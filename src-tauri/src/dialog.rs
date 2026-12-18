use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetDlgCtrlID, GetDlgItem, GetParent, GetWindowRect, SendMessageTimeoutW,
    IDOK, SMTO_ABORTIFHUNG, WM_COMMAND, WM_GETTEXT, WM_GETTEXTLENGTH, WM_SETTEXT,
};

use crate::explorer::get_class_name;

pub fn get_visible_window_rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if hr.is_ok() {
        return Some(rect);
    }
    unsafe { GetWindowRect(hwnd, &mut rect).ok().map(|()| rect) }
}

pub fn find_file_dialog_edit(dialog_hwnd: HWND) -> Option<HWND> {
    if get_class_name(dialog_hwnd) != "#32770" {
        return None;
    }

    struct SearchState {
        has_shell_view: bool,
        edit_hwnd: Option<HWND>,
    }

    unsafe extern "system" fn enum_child(child: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut SearchState) };
        let class = get_class_name(child);

        if class == "DUIViewWndClassName" || class == "SHELLDLL_DefView" {
            state.has_shell_view = true;
        }

        if class == "Edit" && state.edit_hwnd.is_none() {
            let id = unsafe { GetDlgCtrlID(child) };
            let parent_id = unsafe { GetParent(child) }
                .map(|p| unsafe { GetDlgCtrlID(p) })
                .unwrap_or(0);
            let grand_parent_id = unsafe { GetParent(child) }
                .and_then(|p| unsafe { GetParent(p) })
                .map(|gp| unsafe { GetDlgCtrlID(gp) })
                .unwrap_or(0);

            if matches!(id, 1148 | 1152)
                || matches!(parent_id, 1148 | 1152)
                || matches!(grand_parent_id, 1148 | 1152)
            {
                state.edit_hwnd = Some(child);
            }
        }

        BOOL(1)
    }

    let mut state = SearchState {
        has_shell_view: false,
        edit_hwnd: None,
    };
    unsafe {
        let _ = EnumChildWindows(
            dialog_hwnd,
            Some(enum_child),
            LPARAM(&mut state as *mut SearchState as isize),
        );
    }

    if state.has_shell_view {
        state.edit_hwnd
    } else {
        None
    }
}

pub fn switch_file_dialog_dir(
    dialog_hwnd: HWND,
    edit_hwnd: HWND,
    target_dir: &Path,
) -> Result<(), String> {
    let saved_filename = get_window_text_timeout(edit_hwnd).unwrap_or_default();
    let dir_str = target_dir.to_string_lossy().to_string();
    set_window_text_timeout(edit_hwnd, &dir_str)?;

    let ok_btn = unsafe { GetDlgItem(dialog_hwnd, IDOK.0) }.unwrap_or(HWND::default());
    let mut _res = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            dialog_hwnd,
            WM_COMMAND,
            WPARAM(IDOK.0 as usize),
            LPARAM(ok_btn.0 as isize),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut _res),
        )
    };
    if sent.0 == 0 {
        return Err("WM_COMMAND(IDOK) 发送失败或超时".into());
    }

    if !saved_filename.is_empty() {
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            if let Ok(curr) = get_window_text_timeout(edit_hwnd) {
                if curr != dir_str {
                    break;
                }
            }
        }
        let _ = set_window_text_timeout(edit_hwnd, &saved_filename);
    }

    Ok(())
}

pub fn switch_file_dialog_to_file(
    dialog_hwnd: HWND,
    edit_hwnd: HWND,
    file_path: &Path,
) -> Result<(), String> {
    let Some(parent) = file_path.parent() else {
        return switch_file_dialog_dir(dialog_hwnd, edit_hwnd, file_path);
    };
    let file_name = file_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let dir_str = parent.to_string_lossy().to_string();
    set_window_text_timeout(edit_hwnd, &dir_str)?;

    let ok_btn = unsafe { GetDlgItem(dialog_hwnd, IDOK.0) }.unwrap_or(HWND::default());
    let mut _res = 0usize;
    let sent = unsafe {
        SendMessageTimeoutW(
            dialog_hwnd,
            WM_COMMAND,
            WPARAM(IDOK.0 as usize),
            LPARAM(ok_btn.0 as isize),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut _res),
        )
    };
    if sent.0 == 0 {
        return Err("WM_COMMAND(IDOK) 发送失败或超时".into());
    }

    if !file_name.is_empty() {
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            if let Ok(curr) = get_window_text_timeout(edit_hwnd) {
                if curr != dir_str {
                    break;
                }
            }
        }
        let _ = set_window_text_timeout(edit_hwnd, &file_name);
    }

    Ok(())
}

fn get_window_text_timeout(hwnd: HWND) -> Result<String, String> {
    let mut len = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETTEXTLENGTH,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            300,
            Some(&mut len),
        )
    };
    if ok.0 == 0 {
        return Err("WM_GETTEXTLENGTH failed".into());
    }
    if len == 0 {
        return Ok(String::new());
    }

    let mut buf = vec![0u16; len + 1];
    let mut copied = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            WPARAM(buf.len()),
            LPARAM(buf.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG,
            300,
            Some(&mut copied),
        )
    };
    if ok.0 == 0 {
        return Err("WM_GETTEXT failed".into());
    }
    Ok(OsString::from_wide(&buf[..copied])
        .to_string_lossy()
        .into_owned())
}

fn set_window_text_timeout(hwnd: HWND, text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let mut res = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_SETTEXT,
            WPARAM(0),
            LPARAM(wide.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut res),
        )
    };
    if ok.0 == 0 {
        return Err("WM_SETTEXT failed (target window may be elevated)".into());
    }
    Ok(())
}

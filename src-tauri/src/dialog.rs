use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    VIRTUAL_KEY, VK_D, VK_MENU, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetDlgCtrlID, GetDlgItem, GetParent, GetWindowRect, IsWindowVisible,
    SendMessageTimeoutW, SetForegroundWindow, IDOK, SMTO_ABORTIFHUNG, WM_COMMAND, WM_GETTEXT,
    WM_GETTEXTLENGTH, WM_SETTEXT,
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
        open_edit: Option<HWND>,     // IFileOpenDialog / legacy (ID 1148 / 1152)
        save_edit: Option<HWND>,     // IFileSaveDialog (FloatNotifySink -> ComboBox -> Edit 1001)
        fallback_edit: Option<HWND>, // Visible Edit id=1001 not in Address Band
    }

    unsafe extern "system" fn enum_child(child: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut SearchState) };
        let class = get_class_name(child);

        if class == "DUIViewWndClassName" || class == "SHELLDLL_DefView" {
            state.has_shell_view = true;
        }

        if class == "Edit" {
            let id = unsafe { GetDlgCtrlID(child) };
            let parent = unsafe { GetParent(child) }.ok();
            let grand_parent = parent.and_then(|p| unsafe { GetParent(p) }.ok());

            let parent_id = parent.map(|p| unsafe { GetDlgCtrlID(p) }).unwrap_or(0);
            let grand_parent_id = grand_parent
                .map(|gp| unsafe { GetDlgCtrlID(gp) })
                .unwrap_or(0);

            // 优先级 1：IFileOpenDialog / 老式 GetOpenFileName & GetSaveFileName（ID 1148 / 1152）
            if state.open_edit.is_none()
                && (matches!(id, 1148 | 1152)
                    || matches!(parent_id, 1148 | 1152)
                    || matches!(grand_parent_id, 1148 | 1152))
            {
                state.open_edit = Some(child);
                return BOOL(1);
            }

            // 优先级 2：Win10/11 现代 IFileSaveDialog（Typora / 记事本保存 / Chrome 另存为等）
            // 控件树为 FloatNotifySink -> ComboBox(0) -> Edit(1001, visible)
            if state.save_edit.is_none() && unsafe { IsWindowVisible(child).as_bool() } {
                let parent_cls = parent.map(get_class_name).unwrap_or_default();
                let gp_cls = grand_parent.map(get_class_name).unwrap_or_default();
                if parent_cls == "ComboBox" && gp_cls == "FloatNotifySink" {
                    state.save_edit = Some(child);
                    return BOOL(1);
                }

                // 优先级 3：兜底匹配可见的 Edit(1001)，排除地址栏(41477)与搜索框
                if state.fallback_edit.is_none()
                    && id == 1001
                    && parent_id != 41477
                    && grand_parent_id != 41477
                    && parent_cls != "Address Band Root"
                    && gp_cls != "Address Band Root"
                    && gp_cls != "ComboBoxEx32"
                {
                    state.fallback_edit = Some(child);
                }
            }
        }

        BOOL(1)
    }

    let mut state = SearchState {
        has_shell_view: false,
        open_edit: None,
        save_edit: None,
        fallback_edit: None,
    };
    unsafe {
        let _ = EnumChildWindows(
            dialog_hwnd,
            Some(enum_child),
            LPARAM(&mut state as *mut SearchState as isize),
        );
    }

    if state.has_shell_view {
        state
            .open_edit
            .or(state.save_edit)
            .or(state.fallback_edit)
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
    let mut dir_str = target_dir.to_string_lossy().to_string();
    // 末尾补 `\`：确保 IFileSaveDialog（如 Typora 保存 .md）100% 当作目录跳转，绝不会误拼扩展名或误触发保存！
    if !dir_str.ends_with('\\') {
        dir_str.push('\\');
    }
    if set_window_text_timeout(edit_hwnd, &dir_str).is_err() {
        // 兜底：部分非标准魔改对话框走 Alt+D 地址栏输入路径导航
        return fallback_address_bar_navigate(dialog_hwnd, &dir_str);
    }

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
        return fallback_address_bar_navigate(dialog_hwnd, &dir_str);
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

    let mut dir_str = parent.to_string_lossy().to_string();
    if !dir_str.ends_with('\\') {
        dir_str.push('\\');
    }
    if set_window_text_timeout(edit_hwnd, &dir_str).is_err() {
        // 兜底：部分非标准魔改对话框走 Alt+D 地址栏输入路径导航
        return fallback_address_bar_navigate(dialog_hwnd, &dir_str);
    }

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
        return fallback_address_bar_navigate(dialog_hwnd, &dir_str);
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

/// 兜底方案：向对话框发送 Alt+D 聚焦地址栏，再输入目录路径回车（不干扰文件名框与剪贴板）。
fn fallback_address_bar_navigate(dialog_hwnd: HWND, dir_str: &str) -> Result<(), String> {
    unsafe {
        let _ = SetForegroundWindow(dialog_hwnd);
    }
    thread::sleep(Duration::from_millis(40));

    let alt_d = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MENU,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_D,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_D,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MENU,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&alt_d, std::mem::size_of::<INPUT>() as i32);
    }
    thread::sleep(Duration::from_millis(60));

    let mut inputs = Vec::with_capacity(dir_str.len() * 2 + 2);
    for u in dir_str.encode_utf16() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: u,
                    dwFlags: KEYEVENTF_UNICODE,
                    ..Default::default()
                },
            },
        });
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: u,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        });
    }
    inputs.push(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_RETURN,
                ..Default::default()
            },
        },
    });
    inputs.push(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_RETURN,
                dwFlags: KEYEVENTF_KEYUP,
                ..Default::default()
            },
        },
    });
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
    Ok(())
}

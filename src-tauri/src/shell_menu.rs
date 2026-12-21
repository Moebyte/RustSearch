//! Native Windows Shell Context Menu (`IContextMenu` / `IContextMenu2` / `IContextMenu3`) manager.
//! Runs on a lazy, single-threaded COM STA worker so Shell Extensions (WinRAR, 7-Zip, Start11,
//! Kaspersky, Open With, Properties, etc.) can populate lazy submenus and invoke commands safely
//! on the exact STA thread that created them, while keeping 0 extra RAM when idle!

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::mpsc::{self, Sender};
use std::thread;

use base64::Engine as _;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use windows::core::{w, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    IContextMenu, IContextMenu2, IContextMenu3, IShellFolder, SHBindToParent, SHParseDisplayName,
    CMF_EXPLORE, CMF_NORMAL, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, SEE_MASK_UNICODE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, GetMenuItemCount, GetMenuItemInfoW, RegisterClassW, ASFW_ANY, HMENU,
    HWND_MESSAGE, MENUITEMINFOW, MFS_DISABLED, MFS_GRAYED, MFT_SEPARATOR, MIIM_BITMAP, MIIM_FTYPE,
    MIIM_ID, MIIM_STATE, MIIM_STRING, MIIM_SUBMENU, SW_SHOWNORMAL, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_INITMENUPOPUP, WNDCLASSW,
};

const CMD_ID_FIRST: u32 = 1;
const CMD_ID_LAST: u32 = 0x7FFF;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellMenuItem {
    pub cmd_id: u32,
    pub label: String,
    pub pinyin: String,
    pub icon: Option<String>,
    pub has_submenu: bool,
    pub children: Vec<ShellMenuItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellMenuResponse {
    pub session_id: u64,
    pub items: Vec<ShellMenuItem>,
}

enum WorkerMsg {
    Load {
        path: String,
        reply: mpsc::Sender<Result<ShellMenuResponse, String>>,
    },
    Invoke {
        session_id: u64,
        cmd_id: u32,
        reply: mpsc::Sender<Result<(), String>>,
    },
    Release,
}

struct ActiveSession {
    session_id: u64,
    cm: IContextMenu,
    hmenu: HMENU,
}

impl Drop for ActiveSession {
    fn drop(&mut self) {
        if !self.hmenu.is_invalid() {
            unsafe {
                let _ = DestroyMenu(self.hmenu);
            }
        }
    }
}

pub struct ShellMenuManager {
    tx: Mutex<Option<Sender<WorkerMsg>>>,
}

impl ShellMenuManager {
    pub fn new() -> Self {
        Self {
            tx: Mutex::new(None),
        }
    }

    fn ensure_worker(&self) -> Result<Sender<WorkerMsg>, String> {
        let mut guard = self.tx.lock();
        if let Some(ref tx) = *guard {
            return Ok(tx.clone());
        }
        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        thread::Builder::new()
            .name("rustsearch-shell-menu-sta".to_string())
            .spawn(move || sta_worker_loop(rx))
            .map_err(|e| format!("启动右键菜单 STA 线程失败: {e}"))?;
        *guard = Some(tx.clone());
        Ok(tx)
    }

    pub fn load_menu(&self, path: String) -> Result<ShellMenuResponse, String> {
        let tx = self.ensure_worker()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(WorkerMsg::Load {
            path,
            reply: reply_tx,
        })
        .map_err(|_| "右键菜单工作线程已关闭".to_string())?;
        reply_rx
            .recv_timeout(std::time::Duration::from_secs(6))
            .map_err(|_| "读取系统右键菜单超时".to_string())?
    }

    pub fn invoke_command(&self, session_id: u64, cmd_id: u32) -> Result<(), String> {
        let tx = self.ensure_worker()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(WorkerMsg::Invoke {
            session_id,
            cmd_id,
            reply: reply_tx,
        })
        .map_err(|_| "右键菜单工作线程已关闭".to_string())?;
        reply_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .map_err(|_| "执行系统右键菜单超时".to_string())?
    }

    pub fn release(&self) {
        if let Some(ref tx) = *self.tx.lock() {
            let _ = tx.send(WorkerMsg::Release);
        }
    }
}

fn sta_worker_loop(rx: mpsc::Receiver<WorkerMsg>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let hidden_hwnd = create_hidden_host_window();
    let mut next_session_id: u64 = 1;
    let mut active: Option<ActiveSession> = None;

    while let Ok(msg) = rx.recv() {
        match msg {
            WorkerMsg::Load { path, reply } => {
                // 先销毁上一次会话，防止 HMENU 与 COM 扩展句柄堆积
                active = None;
                let sid = next_session_id;
                next_session_id = next_session_id.wrapping_add(1).max(1);
                match query_shell_menu(&path, hidden_hwnd, sid) {
                    Ok((session, items)) => {
                        active = Some(session);
                        let _ = reply.send(Ok(ShellMenuResponse {
                            session_id: sid,
                            items,
                        }));
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
            WorkerMsg::Invoke {
                session_id,
                cmd_id,
                reply,
            } => {
                let res = match active.as_ref() {
                    Some(sess) if sess.session_id == session_id => {
                        invoke_shell_command(&sess.cm, hidden_hwnd, cmd_id)
                    }
                    _ => Err("右键菜单会话已过期，请重新按 → 打开动作菜单".to_string()),
                };
                // 执行完毕后立即释放 COM 对象与 HMENU
                active = None;
                let _ = reply.send(res);
            }
            WorkerMsg::Release => {
                active = None;
            }
        }
    }

    drop(active);
    if !hidden_hwnd.0.is_null() {
        unsafe {
            let _ = DestroyWindow(hidden_hwnd);
        }
    }
    unsafe {
        CoUninitialize();
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn create_hidden_host_window() -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = w!("RustSearchShellMenuHost");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(host_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            cls,
            w!("RustSearchShellMenuHost"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            hinst,
            None,
        )
        .unwrap_or_default()
    }
}

fn query_shell_menu(
    path: &str,
    host_hwnd: HWND,
    session_id: u64,
) -> Result<(ActiveSession, Vec<ShellMenuItem>), String> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut pidl = std::ptr::null_mut();
        SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None)
            .map_err(|e| format!("无法解析文件路径: {e}"))?;
        if pidl.is_null() {
            return Err("路径 PIDL 为空".to_string());
        }

        let mut child_pidl = std::ptr::null_mut();
        let folder_res: windows::core::Result<IShellFolder> =
            SHBindToParent(pidl, Some(&mut child_pidl));
        let folder = match folder_res {
            Ok(f) => f,
            Err(e) => {
                CoTaskMemFree(Some(pidl as *const _));
                return Err(format!("无法绑定父文件夹: {e}"));
            }
        };

        let child_arr = [child_pidl as *const _];
        let cm_res: windows::core::Result<IContextMenu> =
            folder.GetUIObjectOf(host_hwnd, &child_arr, None);
        CoTaskMemFree(Some(pidl as *const _));
        let cm = cm_res.map_err(|e| format!("获取系统右键菜单失败: {e}"))?;

        let hmenu = CreatePopupMenu().map_err(|e| format!("创建菜单失败: {e}"))?;
        let hr = cm.QueryContextMenu(
            hmenu,
            0,
            CMD_ID_FIRST,
            CMD_ID_LAST,
            CMF_NORMAL | CMF_EXPLORE,
        );
        if hr.is_err() {
            let _ = DestroyMenu(hmenu);
            return Err(format!("填充系统右键菜单失败: {:?}", hr.err()));
        }

        let cm2 = cm.cast::<IContextMenu2>().ok();
        let cm3 = cm.cast::<IContextMenu3>().ok();
        let items = enumerate_hmenu(hmenu, cm2.as_ref(), cm3.as_ref(), 0);

        Ok((
            ActiveSession {
                session_id,
                cm,
                hmenu,
            },
            items,
        ))
    }
}

unsafe fn enumerate_hmenu(
    hmenu: HMENU,
    cm2: Option<&IContextMenu2>,
    cm3: Option<&IContextMenu3>,
    depth: usize,
) -> Vec<ShellMenuItem> {
    let count = GetMenuItemCount(hmenu);
    if count <= 0 {
        return Vec::new();
    }

    let mut out = Vec::new();
    let max_items = if depth == 0 { 64 } else { 40 };

    for idx in 0..count.min(max_items) {
        let mut mii = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_BITMAP | MIIM_STRING,
            ..Default::default()
        };
        // 先探字符串长度
        if GetMenuItemInfoW(hmenu, idx as u32, true, &mut mii).is_err() {
            continue;
        }
        if (mii.fType.0 & MFT_SEPARATOR.0) != 0 {
            continue;
        }
        if (mii.fState.0 & (MFS_DISABLED.0 | MFS_GRAYED.0)) != 0 {
            continue;
        }
        if mii.cch == 0 {
            continue;
        }

        let mut text_buf = vec![0u16; (mii.cch as usize) + 2];
        mii.dwTypeData = windows::core::PWSTR(text_buf.as_mut_ptr());
        mii.cch = text_buf.len() as u32;
        if GetMenuItemInfoW(hmenu, idx as u32, true, &mut mii).is_err() {
            continue;
        }

        let actual_len = text_buf.iter().position(|&c| c == 0).unwrap_or(text_buf.len());
        let raw_label = OsString::from_wide(&text_buf[..actual_len])
            .to_string_lossy()
            .into_owned();
        let label = clean_menu_label(&raw_label);
        if label.is_empty() {
            continue;
        }

        let icon = extract_menu_bitmap_png(mii.hbmpItem);
        let sub = mii.hSubMenu;
        let has_sub = !sub.is_invalid() && !sub.0.is_null();

        let children = if has_sub && depth < 2 {
            // 通知延迟加载子菜单的壳扩展（WinRAR / 7-Zip / 打开方式 / 发送到等）填充子菜单！
            let wp = WPARAM(sub.0 as usize);
            let lp = LPARAM(idx as isize);
            if let Some(c3) = cm3 {
                let mut lres = LRESULT(0);
                let _ = c3.HandleMenuMsg2(
                    WM_INITMENUPOPUP,
                    wp,
                    lp,
                    Some(&mut lres as *mut LRESULT),
                );
            } else if let Some(c2) = cm2 {
                let _ = c2.HandleMenuMsg(WM_INITMENUPOPUP, wp, lp);
            }
            enumerate_hmenu(sub, cm2, cm3, depth + 1)
        } else {
            Vec::new()
        };

        // 跳过既没有有效命令 ID 又没有可用子项的空占位项
        let valid_cmd = mii.wID >= CMD_ID_FIRST && mii.wID <= CMD_ID_LAST;
        if !has_sub && !valid_cmd {
            continue;
        }
        if has_sub && children.is_empty() && !valid_cmd {
            continue;
        }

        let pinyin = crate::apps::extract_pinyin_index(&label);
        out.push(ShellMenuItem {
            cmd_id: if has_sub && !children.is_empty() {
                0
            } else {
                mii.wID
            },
            label,
            pinyin,
            icon,
            has_submenu: has_sub && !children.is_empty(),
            children,
        });
    }

    out
}

fn invoke_shell_command(cm: &IContextMenu, host_hwnd: HWND, cmd_id: u32) -> Result<(), String> {
    if cmd_id < CMD_ID_FIRST || cmd_id > CMD_ID_LAST {
        return Err("无效的系统菜单命令 ID".to_string());
    }
    let offset = (cmd_id - CMD_ID_FIRST) as usize;
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let cmi = CMINVOKECOMMANDINFOEX {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: SEE_MASK_UNICODE,
            hwnd: host_hwnd,
            lpVerb: PCSTR(offset as *const u8),
            lpVerbW: PCWSTR(offset as *const u16),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        cm.InvokeCommand(&cmi as *const _ as *const CMINVOKECOMMANDINFO)
            .map_err(|e| format!("执行右键菜单命令失败: {e}"))
    }
}

/// 清理 Win32 菜单快捷键标记：`"打开(&O)" -> "打开(O)"`、`"&Open" -> "Open"`、`"A && B" -> "A & B"`，并去掉 Tab 后的快捷键提示。
pub fn clean_menu_label(raw: &str) -> String {
    let head = raw.split('\t').next().unwrap_or(raw).trim();
    let mut out = String::with_capacity(head.len());
    let mut chars = head.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                chars.next();
                out.push('&');
            }
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// 将 Win32 菜单项的 `HBITMAP`（`hbmpItem`）转为 PNG Data URL，自动跳过系统哨兵句柄（`HBMMENU_*`）。
unsafe fn extract_menu_bitmap_png(hbmp: HBITMAP) -> Option<String> {
    let raw = hbmp.0 as isize;
    // HBMMENU_CALLBACK (-1), HBMMENU_SYSTEM (1)..HBMMENU_POPUP_MINIMIZE (11) 不是真实位图
    if raw <= 16 || raw == -1 {
        return None;
    }

    let mut bm = BITMAP::default();
    let got = GetObjectW(
        hbmp,
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bm as *mut _ as *mut _),
    );
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 || bm.bmWidth > 128 || bm.bmHeight > 128 {
        return None;
    }

    let w = bm.bmWidth as usize;
    let h = bm.bmHeight as usize;
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let hdc = CreateCompatibleDC(None);
    if hdc.is_invalid() {
        return None;
    }

    let mut bgra = vec![0u8; w * h * 4];
    let lines = GetDIBits(
        hdc,
        hbmp,
        0,
        h as u32,
        Some(bgra.as_mut_ptr() as *mut _),
        &mut bmi,
        DIB_RGB_COLORS,
    );
    let _ = DeleteDC(hdc);
    if lines == 0 {
        return None;
    }

    let any_alpha = bgra.chunks_exact(4).any(|px| px[3] != 0);
    let mut rgba = vec![0u8; w * h * 4];
    for (src, dst) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        let a = if any_alpha { src[3] } else { 255 };
        // 32-bit menu bitmaps are often premultiplied (PARGB); unpremultiply for crisp PNG rendering
        if any_alpha && a > 0 && a < 255 {
            let af = a as f32 / 255.0;
            dst[0] = ((src[2] as f32 / af).min(255.0)) as u8;
            dst[1] = ((src[1] as f32 / af).min(255.0)) as u8;
            dst[2] = ((src[0] as f32 / af).min(255.0)) as u8;
        } else {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
        }
        dst[3] = a;
    }

    let mut png_bytes = Vec::with_capacity(512);
    {
        let mut enc = png::Encoder::new(&mut png_bytes, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
    }

    let b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    Some(format!("data:image/png;base64,{b64}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_menu_label() {
        assert_eq!(clean_menu_label("打开(&O)"), "打开(O)");
        assert_eq!(clean_menu_label("&Open\tEnter"), "Open");
        assert_eq!(clean_menu_label("以管理员身份运行(&A)"), "以管理员身份运行(A)");
        assert_eq!(clean_menu_label("Cut && Paste"), "Cut & Paste");
    }

    #[test]
    fn test_query_real_shell_context_menu() {
        let mgr = ShellMenuManager::new();
        let resp = mgr
            .load_menu("C:\\Windows\\notepad.exe".to_string())
            .expect("should load Windows IContextMenu for notepad.exe");
        assert!(resp.session_id > 0);
        assert!(
            !resp.items.is_empty(),
            "expected native Windows shell menu items"
        );
        mgr.release();
    }
}

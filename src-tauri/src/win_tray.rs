use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT, WPARAM, LPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    PostMessageW, SetForegroundWindow, TrackPopupMenuEx, HICON, LR_DEFAULTCOLOR, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

use crate::config::AppConfig;

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 10;
const TRAY_UID: u32 = 0x5253_5352; // "RSSR"

pub const CMD_OPEN_SEARCH: u32 = 1001;
pub const CMD_OPEN_SETTINGS: u32 = 1002;
pub const CMD_INSTALL_SERVICE: u32 = 1003;
pub const CMD_REINDEX: u32 = 1004;
pub const CMD_TOGGLE_AUTOSTART: u32 = 1005;
pub const CMD_CHECK_UPDATE: u32 = 1006;
pub const CMD_OPEN_ABOUT: u32 = 1007;
pub const CMD_QUIT: u32 = 1008;

pub struct NativeTray {
    hwnd: HWND,
    hicon: HICON,
    added: bool,
}

impl NativeTray {
    pub fn new(hwnd: HWND) -> Self {
        let hicon = create_png_icon(include_bytes!("../icons/32x32.png"));
        let mut tray = Self {
            hwnd,
            hicon,
            added: false,
        };
        tray.add();
        tray
    }

    pub fn add(&mut self) {
        unsafe {
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_UID,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_TRAY_CALLBACK,
                hIcon: self.hicon,
                ..Default::default()
            };
            let tip = "RustSearch · 双击 Ctrl 秒搜全盘";
            for (i, ch) in tip.encode_utf16().take(127).enumerate() {
                nid.szTip[i] = ch;
            }
            self.added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        }
    }

    pub fn re_add(&mut self) {
        self.add();
    }

    pub fn remove(&mut self) {
        if self.added {
            unsafe {
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: self.hwnd,
                    uID: TRAY_UID,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.added = false;
        }
    }

    pub fn show_context_menu(&self, cfg: &AppConfig, service_connected: bool) -> Option<u32> {
        let zh = cfg.language != "en";
        unsafe {
            let hmenu = CreatePopupMenu().ok()?;

            append_str(
                hmenu,
                MF_STRING,
                CMD_OPEN_SEARCH as usize,
                if zh { "打开搜索 (双击 Ctrl)" } else { "Open Search (Double Ctrl)" },
            );
            append_str(
                hmenu,
                MF_STRING,
                CMD_OPEN_SETTINGS as usize,
                if zh { "设置与索引状态" } else { "Settings & Index Status" },
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

            if service_connected {
                append_str(
                    hmenu,
                    MF_STRING,
                    CMD_REINDEX as usize,
                    if zh { "重新扫描 NTFS 索引" } else { "Reindex NTFS Volumes" },
                );
            } else {
                append_str(
                    hmenu,
                    MF_STRING,
                    CMD_INSTALL_SERVICE as usize,
                    if zh {
                        "安装并启动 NTFS 索引服务 (需管理员)"
                    } else {
                        "Install & Start NTFS Index Service (Admin)"
                    },
                );
            }

            let autostart_flag = if cfg.auto_start {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            append_str(
                hmenu,
                autostart_flag,
                CMD_TOGGLE_AUTOSTART as usize,
                if zh { "开机自启" } else { "Launch at Startup" },
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

            append_str(
                hmenu,
                MF_STRING,
                CMD_CHECK_UPDATE as usize,
                if zh { "检查更新" } else { "Check for Updates" },
            );
            append_str(
                hmenu,
                MF_STRING,
                CMD_OPEN_ABOUT as usize,
                if zh { "关于 RustSearch" } else { "About RustSearch" },
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

            append_str(
                hmenu,
                MF_STRING,
                CMD_QUIT as usize,
                if zh { "退出 RustSearch" } else { "Quit RustSearch" },
            );

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);

            let chosen = TrackPopupMenuEx(
                hmenu,
                (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                pt.x,
                pt.y,
                self.hwnd,
                None,
            );
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(hmenu);

            if chosen.0 > 0 {
                Some(chosen.0 as u32)
            } else {
                None
            }
        }
    }
}

impl Drop for NativeTray {
    fn drop(&mut self) {
        self.remove();
        if !self.hicon.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

unsafe fn append_str(
    hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS,
    id: usize,
    text: &str,
) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let _ = AppendMenuW(hmenu, flags, id, PCWSTR(wide.as_ptr()));
}

fn create_png_icon(png_bytes: &[u8]) -> HICON {
    unsafe {
        CreateIconFromResourceEx(png_bytes, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR)
            .unwrap_or_default()
    }
}

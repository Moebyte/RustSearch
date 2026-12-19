use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LCONTROL, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RWIN,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetWindowLongW, GetWindowRect, PostMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, GWL_STYLE, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WS_CAPTION,
};

use crate::dialog::get_visible_window_rect;
use crate::explorer::{get_class_name, is_explorer_file_list_focused, is_native_windows_explorer};

const VK_F: u32 = b'F' as u32;
const VK_G: u32 = b'G' as u32;

static TARGET_DAEMON_HWND: AtomicU64 = AtomicU64::new(0);
static MSG_OPEN_SEARCH: AtomicU32 = AtomicU32::new(0);
static MSG_DIALOG_QUICK_SWITCH: AtomicU32 = AtomicU32::new(0);
static MSG_DIALOG_SEARCH: AtomicU32 = AtomicU32::new(0);
static MSG_TERMINAL_QUICK_CD: AtomicU32 = AtomicU32::new(0);
static MSG_DIALOG_QUICK_MENU: AtomicU32 = AtomicU32::new(0);
static MSG_EXPLORER_TYPE_SEARCH: AtomicU32 = AtomicU32::new(0);

static DOUBLE_CTRL_ENABLED: AtomicBool = AtomicBool::new(true);
static DOUBLE_CTRL_WINDOW_MS: AtomicU64 = AtomicU64::new(380);
static PAUSE_IN_FULLSCREEN: AtomicBool = AtomicBool::new(true);
static DIALOG_ACTIVE: AtomicBool = AtomicBool::new(false);
static ACTIVE_DIALOG_HWND: AtomicU64 = AtomicU64::new(0);
static DIALOG_MIDDLE_CLICK_ENABLED: AtomicBool = AtomicBool::new(true);
static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);
static EXPLORER_ACTIVE: AtomicBool = AtomicBool::new(false);
static ACTIVE_EXPLORER_HWND: AtomicU64 = AtomicU64::new(0);
static EXPLORER_TYPE_SEARCH_ENABLED: AtomicBool = AtomicBool::new(true);

// 双击 Ctrl 状态机（完全无锁，零阻塞）
static CTRL_DOWN: AtomicBool = AtomicBool::new(false);
static OTHER_KEY_DURING_CTRL: AtomicBool = AtomicBool::new(false);
static LAST_CLEAN_CTRL_UP_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub struct InputHooksGuard {
    kb: HHOOK,
    mouse: HHOOK,
}

impl Drop for InputHooksGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.kb.is_invalid() {
                let _ = UnhookWindowsHookEx(self.kb);
            }
            if !self.mouse.is_invalid() {
                let _ = UnhookWindowsHookEx(self.mouse);
            }
        }
    }
}

pub fn set_double_ctrl_config(enabled: bool, window_ms: u32) {
    DOUBLE_CTRL_ENABLED.store(enabled, Ordering::Relaxed);
    DOUBLE_CTRL_WINDOW_MS.store(window_ms as u64, Ordering::Relaxed);
}

pub fn set_pause_in_fullscreen(enabled: bool) {
    PAUSE_IN_FULLSCREEN.store(enabled, Ordering::Relaxed);
}

/// 检测当前是否处于全屏游戏 / 独占 D3D / 无边框全屏应用或全屏演示状态，避免玩游戏连按 Ctrl 蹲起时误弹搜索窗抢焦点。
fn is_fullscreen_game_or_app() -> bool {
    unsafe {
        if let Ok(state) = SHQueryUserNotificationState() {
            if state == QUNS_BUSY
                || state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_PRESENTATION_MODE
            {
                return true;
            }
        }
        // 兼容现代无边框全屏游戏（Borderless Fullscreen）：前台窗口完全铺满整块显示器（压过任务栏）且非桌面宿主
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let cls = get_class_name(fg);
        if matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
        let mut rc = RECT::default();
        if GetWindowRect(fg, &mut rc).is_err() {
            return false;
        }
        let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return false;
        }
        let mon = mi.rcMonitor;
        let covers_full_monitor =
            rc.left <= mon.left && rc.top <= mon.top && rc.right >= mon.right && rc.bottom >= mon.bottom;
        if !covers_full_monitor {
            return false;
        }
        // 排除带标题栏的普通最大化窗口（只拦截真正的无边框全屏游戏/视频/演示窗口）
        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        (style & WS_CAPTION.0) != WS_CAPTION.0
    }
}

pub fn set_dialog_middle_click_enabled(enabled: bool) {
    DIALOG_MIDDLE_CLICK_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn set_dialog_active(active: bool, dialog_hwnd: HWND) {
    DIALOG_ACTIVE.store(active, Ordering::Relaxed);
    ACTIVE_DIALOG_HWND.store(if active { dialog_hwnd.0 as u64 } else { 0 }, Ordering::Relaxed);
}

pub fn set_terminal_active(active: bool) {
    TERMINAL_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn set_explorer_type_search_enabled(enabled: bool) {
    EXPLORER_TYPE_SEARCH_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn set_explorer_active(active: bool, explorer_hwnd: HWND) {
    EXPLORER_ACTIVE.store(active, Ordering::Relaxed);
    ACTIVE_EXPLORER_HWND.store(
        if active { explorer_hwnd.0 as u64 } else { 0 },
        Ordering::Relaxed,
    );
}

pub fn install_hooks(
    daemon_hwnd: HWND,
    wm_open_search: u32,
    wm_dialog_quick_switch: u32,
    wm_dialog_search: u32,
    wm_terminal_quick_cd: u32,
    wm_dialog_quick_menu: u32,
    wm_explorer_type_search: u32,
) -> Option<InputHooksGuard> {
    TARGET_DAEMON_HWND.store(daemon_hwnd.0 as u64, Ordering::SeqCst);
    MSG_OPEN_SEARCH.store(wm_open_search, Ordering::SeqCst);
    MSG_DIALOG_QUICK_SWITCH.store(wm_dialog_quick_switch, Ordering::SeqCst);
    MSG_DIALOG_SEARCH.store(wm_dialog_search, Ordering::SeqCst);
    MSG_TERMINAL_QUICK_CD.store(wm_terminal_quick_cd, Ordering::SeqCst);
    MSG_DIALOG_QUICK_MENU.store(wm_dialog_quick_menu, Ordering::SeqCst);
    MSG_EXPLORER_TYPE_SEARCH.store(wm_explorer_type_search, Ordering::SeqCst);

    let kb = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_ll_proc), None, 0) }
        .unwrap_or_default();
    let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_ll_proc), None, 0) }
        .unwrap_or_default();

    Some(InputHooksGuard { kb, mouse })
}

unsafe extern "system" fn kb_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let vk = kb.vkCode;
        let is_ctrl_key = vk == VK_LCONTROL.0 as u32 || vk == VK_RCONTROL.0 as u32;

        // 1. 双击 Ctrl 状态机
        if DOUBLE_CTRL_ENABLED.load(Ordering::Relaxed) {
            match msg {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    if is_ctrl_key {
                        if !CTRL_DOWN.swap(true, Ordering::Relaxed) {
                            OTHER_KEY_DURING_CTRL.store(false, Ordering::Relaxed);
                        }
                    } else if CTRL_DOWN.load(Ordering::Relaxed) {
                        OTHER_KEY_DURING_CTRL.store(true, Ordering::Relaxed);
                    }
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    if is_ctrl_key {
                        CTRL_DOWN.store(false, Ordering::Relaxed);
                        let dirty = OTHER_KEY_DURING_CTRL.swap(false, Ordering::Relaxed);
                        if !dirty {
                            let now = now_ms();
                            let prev = LAST_CLEAN_CTRL_UP_MS.load(Ordering::Relaxed);
                            let limit = DOUBLE_CTRL_WINDOW_MS.load(Ordering::Relaxed);
                            if prev > 0 && now.saturating_sub(prev) <= limit {
                                LAST_CLEAN_CTRL_UP_MS.store(0, Ordering::Relaxed);
                                if !(PAUSE_IN_FULLSCREEN.load(Ordering::Relaxed)
                                    && is_fullscreen_game_or_app())
                                {
                                    post_to_daemon(MSG_OPEN_SEARCH.load(Ordering::Relaxed));
                                }
                            } else {
                                LAST_CLEAN_CTRL_UP_MS.store(now, Ordering::Relaxed);
                            }
                        } else {
                            LAST_CLEAN_CTRL_UP_MS.store(0, Ordering::Relaxed);
                        }
                    }
                }
                _ => {}
            }
        }

        // 2. 文件对话框激活时拦截 Ctrl+G / Ctrl+F；终端激活时拦截 Ctrl+G 自动 cd
        if msg == WM_KEYDOWN
            && (DIALOG_ACTIVE.load(Ordering::Relaxed) || TERMINAL_ACTIVE.load(Ordering::Relaxed))
        {
            let ctrl = unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0;
            let alt = unsafe { GetAsyncKeyState(VK_MENU.0 as i32) } < 0;
            let win = unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) } < 0
                || unsafe { GetAsyncKeyState(VK_RWIN.0 as i32) } < 0;

            if ctrl && !alt && !win {
                if DIALOG_ACTIVE.load(Ordering::Relaxed) {
                    if vk == VK_G {
                        OTHER_KEY_DURING_CTRL.store(true, Ordering::Relaxed);
                        post_to_daemon(MSG_DIALOG_QUICK_SWITCH.load(Ordering::Relaxed));
                        return LRESULT(1);
                    }
                    if vk == VK_F {
                        OTHER_KEY_DURING_CTRL.store(true, Ordering::Relaxed);
                        post_to_daemon(MSG_DIALOG_SEARCH.load(Ordering::Relaxed));
                        return LRESULT(1);
                    }
                } else if TERMINAL_ACTIVE.load(Ordering::Relaxed) && vk == VK_G {
                    OTHER_KEY_DURING_CTRL.store(true, Ordering::Relaxed);
                    post_to_daemon(MSG_TERMINAL_QUICK_CD.load(Ordering::Relaxed));
                    return LRESULT(1);
                }
            }
        }

        // 3. 资源管理器原地「即输即搜」：直接读取真实 GetForegroundWindow()（不惧事件滞后），
        // 仅在 Win10/11 资源管理器文件列表聚焦且无修饰键时拦截首字符（A-Z / 0-9），右下角瞬弹当前目录搜索框！
        if msg == WM_KEYDOWN
            && (kb.flags.0 & LLKHF_INJECTED.0) == 0
            && EXPLORER_TYPE_SEARCH_ENABLED.load(Ordering::Relaxed)
            && ((b'A' as u32..=b'Z' as u32).contains(&vk)
                || (b'0' as u32..=b'9' as u32).contains(&vk))
        {
            let ctrl = unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0;
            let alt = unsafe { GetAsyncKeyState(VK_MENU.0 as i32) } < 0;
            let win = unsafe { GetAsyncKeyState(VK_LWIN.0 as i32) } < 0
                || unsafe { GetAsyncKeyState(VK_RWIN.0 as i32) } < 0;
            if !ctrl && !alt && !win {
                let fg = unsafe { GetForegroundWindow() };
                if !fg.0.is_null()
                    && is_native_windows_explorer(fg)
                    && is_explorer_file_list_focused(fg)
                {
                    let ch = if (b'A' as u32..=b'Z' as u32).contains(&vk) {
                        ((vk as u8) + 32) as usize
                    } else {
                        vk as usize
                    };
                    let raw = TARGET_DAEMON_HWND.load(Ordering::Relaxed);
                    let m = MSG_EXPLORER_TYPE_SEARCH.load(Ordering::Relaxed);
                    if raw != 0 && m != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                HWND(raw as *mut _),
                                m,
                                WPARAM(ch),
                                LPARAM(fg.0 as isize),
                            );
                        }
                        return LRESULT(1);
                    }
                }
            }
        }
    }

    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// 1. 按住 Ctrl 期间发生鼠标点击或滚轮缩放时标记组合修饰，彻底杜绝 Ctrl+左键多选 / Ctrl+滚轮缩放误触发双击 Ctrl；
/// 2. 仅当文件对话框激活且鼠标中键点击在对话框区域内时，弹出 Listary 同款快捷目录菜单。
unsafe extern "system" fn mouse_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        if CTRL_DOWN.load(Ordering::Relaxed)
            && matches!(
                msg,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
            )
        {
            OTHER_KEY_DURING_CTRL.store(true, Ordering::Relaxed);
        }

        if msg == WM_MBUTTONDOWN
            && DIALOG_ACTIVE.load(Ordering::Relaxed)
            && DIALOG_MIDDLE_CLICK_ENABLED.load(Ordering::Relaxed)
        {
            let dlg_raw = ACTIVE_DIALOG_HWND.load(Ordering::Relaxed);
            if dlg_raw != 0 {
                let ms = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
                let pt: POINT = ms.pt;
                let dlg = HWND(dlg_raw as *mut _);
                if let Some(rc) = get_visible_window_rect(dlg) {
                    if pt.x >= rc.left && pt.x <= rc.right && pt.y >= rc.top && pt.y <= rc.bottom {
                        post_to_daemon(MSG_DIALOG_QUICK_MENU.load(Ordering::Relaxed));
                        return LRESULT(1);
                    }
                }
            }
        }
    }

    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn post_to_daemon(msg: u32) {
    let raw = TARGET_DAEMON_HWND.load(Ordering::Relaxed);
    if raw != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(HWND(raw as *mut _), msg, WPARAM(0), LPARAM(0));
        }
    }
}

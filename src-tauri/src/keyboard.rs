use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LCONTROL, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
    WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const VK_F: u32 = b'F' as u32;
const VK_G: u32 = b'G' as u32;

static TARGET_DAEMON_HWND: AtomicU64 = AtomicU64::new(0);
static MSG_OPEN_SEARCH: AtomicU32 = AtomicU32::new(0);
static MSG_DIALOG_QUICK_SWITCH: AtomicU32 = AtomicU32::new(0);
static MSG_DIALOG_SEARCH: AtomicU32 = AtomicU32::new(0);
static MSG_TERMINAL_QUICK_CD: AtomicU32 = AtomicU32::new(0);

static DOUBLE_CTRL_ENABLED: AtomicBool = AtomicBool::new(true);
static DOUBLE_CTRL_WINDOW_MS: AtomicU64 = AtomicU64::new(380);
static DIALOG_ACTIVE: AtomicBool = AtomicBool::new(false);
static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);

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

pub struct KeyboardHookGuard(HHOOK);

impl Drop for KeyboardHookGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = UnhookWindowsHookEx(self.0);
            }
        }
    }
}

pub fn set_double_ctrl_config(enabled: bool, window_ms: u32) {
    DOUBLE_CTRL_ENABLED.store(enabled, Ordering::Relaxed);
    DOUBLE_CTRL_WINDOW_MS.store(window_ms as u64, Ordering::Relaxed);
}

pub fn set_dialog_active(active: bool) {
    DIALOG_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn set_terminal_active(active: bool) {
    TERMINAL_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn install_hook(
    daemon_hwnd: HWND,
    wm_open_search: u32,
    wm_dialog_quick_switch: u32,
    wm_dialog_search: u32,
    wm_terminal_quick_cd: u32,
) -> Option<KeyboardHookGuard> {
    TARGET_DAEMON_HWND.store(daemon_hwnd.0 as u64, Ordering::SeqCst);
    MSG_OPEN_SEARCH.store(wm_open_search, Ordering::SeqCst);
    MSG_DIALOG_QUICK_SWITCH.store(wm_dialog_quick_switch, Ordering::SeqCst);
    MSG_DIALOG_SEARCH.store(wm_dialog_search, Ordering::SeqCst);
    MSG_TERMINAL_QUICK_CD.store(wm_terminal_quick_cd, Ordering::SeqCst);

    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_ll_proc), None, 0).ok() }
        .map(KeyboardHookGuard)
}

unsafe extern "system" fn kb_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let vk = kb.vkCode;
        let is_ctrl_key = vk == VK_LCONTROL.0 as u32 || vk == VK_RCONTROL.0 as u32;

        // 1. 双击 Ctrl 状态机（忽略长按自动重复，忽略 Ctrl+C / Ctrl+V / Ctrl+G 等组合键）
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
                                post_to_daemon(MSG_OPEN_SEARCH.load(Ordering::Relaxed));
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

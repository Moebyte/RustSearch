//! Pure Win32 Daemon: ZERO Tauri, ZERO WebView2 (~8-12 MB RAM idle).
//! - Native system tray icon & menu
//! - Double-Ctrl hook -> spawns on-demand `--search` Tauri Fluent 2 Acrylic UI
//! - Native Win32 DWM File Dialog Dock Bar (Explorer / Favorites / Recent) + Ctrl+G / Ctrl+F
//! - Terminal Ctrl+G auto-`cd` to active Explorer directory
//! - Native Shell Icon Cache, Web Search Keywords, System Commands, File Actions (CF_HDROP, Recycle, Properties, RunAs, Open Terminal)

use std::collections::HashSet;
use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::{Mutex, RwLock};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    POINT, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DispatchMessageW, FindWindowW, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetWindowLongPtrW, IsWindow, IsWindowVisible, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    ShowWindowAsync, TrackPopupMenuEx, TranslateMessage, ASFW_ANY, EVENT_OBJECT_DESTROY,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZESTART,
    GWLP_USERDATA, HWND_NOTOPMOST, HWND_TOPMOST, MF_DISABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    MSG, OBJID_WINDOW, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, WINDOW_EX_STYLE, WINDOW_STYLE,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_CLIPBOARDUPDATE, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_SETTINGCHANGE, WNDCLASSW,
};

use crate::actions;
use crate::apps::{try_eval_calc, LocalCatalog, SearchResultItem};
use crate::config::{AppConfig, KEEP_ALIVE_ALWAYS};
use crate::dialog::{
    find_file_dialog_edit, get_visible_window_rect, switch_file_dialog_dir,
    switch_file_dialog_to_file,
};
use crate::dock_bar;
use crate::explorer::{
    get_active_path_for_explorer, get_explorer_tabs, is_explorer_window,
    is_native_windows_explorer,
};
use crate::icon_cache::IconCache;
use crate::ipc::{generate_session_token, spawn_ipc_server, IpcCommand, RuntimeInfo, SearchResponse};
use crate::keyboard;
use crate::pipe_client;
use crate::service_ctrl;
use crate::shell_menu::ShellMenuManager;
use crate::theme;
use crate::win_tray::{
    NativeTray, CMD_CHECK_UPDATE, CMD_INSTALL_SERVICE, CMD_OPEN_ABOUT, CMD_OPEN_SEARCH,
    CMD_OPEN_SETTINGS, CMD_QUIT, CMD_REINDEX, CMD_TOGGLE_AUTOSTART, WM_TRAY_CALLBACK,
};

const WM_OPEN_SEARCH: u32 = WM_APP + 20;
const WM_DIALOG_QUICK_SWITCH: u32 = WM_APP + 21;
const WM_DIALOG_SEARCH: u32 = WM_APP + 22;
const WM_OPEN_SETTINGS_MSG: u32 = WM_APP + 23;
const WM_TERMINAL_QUICK_CD: u32 = WM_APP + 24;
const WM_DIALOG_QUICK_MENU: u32 = WM_APP + 25;
const WM_AUTO_FOLLOW_SWITCH: u32 = WM_APP + 26;
const WM_GRACEFUL_QUIT_MSG: u32 = WM_APP + 27;
const WM_EXPLORER_TYPE_SEARCH: u32 = WM_APP + 28;
const WM_PRELOAD_SEARCH: u32 = WM_APP + 29;

#[derive(Default)]
struct SearchOpenOpts {
    dialog_target: Option<(HWND, HWND)>,
    scope_dir: Option<String>,
    initial_query: Option<String>,
    anchor_right: Option<i32>,
    anchor_bottom: Option<i32>,
}

unsafe impl Send for SearchOpenOpts {}

#[derive(Default)]
struct AutoFollowState {
    active_dialog: Option<(HWND, HWND)>,
    last_auto_switch: Option<(Instant, HWND)>,
    browsing_explorer: Option<(HWND, HWND, HWND)>, // (dialog, edit, explorer)
    pending_switch: Option<(HWND, HWND, HWND)>,    // (dialog, edit, explorer)
    last_clipboard_jump: Option<(HWND, String)>,   // 避免同一对话框重复抢跳同一剪贴板路径
}

unsafe impl Send for AutoFollowState {}

struct SingleInstanceGuard(HANDLE);
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    unsafe {
        let h = CreateMutexW(None, true, w!("Local\\RustSearch_SingleInstance_Mutex")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return None;
        }
        Some(SingleInstanceGuard(h))
    }
}

struct SharedCore {
    config: RwLock<AppConfig>,
    catalog: LocalCatalog,
    icons: IconCache,
    shell_menu: ShellMenuManager,
    daemon_hwnd: AtomicU64,
    shutting_down: AtomicBool,
    search_child: Mutex<Option<Child>>,
    search_spawned_at: Mutex<Option<Instant>>,
    search_is_preloading: AtomicBool,
    search_wake_port: AtomicU16,
    pending_cold_opts: Mutex<Option<SearchOpenOpts>>,
    pending_cold_show: AtomicBool,
    settings_child: Mutex<Option<Child>>,
    ipc_port: u16,
    ipc_token: String,
    dock_enabled: AtomicBool,
    quick_switch_auto_follow: AtomicBool,
    clipboard_auto_jump: AtomicBool,
    clipboard_auto_jump_secs: AtomicU32,
    last_clipboard_change: Mutex<Option<Instant>>,
    terminal_ctrl_g: AtomicBool,
    auto_follow: Mutex<AutoFollowState>,
}

static GLOBAL_CORE: OnceLock<Arc<SharedCore>> = OnceLock::new();

impl SharedCore {
    fn open_search_ui(&self, dialog_target: Option<(HWND, HWND)>) {
        self.open_search_ui_with_opts(SearchOpenOpts {
            dialog_target,
            ..Default::default()
        });
    }

    fn open_search_ui_with_opts(&self, opts: SearchOpenOpts) {
        let mut guard = self.search_child.lock();
        if let Some(ref mut child) = *guard {
            if let Ok(None) = child.try_wait() {
                // 优先通过智能休眠唤醒通道 <16ms 瞬开已保活的搜索窗
                let wake_port = self.search_wake_port.load(Ordering::SeqCst);
                if wake_port != 0 {
                    unsafe {
                        let _ = AllowSetForegroundWindow(ASFW_ANY);
                    }
                    let payload = serde_json::json!({
                        "dialogHwnd": opts.dialog_target.map(|(d, _)| d.0 as isize),
                        "editHwnd": opts.dialog_target.map(|(_, e)| e.0 as isize),
                        "scopeDir": opts.scope_dir,
                        "initialQuery": opts.initial_query,
                        "anchorRight": opts.anchor_right,
                        "anchorBottom": opts.anchor_bottom,
                    })
                    .to_string();
                    if let Ok(mut stream) = TcpStream::connect_timeout(
                        &([127, 0, 0, 1], wake_port).into(),
                        Duration::from_millis(120),
                    ) {
                        let _ = stream.write_all(format!("{payload}\n").as_bytes());
                        let _ = stream.flush();
                        return;
                    }
                } else {
                    // 搜索窗正在首次冷启动或后台静默预热（<5秒）：绝不粗暴杀掉启动中的子进程！
                    let recently_spawned = self
                        .search_spawned_at
                        .lock()
                        .map(|t| t.elapsed() < Duration::from_secs(5))
                        .unwrap_or(false);
                    if recently_spawned {
                        let mut pend = self.pending_cold_opts.lock();
                        if let Some(ref mut prev) = *pend {
                            if let Some(ref ch) = opts.initial_query {
                                let s = prev.initial_query.get_or_insert_with(String::new);
                                if s.len() < 32 {
                                    s.push_str(ch);
                                }
                            } else {
                                *prev = opts;
                            }
                        } else {
                            *pend = Some(opts);
                        }
                        self.pending_cold_show.store(true, Ordering::SeqCst);
                        return;
                    }
                }
                let _ = child.kill();
            }
        }
        *guard = None;
        self.search_wake_port.store(0, Ordering::SeqCst);
        self.search_is_preloading.store(false, Ordering::SeqCst);
        self.pending_cold_show.store(false, Ordering::SeqCst);

        if let Ok(exe) = std::env::current_exe() {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            let mut cmd = Command::new(exe);
            cmd.args([
                "--search",
                "--ipc-port",
                &self.ipc_port.to_string(),
                "--ipc-token",
                &self.ipc_token,
            ]);
            if let Some((dlg, edit)) = opts.dialog_target {
                cmd.args([
                    "--dialog-hwnd",
                    &(dlg.0 as isize).to_string(),
                    "--edit-hwnd",
                    &(edit.0 as isize).to_string(),
                ]);
            }
            if let Some(ref scope) = opts.scope_dir {
                cmd.args(["--scope-dir", scope]);
            }
            if let Some(ref init_q) = opts.initial_query {
                cmd.args(["--initial-query", init_q]);
            }
            if let (Some(ar), Some(ab)) = (opts.anchor_right, opts.anchor_bottom) {
                cmd.args([
                    "--anchor-right",
                    &ar.to_string(),
                    "--anchor-bottom",
                    &ab.to_string(),
                ]);
            }
            if let Ok(child) = cmd.spawn() {
                *guard = Some(child);
                *self.search_spawned_at.lock() = Some(Instant::now());
                if opts.initial_query.is_some() {
                    *self.pending_cold_opts.lock() = Some(opts);
                } else {
                    *self.pending_cold_opts.lock() = None;
                }
            }
        }
    }

    /// 常驻瞬开模式下，后台静默预热隐藏态搜索窗（不显示、不抢焦点），让开机首次双击 Ctrl 也 <16ms 随按随弹。
    fn preload_search_ui(&self) {
        if self.shutting_down.load(Ordering::Acquire) {
            return;
        }
        if self.config.read().search_keep_alive_secs < KEEP_ALIVE_ALWAYS {
            return;
        }
        let mut guard = self.search_child.lock();
        if let Some(ref mut child) = *guard {
            if let Ok(None) = child.try_wait() {
                return;
            }
        }
        *guard = None;
        self.search_wake_port.store(0, Ordering::SeqCst);
        self.search_is_preloading.store(true, Ordering::SeqCst);
        self.pending_cold_show.store(false, Ordering::SeqCst);

        if let Ok(exe) = std::env::current_exe() {
            let mut cmd = Command::new(exe);
            cmd.args([
                "--search",
                "--preload",
                "--ipc-port",
                &self.ipc_port.to_string(),
                "--ipc-token",
                &self.ipc_token,
            ]);
            if let Ok(child) = cmd.spawn() {
                *guard = Some(child);
                *self.search_spawned_at.lock() = Some(Instant::now());
            } else {
                self.search_is_preloading.store(false, Ordering::SeqCst);
            }
        }
    }

    fn open_settings_ui(&self, initial_tab: Option<&str>, auto_check_update: bool) {
        let mut guard = self.settings_child.lock();
        if let Some(ref mut child) = *guard {
            if let Ok(None) = child.try_wait() {
                if initial_tab.is_none() && !auto_check_update {
                    // 在后台线程异步置顶设置窗，绝不在守护进程主消息线程同步调用 ShowWindow，
                    // 避免跨进程 SendMessage 与 WebView2/UI 线程互锁导致消息循环假死。
                    thread::spawn(|| unsafe {
                        if let Ok(hwnd) = FindWindowW(None, w!("RustSearch 设置")) {
                            if !hwnd.is_invalid() {
                                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
                                let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
                                let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                                let _ = SetForegroundWindow(hwnd);
                            }
                        }
                    });
                    return;
                }
                let _ = child.kill();
            }
        }
        *guard = None;

        if let Ok(exe) = std::env::current_exe() {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            let mut cmd = Command::new(exe);
            cmd.args([
                "--settings",
                "--ipc-port",
                &self.ipc_port.to_string(),
                "--ipc-token",
                &self.ipc_token,
            ]);
            if let Some(tab) = initial_tab {
                cmd.args(["--tab", tab]);
            }
            if auto_check_update {
                cmd.arg("--auto-check-update");
            }
            if let Ok(child) = cmd.spawn() {
                *guard = Some(child);
            }
        }
    }

    fn perform_graceful_shutdown(&self) {
        if self.shutting_down.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some(mut c) = self.search_child.lock().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(mut c) = self.settings_child.lock().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn schedule_graceful_exit(self: &Arc<Self>, delay_ms: u64) {
        let core = Arc::clone(self);
        let _ = thread::Builder::new()
            .name("rustsearch-shutdown".to_string())
            .spawn(move || {
                thread::sleep(Duration::from_millis(delay_ms));
                let hwnd_raw = core.daemon_hwnd.load(Ordering::Acquire);
                if hwnd_raw != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_GRACEFUL_QUIT_MSG,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }

                // 等待主消息循环进入正常停机；若主线程被托盘菜单等阻塞，1.5 秒后直接接管并退出
                let deadline = Instant::now() + Duration::from_millis(1500);
                while Instant::now() < deadline {
                    if core.shutting_down.load(Ordering::Acquire) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }

                if !core.shutting_down.load(Ordering::Acquire) {
                    core.perform_graceful_shutdown();
                    std::process::exit(0);
                } else {
                    // 兜底：若清理卡住超过 8 秒，强制结束确保不锁住更新包替换
                    thread::sleep(Duration::from_secs(8));
                    std::process::exit(0);
                }
            });
    }
}

struct DaemonWndData {
    core: Arc<SharedCore>,
    tray: NativeTray,
    wm_taskbar_created: u32,
}

pub fn run_daemon() {
    let Some(_guard) = acquire_single_instance() else {
        return;
    };

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let mut initial_config = AppConfig::load();
    initial_config.auto_start = theme::get_auto_start();
    keyboard::set_double_ctrl_config(
        initial_config.double_ctrl_enabled,
        initial_config.double_ctrl_ms,
    );
    keyboard::set_pause_in_fullscreen(initial_config.pause_in_fullscreen);
    keyboard::set_dialog_middle_click_enabled(initial_config.dialog_middle_click_menu);
    keyboard::set_explorer_type_search_enabled(initial_config.explorer_type_to_search);

    let token = generate_session_token();
    let core_holder: Arc<Mutex<Option<Arc<SharedCore>>>> = Arc::new(Mutex::new(None));

    let holder_ipc = Arc::clone(&core_holder);
    let ipc_port = spawn_ipc_server(token.clone(), move |cmd| {
        let core = holder_ipc
            .lock()
            .clone()
            .ok_or_else(|| "Daemon not ready".to_string())?;
        handle_ipc_command(&core, cmd)
    })
    .unwrap_or(0);

    let initial_watch_dirs = initial_config.extra_watch_dirs.clone();
    let core = Arc::new(SharedCore {
        dock_enabled: AtomicBool::new(initial_config.dialog_dock_enabled),
        quick_switch_auto_follow: AtomicBool::new(initial_config.quick_switch_auto_follow),
        clipboard_auto_jump: AtomicBool::new(initial_config.clipboard_auto_jump),
        clipboard_auto_jump_secs: AtomicU32::new(initial_config.clipboard_auto_jump_secs),
        last_clipboard_change: Mutex::new(None),
        terminal_ctrl_g: AtomicBool::new(initial_config.terminal_ctrl_g),
        auto_follow: Mutex::new(AutoFollowState::default()),
        config: RwLock::new(initial_config),
        catalog: LocalCatalog::new(),
        icons: IconCache::new(),
        shell_menu: ShellMenuManager::new(),
        daemon_hwnd: AtomicU64::new(0),
        shutting_down: AtomicBool::new(false),
        search_child: Mutex::new(None),
        search_spawned_at: Mutex::new(None),
        search_is_preloading: AtomicBool::new(false),
        search_wake_port: AtomicU16::new(0),
        pending_cold_opts: Mutex::new(None),
        pending_cold_show: AtomicBool::new(false),
        settings_child: Mutex::new(None),
        ipc_port,
        ipc_token: token,
    });
    if !initial_watch_dirs.is_empty() {
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(800));
            let _ = pipe_client::set_watch_dirs(initial_watch_dirs);
        });
    }
    *core_holder.lock() = Some(Arc::clone(&core));
    let _ = GLOBAL_CORE.set(Arc::clone(&core));

    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_name = w!("RustSearchDaemonClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(daemon_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let Ok(daemon_hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("RustSearchDaemon"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        ) else {
            CoUninitialize();
            return;
        };

        core.daemon_hwnd
            .store(daemon_hwnd.0 as u64, Ordering::SeqCst);

        let _ = dock_bar::create(daemon_hwnd, WM_DIALOG_SEARCH);
        let _ = AddClipboardFormatListener(daemon_hwnd);
        let tray = NativeTray::new(daemon_hwnd);
        let wm_taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));

        let mut wnd_data = Box::new(DaemonWndData {
            core: Arc::clone(&core),
            tray,
            wm_taskbar_created,
        });
        SetWindowLongPtrW(
            daemon_hwnd,
            GWLP_USERDATA,
            wnd_data.as_mut() as *mut DaemonWndData as isize,
        );

        let _kb_guard = keyboard::install_hooks(
            daemon_hwnd,
            WM_OPEN_SEARCH,
            WM_DIALOG_QUICK_SWITCH,
            WM_DIALOG_SEARCH,
            WM_TERMINAL_QUICK_CD,
            WM_DIALOG_QUICK_MENU,
            WM_EXPLORER_TYPE_SEARCH,
        );
        let win_hooks = install_win_event_hooks();

        sync_foreground_state(GetForegroundWindow());

        thread::spawn(|| {
            thread::sleep(Duration::from_millis(500));
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        });

        // 若启用了「常驻瞬开」模式，启动 2 秒后后台静默预热隐藏搜索窗，实现随按随弹
        if core.config.read().search_keep_alive_secs >= KEEP_ALIVE_ALWAYS {
            let dhwnd_raw = daemon_hwnd.0 as u64;
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(2000));
                let _ = PostMessageW(
                    HWND(dhwnd_raw as *mut _),
                    WM_PRELOAD_SEARCH,
                    WPARAM(0),
                    LPARAM(0),
                );
            });
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        for h in win_hooks {
            if !h.0.is_null() {
                let _ = UnhookWinEvent(h);
            }
        }
        let _ = RemoveClipboardFormatListener(daemon_hwnd);
        core.perform_graceful_shutdown();
        SetWindowLongPtrW(daemon_hwnd, GWLP_USERDATA, 0);
        CoUninitialize();
    }
}

unsafe fn install_win_event_hooks() -> Vec<HWINEVENTHOOK> {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let ranges = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART),
        (EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY),
        (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
    ];
    ranges
        .into_iter()
        .map(|(min, max)| SetWinEventHook(min, max, None, Some(win_event_proc), 0, 0, flags))
        .collect()
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    match event {
        EVENT_SYSTEM_FOREGROUND => {
            sync_foreground_state(hwnd);
        }
        EVENT_OBJECT_LOCATIONCHANGE => {
            if id_object == OBJID_WINDOW.0 {
                if let Some((dlg, _)) = dock_bar::tracked_dialog() {
                    if hwnd == dlg {
                        dock_bar::reposition();
                    }
                }
            }
        }
        EVENT_OBJECT_DESTROY | EVENT_SYSTEM_MINIMIZESTART => {
            if id_object == OBJID_WINDOW.0 {
                if let Some((dlg, _)) = dock_bar::tracked_dialog() {
                    if hwnd == dlg {
                        keyboard::set_dialog_active(false, HWND::default());
                        dock_bar::hide();
                        if let Some(core) = GLOBAL_CORE.get() {
                            let mut af = core.auto_follow.lock();
                            af.active_dialog = None;
                            af.browsing_explorer = None;
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn sync_foreground_state(fg: HWND) {
    if fg.0.is_null() || fg == dock_bar::hwnd() {
        return;
    }

    let Some(core) = GLOBAL_CORE.get() else {
        return;
    };

    if let Some(edit_hwnd) = find_file_dialog_edit(fg) {
        keyboard::set_terminal_active(false);
        keyboard::set_explorer_active(false, HWND::default());
        keyboard::set_dialog_active(true, fg);

        let clip_path = actions::get_clipboard_valid_path();

        // 1. 若用户刚从该对话框切去资源管理器浏览了子目录，切回对话框时自动跳到最新浏览的目录
        let return_exp = {
            let mut af = core.auto_follow.lock();
            af.active_dialog = Some((fg, edit_hwnd));
            match af.browsing_explorer.take() {
                Some((d, _, exp)) if d == fg => Some(exp),
                _ => None,
            }
        };
        if let Some(exp_hwnd) = return_exp {
            if core.quick_switch_auto_follow.load(Ordering::Relaxed) {
                if let Some(path) = get_active_path_for_explorer(exp_hwnd) {
                    let _ = switch_file_dialog_dir(fg, edit_hwnd, &path);
                }
            }
        } else if core.clipboard_auto_jump.load(Ordering::Relaxed) {
            // 2. 仅当剪贴板路径在设定有效时长内（默认 60 秒；0 = 不限）刚被复制时，打开文件框才自动跳转一次，
            // 超时则不自动抢跳，但仍保留底栏置顶卡片供手动点击！
            let max_age_secs = core.clipboard_auto_jump_secs.load(Ordering::Relaxed);
            let clipboard_is_fresh = if max_age_secs == 0 {
                true
            } else {
                core.last_clipboard_change
                    .lock()
                    .map(|t| t.elapsed() <= Duration::from_secs(max_age_secs as u64))
                    .unwrap_or(false)
            };
            if clipboard_is_fresh {
                if let Some((ref cp, is_dir)) = clip_path {
                    let target_dir = if is_dir {
                        Some(cp.clone())
                    } else {
                        cp.parent().map(|p| p.to_path_buf())
                    };
                    if let Some(dir) = target_dir {
                        let key = dir.to_string_lossy().to_lowercase();
                        let should_jump = {
                            let mut af = core.auto_follow.lock();
                            let already = af
                                .last_clipboard_jump
                                .as_ref()
                                .map(|(d, k)| *d == fg && *k == key)
                                .unwrap_or(false);
                            if already {
                                false
                            } else {
                                af.last_clipboard_jump = Some((fg, key));
                                true
                            }
                        };
                        if should_jump {
                            let _ = switch_file_dialog_dir(fg, edit_hwnd, &dir);
                        }
                    }
                }
            }
        }

        if core.dock_enabled.load(Ordering::Relaxed) {
            let cfg = core.config.read().clone();
            let recent_dirs = core.catalog.recent_dirs(6);
            dock_bar::attach_to_dialog(
                fg,
                edit_hwnd,
                &cfg.theme,
                cfg.favorites,
                recent_dirs,
                clip_path,
            );
        }
        return;
    }

    // Listary 封神 Quick Switch：文件对话框开启期间点击了任意资源管理器窗口 -> 自动跳转并切回对话框！
    // 若 2 秒内再次点击同一资源管理器，则放行让用户自由浏览子目录，待切回对话框时自动同步新目录。
    if core.quick_switch_auto_follow.load(Ordering::Relaxed) && is_explorer_window(fg) {
        let mut af = core.auto_follow.lock();
        if let Some((dlg, edit)) = af.active_dialog.take() {
            let dlg_alive = unsafe { IsWindow(dlg).as_bool() && IsWindowVisible(dlg).as_bool() };
            if dlg_alive {
                let recently_switched = af
                    .last_auto_switch
                    .map(|(t, last_exp)| {
                        last_exp == fg && t.elapsed() < Duration::from_millis(2000)
                    })
                    .unwrap_or(false);

                if recently_switched {
                    // 第二次点击同一资源管理器：不抢焦点，允许用户点进子目录，切回时自动同步
                    af.browsing_explorer = Some((dlg, edit, fg));
                } else {
                    af.pending_switch = Some((dlg, edit, fg));
                    af.last_auto_switch = Some((Instant::now(), fg));
                    let dhwnd = core.daemon_hwnd.load(Ordering::SeqCst);
                    if dhwnd != 0 {
                        // 稍等 90ms 让资源管理器完成点击标签页切换，再读取其激活目录并切回对话框
                        thread::spawn(move || {
                            thread::sleep(Duration::from_millis(90));
                            unsafe {
                                let _ = PostMessageW(
                                    HWND(dhwnd as *mut _),
                                    WM_AUTO_FOLLOW_SWITCH,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        });
                    }
                }
            }
        }
    } else {
        let mut af = core.auto_follow.lock();
        af.active_dialog = None;
        af.browsing_explorer = None;
    }

    keyboard::set_dialog_active(false, HWND::default());
    dock_bar::hide();

    let is_term = core.terminal_ctrl_g.load(Ordering::Relaxed) && actions::is_terminal_window(fg);
    keyboard::set_terminal_active(is_term);

    let is_native_exp = is_native_windows_explorer(fg);
    keyboard::set_explorer_active(is_native_exp, fg);
}

unsafe extern "system" fn daemon_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DaemonWndData;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let data = &mut *ptr;

    if msg == data.wm_taskbar_created && data.wm_taskbar_created != 0 {
        data.tray.re_add();
        return LRESULT(0);
    }

    match msg {
        WM_OPEN_SEARCH => {
            let target = dock_bar::tracked_dialog();
            data.core.open_search_ui(target);
            LRESULT(0)
        }
        WM_DIALOG_QUICK_SWITCH => {
            dock_bar::trigger_quick_switch_default();
            LRESULT(0)
        }
        WM_DIALOG_SEARCH => {
            let target = dock_bar::tracked_dialog();
            data.core.open_search_ui(target);
            LRESULT(0)
        }
        WM_TERMINAL_QUICK_CD => {
            if let Ok(tabs) = get_explorer_tabs() {
                if let Some(tab) = tabs.iter().find(|t| t.is_active_tab).or_else(|| tabs.first()) {
                    actions::send_cd_to_terminal(&tab.path);
                }
            }
            LRESULT(0)
        }
        WM_AUTO_FOLLOW_SWITCH => {
            let pending = data.core.auto_follow.lock().pending_switch.take();
            if let Some((dlg, edit, exp)) = pending {
                if IsWindow(dlg).as_bool() && IsWindowVisible(dlg).as_bool() {
                    if let Some(path) = get_active_path_for_explorer(exp) {
                        let _ = switch_file_dialog_dir(dlg, edit, &path);
                        let _ = SetForegroundWindow(dlg);
                    }
                }
            }
            LRESULT(0)
        }
        WM_DIALOG_QUICK_MENU => {
            show_dialog_quick_menu(hwnd, &data.core);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let theme_pref = data.core.config.read().theme.clone();
            dock_bar::refresh_theme(&theme_pref);
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE => {
            *data.core.last_clipboard_change.lock() = Some(Instant::now());
            LRESULT(0)
        }
        WM_OPEN_SETTINGS_MSG => {
            data.core.open_settings_ui(None, false);
            LRESULT(0)
        }
        WM_GRACEFUL_QUIT_MSG => {
            data.tray.remove();
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_PRELOAD_SEARCH => {
            data.core.preload_search_ui();
            LRESULT(0)
        }
        WM_EXPLORER_TYPE_SEARCH => {
            let ch = (wparam.0 as u8) as char;
            let exp_hwnd = HWND(lparam.0 as *mut _);
            let scope_dir = get_active_path_for_explorer(exp_hwnd)
                .map(|p| p.to_string_lossy().into_owned());
            let (anchor_right, anchor_bottom) = get_visible_window_rect(exp_hwnd)
                .map(|rc| (Some(rc.right - 16), Some(rc.bottom - 16)))
                .unwrap_or((None, None));
            data.core.open_search_ui_with_opts(SearchOpenOpts {
                dialog_target: None,
                scope_dir,
                initial_query: Some(ch.to_string()),
                anchor_right,
                anchor_bottom,
            });
            LRESULT(0)
        }
        WM_TRAY_CALLBACK => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP {
                data.core.open_search_ui(None);
            } else if ev == WM_LBUTTONDBLCLK {
                data.core.open_settings_ui(None, false);
            } else if ev == WM_RBUTTONUP {
                let mut cfg = data.core.config.read().clone();
                cfg.auto_start = theme::get_auto_start();
                let svc_ok = pipe_client::query_status().is_ok();
                if let Some(cmd) = data.tray.show_context_menu(&cfg, svc_ok) {
                    match cmd {
                        CMD_OPEN_SEARCH => data.core.open_search_ui(None),
                        CMD_OPEN_SETTINGS => data.core.open_settings_ui(None, false),
                        CMD_CHECK_UPDATE => data.core.open_settings_ui(Some("about"), true),
                        CMD_OPEN_ABOUT => data.core.open_settings_ui(Some("about"), false),
                        CMD_INSTALL_SERVICE => {
                            let _ = service_ctrl::run_service_action_elevated("--install");
                        }
                        CMD_REINDEX => {
                            let _ = pipe_client::trigger_reindex();
                        }
                        CMD_TOGGLE_AUTOSTART => {
                            let next = !cfg.auto_start;
                            if theme::set_auto_start(next).is_ok() {
                                let mut guard = data.core.config.write();
                                guard.auto_start = next;
                                let _ = guard.save();
                            }
                        }
                        CMD_QUIT => {
                            data.tray.remove();
                            PostQuitMessage(0);
                        }
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn post_open_settings(core: &Arc<SharedCore>) {
    let raw = core.daemon_hwnd.load(Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(
                HWND(raw as *mut _),
                WM_OPEN_SETTINGS_MSG,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// 在文件对话框内点击鼠标中键时，在光标处弹出原生快捷跳转菜单（当前资源管理器 + 收藏夹 + 最近目录 + 全盘搜索）。
unsafe fn show_dialog_quick_menu(daemon_hwnd: HWND, core: &Arc<SharedCore>) {
    let target_dlg = core
        .auto_follow
        .lock()
        .active_dialog
        .or_else(dock_bar::tracked_dialog);
    let Some((dlg, edit)) = target_dlg else {
        return;
    };

    let Ok(hmenu) = CreatePopupMenu() else {
        return;
    };

    let mut entries: Vec<(PathBuf, bool)> = Vec::new();
    let mut next_id: usize = 2001;
    const CMD_MENU_SEARCH_ALL: usize = 1999;

    let append_label = |menu, flags, id, text: &str| {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let _ = AppendMenuW(menu, flags, id, PCWSTR(wide.as_ptr()));
    };

    // 0. 剪贴板有效路径（最优先）
    if let Some((cp, is_dir)) = actions::get_clipboard_valid_path() {
        append_label(hmenu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, "📋 剪贴板路径");
        let name = cp
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cp.to_string_lossy().into_owned());
        let label = format!("📋 {}   —   {}", name, cp.display());
        append_label(hmenu, MF_STRING, next_id, &label);
        entries.push((cp, is_dir));
        next_id += 1;
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
    }

    // 1. 当前打开的资源管理器标签页
    let tabs = get_explorer_tabs().unwrap_or_default();
    if !tabs.is_empty() {
        append_label(hmenu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, "当前打开的资源管理器");
        for tab in tabs.into_iter().take(8) {
            let label = format!("📂 {}   —   {}", tab.folder_name(), tab.path.display());
            append_label(hmenu, MF_STRING, next_id, &label);
            entries.push((tab.path, true));
            next_id += 1;
        }
    }

    // 2. 收藏夹
    let favs = core.config.read().favorites.clone();
    if !favs.is_empty() {
        if !entries.is_empty() {
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        append_label(hmenu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, "★ 收藏夹");
        for fav in favs.into_iter().take(8) {
            let label = format!("★ {}   —   {}", fav.name, fav.path);
            append_label(hmenu, MF_STRING, next_id, &label);
            entries.push((PathBuf::from(fav.path), fav.is_dir));
            next_id += 1;
        }
    }

    // 3. 最近目录
    let recent = core.catalog.recent_dirs(6);
    if !recent.is_empty() {
        if !entries.is_empty() {
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        append_label(hmenu, MF_STRING | MF_DISABLED | MF_GRAYED, 0, "最近目录");
        for dir in recent {
            let name = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| dir.to_string_lossy().into_owned());
            let label = format!("🕒 {}   —   {}", name, dir.display());
            append_label(hmenu, MF_STRING, next_id, &label);
            entries.push((dir, true));
            next_id += 1;
        }
    }

    if !entries.is_empty() {
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    append_label(hmenu, MF_STRING, CMD_MENU_SEARCH_ALL, "🔍 搜索全盘文件 (Ctrl+F)");

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(daemon_hwnd);

    let chosen = TrackPopupMenuEx(
        hmenu,
        (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
        pt.x,
        pt.y,
        daemon_hwnd,
        None,
    );
    let _ = PostMessageW(daemon_hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(hmenu);

    let cmd_id = chosen.0 as usize;
    if cmd_id == CMD_MENU_SEARCH_ALL {
        core.open_search_ui(Some((dlg, edit)));
        return;
    }

    let _ = SetForegroundWindow(dlg);
    if cmd_id >= 2001 {
        if let Some((path, is_dir)) = entries.get(cmd_id - 2001) {
            if *is_dir {
                let _ = switch_file_dialog_dir(dlg, edit, path);
            } else {
                let _ = switch_file_dialog_to_file(dlg, edit, path);
            }
        }
    }
}

fn handle_ipc_command(
    core: &Arc<SharedCore>,
    cmd: IpcCommand,
) -> Result<serde_json::Value, String> {
    match cmd {
        IpcCommand::GetConfig => {
            let mut cfg = core.config.read().clone();
            cfg.auto_start = theme::get_auto_start();
            serde_json::to_value(cfg).map_err(|e| e.to_string())
        }
        IpcCommand::SaveConfig(mut next) => {
            next.sanitize();
            let prev_auto = core.config.read().auto_start;
            if next.auto_start != prev_auto {
                theme::set_auto_start(next.auto_start)?;
            }
            next.save()?;
            keyboard::set_double_ctrl_config(next.double_ctrl_enabled, next.double_ctrl_ms);
            keyboard::set_pause_in_fullscreen(next.pause_in_fullscreen);
            keyboard::set_dialog_middle_click_enabled(next.dialog_middle_click_menu);
            keyboard::set_explorer_type_search_enabled(next.explorer_type_to_search);
            core.dock_enabled
                .store(next.dialog_dock_enabled, Ordering::Relaxed);
            core.quick_switch_auto_follow
                .store(next.quick_switch_auto_follow, Ordering::Relaxed);
            core.clipboard_auto_jump
                .store(next.clipboard_auto_jump, Ordering::Relaxed);
            core.clipboard_auto_jump_secs
                .store(next.clipboard_auto_jump_secs, Ordering::Relaxed);
            core.terminal_ctrl_g
                .store(next.terminal_ctrl_g, Ordering::Relaxed);
            let watch_dirs = next.extra_watch_dirs.clone();
            let theme_pref = next.theme.clone();
            let want_preload = next.search_keep_alive_secs >= KEEP_ALIVE_ALWAYS;
            let want_release_now = next.search_keep_alive_secs == 0;
            *core.config.write() = next.clone();
            dock_bar::refresh_theme(&theme_pref);
            if want_release_now {
                if let Some(mut child) = core.search_child.lock().take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                core.search_wake_port.store(0, Ordering::SeqCst);
                core.search_is_preloading.store(false, Ordering::SeqCst);
            } else if want_preload {
                let raw = core.daemon_hwnd.load(Ordering::SeqCst);
                if raw != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(raw as *mut _),
                            WM_PRELOAD_SEARCH,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
            thread::spawn(move || {
                let _ = pipe_client::set_watch_dirs(watch_dirs);
            });
            serde_json::to_value(next).map_err(|e| e.to_string())
        }
        IpcCommand::GetRuntimeInfo => {
            let svc_path = service_ctrl::locate_service_exe()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let info = RuntimeInfo {
                version: env!("CARGO_PKG_VERSION").to_string(),
                config_path: AppConfig::config_path().to_string_lossy().to_string(),
                is_portable: AppConfig::is_portable(),
                service_exe_path: svc_path,
            };
            serde_json::to_value(info).map_err(|e| e.to_string())
        }
        IpcCommand::GetServiceOverview => {
            let overview = service_ctrl::get_service_overview();
            serde_json::to_value(overview).map_err(|e| e.to_string())
        }
        IpcCommand::InstallService => {
            service_ctrl::run_service_action_elevated("--install")?;
            Ok(serde_json::Value::Null)
        }
        IpcCommand::UninstallService => {
            service_ctrl::run_service_action_elevated("--uninstall")?;
            Ok(serde_json::Value::Null)
        }
        IpcCommand::TriggerReindex => {
            pipe_client::trigger_reindex()?;
            Ok(serde_json::Value::Null)
        }
        IpcCommand::Search {
            query,
            limit,
            dialog_mode,
            scope_dir,
        } => {
            let resp =
                execute_unified_search(core, &query, limit, dialog_mode, scope_dir.as_deref());
            serde_json::to_value(resp).map_err(|e| e.to_string())
        }
        IpcCommand::GetFileMeta(path) => {
            let cfg = core.config.read();
            let meta = actions::get_file_meta(&path, &cfg);
            serde_json::to_value(meta).map_err(|e| e.to_string())
        }
        IpcCommand::GetFilePreview(path) => {
            let preview = actions::get_file_preview(&path);
            serde_json::to_value(preview).map_err(|e| e.to_string())
        }
        IpcCommand::GetShellMenu(path) => {
            let resp = core.shell_menu.load_menu(path)?;
            serde_json::to_value(resp).map_err(|e| e.to_string())
        }
        IpcCommand::InvokeShellMenu { session_id, cmd_id } => {
            core.shell_menu.invoke_command(session_id, cmd_id)?;
            Ok(serde_json::Value::Null)
        }
        IpcCommand::ReleaseShellMenu => {
            core.shell_menu.release();
            Ok(serde_json::Value::Null)
        }
        IpcCommand::RegisterSearchWake(port) => {
            core.search_wake_port.store(port, Ordering::SeqCst);
            let was_preloading = core.search_is_preloading.swap(false, Ordering::SeqCst);
            let need_show = core.pending_cold_show.swap(false, Ordering::SeqCst);
            let pend = core.pending_cold_opts.lock().take();
            let has_extra_query = pend
                .as_ref()
                .and_then(|p| p.initial_query.as_ref())
                .map(|q| q.len() > 1)
                .unwrap_or(false);
            if (was_preloading && need_show) || has_extra_query {
                let opts = pend.unwrap_or_default();
                let payload = serde_json::json!({
                    "dialogHwnd": opts.dialog_target.map(|(d, _)| d.0 as isize),
                    "editHwnd": opts.dialog_target.map(|(_, e)| e.0 as isize),
                    "scopeDir": opts.scope_dir,
                    "initialQuery": opts.initial_query,
                    "anchorRight": opts.anchor_right,
                    "anchorBottom": opts.anchor_bottom,
                })
                .to_string();
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(30));
                    if let Ok(mut stream) = TcpStream::connect_timeout(
                        &([127, 0, 0, 1], port).into(),
                        Duration::from_millis(200),
                    ) {
                        let _ = stream.write_all(format!("{payload}\n").as_bytes());
                        let _ = stream.flush();
                    }
                });
            }
            Ok(serde_json::Value::Null)
        }
        IpcCommand::ExecuteAction {
            action,
            path,
            is_dir,
        } => {
            match action.as_str() {
                "open" => {
                    core.catalog.record_open(&path);
                    actions::shell_open(&path, "open")?;
                }
                "run_as_admin" => {
                    core.catalog.record_open(&path);
                    actions::shell_open(&path, "runas")?;
                }
                "reveal" => {
                    let _ = Command::new("explorer.exe")
                        .arg(format!("/select,\"{path}\""))
                        .spawn();
                }
                "open_terminal" => {
                    actions::open_terminal_in_dir(&path, is_dir)?;
                }
                "open_vscode" => {
                    actions::open_in_vscode(&path)?;
                }
                "copy_path" => {
                    actions::copy_text_to_clipboard(&path)?;
                }
                "copy_name" => {
                    let name = Path::new(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or(path);
                    actions::copy_text_to_clipboard(&name)?;
                }
                "copy_file" => {
                    actions::copy_file_to_clipboard(&path)?;
                }
                "cut_file" => {
                    actions::cut_file_to_clipboard(&path)?;
                }
                "properties" => {
                    actions::open_file_properties(&path)?;
                }
                "toggle_favorite" => {
                    let mut cfg = core.config.write();
                    let added = cfg.toggle_favorite(&path, is_dir);
                    let _ = cfg.save();
                    return Ok(serde_json::json!({ "isFavorite": added }));
                }
                "recycle" => {
                    actions::move_to_recycle_bin(&path)?;
                }
                other => return Err(format!("Unsupported action: {other}")),
            }
            Ok(serde_json::Value::Null)
        }
        IpcCommand::OpenItem {
            path,
            kind,
            is_dir,
            reveal_in_explorer,
            dialog_hwnd,
            edit_hwnd,
            query,
        } => {
            if kind == "calc" {
                actions::copy_text_to_clipboard(&path)?;
                return Ok(serde_json::Value::Null);
            }
            if kind == "web" {
                actions::shell_open(&path, "open")?;
                return Ok(serde_json::Value::Null);
            }
            if kind == "cmd" {
                if actions::execute_system_command(&path)? {
                    post_open_settings(core);
                }
                return Ok(serde_json::Value::Null);
            }
            if kind == "custom" {
                actions::execute_custom_command(&path)?;
                return Ok(serde_json::Value::Null);
            }

            core.catalog
                .record_open_with_query(query.as_deref(), &path, &kind, is_dir);

            if let (Some(dlg_raw), Some(edit_raw)) = (dialog_hwnd, edit_hwnd) {
                let dlg = HWND(dlg_raw as *mut _);
                let edit = HWND(edit_raw as *mut _);
                let p = Path::new(&path);
                if is_dir {
                    switch_file_dialog_dir(dlg, edit, p)?;
                } else {
                    switch_file_dialog_to_file(dlg, edit, p)?;
                }
                unsafe {
                    let _ = SetForegroundWindow(dlg);
                }
                return Ok(serde_json::Value::Null);
            }

            if reveal_in_explorer {
                let _ = Command::new("explorer.exe")
                    .arg(format!("/select,\"{path}\""))
                    .spawn();
            } else {
                actions::shell_open(&path, "open")?;
            }
            Ok(serde_json::Value::Null)
        }
        IpcCommand::CopyText(text) => {
            actions::copy_text_to_clipboard(&text)?;
            Ok(serde_json::Value::Null)
        }
        IpcCommand::OpenSettings => {
            post_open_settings(core);
            Ok(serde_json::Value::Null)
        }
        IpcCommand::InstallAppUpdate(req) => {
            let res = actions::download_verify_and_stage_update(&req)?;
            core.schedule_graceful_exit(350);
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
    }
}

fn execute_unified_search(
    core: &SharedCore,
    query: &str,
    limit: usize,
    dialog_mode: bool,
    scope_dir: Option<&str>,
) -> SearchResponse {
    let start = Instant::now();
    let cfg = core.config.read().clone();
    let max_items = limit.clamp(1, cfg.max_results.max(24));

    let svc_status = pipe_client::query_status().ok();
    let service_connected = svc_status.is_some();
    let total_indexed = svc_status.as_ref().map(|s| s.total_entries).unwrap_or(0);

    let trimmed = query.trim();
    if trimmed.is_empty() {
        let mut items = Vec::new();
        let mut seen = HashSet::new();

        if let Some(dir) = scope_dir {
            for mut item in core.catalog.search_directory(Path::new(dir), "", 12, &cfg) {
                if seen.insert(item.path.to_lowercase()) {
                    item.icon = core.icons.get_data_url(&item.path, item.is_dir);
                    items.push(item);
                }
            }
            return SearchResponse {
                items,
                elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
                service_connected,
                total_indexed,
            };
        }

        // 空查询时优先显示收藏夹 + 最近使用
        for fav in &cfg.favorites {
            let key = fav.path.to_lowercase();
            if seen.insert(key) {
                let p = Path::new(&fav.path);
                let sub = p
                    .parent()
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_else(|| fav.path.clone());
                items.push(SearchResultItem {
                    id: format!("fav:{}", fav.path),
                    kind: if fav.is_dir { "dir" } else { "file" }.into(),
                    name: fav.name.clone(),
                    subtitle: sub,
                    path: fav.path.clone(),
                    is_dir: fav.is_dir,
                    score: 5000,
                    icon: core.icons.get_data_url(&fav.path, fav.is_dir),
                    is_favorite: true,
                    in_scope: false,
                    learned: false,
                });
            }
        }
        for mut item in core.catalog.recent_items(10) {
            if dialog_mode && item.kind == "app" {
                continue;
            }
            if seen.insert(item.path.to_lowercase()) {
                item.is_favorite = cfg.is_favorite(&item.path);
                item.icon = core.icons.get_data_url(&item.path, item.is_dir);
                items.push(item);
            }
        }
        items.truncate(12);
        return SearchResponse {
            items,
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
            service_connected,
            total_indexed,
        };
    }

    let mut items: Vec<SearchResultItem> = Vec::with_capacity(max_items + 14);
    let mut seen: HashSet<String> = HashSet::new();

    // 0. 资源管理器原地「即输即搜」：优先扫描当前目录（+2800 优先级并标 in_scope=true）
    if let Some(dir) = scope_dir {
        for item in core.catalog.search_directory(Path::new(dir), trimmed, 14, &cfg) {
            if seen.insert(item.path.to_lowercase()) {
                items.push(item);
            }
        }
    }

    // 0.5 关键词 → 选中项精准学习注入：曾经用该关键词打开过的目标稳居前排！
    for item in core.catalog.learned_items_for_query(trimmed, &cfg) {
        if dialog_mode && item.kind == "app" {
            continue;
        }
        if seen.insert(item.path.to_lowercase()) {
            items.push(item);
        }
    }

    // 1. 计算器 / 网页搜索关键字 / 直达网址路径 / 系统命令
    if !dialog_mode {
        if let Some(calc) = try_eval_calc(trimmed) {
            items.push(calc);
        }
        for web in actions::match_web_and_direct(trimmed, &cfg.web_searches) {
            seen.insert(web.path.to_lowercase());
            items.push(web);
        }
        for cmd in actions::match_system_commands(trimmed) {
            items.push(cmd);
        }
        for custom in actions::match_custom_commands(trimmed, &cfg.custom_commands) {
            items.push(custom);
        }
        // `a:` 或普通查询时搜索开始菜单应用
        let app_q = trimmed
            .strip_prefix("a:")
            .or_else(|| trimmed.strip_prefix("app:"))
            .map(str::trim);
        let is_fs_filter = trimmed.starts_with("f:")
            || trimmed.starts_with("ext:")
            || trimmed.starts_with("*.");
        if !is_fs_filter {
            for app in core.catalog.search_apps(app_q.unwrap_or(trimmed), 8) {
                if seen.insert(app.path.to_lowercase()) {
                    items.push(app);
                }
            }
        }
    }

    // 2. 收藏夹加权匹配（支持全拼/首字母/子序列/1-typo）
    let q_lower = trimmed.to_lowercase();
    for fav in &cfg.favorites {
        let fav_name_l = fav.name.to_lowercase();
        let fav_py = crate::apps::extract_pinyin_index(&fav.name);
        let matched = crate::apps::match_score(&q_lower, &fav_name_l, &fav_py).is_some()
            || fav.path.to_lowercase().contains(&q_lower);
        if matched && seen.insert(fav.path.to_lowercase()) {
            let p = Path::new(&fav.path);
            let (affinity, learned) = core.catalog.query_affinity_bonus(trimmed, &fav.path);
            items.push(SearchResultItem {
                id: format!("fav:{}", fav.path),
                kind: if fav.is_dir { "dir" } else { "file" }.into(),
                name: fav.name.clone(),
                subtitle: p
                    .parent()
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: fav.path.clone(),
                is_dir: fav.is_dir,
                score: 3600 + affinity,
                icon: None,
                is_favorite: true,
                in_scope: false,
                learned,
            });
        }
    }

    // 3. 全盘 NTFS MFT 服务搜索（拉宽候选池至 3× 并在守护层做智能路径/类型/版本重排，热更新即刻生效）
    let is_app_only = trimmed.starts_with("a:") || trimmed.starts_with("app:");
    let is_web_kw = items.iter().any(|it| it.kind == "web");
    if !is_app_only && !is_web_kw {
        let fetch_limit = (max_items * 3).clamp(48, 80);
        if let Ok((hits, _)) =
            pipe_client::search_files(trimmed, fetch_limit, cfg.exclude_patterns.clone())
        {
            for hit in hits {
                let key = hit.path.to_lowercase();
                if !seen.insert(key) {
                    continue;
                }
                let ranked = crate::apps::smart_file_rank_score(
                    trimmed,
                    &hit.name,
                    &hit.path,
                    hit.is_dir,
                    dialog_mode,
                    hit.score,
                );
                let bonus = core.catalog.frecency_bonus(&hit.path);
                let (affinity, learned) = core.catalog.query_affinity_bonus(trimmed, &hit.path);
                let is_fav = cfg.is_favorite(&hit.path);
                items.push(SearchResultItem {
                    id: format!("fs:{}", hit.path),
                    kind: if hit.is_dir { "dir" } else { "file" }.to_string(),
                    name: hit.name,
                    subtitle: hit.parent,
                    path: hit.path,
                    is_dir: hit.is_dir,
                    score: ranked + bonus + affinity + if is_fav { 500 } else { 0 },
                    icon: None,
                    is_favorite: is_fav,
                    in_scope: false,
                    learned,
                });
            }
        }
    }

    items.sort_by(crate::apps::compare_ranked_items);
    items.truncate(max_items);

    // 只给最终展示的 Top N 条目提取/命中 Windows 原生 Shell 图标缓存，零多余开销
    for item in &mut items {
        if matches!(item.kind.as_str(), "app" | "dir" | "file") && item.icon.is_none() {
            item.icon = core.icons.get_data_url(&item.path, item.is_dir);
        }
    }

    SearchResponse {
        items,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        service_connected,
        total_indexed,
    }
}

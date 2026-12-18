//! Pure Win32 Daemon: ZERO Tauri, ZERO WebView2 (~8-12 MB RAM idle).
//! - Native system tray icon & menu
//! - Double-Ctrl hook -> spawns on-demand `--search` Tauri Fluent 2 Acrylic UI
//! - Native Win32 DWM File Dialog Dock Bar (Explorer / Favorites / Recent) + Ctrl+G / Ctrl+F
//! - Terminal Ctrl+G auto-`cd` to active Explorer directory
//! - Native Shell Icon Cache, Web Search Keywords, System Commands, File Actions (CF_HDROP, Recycle, Properties, RunAs, Open Terminal)

use std::collections::HashSet;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::{Mutex, RwLock};
use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW,
    GetForegroundWindow, GetMessageW, GetWindowLongPtrW, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, ASFW_ANY, EVENT_OBJECT_DESTROY, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZESTART, GWLP_USERDATA, MSG, OBJID_WINDOW,
    SW_RESTORE, WINDOW_EX_STYLE, WINDOW_STYLE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_APP, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};

use crate::actions;
use crate::apps::{try_eval_calc, LocalCatalog, SearchResultItem};
use crate::config::AppConfig;
use crate::dialog::{find_file_dialog_edit, switch_file_dialog_dir, switch_file_dialog_to_file};
use crate::dock_bar;
use crate::explorer::get_explorer_tabs;
use crate::icon_cache::IconCache;
use crate::ipc::{generate_session_token, spawn_ipc_server, IpcCommand, RuntimeInfo, SearchResponse};
use crate::keyboard;
use crate::pipe_client;
use crate::service_ctrl;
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
    daemon_hwnd: AtomicU64,
    search_child: Mutex<Option<Child>>,
    settings_child: Mutex<Option<Child>>,
    ipc_port: u16,
    ipc_token: String,
    dock_enabled: AtomicBool,
    terminal_ctrl_g: AtomicBool,
}

static GLOBAL_CORE: OnceLock<Arc<SharedCore>> = OnceLock::new();

impl SharedCore {
    fn open_search_ui(&self, dialog_target: Option<(HWND, HWND)>) {
        let mut guard = self.search_child.lock();
        if let Some(ref mut child) = *guard {
            if let Ok(None) = child.try_wait() {
                if dialog_target.is_none() {
                    unsafe {
                        if let Ok(hwnd) = FindWindowW(None, w!("RustSearch")) {
                            if !hwnd.is_invalid() {
                                let _ = ShowWindow(hwnd, SW_RESTORE);
                                let _ = SetForegroundWindow(hwnd);
                                return;
                            }
                        }
                    }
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
                "--search",
                "--ipc-port",
                &self.ipc_port.to_string(),
                "--ipc-token",
                &self.ipc_token,
            ]);
            if let Some((dlg, edit)) = dialog_target {
                cmd.args([
                    "--dialog-hwnd",
                    &(dlg.0 as isize).to_string(),
                    "--edit-hwnd",
                    &(edit.0 as isize).to_string(),
                ]);
            }
            if let Ok(child) = cmd.spawn() {
                *guard = Some(child);
            }
        }
    }

    fn open_settings_ui(&self, initial_tab: Option<&str>, auto_check_update: bool) {
        let mut guard = self.settings_child.lock();
        if let Some(ref mut child) = *guard {
            if let Ok(None) = child.try_wait() {
                if initial_tab.is_none() && !auto_check_update {
                    unsafe {
                        if let Ok(hwnd) = FindWindowW(None, w!("RustSearch 设置")) {
                            if !hwnd.is_invalid() {
                                let _ = ShowWindow(hwnd, SW_RESTORE);
                                let _ = SetForegroundWindow(hwnd);
                            }
                        }
                    }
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

    let core = Arc::new(SharedCore {
        dock_enabled: AtomicBool::new(initial_config.dialog_dock_enabled),
        terminal_ctrl_g: AtomicBool::new(initial_config.terminal_ctrl_g),
        config: RwLock::new(initial_config),
        catalog: LocalCatalog::new(),
        icons: IconCache::new(),
        daemon_hwnd: AtomicU64::new(0),
        search_child: Mutex::new(None),
        settings_child: Mutex::new(None),
        ipc_port,
        ipc_token: token,
    });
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

        let _kb_guard = keyboard::install_hook(
            daemon_hwnd,
            WM_OPEN_SEARCH,
            WM_DIALOG_QUICK_SWITCH,
            WM_DIALOG_SEARCH,
            WM_TERMINAL_QUICK_CD,
        );
        let win_hooks = install_win_event_hooks();

        sync_foreground_state(GetForegroundWindow());

        thread::spawn(|| {
            thread::sleep(Duration::from_millis(500));
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        });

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
        if let Some(mut c) = core.search_child.lock().take() {
            let _ = c.kill();
        }
        if let Some(mut c) = core.settings_child.lock().take() {
            let _ = c.kill();
        }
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
                        keyboard::set_dialog_active(false);
                        dock_bar::hide();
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

    if core.dock_enabled.load(Ordering::Relaxed) {
        if let Some(edit_hwnd) = find_file_dialog_edit(fg) {
            keyboard::set_terminal_active(false);
            keyboard::set_dialog_active(true);
            let cfg = core.config.read().clone();
            let recent_dirs = core.catalog.recent_dirs(6);
            dock_bar::attach_to_dialog(fg, edit_hwnd, &cfg.theme, cfg.favorites, recent_dirs);
            return;
        }
    }

    keyboard::set_dialog_active(false);
    dock_bar::hide();

    let is_term = core.terminal_ctrl_g.load(Ordering::Relaxed) && actions::is_terminal_window(fg);
    keyboard::set_terminal_active(is_term);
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
        WM_OPEN_SETTINGS_MSG => {
            data.core.open_settings_ui(None, false);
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
            core.dock_enabled
                .store(next.dialog_dock_enabled, Ordering::Relaxed);
            core.terminal_ctrl_g
                .store(next.terminal_ctrl_g, Ordering::Relaxed);
            *core.config.write() = next.clone();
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
        } => {
            let resp = execute_unified_search(core, &query, limit, dialog_mode);
            serde_json::to_value(resp).map_err(|e| e.to_string())
        }
        IpcCommand::GetFileMeta(path) => {
            let cfg = core.config.read();
            let meta = actions::get_file_meta(&path, &cfg);
            serde_json::to_value(meta).map_err(|e| e.to_string())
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

            core.catalog.record_open(&path);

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
    }
}

fn execute_unified_search(
    core: &SharedCore,
    query: &str,
    limit: usize,
    dialog_mode: bool,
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

    let mut items: Vec<SearchResultItem> = Vec::with_capacity(max_items + 10);
    let mut seen: HashSet<String> = HashSet::new();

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

    // 2. 收藏夹加权匹配
    let q_lower = trimmed.to_lowercase();
    for fav in &cfg.favorites {
        if fav.name.to_lowercase().contains(&q_lower)
            || fav.path.to_lowercase().contains(&q_lower)
        {
            if seen.insert(fav.path.to_lowercase()) {
                let p = Path::new(&fav.path);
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
                    score: 3600,
                    icon: None,
                    is_favorite: true,
                });
            }
        }
    }

    // 3. 全盘 NTFS MFT 服务搜索（仅在非 `a:` 纯应用搜索且非网页搜索关键字时）
    let is_app_only = trimmed.starts_with("a:") || trimmed.starts_with("app:");
    let is_web_kw = items.iter().any(|it| it.kind == "web");
    if !is_app_only && !is_web_kw {
        if let Ok((hits, _)) = pipe_client::search_files(trimmed, max_items, cfg.exclude_patterns.clone()) {
            for hit in hits {
                let key = hit.path.to_lowercase();
                if !seen.insert(key) {
                    continue;
                }
                let bonus = core.catalog.frecency_bonus(&hit.path);
                let is_fav = cfg.is_favorite(&hit.path);
                items.push(SearchResultItem {
                    id: format!("fs:{}", hit.path),
                    kind: if hit.is_dir { "dir" } else { "file" }.to_string(),
                    name: hit.name,
                    subtitle: hit.parent,
                    path: hit.path,
                    is_dir: hit.is_dir,
                    score: hit.score + bonus + if is_fav { 500 } else { 0 },
                    icon: None,
                    is_favorite: is_fav,
                });
            }
        }
    }

    items.sort_by(|a, b| b.score.cmp(&a.score).then(a.name.len().cmp(&b.name.len())));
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

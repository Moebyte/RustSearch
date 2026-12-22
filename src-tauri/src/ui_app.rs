//! On-demand Tauri v2 UI runner for `--search` (Win11 Acrylic + Smart Keep-Alive) and `--settings` (Win11 Mica).
//! - When `search_keep_alive_secs == 0`: exits immediately on dismiss (0 MB WebView2 RAM).
//! - When `search_keep_alive_secs > 0` (default 180s): hides on dismiss for <16ms instant next-open,
//!   then automatically exits after idle timeout to free 100% of WebView2 RAM!

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{
    Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentThreadId, SetProcessWorkingSetSize,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::SetActiveWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, GetCursorPos, GetForegroundWindow,
    GetWindowThreadProcessId, IsChild, SetForegroundWindow, SetWindowPos, ASFW_ANY, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
};

use crate::actions::{FileMetaInfo, FilePreview};
use crate::config::{AppConfig, KEEP_ALIVE_ALWAYS};
use crate::ipc::{IpcClient, IpcCommand, RuntimeInfo, SearchResponse};
use crate::service_ctrl::ServiceOverview;
use crate::shell_menu::ShellMenuResponse;
use crate::theme::{self, SystemTheme};
use crate::window;

const DEFAULT_BAR_WIDTH_DIP: f64 = 620.0;
const INITIAL_HEIGHT_DIP: f64 = 56.0;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchContext {
    pub mode: String, // "search" | "settings"
    pub dialog_mode: bool,
    pub dialog_hwnd: Option<isize>,
    pub edit_hwnd: Option<isize>,
    pub scope_dir: Option<String>,
    pub initial_query: Option<String>,
    pub initial_tab: Option<String>,
    pub auto_check_update: bool,
}

#[derive(Clone, Copy)]
struct SearchAnchor {
    work_left: i32,
    work_right: i32,
    work_top: i32,
    work_bottom: i32,
    anchor_right: Option<i32>,
    anchor_bottom: i32,
    scale: f64,
}

struct UiState {
    ipc: Option<IpcClient>,
    context: Mutex<LaunchContext>,
    search_anchor: Mutex<Option<SearchAnchor>>,
    keep_alive_secs: AtomicU32,
    last_dark: AtomicBool,
    wake_gen: Arc<AtomicU64>,
    last_shown_at: Mutex<Instant>,
    had_focus: Arc<AtomicBool>,
    is_hidden: Arc<AtomicBool>,
}

/// 可靠抢占 Windows 前台焦点：穿透 Windows 200s ForegroundLockTimeout 限制，
/// 彻底解决长时间未使用后冷启动/热唤醒搜索框被系统拒焦导致立刻失焦闪退的问题。
unsafe fn force_foreground_window(hwnd: HWND) -> bool {
    if GetForegroundWindow() == hwnd {
        return true;
    }
    if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
        return true;
    }
    let fg = GetForegroundWindow();
    let cur_tid = GetCurrentThreadId();
    let fg_tid = if !fg.0.is_null() {
        GetWindowThreadProcessId(fg, None)
    } else {
        0
    };
    let attached =
        fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
    let _ = BringWindowToTop(hwnd);
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
    let _ = SetForegroundWindow(hwnd);
    let _ = SetActiveWindow(hwnd);
    if attached {
        let _ = AttachThreadInput(cur_tid, fg_tid, false);
    }
    GetForegroundWindow() == hwnd
}

fn schedule_focus_verify(app: &tauri::AppHandle, gen: u64) {
    let ah = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(90));
        let ah_main = ah.clone();
        let _ = ah.run_on_main_thread(move || {
            let st = ah_main.state::<UiState>();
            if st.is_hidden.load(Ordering::SeqCst) || st.wake_gen.load(Ordering::SeqCst) != gen {
                return;
            }
            if let Some(w) = ah_main.get_webview_window("search") {
                if let Ok(raw) = w.hwnd() {
                    let hwnd = HWND(raw.0 as *mut _);
                    let fg = unsafe { GetForegroundWindow() };
                    let already_ours =
                        fg == hwnd || (!fg.0.is_null() && unsafe { IsChild(hwnd, fg).as_bool() });
                    if !already_ours {
                        if unsafe { force_foreground_window(hwnd) } {
                            st.had_focus.store(true, Ordering::Relaxed);
                        }
                        let _ = w.set_focus();
                    } else {
                        st.had_focus.store(true, Ordering::Relaxed);
                    }
                }
            }
        });
    });
}

fn trim_working_set_async() {
    thread::spawn(|| {
        thread::sleep(Duration::from_millis(160));
        unsafe {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    });
}

fn resolve_is_dark(cfg: &AppConfig, sys: &SystemTheme) -> bool {
    cfg.theme == "dark" || (cfg.theme == "system" && sys.is_dark)
}

fn compute_anchor(
    hwnd: HWND,
    custom_right: Option<i32>,
    custom_bottom: Option<i32>,
) -> Option<SearchAnchor> {
    unsafe {
        let pt = if let (Some(r), Some(b)) = (custom_right, custom_bottom) {
            POINT {
                x: r.saturating_sub(120),
                y: b.saturating_sub(60),
            }
        } else {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            p
        };
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return None;
        }
        let work = mi.rcWork;
        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
        let anchor_bottom = custom_bottom
            .map(|b| b.clamp(work.top + 120, work.bottom - 12))
            .unwrap_or_else(|| {
                work.top + ((work.bottom - work.top) as f64 * 0.78).round() as i32
            });
        Some(SearchAnchor {
            work_left: work.left,
            work_right: work.right,
            work_top: work.top,
            work_bottom: work.bottom,
            anchor_right: custom_right,
            anchor_bottom,
            scale,
        })
    }
}

fn position_search_window(
    win: &WebviewWindow,
    anchor: SearchAnchor,
    width_dip: f64,
    height_dip: f64,
    show: bool,
) {
    let w_dip = width_dip.clamp(520.0, 1060.0);
    let h_dip = height_dip.clamp(56.0, 520.0);

    // 1. 先粗定位到目标显示器，确保跨不同 DPI 显示器时拿到目标屏真实缩放因子
    let est_scale = win.scale_factor().unwrap_or(anchor.scale).max(0.5);
    let est_w = (w_dip * est_scale).round() as i32;
    let est_h = (h_dip * est_scale).round() as i32;
    let est_x = if let Some(ar) = anchor.anchor_right {
        (ar - est_w).clamp(
            anchor.work_left + 12,
            (anchor.work_right - est_w - 12).max(anchor.work_left + 12),
        )
    } else {
        anchor.work_left + ((anchor.work_right - anchor.work_left) - est_w) / 2
    };
    let max_bottom = anchor.work_bottom - 12;
    let est_y = (anchor.anchor_bottom.min(max_bottom) - est_h).max(anchor.work_top + 12);
    let _ = win.set_position(PhysicalPosition::new(est_x, est_y));

    // 2. 通过 Tauri 原生 set_size(LogicalSize) 调整尺寸，强制同步 Wry/WebView2 视口铺满整个窗口（修复笔记本高 DPI 下半截留空）
    let _ = win.set_size(LogicalSize::new(w_dip, h_dip));

    // 3. 按实际外框物理尺寸精确锚定底边，避免向上展开时底部抖动
    let (w_px, h_px) = win
        .outer_size()
        .map(|s| (s.width as i32, s.height as i32))
        .unwrap_or((est_w, est_h));
    let x = if let Some(ar) = anchor.anchor_right {
        (ar - w_px).clamp(
            anchor.work_left + 12,
            (anchor.work_right - w_px - 12).max(anchor.work_left + 12),
        )
    } else {
        anchor.work_left + ((anchor.work_right - anchor.work_left) - w_px) / 2
    };
    let y = (anchor.anchor_bottom.min(max_bottom) - h_px).max(anchor.work_top + 12);
    let _ = win.set_position(PhysicalPosition::new(x, y));

    if show {
        let _ = win.show();
    }
}

fn dismiss_search_window(app: &tauri::AppHandle) {
    let state = app.state::<UiState>();
    if let Some(ref ipc) = state.ipc {
        let client = ipc.clone();
        thread::spawn(move || {
            let _ = client.call(IpcCommand::ReleaseShellMenu);
        });
    }
    let keep_secs = state.keep_alive_secs.load(Ordering::Relaxed);

    if keep_secs == 0 {
        app.exit(0);
        return;
    }

    if state.is_hidden.swap(true, Ordering::SeqCst) {
        return;
    }

    if let Some(win) = app.get_webview_window("search") {
        let _ = win.hide();
    }

    // 隐藏时主动收缩进程工作集，让休眠/常驻瞬开态的内存占用降到最低
    trim_working_set_async();

    // 常驻瞬开模式（>= KEEP_ALIVE_ALWAYS）：永不自动退出，随时随按 <16ms 瞬弹
    if keep_secs >= KEEP_ALIVE_ALWAYS {
        state.wake_gen.fetch_add(1, Ordering::SeqCst);
        return;
    }

    // 启动智能休眠倒计时：若 keep_secs 内未再次唤醒，自动退出子进程释放 100% WebView2 内存！
    let gen = state.wake_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let wake_gen_ref = Arc::clone(&state.wake_gen);
    let hidden_ref = Arc::clone(&state.is_hidden);
    let app_clone = app.clone();

    thread::spawn(move || {
        thread::sleep(Duration::from_secs(keep_secs as u64));
        if hidden_ref.load(Ordering::SeqCst) && wake_gen_ref.load(Ordering::SeqCst) == gen {
            app_clone.exit(0);
        }
    });
}

fn wake_search_window(app: &tauri::AppHandle, win: &WebviewWindow, wp: WakePayload) {
    let state = app.state::<UiState>();

    // 拉取最新配置以同步深浅色主题和休眠时长（仅在主题实际变化时重刷 DWM，消除热唤醒闪烁）
    if let Some(ref ipc) = state.ipc {
        if let Ok(val) = ipc.call(IpcCommand::GetConfig) {
            if let Ok(cfg) = serde_json::from_value::<AppConfig>(val) {
                state
                    .keep_alive_secs
                    .store(cfg.search_keep_alive_secs, Ordering::Relaxed);
                let dark = resolve_is_dark(&cfg, &theme::get_system_theme());
                if state.last_dark.swap(dark, Ordering::Relaxed) != dark {
                    window::apply_win11_window_style(win, dark, true);
                }
            }
        }
    }

    let next_ctx = {
        let mut ctx = state.context.lock();
        ctx.dialog_hwnd = wp.dialog_hwnd;
        ctx.edit_hwnd = wp.edit_hwnd;
        ctx.dialog_mode = wp.dialog_hwnd.is_some() && wp.edit_hwnd.is_some();
        ctx.scope_dir = wp.scope_dir;
        ctx.initial_query = wp.initial_query;
        ctx.clone()
    };

    let gen = state.wake_gen.fetch_add(1, Ordering::SeqCst) + 1;
    state.is_hidden.store(false, Ordering::SeqCst);
    state.had_focus.store(false, Ordering::Relaxed);
    *state.last_shown_at.lock() = Instant::now();

    if let Ok(raw) = win.hwnd() {
        let hwnd = HWND(raw.0 as *mut _);
        if let Some(anchor) = compute_anchor(hwnd, wp.anchor_right, wp.anchor_bottom) {
            *state.search_anchor.lock() = Some(anchor);
            position_search_window(win, anchor, DEFAULT_BAR_WIDTH_DIP, INITIAL_HEIGHT_DIP, true);
        }
        let _ = win.show();
        let focused = unsafe { force_foreground_window(hwnd) };
        let _ = win.set_focus();
        *state.last_shown_at.lock() = Instant::now();
        if focused {
            state.had_focus.store(true, Ordering::Relaxed);
        } else {
            schedule_focus_verify(app, gen);
        }
    }

    let _ = app.emit("rustsearch://wake", next_ctx);
}

#[tauri::command]
fn get_launch_context(state: tauri::State<'_, UiState>) -> LaunchContext {
    state.context.lock().clone()
}

#[tauri::command]
fn get_system_theme() -> SystemTheme {
    theme::get_system_theme()
}

#[tauri::command]
fn get_config(state: tauri::State<'_, UiState>) -> Result<AppConfig, String> {
    if let Some(ref ipc) = state.ipc {
        let val = ipc.call(IpcCommand::GetConfig)?;
        serde_json::from_value(val).map_err(|e| e.to_string())
    } else {
        let mut cfg = AppConfig::load();
        cfg.auto_start = theme::get_auto_start();
        Ok(cfg)
    }
}

#[tauri::command]
fn save_config(
    app: tauri::AppHandle,
    state: tauri::State<'_, UiState>,
    mut new_config: AppConfig,
) -> Result<AppConfig, String> {
    new_config.sanitize();
    let saved: AppConfig = if let Some(ref ipc) = state.ipc {
        let val = ipc.call(IpcCommand::SaveConfig(new_config))?;
        serde_json::from_value(val).map_err(|e| e.to_string())?
    } else {
        let _ = theme::set_auto_start(new_config.auto_start);
        new_config.save()?;
        new_config
    };

    state
        .keep_alive_secs
        .store(saved.search_keep_alive_secs, Ordering::Relaxed);

    if let Some(win) = app.get_webview_window("settings") {
        let sys = theme::get_system_theme();
        window::apply_win11_window_style(&win, resolve_is_dark(&saved, &sys), false);
    }

    Ok(saved)
}

#[tauri::command]
fn get_runtime_info(state: tauri::State<'_, UiState>) -> Result<RuntimeInfo, String> {
    if let Some(ref ipc) = state.ipc {
        let val = ipc.call(IpcCommand::GetRuntimeInfo)?;
        serde_json::from_value(val).map_err(|e| e.to_string())
    } else {
        Ok(RuntimeInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            config_path: AppConfig::config_path().to_string_lossy().to_string(),
            is_portable: AppConfig::is_portable(),
            service_exe_path: String::new(),
        })
    }
}

#[tauri::command]
fn get_service_overview(state: tauri::State<'_, UiState>) -> Result<ServiceOverview, String> {
    if let Some(ref ipc) = state.ipc {
        ipc.get_service_overview()
    } else {
        Ok(crate::service_ctrl::get_service_overview())
    }
}

#[tauri::command]
fn install_service(state: tauri::State<'_, UiState>) -> Result<(), String> {
    if let Some(ref ipc) = state.ipc {
        ipc.call(IpcCommand::InstallService)?;
        Ok(())
    } else {
        crate::service_ctrl::run_service_action_elevated("--install")
    }
}

#[tauri::command]
fn uninstall_service(state: tauri::State<'_, UiState>) -> Result<(), String> {
    if let Some(ref ipc) = state.ipc {
        ipc.call(IpcCommand::UninstallService)?;
        Ok(())
    } else {
        crate::service_ctrl::run_service_action_elevated("--uninstall")
    }
}

#[tauri::command]
fn trigger_reindex(state: tauri::State<'_, UiState>) -> Result<(), String> {
    if let Some(ref ipc) = state.ipc {
        ipc.call(IpcCommand::TriggerReindex)?;
        Ok(())
    } else {
        crate::pipe_client::trigger_reindex()
    }
}

#[tauri::command]
fn search_query(
    state: tauri::State<'_, UiState>,
    query: String,
    limit: Option<usize>,
    scope_dir: Option<String>,
) -> Result<SearchResponse, String> {
    let lim = limit.unwrap_or(24);
    let dialog_mode = state.context.lock().dialog_mode;
    if let Some(ref ipc) = state.ipc {
        let val = ipc.call(IpcCommand::Search {
            query,
            limit: lim,
            dialog_mode,
            scope_dir,
        })?;
        serde_json::from_value(val).map_err(|e| e.to_string())
    } else {
        Ok(SearchResponse {
            items: Vec::new(),
            elapsed_ms: 0.0,
            service_connected: false,
            total_indexed: 0,
        })
    }
}

#[tauri::command]
fn get_file_meta(state: tauri::State<'_, UiState>, path: String) -> Result<FileMetaInfo, String> {
    if let Some(ref ipc) = state.ipc {
        let val = ipc.call(IpcCommand::GetFileMeta(path))?;
        serde_json::from_value(val).map_err(|e| e.to_string())
    } else {
        let cfg = AppConfig::load();
        Ok(crate::actions::get_file_meta(&path, &cfg))
    }
}

#[tauri::command]
fn get_file_preview(state: tauri::State<'_, UiState>, path: String) -> Result<FilePreview, String> {
    if let Some(ref ipc) = state.ipc {
        let val = ipc.call(IpcCommand::GetFilePreview(path))?;
        serde_json::from_value(val).map_err(|e| e.to_string())
    } else {
        Ok(crate::actions::get_file_preview(&path))
    }
}

#[tauri::command]
async fn get_shell_menu(
    state: tauri::State<'_, UiState>,
    path: String,
) -> Result<ShellMenuResponse, String> {
    let maybe_ipc = state.ipc.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(ipc) = maybe_ipc else {
            return Ok(ShellMenuResponse {
                session_id: 0,
                items: Vec::new(),
            });
        };
        let val = ipc.call_with_timeout(IpcCommand::GetShellMenu(path), Duration::from_secs(8))?;
        serde_json::from_value(val).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("读取右键菜单任务异常: {e}"))?
}

#[tauri::command]
async fn invoke_shell_menu(
    app: tauri::AppHandle,
    state: tauri::State<'_, UiState>,
    session_id: u64,
    cmd_id: u32,
) -> Result<(), String> {
    let maybe_ipc = state.ipc.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        if let Some(ipc) = maybe_ipc {
            ipc.call_with_timeout(
                IpcCommand::InvokeShellMenu { session_id, cmd_id },
                Duration::from_secs(12),
            )?;
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| format!("执行右键菜单任务异常: {e}"))?;
    res?;
    dismiss_search_window(&app);
    Ok(())
}

#[tauri::command]
fn release_shell_menu(state: tauri::State<'_, UiState>) {
    if let Some(ref ipc) = state.ipc {
        let client = ipc.clone();
        thread::spawn(move || {
            let _ = client.call(IpcCommand::ReleaseShellMenu);
        });
    }
}

#[tauri::command]
fn execute_item_action(
    app: tauri::AppHandle,
    state: tauri::State<'_, UiState>,
    action: String,
    path: String,
    is_dir: bool,
    close_after: Option<bool>,
) -> Result<serde_json::Value, String> {
    let val = if let Some(ref ipc) = state.ipc {
        ipc.call(IpcCommand::ExecuteAction {
            action,
            path,
            is_dir,
        })?
    } else {
        serde_json::Value::Null
    };
    if close_after.unwrap_or(true) {
        dismiss_search_window(&app);
    }
    Ok(val)
}

#[tauri::command]
fn open_result_item(
    app: tauri::AppHandle,
    state: tauri::State<'_, UiState>,
    path: String,
    kind: String,
    is_dir: bool,
    reveal_in_explorer: Option<bool>,
    query: Option<String>,
) -> Result<(), String> {
    let (dlg, edit) = {
        let ctx = state.context.lock();
        (ctx.dialog_hwnd, ctx.edit_hwnd)
    };
    if let Some(ref ipc) = state.ipc {
        ipc.call(IpcCommand::OpenItem {
            path,
            kind,
            is_dir,
            reveal_in_explorer: reveal_in_explorer.unwrap_or(false),
            dialog_hwnd: dlg,
            edit_hwnd: edit,
            query,
        })?;
    }
    dismiss_search_window(&app);
    Ok(())
}

#[tauri::command]
fn copy_result_path(
    app: tauri::AppHandle,
    state: tauri::State<'_, UiState>,
    text: String,
    close_after: Option<bool>,
) -> Result<(), String> {
    if let Some(ref ipc) = state.ipc {
        ipc.call(IpcCommand::CopyText(text))?;
    }
    if close_after.unwrap_or(false) {
        dismiss_search_window(&app);
    }
    Ok(())
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("Only http/https URLs are allowed".to_string());
    }
    crate::actions::shell_open(trimmed, "open")
}

#[tauri::command]
async fn download_and_install_update(
    app: tauri::AppHandle,
    state: tauri::State<'_, UiState>,
    request: crate::actions::AppUpdateInstallRequest,
) -> Result<serde_json::Value, String> {
    let maybe_ipc = state.ipc.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        if let Some(ipc) = maybe_ipc {
            ipc.call_with_timeout(
                IpcCommand::InstallAppUpdate(request),
                Duration::from_secs(180),
            )
        } else {
            let r = crate::actions::download_verify_and_stage_update(&request)?;
            serde_json::to_value(r).map_err(|e| e.to_string())
        }
    })
    .await
    .map_err(|e| format!("更新任务异常中止: {e}"))??;

    // 主动优雅退出设置 UI 进程，释放 rustsearch.exe 句柄，配合守护进程完成无缝替换
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        handle.exit(0);
    });

    Ok(res)
}

#[tauri::command]
fn open_settings_from_search(app: tauri::AppHandle, state: tauri::State<'_, UiState>) {
    // 搜索窗当前持有系统前台权限，先放行新设置窗抢占前台再通知守护进程拉起设置窗
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    if let Some(ref ipc) = state.ipc {
        let _ = ipc.call(IpcCommand::OpenSettings);
    }
    dismiss_search_window(&app);
}

#[tauri::command]
fn close_ui(app: tauri::AppHandle) {
    let is_search = app.state::<UiState>().context.lock().mode == "search";
    if is_search {
        dismiss_search_window(&app);
    } else {
        app.exit(0);
    }
}

#[tauri::command]
fn set_search_window_size(
    app: tauri::AppHandle,
    state: tauri::State<'_, UiState>,
    width_dip: Option<f64>,
    height_dip: f64,
) {
    if state.is_hidden.load(Ordering::SeqCst) {
        return;
    }
    let Some(anchor) = *state.search_anchor.lock() else {
        return;
    };
    let Some(win) = app.get_webview_window("search") else {
        return;
    };
    let w = width_dip.unwrap_or(DEFAULT_BAR_WIDTH_DIP);
    position_search_window(&win, anchor, w, height_dip, false);
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WakePayload {
    dialog_hwnd: Option<isize>,
    edit_hwnd: Option<isize>,
    scope_dir: Option<String>,
    initial_query: Option<String>,
    anchor_right: Option<i32>,
    anchor_bottom: Option<i32>,
}

#[allow(clippy::too_many_arguments)]
pub fn run_ui(
    mode: &str,
    port: u16,
    token: String,
    dialog_hwnd: Option<isize>,
    edit_hwnd: Option<isize>,
    scope_dir: Option<String>,
    initial_query: Option<String>,
    anchor_right: Option<i32>,
    anchor_bottom: Option<i32>,
    initial_tab: Option<String>,
    auto_check_update: bool,
    preload: bool,
) {
    let ipc = if port != 0 && !token.is_empty() {
        Some(IpcClient::new(port, token))
    } else {
        None
    };

    let initial_cfg = ipc
        .as_ref()
        .and_then(|c| c.call(IpcCommand::GetConfig).ok())
        .and_then(|v| serde_json::from_value::<AppConfig>(v).ok())
        .unwrap_or_else(AppConfig::load);
    let initial_dark = resolve_is_dark(&initial_cfg, &theme::get_system_theme());
    let keep_alive_secs = initial_cfg.search_keep_alive_secs;

    let is_search = mode == "search";
    let context = LaunchContext {
        mode: mode.to_string(),
        dialog_mode: dialog_hwnd.is_some() && edit_hwnd.is_some(),
        dialog_hwnd,
        edit_hwnd,
        scope_dir,
        initial_query,
        initial_tab,
        auto_check_update,
    };

    let ipc_for_wake = ipc.clone();

    tauri::Builder::default()
        .manage(UiState {
            ipc,
            context: Mutex::new(context),
            search_anchor: Mutex::new(None),
            keep_alive_secs: AtomicU32::new(keep_alive_secs),
            last_dark: AtomicBool::new(initial_dark),
            wake_gen: Arc::new(AtomicU64::new(0)),
            last_shown_at: Mutex::new(Instant::now()),
            had_focus: Arc::new(AtomicBool::new(false)),
            is_hidden: Arc::new(AtomicBool::new(is_search && preload)),
        })
        .setup(move |app| {
            if is_search {
                let win = WebviewWindowBuilder::new(
                    app,
                    "search",
                    WebviewUrl::App("index.html#search".into()),
                )
                .title("RustSearch")
                .inner_size(DEFAULT_BAR_WIDTH_DIP, INITIAL_HEIGHT_DIP)
                .decorations(false)
                .transparent(true)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .build()?;

                window::apply_win11_window_style(&win, initial_dark, true);

                // 先绑定窗口事件再 show/置前，确保绝不漏掉首次 Focused(true) 事件，
                // 并忽略内部 WebView2 子窗口切换导致的伪 Focused(false) 抖动！
                let app_handle_ev = app.handle().clone();
                let win_for_ev = win.clone();
                win.on_window_event(move |event| {
                    let st = app_handle_ev.state::<UiState>();
                    match event {
                        WindowEvent::Focused(true) => {
                            st.had_focus.store(true, Ordering::Relaxed);
                        }
                        WindowEvent::Focused(false) => {
                            if st.is_hidden.load(Ordering::SeqCst) {
                                return;
                            }
                            if let Ok(raw) = win_for_ev.hwnd() {
                                let self_hwnd = HWND(raw.0 as *mut _);
                                unsafe {
                                    let fg = GetForegroundWindow();
                                    if fg == self_hwnd
                                        || (!fg.0.is_null() && IsChild(self_hwnd, fg).as_bool())
                                    {
                                        return;
                                    }
                                }
                            }
                            let elapsed = st.last_shown_at.lock().elapsed();
                            let had_focus = st.had_focus.load(Ordering::Relaxed);
                            if (had_focus && elapsed >= Duration::from_millis(220))
                                || (!had_focus && elapsed >= Duration::from_millis(1200))
                            {
                                dismiss_search_window(&app_handle_ev);
                            }
                        }
                        WindowEvent::CloseRequested { api, .. } => {
                            if st.keep_alive_secs.load(Ordering::Relaxed) > 0 {
                                api.prevent_close();
                                dismiss_search_window(&app_handle_ev);
                            } else {
                                app_handle_ev.exit(0);
                            }
                        }
                        _ => {}
                    }
                });

                if preload {
                    // 后台静默预热模式：不显示、不抢焦点，仅注册唤醒端口并收缩工作集，等待双击 Ctrl <16ms 瞬弹
                    trim_working_set_async();
                } else {
                    let st = app.state::<UiState>();
                    let gen = st.wake_gen.fetch_add(1, Ordering::SeqCst) + 1;
                    // 关键修复：WebView2 冷启动 build() 可能耗时 400~1200ms，必须在建窗完成、即将展示时重置计时！
                    *st.last_shown_at.lock() = Instant::now();

                    if let Ok(raw) = win.hwnd() {
                        let hwnd = HWND(raw.0 as *mut _);
                        if let Some(anchor) = compute_anchor(hwnd, anchor_right, anchor_bottom) {
                            *st.search_anchor.lock() = Some(anchor);
                            position_search_window(
                                &win,
                                anchor,
                                DEFAULT_BAR_WIDTH_DIP,
                                INITIAL_HEIGHT_DIP,
                                true,
                            );
                        }
                        let _ = win.show();
                        let focused = unsafe { force_foreground_window(hwnd) };
                        let _ = win.set_focus();
                        *st.last_shown_at.lock() = Instant::now();
                        if focused {
                            st.had_focus.store(true, Ordering::Relaxed);
                        }
                        // 冷启动 90ms 后二次校验焦点，防止 WebView2 内部 Chromium 子窗异步就绪时短暂丢焦
                        schedule_focus_verify(app.handle(), gen);
                    } else {
                        let _ = win.show();
                        let _ = win.set_focus();
                        *st.last_shown_at.lock() = Instant::now();
                    }
                }

                // 启动本地极速唤醒监听（支持智能休眠 / 常驻瞬开模式下 <16ms 瞬开）
                if let Ok(listener) = TcpListener::bind("127.0.0.1:0") {
                    if let Ok(addr) = listener.local_addr() {
                        if let Some(ref client) = ipc_for_wake {
                            let _ = client.call(IpcCommand::RegisterSearchWake(addr.port()));
                        }
                        let app_handle = app.handle().clone();
                        thread::spawn(move || {
                            for stream in listener.incoming().flatten() {
                                let mut line = String::new();
                                let mut reader = BufReader::new(&stream);
                                if reader.read_line(&mut line).is_ok() {
                                    let wp = serde_json::from_str::<WakePayload>(line.trim())
                                        .unwrap_or_default();
                                    let ah = app_handle.clone();
                                    let _ = app_handle.run_on_main_thread(move || {
                                        if let Some(w) = ah.get_webview_window("search") {
                                            wake_search_window(&ah, &w, wp);
                                        }
                                    });
                                }
                            }
                        });
                    }
                }
            } else {
                let win = WebviewWindowBuilder::new(
                    app,
                    "settings",
                    WebviewUrl::App("index.html#settings".into()),
                )
                .title("RustSearch 设置")
                .inner_size(920.0, 660.0)
                .min_inner_size(760.0, 540.0)
                .center()
                .transparent(true)
                .resizable(true)
                .visible(true)
                .build()?;

                window::apply_win11_window_style(&win, initial_dark, false);
                let _ = win.unminimize();
                let _ = win.show();
                if let Ok(raw) = win.hwnd() {
                    let hwnd = HWND(raw.0 as *mut _);
                    unsafe {
                        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
                        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
                        let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                        let _ = SetForegroundWindow(hwnd);
                    }
                }
                let _ = win.set_focus();

                let app_handle = app.handle().clone();
                win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { .. } = event {
                        app_handle.exit(0);
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_launch_context,
            get_system_theme,
            get_config,
            save_config,
            get_runtime_info,
            get_service_overview,
            install_service,
            uninstall_service,
            trigger_reindex,
            search_query,
            get_file_meta,
            get_file_preview,
            get_shell_menu,
            invoke_shell_menu,
            release_shell_menu,
            execute_item_action,
            open_result_item,
            copy_result_path,
            open_external_url,
            download_and_install_update,
            open_settings_from_search,
            set_search_window_size,
            close_ui,
        ])
        .run(tauri::generate_context!())
        .expect("error while running RustSearch UI");
}

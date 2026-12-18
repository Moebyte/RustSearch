//! On-demand Tauri v2 UI runner for `--search` (Win11 Acrylic) and `--settings` (Win11 Mica).
//! Closing the window exits the child process completely, freeing 100% of WebView2 RAM!

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SetForegroundWindow, SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW,
};

use crate::actions::FileMetaInfo;
use crate::config::AppConfig;
use crate::ipc::{IpcClient, IpcCommand, RuntimeInfo, SearchResponse};
use crate::service_ctrl::ServiceOverview;
use crate::theme::{self, SystemTheme};
use crate::window;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchContext {
    pub mode: String, // "search" | "settings"
    pub dialog_mode: bool,
    pub dialog_hwnd: Option<isize>,
    pub edit_hwnd: Option<isize>,
    pub initial_tab: Option<String>,
    pub auto_check_update: bool,
}

#[derive(Clone, Copy)]
struct SearchAnchor {
    x: i32,
    anchor_bottom: i32,
    work_top: i32,
    width_px: i32,
    scale: f64,
}

struct UiState {
    ipc: Option<IpcClient>,
    context: LaunchContext,
    search_anchor: Mutex<Option<SearchAnchor>>,
}

fn resolve_is_dark(cfg: &AppConfig, sys: &SystemTheme) -> bool {
    cfg.theme == "dark" || (cfg.theme == "system" && sys.is_dark)
}

#[tauri::command]
fn get_launch_context(state: tauri::State<'_, UiState>) -> LaunchContext {
    state.context.clone()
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
) -> Result<SearchResponse, String> {
    let lim = limit.unwrap_or(24);
    if let Some(ref ipc) = state.ipc {
        let val = ipc.call(IpcCommand::Search {
            query,
            limit: lim,
            dialog_mode: state.context.dialog_mode,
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
        app.exit(0);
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
) -> Result<(), String> {
    if let Some(ref ipc) = state.ipc {
        ipc.call(IpcCommand::OpenItem {
            path,
            kind,
            is_dir,
            reveal_in_explorer: reveal_in_explorer.unwrap_or(false),
            dialog_hwnd: state.context.dialog_hwnd,
            edit_hwnd: state.context.edit_hwnd,
        })?;
    }
    app.exit(0);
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
        app.exit(0);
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
fn open_settings_from_search(app: tauri::AppHandle, state: tauri::State<'_, UiState>) {
    if let Some(ref ipc) = state.ipc {
        let _ = ipc.call(IpcCommand::OpenSettings);
    }
    app.exit(0);
}

#[tauri::command]
fn close_ui(app: tauri::AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn set_search_window_height(
    app: tauri::AppHandle,
    state: tauri::State<'_, UiState>,
    height_dip: f64,
) {
    let Some(anchor) = *state.search_anchor.lock() else {
        return;
    };
    let Some(win) = app.get_webview_window("search") else {
        return;
    };
    let Ok(raw) = win.hwnd() else {
        return;
    };
    let h_px = (height_dip.clamp(56.0, 520.0) * anchor.scale).round() as i32;
    let new_y = (anchor.anchor_bottom - h_px).max(anchor.work_top + 12);
    unsafe {
        let _ = SetWindowPos(
            HWND(raw.0 as *mut _),
            HWND_TOPMOST,
            anchor.x,
            new_y,
            anchor.width_px,
            h_px,
            SWP_NOACTIVATE,
        );
    }
}

pub fn run_ui(
    mode: &str,
    port: u16,
    token: String,
    dialog_hwnd: Option<isize>,
    edit_hwnd: Option<isize>,
    initial_tab: Option<String>,
    auto_check_update: bool,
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

    let is_search = mode == "search";
    let context = LaunchContext {
        mode: mode.to_string(),
        dialog_mode: dialog_hwnd.is_some() && edit_hwnd.is_some(),
        dialog_hwnd,
        edit_hwnd,
        initial_tab,
        auto_check_update,
    };

    tauri::Builder::default()
        .manage(UiState {
            ipc,
            context,
            search_anchor: Mutex::new(None),
        })
        .setup(move |app| {
            if is_search {
                const BAR_WIDTH_DIP: f64 = 640.0;
                const INITIAL_HEIGHT_DIP: f64 = 60.0;

                let win = WebviewWindowBuilder::new(
                    app,
                    "search",
                    WebviewUrl::App("index.html#search".into()),
                )
                .title("RustSearch")
                .inner_size(BAR_WIDTH_DIP, INITIAL_HEIGHT_DIP)
                .decorations(false)
                .transparent(true)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .build()?;

                window::apply_win11_window_style(&win, initial_dark, true);

                // 定位到当前鼠标所在屏幕的中下方（底边锚定在屏幕工作区约 78% 处，结果向上展开）
                if let Ok(raw) = win.hwnd() {
                    let hwnd = HWND(raw.0 as *mut _);
                    unsafe {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                        let mut mi = MONITORINFO {
                            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                            let work = mi.rcWork;
                            let dpi = GetDpiForWindow(hwnd);
                            let scale = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
                            let width_px = (BAR_WIDTH_DIP * scale).round() as i32;
                            let init_h_px = (INITIAL_HEIGHT_DIP * scale).round() as i32;
                            let x = work.left + (work.right - work.left - width_px) / 2;
                            let anchor_bottom = work.top
                                + ((work.bottom - work.top) as f64 * 0.78).round() as i32;
                            let y = anchor_bottom - init_h_px;

                            *app.state::<UiState>().search_anchor.lock() = Some(SearchAnchor {
                                x,
                                anchor_bottom,
                                work_top: work.top,
                                width_px,
                                scale,
                            });

                            let _ = SetWindowPos(
                                hwnd,
                                HWND_TOPMOST,
                                x,
                                y,
                                width_px,
                                init_h_px,
                                SWP_SHOWWINDOW,
                            );
                        }
                        let _ = SetForegroundWindow(hwnd);
                    }
                }
                let _ = win.show();
                let _ = win.set_focus();

                let opened_at = Instant::now();
                let had_focus = Arc::new(AtomicBool::new(false));
                let had_focus_ev = Arc::clone(&had_focus);
                let app_handle = app.handle().clone();
                win.on_window_event(move |event| match event {
                    WindowEvent::Focused(true) => {
                        had_focus_ev.store(true, Ordering::Relaxed);
                    }
                    WindowEvent::Focused(false) => {
                        let elapsed = opened_at.elapsed();
                        if elapsed >= Duration::from_millis(450)
                            || (had_focus_ev.load(Ordering::Relaxed)
                                && elapsed >= Duration::from_millis(250))
                        {
                            app_handle.exit(0);
                        }
                    }
                    WindowEvent::CloseRequested { .. } => {
                        app_handle.exit(0);
                    }
                    _ => {}
                });
            } else {
                let win = WebviewWindowBuilder::new(
                    app,
                    "settings",
                    WebviewUrl::App("index.html#settings".into()),
                )
                .title("RustSearch 设置")
                .inner_size(900.0, 650.0)
                .min_inner_size(740.0, 520.0)
                .center()
                .transparent(true)
                .resizable(true)
                .visible(true)
                .build()?;

                window::apply_win11_window_style(&win, initial_dark, false);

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
            execute_item_action,
            open_result_item,
            copy_result_path,
            open_external_url,
            open_settings_from_search,
            set_search_window_height,
            close_ui,
        ])
        .run(tauri::generate_context!())
        .expect("error while running RustSearch UI");
}

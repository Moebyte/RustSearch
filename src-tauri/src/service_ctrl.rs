use std::path::PathBuf;

use rustsearch_protocol::{ServiceStatus, SERVICE_NAME};
use serde::{Deserialize, Serialize};
use windows::core::{w, PCWSTR};
use windows::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_MANAGER_CONNECT,
    SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::pipe_client;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceOverview {
    pub installed: bool,
    pub running: bool,
    pub pipe_connected: bool,
    pub service_exe_found: bool,
    pub service_exe_path: String,
    pub index_status: Option<ServiceStatus>,
}

pub fn locate_service_exe() -> Option<PathBuf> {
    let current = std::env::current_exe().ok()?;
    let dir = current.parent()?;
    let sibling = dir.join("rustsearch-service.exe");
    if sibling.exists() {
        return Some(sibling);
    }
    // dev 模式下检查 target/release 或 target/debug
    if let Some(parent) = dir.parent() {
        let rel = parent.join("release").join("rustsearch-service.exe");
        if rel.exists() {
            return Some(rel);
        }
        let dbg = parent.join("debug").join("rustsearch-service.exe");
        if dbg.exists() {
            return Some(dbg);
        }
    }
    None
}

pub fn get_service_overview() -> ServiceOverview {
    let (installed, running) = query_scm_state();
    let index_status = pipe_client::query_status().ok();
    let pipe_connected = index_status.is_some();
    let exe = locate_service_exe();

    ServiceOverview {
        installed,
        running: running || pipe_connected,
        pipe_connected,
        service_exe_found: exe.is_some(),
        service_exe_path: exe
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        index_status,
    }
}

fn query_scm_state() -> (bool, bool) {
    let name_w: Vec<u16> = SERVICE_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) else {
            return (false, false);
        };
        let Ok(svc) = OpenServiceW(scm, PCWSTR(name_w.as_ptr()), SERVICE_QUERY_STATUS) else {
            let _ = CloseServiceHandle(scm);
            return (false, false);
        };
        let mut status = SERVICE_STATUS::default();
        let running = QueryServiceStatus(svc, &mut status).is_ok()
            && status.dwCurrentState == SERVICE_RUNNING;
        let _ = CloseServiceHandle(svc);
        let _ = CloseServiceHandle(scm);
        (true, running)
    }
}

/// 仅对 1 秒的服务安装/卸载动作通过 UAC 提权执行 `rustsearch-service.exe`，UI 自身始终保持普通权限。
pub fn run_service_action_elevated(arg: &str) -> Result<(), String> {
    let exe = locate_service_exe().ok_or_else(|| {
        "未找到 rustsearch-service.exe，请先编译或将其放在主程序同级目录".to_string()
    })?;
    let exe_w: Vec<u16> = exe
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let arg_w: Vec<u16> = arg.encode_utf16().chain(std::iter::once(0)).collect();

    let h = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(exe_w.as_ptr()),
            PCWSTR(arg_w.as_ptr()),
            PCWSTR::null(),
            SW_HIDE,
        )
    };
    if (h.0 as isize) <= 32 {
        return Err("UAC 提权被取消或启动失败".into());
    }
    Ok(())
}

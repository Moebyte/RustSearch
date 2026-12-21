use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::actions::AppUpdateInstallRequest;
use crate::apps::SearchResultItem;
use crate::config::AppConfig;
use crate::service_ctrl::ServiceOverview;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub version: String,
    pub config_path: String,
    pub is_portable: bool,
    pub service_exe_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub items: Vec<SearchResultItem>,
    pub elapsed_ms: f64,
    pub service_connected: bool,
    pub total_indexed: usize,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "payload", rename_all = "snake_case")]
pub enum IpcCommand {
    GetConfig,
    SaveConfig(AppConfig),
    GetRuntimeInfo,
    GetServiceOverview,
    InstallService,
    UninstallService,
    TriggerReindex,
    Search {
        query: String,
        limit: usize,
        dialog_mode: bool,
        #[serde(default)]
        scope_dir: Option<String>,
    },
    OpenItem {
        path: String,
        kind: String,
        is_dir: bool,
        reveal_in_explorer: bool,
        dialog_hwnd: Option<isize>,
        edit_hwnd: Option<isize>,
        #[serde(default)]
        query: Option<String>,
    },
    CopyText(String),
    GetFileMeta(String),
    GetFilePreview(String),
    GetShellMenu(String),
    InvokeShellMenu {
        session_id: u64,
        cmd_id: u32,
    },
    ReleaseShellMenu,
    RegisterSearchWake(u16),
    ExecuteAction {
        action: String, // "open" | "run_as_admin" | "reveal" | "open_terminal" | "open_vscode" | "copy_path" | "copy_name" | "copy_file" | "properties" | "toggle_favorite" | "recycle"
        path: String,
        is_dir: bool,
    },
    OpenSettings,
    InstallAppUpdate(AppUpdateInstallRequest),
}

#[derive(Debug, Serialize, Deserialize)]
struct IpcRequest {
    token: String,
    command: IpcCommand,
}

#[derive(Debug, Serialize, Deserialize)]
struct IpcResponse {
    ok: bool,
    data: serde_json::Value,
    error: Option<String>,
}

pub fn generate_session_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    format!("{:032x}", nanos ^ (pid.wrapping_mul(0x9E37_79B9_7F4A_7C15)))
}

pub fn spawn_ipc_server<F>(token: String, handler: F) -> Result<u16, String>
where
    F: Fn(IpcCommand) -> Result<serde_json::Value, String> + Send + Sync + 'static,
{
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|e| format!("IPC bind failed: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("IPC local_addr failed: {e}"))?
        .port();

    let handler = Arc::new(handler);
    std::thread::Builder::new()
        .name("rustsearch-ipc".to_string())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let tok = token.clone();
                let h = handler.clone();
                let _ = std::thread::spawn(move || handle_client(stream, &tok, &*h));
            }
        })
        .map_err(|e| format!("IPC thread spawn failed: {e}"))?;

    Ok(port)
}

fn handle_client<F>(mut stream: TcpStream, expected_token: &str, handler: &F)
where
    F: Fn(IpcCommand) -> Result<serde_json::Value, String>,
{
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));

    let mut line = String::new();
    {
        let mut reader = BufReader::new(&stream);
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            return;
        }
    }

    let resp = match serde_json::from_str::<IpcRequest>(&line) {
        Ok(req) if req.token == expected_token => match handler(req.command) {
            Ok(data) => IpcResponse {
                ok: true,
                data,
                error: None,
            },
            Err(err) => IpcResponse {
                ok: false,
                data: serde_json::Value::Null,
                error: Some(err),
            },
        },
        Ok(_) => IpcResponse {
            ok: false,
            data: serde_json::Value::Null,
            error: Some("Unauthorized IPC token".to_string()),
        },
        Err(e) => IpcResponse {
            ok: false,
            data: serde_json::Value::Null,
            error: Some(format!("Invalid IPC request: {e}")),
        },
    };

    if let Ok(mut encoded) = serde_json::to_string(&resp) {
        encoded.push('\n');
        let _ = stream.write_all(encoded.as_bytes());
        let _ = stream.flush();
    }
}

#[derive(Clone)]
pub struct IpcClient {
    port: u16,
    token: String,
}

impl IpcClient {
    pub fn new(port: u16, token: String) -> Self {
        Self { port, token }
    }

    pub fn call(&self, command: IpcCommand) -> Result<serde_json::Value, String> {
        self.call_with_timeout(command, Duration::from_secs(5))
    }

    pub fn call_with_timeout(
        &self,
        command: IpcCommand,
        read_timeout: Duration,
    ) -> Result<serde_json::Value, String> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port))
            .map_err(|e| format!("IPC connect failed: {e}"))?;
        let _ = stream.set_read_timeout(Some(read_timeout));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

        let req = IpcRequest {
            token: self.token.clone(),
            command,
        };
        let mut payload =
            serde_json::to_string(&req).map_err(|e| format!("IPC serialize failed: {e}"))?;
        payload.push('\n');
        stream
            .write_all(payload.as_bytes())
            .map_err(|e| format!("IPC write failed: {e}"))?;
        let _ = stream.flush();

        let mut line = String::new();
        let mut reader = BufReader::new(&stream);
        reader
            .read_line(&mut line)
            .map_err(|e| format!("IPC read failed: {e}"))?;

        let resp: IpcResponse =
            serde_json::from_str(&line).map_err(|e| format!("IPC parse failed: {e}"))?;
        if resp.ok {
            Ok(resp.data)
        } else {
            Err(resp.error.unwrap_or_else(|| "Unknown IPC error".to_string()))
        }
    }

    pub fn get_service_overview(&self) -> Result<ServiceOverview, String> {
        let val = self.call(IpcCommand::GetServiceOverview)?;
        serde_json::from_value(val).map_err(|e| e.to_string())
    }
}

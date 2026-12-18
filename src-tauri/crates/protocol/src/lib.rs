use serde::{Deserialize, Serialize};

pub const PIPE_NAME: &str = r"\\.\pipe\RustSearchIndexService";
pub const SERVICE_NAME: &str = "RustSearchService";
pub const SERVICE_DISPLAY_NAME: &str = "RustSearch NTFS Index Service";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "payload", rename_all = "snake_case")]
pub enum PipeRequest {
    Ping,
    Status,
    Search {
        query: String,
        limit: usize,
        #[serde(default)]
        exclude_patterns: Vec<String>,
    },
    SetWatchDirs(Vec<String>),
    Reindex,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VolumeStat {
    pub drive: String,
    pub count: usize,
    pub usn_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    pub ready: bool,
    pub scanning: bool,
    pub total_entries: usize,
    pub extra_entries: usize,
    pub volumes: Vec<VolumeStat>,
    pub last_scan_ms: u64,
    pub loaded_from_snapshot: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileHit {
    pub name: String,
    pub path: String,
    pub parent: String,
    pub is_dir: bool,
    pub score: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipeResponse {
    pub ok: bool,
    pub error: Option<String>,
    pub status: Option<ServiceStatus>,
    pub hits: Option<Vec<FileHit>>,
    pub elapsed_ms: f64,
}

impl PipeResponse {
    pub fn ok_status(status: ServiceStatus, elapsed_ms: f64) -> Self {
        Self {
            ok: true,
            error: None,
            status: Some(status),
            hits: None,
            elapsed_ms,
        }
    }

    pub fn ok_hits(hits: Vec<FileHit>, elapsed_ms: f64) -> Self {
        Self {
            ok: true,
            error: None,
            status: None,
            hits: Some(hits),
            elapsed_ms,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(msg.into()),
            status: None,
            hits: None,
            elapsed_ms: 0.0,
        }
    }
}

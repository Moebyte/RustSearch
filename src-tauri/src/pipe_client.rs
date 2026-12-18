use rustsearch_protocol::{FileHit, PipeRequest, PipeResponse, ServiceStatus, PIPE_NAME};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows::Win32::System::Pipes::WaitNamedPipeW;

fn call_service(req: &PipeRequest) -> Result<PipeResponse, String> {
    let pipe_w: Vec<u16> = PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();

    let handle = loop {
        let res = unsafe {
            CreateFileW(
                PCWSTR(pipe_w.as_ptr()),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };
        match res {
            Ok(h) => break h,
            Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                let waited = unsafe { WaitNamedPipeW(PCWSTR(pipe_w.as_ptr()), 1200) };
                if !waited.as_bool() {
                    return Err("索引服务管道繁忙超时".into());
                }
            }
            Err(_) => {
                return Err("索引服务未运行（请安装并启动 RustSearchService）".into());
            }
        }
    };

    let mut payload =
        serde_json::to_string(req).map_err(|e| format!("Serialize pipe request failed: {e}"))?;
    payload.push('\n');

    let mut written = 0u32;
    let write_res = unsafe { WriteFile(handle, Some(payload.as_bytes()), Some(&mut written), None) };
    if let Err(e) = write_res {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return Err(format!("Write pipe failed: {e}"));
    }

    let mut resp_bytes = Vec::with_capacity(4096);
    let mut buf = [0u8; 8192];
    loop {
        let mut read_len = 0u32;
        let ok = unsafe { ReadFile(handle, Some(&mut buf), Some(&mut read_len), None) };
        if ok.is_err() || read_len == 0 {
            break;
        }
        resp_bytes.extend_from_slice(&buf[..read_len as usize]);
        if resp_bytes.contains(&b'\n') {
            break;
        }
    }

    unsafe {
        let _ = CloseHandle(handle);
    }

    let line = String::from_utf8_lossy(&resp_bytes);
    serde_json::from_str::<PipeResponse>(line.trim())
        .map_err(|e| format!("Invalid service response: {e}"))
}

pub fn query_status() -> Result<ServiceStatus, String> {
    let resp = call_service(&PipeRequest::Status)?;
    if !resp.ok {
        return Err(resp.error.unwrap_or_else(|| "Service error".into()));
    }
    resp.status.ok_or_else(|| "Missing status payload".into())
}

pub fn search_files(
    query: &str,
    limit: usize,
    exclude_patterns: Vec<String>,
) -> Result<(Vec<FileHit>, f64), String> {
    let resp = call_service(&PipeRequest::Search {
        query: query.to_string(),
        limit,
        exclude_patterns,
    })?;
    if !resp.ok {
        return Err(resp.error.unwrap_or_else(|| "Search error".into()));
    }
    Ok((resp.hits.unwrap_or_default(), resp.elapsed_ms))
}

pub fn trigger_reindex() -> Result<(), String> {
    let resp = call_service(&PipeRequest::Reindex)?;
    if resp.ok {
        Ok(())
    } else {
        Err(resp.error.unwrap_or_else(|| "Reindex failed".into()))
    }
}

pub fn set_watch_dirs(dirs: Vec<String>) -> Result<(), String> {
    let resp = call_service(&PipeRequest::SetWatchDirs(dirs))?;
    if resp.ok {
        Ok(())
    } else {
        Err(resp.error.unwrap_or_else(|| "SetWatchDirs failed".into()))
    }
}

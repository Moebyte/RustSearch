use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rustsearch_protocol::{PipeRequest, PipeResponse, PIPE_NAME};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    FlushFileBuffers, ReadFile, WriteFile, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

use crate::indexer::MftEngine;

/// 运行 Named Pipe RPC 服务（带 SDDL 权限描述，允许普通用户权限的 rustsearch.exe 连接 LocalSystem 服务）。
pub fn run_pipe_server(engine: Arc<MftEngine>, stop: Arc<AtomicBool>) {
    let pipe_name_w: Vec<u16> = PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();

    while !stop.load(Ordering::Relaxed) {
        let pipe = match create_pipe_instance(&pipe_name_w) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("[Pipe] CreateNamedPipeW failed: {e}");
                thread::sleep(Duration::from_millis(500));
                continue;
            }
        };

        let connected = unsafe { ConnectNamedPipe(pipe, None) };
        let ok = match connected {
            Ok(()) => true,
            Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult(),
        };

        if !ok || stop.load(Ordering::Relaxed) {
            unsafe {
                let _ = CloseHandle(pipe);
            }
            continue;
        }

        let eng = Arc::clone(&engine);
        let raw_handle = pipe.0 as usize;
        thread::spawn(move || {
            let h = HANDLE(raw_handle as *mut _);
            handle_pipe_client(h, &eng);
            unsafe {
                let _ = FlushFileBuffers(h);
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
            }
        });
    }
}

fn create_pipe_instance(pipe_name_w: &[u16]) -> Result<HANDLE, String> {
    // SDDL: SYSTEM=GA, Builtin Admins=GA, Authenticated Users=GRGW
    // 这样以 LocalSystem 运行的 Windows 服务能被普通用户的托盘/搜索进程无缝连接。
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)"),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .map_err(|e| format!("SDDL parse failed: {e}"))?;
    }

    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };

    let pipe = unsafe {
        CreateNamedPipeW(
            PCWSTR(pipe_name_w.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            Some(&sa),
        )
    };

    unsafe {
        let _ = LocalFree(HLOCAL(sd.0));
    }

    if pipe == INVALID_HANDLE_VALUE || pipe.0.is_null() {
        return Err("CreateNamedPipeW returned INVALID_HANDLE_VALUE".into());
    }
    Ok(pipe)
}

fn handle_pipe_client(pipe: HANDLE, engine: &MftEngine) {
    let mut req_bytes = Vec::with_capacity(512);
    let mut chunk = [0u8; 4096];

    loop {
        let mut read_len = 0u32;
        let ok = unsafe { ReadFile(pipe, Some(&mut chunk), Some(&mut read_len), None) };
        if ok.is_err() || read_len == 0 {
            break;
        }
        req_bytes.extend_from_slice(&chunk[..read_len as usize]);
        if req_bytes.contains(&b'\n') || req_bytes.len() > 128 * 1024 {
            break;
        }
    }

    let line = String::from_utf8_lossy(&req_bytes);
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }

    let start = Instant::now();
    let resp = match serde_json::from_str::<PipeRequest>(trimmed) {
        Ok(PipeRequest::Ping) | Ok(PipeRequest::Status) => {
            PipeResponse::ok_status(engine.status(), start.elapsed().as_secs_f64() * 1000.0)
        }
        Ok(PipeRequest::Search {
            query,
            limit,
            exclude_patterns,
        }) => {
            let hits = engine.search(&query, limit, &exclude_patterns);
            PipeResponse::ok_hits(hits, start.elapsed().as_secs_f64() * 1000.0)
        }
        Ok(PipeRequest::SetWatchDirs(dirs)) => {
            engine.set_watch_dirs(dirs);
            PipeResponse::ok_status(engine.status(), start.elapsed().as_secs_f64() * 1000.0)
        }
        Ok(PipeRequest::Reindex) => {
            engine.trigger_reindex();
            PipeResponse::ok_status(engine.status(), start.elapsed().as_secs_f64() * 1000.0)
        }
        Err(e) => PipeResponse::err(format!("Invalid request: {e}")),
    };

    if let Ok(mut encoded) = serde_json::to_string(&resp) {
        encoded.push('\n');
        let mut written = 0u32;
        unsafe {
            let _ = WriteFile(pipe, Some(encoded.as_bytes()), Some(&mut written), None);
        }
    }
}

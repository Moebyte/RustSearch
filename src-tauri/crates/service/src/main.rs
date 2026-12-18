mod indexer;
mod pipe_server;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Instant;

use rustsearch_protocol::{PIPE_NAME, SERVICE_DISPLAY_NAME, SERVICE_NAME};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_FAILED_SERVICE_CONTROLLER_CONNECT};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, CloseServiceHandle, ControlService, CreateServiceW, DeleteService,
    OpenSCManagerW, OpenServiceW, RegisterServiceCtrlHandlerExW, SetServiceStatus,
    StartServiceCtrlDispatcherW, StartServiceW, SC_MANAGER_ALL_ACCESS, SERVICE_ACCEPT_SHUTDOWN,
    SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONFIG_DESCRIPTION,
    SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
    SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_RUNNING, SERVICE_START_PENDING,
    SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
    SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
};

use indexer::MftEngine;

struct ServiceCtx {
    status_handle: SERVICE_STATUS_HANDLE,
    stop_flag: Arc<AtomicBool>,
}

unsafe impl Send for ServiceCtx {}
unsafe impl Sync for ServiceCtx {}

static SERVICE_CTX: OnceLock<ServiceCtx> = OnceLock::new();

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--install") {
        match install_and_start_service() {
            Ok(()) => println!("RustSearchService installed and started successfully."),
            Err(e) => {
                eprintln!("Failed to install service: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--uninstall") {
        match uninstall_service() {
            Ok(()) => println!("RustSearchService uninstalled successfully."),
            Err(e) => {
                eprintln!("Failed to uninstall service: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--bench") {
        let query = args.get(pos + 1).map(|s| s.as_str()).unwrap_or("flowbar");
        let stop = Arc::new(AtomicBool::new(false));
        let engine = MftEngine::new(stop);
        let status = engine.scan_sync();
        println!(
            "Indexed {} entries in {} ms",
            status.total_entries, status.last_scan_ms
        );
        let t0 = Instant::now();
        let hits = engine.search(query, 10, &[]);
        println!(
            "Rayon parallel search \"{}\" took {:.2} ms ({} hits):",
            query,
            t0.elapsed().as_secs_f64() * 1000.0,
            hits.len()
        );
        for (i, h) in hits.iter().enumerate() {
            println!(
                "  {}. [{}] {} (score={})",
                i + 1,
                if h.is_dir { "DIR " } else { "FILE" },
                h.path,
                h.score
            );
        }
        return;
    }

    if args.iter().any(|a| a == "--console") {
        run_console_mode();
        return;
    }

    // 默认尝试作为 Windows Service 启动；如果是用户直接在命令行双击运行，自动回退为 --console 模式
    let mut name_w = to_wide(SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(name_w.as_mut_ptr()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];

    let res = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    if let Err(e) = res {
        if e.code() == ERROR_FAILED_SERVICE_CONTROLLER_CONNECT.to_hresult() {
            eprintln!("[Service] Not launched by SCM — running in interactive --console mode.");
            eprintln!("[Service] Use --install or --uninstall (as Admin) to manage the Windows Service.");
            run_console_mode();
        } else {
            eprintln!("[Service] StartServiceCtrlDispatcherW failed: {e}");
        }
    }
}

fn run_console_mode() {
    let stop = Arc::new(AtomicBool::new(false));
    let engine = Arc::new(MftEngine::new(Arc::clone(&stop)));
    engine.start_background();
    eprintln!("[Service] Named Pipe listening at {PIPE_NAME}");
    pipe_server::run_pipe_server(engine, stop);
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
    let name_w = to_wide(SERVICE_NAME);
    let stop_flag = Arc::new(AtomicBool::new(false));

    let Ok(status_handle) =
        RegisterServiceCtrlHandlerExW(PCWSTR(name_w.as_ptr()), Some(service_ctrl_handler), None)
    else {
        return;
    };

    let _ = SERVICE_CTX.set(ServiceCtx {
        status_handle,
        stop_flag: Arc::clone(&stop_flag),
    });

    report_status(status_handle, SERVICE_START_PENDING, 0, 3000);

    let engine = Arc::new(MftEngine::new(Arc::clone(&stop_flag)));
    engine.start_background();

    report_status(status_handle, SERVICE_RUNNING, 0, 0);

    pipe_server::run_pipe_server(engine, stop_flag);

    report_status(status_handle, SERVICE_STOPPED, 0, 0);
}

unsafe extern "system" fn service_ctrl_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut std::ffi::c_void,
    _context: *mut std::ffi::c_void,
) -> u32 {
    let Some(ctx) = SERVICE_CTX.get() else {
        return 0;
    };

    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            report_status(ctx.status_handle, SERVICE_STOP_PENDING, 0, 3000);
            ctx.stop_flag.store(true, Ordering::SeqCst);
            wake_pipe_loop();
            0
        }
        SERVICE_CONTROL_INTERROGATE => 0,
        _ => 0,
    }
}

fn wake_pipe_loop() {
    let pipe_w = to_wide(PIPE_NAME);
    unsafe {
        if let Ok(h) = CreateFileW(
            PCWSTR(pipe_w.as_ptr()),
            (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) {
            let _ = CloseHandle(h);
        }
    }
}

fn report_status(
    handle: SERVICE_STATUS_HANDLE,
    state: SERVICE_STATUS_CURRENT_STATE,
    exit_code: u32,
    wait_hint: u32,
) {
    let controls = if state == SERVICE_START_PENDING {
        0
    } else {
        SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
    };
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: controls,
        dwWin32ExitCode: exit_code,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: wait_hint,
    };
    unsafe {
        let _ = SetServiceStatus(handle, &status);
    }
}

fn install_and_start_service() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bin_path = format!("\"{}\"", exe.display());
    let name_w = to_wide(SERVICE_NAME);
    let display_w = to_wide(SERVICE_DISPLAY_NAME);
    let bin_w = to_wide(&bin_path);
    let mut desc_w = to_wide("RustSearch NTFS MFT & USN Journal ultra-fast file indexing service.");

    unsafe {
        let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
            .map_err(|e| format!("OpenSCManagerW failed (need Admin): {e}"))?;

        let svc = match OpenServiceW(scm, PCWSTR(name_w.as_ptr()), SERVICE_ALL_ACCESS) {
            Ok(existing) => existing,
            Err(_) => CreateServiceW(
                scm,
                PCWSTR(name_w.as_ptr()),
                PCWSTR(display_w.as_ptr()),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                PCWSTR(bin_w.as_ptr()),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
            )
            .map_err(|e| {
                let _ = CloseServiceHandle(scm);
                format!("CreateServiceW failed: {e}")
            })?,
        };

        let desc = SERVICE_DESCRIPTIONW {
            lpDescription: PWSTR(desc_w.as_mut_ptr()),
        };
        let _ = ChangeServiceConfig2W(
            svc,
            SERVICE_CONFIG_DESCRIPTION,
            Some(&desc as *const _ as *const _),
        );

        let _ = StartServiceW(svc, None);
        let _ = CloseServiceHandle(svc);
        let _ = CloseServiceHandle(scm);
    }
    Ok(())
}

fn uninstall_service() -> Result<(), String> {
    let name_w = to_wide(SERVICE_NAME);
    unsafe {
        let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
            .map_err(|e| format!("OpenSCManagerW failed (need Admin): {e}"))?;
        let svc = OpenServiceW(scm, PCWSTR(name_w.as_ptr()), SERVICE_ALL_ACCESS).map_err(|e| {
            let _ = CloseServiceHandle(scm);
            format!("Service not found or access denied: {e}")
        })?;

        let mut status = SERVICE_STATUS::default();
        let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
        thread::sleep(std::time::Duration::from_millis(400));

        let del_res = DeleteService(svc);
        let _ = CloseServiceHandle(svc);
        let _ = CloseServiceHandle(scm);
        del_res.map_err(|e| format!("DeleteService failed: {e}"))?;
    }
    Ok(())
}

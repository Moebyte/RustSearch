mod actions;
mod apps;
mod config;
mod daemon;
mod dialog;
mod dock_bar;
mod explorer;
mod icon_cache;
mod ipc;
mod keyboard;
mod pipe_client;
mod service_ctrl;
mod theme;
mod ui_app;
mod win_tray;
mod window;

pub fn run() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--search") {
        let port = find_arg(&args, "--ipc-port")
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(0);
        let token = find_arg(&args, "--ipc-token").unwrap_or_default();
        let dlg = find_arg(&args, "--dialog-hwnd").and_then(|v| v.parse::<isize>().ok());
        let edit = find_arg(&args, "--edit-hwnd").and_then(|v| v.parse::<isize>().ok());
        ui_app::run_ui("search", port, token, dlg, edit, None, false);
        return;
    }

    if args.iter().any(|a| a == "--settings") {
        let port = find_arg(&args, "--ipc-port")
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(0);
        let token = find_arg(&args, "--ipc-token").unwrap_or_default();
        let tab = find_arg(&args, "--tab");
        let auto_check = args.iter().any(|a| a == "--auto-check-update");
        ui_app::run_ui("settings", port, token, None, None, tab, auto_check);
        return;
    }

    daemon::run_daemon();
}

fn find_arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

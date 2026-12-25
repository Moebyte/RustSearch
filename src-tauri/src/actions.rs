//! Complete Listary Actions, System Commands, Web Search, File Clipboard (CF_HDROP),
//! Properties Dialog, Recycle Bin, File Metadata, and Terminal `Ctrl+G` auto-`cd`.

use std::io::Read;
use std::net::UdpSocket;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_RCONTROL, VK_RETURN,
};
use windows::Win32::UI::Shell::{
    DragQueryFileW, ILClone, ILCreateFromPathW, ILFindLastID, ILFree, ILRemoveLastID,
    SHEmptyRecycleBinW, SHFileOperationW, SHOpenFolderAndSelectItems, ShellExecuteExW,
    ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FO_DELETE, HDROP, SEE_MASK_INVOKEIDLIST,
    SHELLEXECUTEINFOW, SHERB_NOCONFIRMATION, SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, SW_SHOWNORMAL,
};

use crate::apps::SearchResultItem;
use crate::config::{AppConfig, CustomCommand, WebSearchRule};
use crate::explorer::get_class_name;

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirPreviewEntry {
    pub name: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePreview {
    pub kind: String, // "image" | "text" | "dir" | "unsupported"
    pub title: String,
    pub subtitle: String,
    pub data_url: Option<String>,
    pub text: Option<String>,
    pub truncated: bool,
    pub dir_entries: Vec<DirPreviewEntry>,
}

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMetaInfo {
    pub exists: bool,
    pub is_dir: bool,
    pub size_display: String,
    pub modified_display: String,
    pub extension: String,
    pub is_favorite: bool,
    pub is_executable: bool,
}

pub fn get_file_meta(path: &str, cfg: &AppConfig) -> FileMetaInfo {
    let p = Path::new(path);
    let is_favorite = cfg.is_favorite(path);
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let is_executable = matches!(ext.as_str(), "exe" | "bat" | "cmd" | "ps1" | "msi" | "lnk");

    let Ok(meta) = std::fs::metadata(p) else {
        return FileMetaInfo {
            exists: false,
            is_dir: false,
            size_display: "-".into(),
            modified_display: "-".into(),
            extension: ext,
            is_favorite,
            is_executable,
        };
    };

    let is_dir = meta.is_dir();
    let size_display = if is_dir {
        "文件夹".to_string()
    } else {
        format_bytes(meta.len())
    };
    let modified_display = meta
        .modified()
        .ok()
        .map(format_system_time)
        .unwrap_or_else(|| "-".into());

    FileMetaInfo {
        exists: true,
        is_dir,
        size_display,
        modified_display,
        extension: if is_dir {
            "文件夹".into()
        } else if ext.is_empty() {
            "文件".into()
        } else {
            format!(".{} 文件", ext.to_uppercase())
        },
        is_favorite,
        is_executable,
    }
}

fn format_bytes(b: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let bf = b as f64;
    if bf >= GB {
        format!("{:.2} GB", bf / GB)
    } else if bf >= MB {
        format!("{:.2} MB", bf / MB)
    } else if bf >= KB {
        format!("{:.1} KB", bf / KB)
    } else {
        format!("{b} B")
    }
}

fn format_system_time(st: SystemTime) -> String {
    let secs = st
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // 转为本地近似时间（UTC+8 偏移或简单 UTC 格式化；用简单 civil date 算法零外部依赖）
    let local_secs = secs + 8 * 3600;
    let days = local_secs.div_euclid(86400);
    let rem = local_secs.rem_euclid(86400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{min:02}")
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// 匹配 Listary 风格网页搜索关键字（如 `g rust`, `bd 天气`, `gh tauri`）或直达 URL/路径。
pub fn match_web_and_direct(query: &str, rules: &[WebSearchRule]) -> Vec<SearchResultItem> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();

    // 1. 直接输入 URL
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        out.push(SearchResultItem {
            id: format!("web:{trimmed}"),
            kind: "web".into(),
            name: format!("在浏览器打开 {trimmed}"),
            subtitle: "直达网址 · 回车打开".into(),
            path: trimmed.to_string(),
            is_dir: false,
            score: 950_000,
            icon: None,
            is_favorite: false,
            in_scope: false,
            learned: false,
        });
    }

    // 2. 直接输入存在的本地路径（如 C:\Soft）
    if trimmed.len() >= 3 && trimmed.as_bytes().get(1) == Some(&b':') {
        let p = Path::new(trimmed);
        if p.exists() {
            let is_dir = p.is_dir();
            out.push(SearchResultItem {
                id: format!("direct:{trimmed}"),
                kind: if is_dir { "dir" } else { "file" }.into(),
                name: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| trimmed.to_string()),
                subtitle: format!("直达路径 · {trimmed}"),
                path: trimmed.to_string(),
                is_dir,
                score: 920_000,
                icon: None,
                is_favorite: false,
                in_scope: false,
                learned: false,
            });
        }
    }

    // 3. 关键字网页搜索（例如 `g rust`, `bd 微软`, `gh tokio`）
    if let Some((kw, rest)) = trimmed.split_once(' ') {
        let kw_lower = kw.to_lowercase();
        let arg = rest.trim();
        if !arg.is_empty() {
            for rule in rules {
                if rule.keyword.eq_ignore_ascii_case(&kw_lower) {
                    let encoded = url_encode(arg);
                    let url = rule.url_template.replace("{query}", &encoded);
                    out.push(SearchResultItem {
                        id: format!("web:{}:{arg}", rule.keyword),
                        kind: "web".into(),
                        name: format!("{}：{}", rule.name, arg),
                        subtitle: url.clone(),
                        path: url,
                        is_dir: false,
                        score: 900_000,
                        icon: None,
                        is_favorite: false,
                        in_scope: false,
                        learned: false,
                    });
                }
            }
        }
    }

    out
}

/// 匹配内置系统命令（支持英文、中文、拼音首字母）。
pub fn match_system_commands(query: &str) -> Vec<SearchResultItem> {
    let q = query.trim().to_lowercase();
    if q.len() < 2 {
        return Vec::new();
    }

    struct CmdSpec {
        id: &'static str,
        name: &'static str,
        desc: &'static str,
        aliases: &'static [&'static str],
    }

    const COMMANDS: &[CmdSpec] = &[
        CmdSpec {
            id: "cmd:terminal",
            name: "打开终端 (Windows Terminal)",
            desc: "启动 Windows Terminal / PowerShell",
            aliases: &["wt", "cmd", "terminal", "powershell", "pwsh", "终端", "zd"],
        },
        CmdSpec {
            id: "cmd:taskmgr",
            name: "任务管理器",
            desc: "打开 Windows 任务管理器 (taskmgr)",
            aliases: &["taskmgr", "rwglq", "任务管理器"],
        },
        CmdSpec {
            id: "cmd:regedit",
            name: "注册表编辑器",
            desc: "打开 Windows 注册表编辑器 (regedit)",
            aliases: &["regedit", "zcb", "注册表"],
        },
        CmdSpec {
            id: "cmd:calc",
            name: "系统计算器",
            desc: "启动 Windows 计算器",
            aliases: &["calc", "jsq", "计算器"],
        },
        CmdSpec {
            id: "cmd:lock",
            name: "锁定电脑 (Lock)",
            desc: "立即锁屏进入登录界面",
            aliases: &["lock", "sp", "锁屏", "锁定"],
        },
        CmdSpec {
            id: "cmd:recycle",
            name: "清空回收站",
            desc: "清空 Windows 回收站",
            aliases: &["recycle", "trash", "qkhsz", "清空回收站", "回收站"],
        },
        CmdSpec {
            id: "cmd:ip",
            name: "复制本机局域网 IP",
            desc: "获取当前局域网 IPv4 并复制到剪贴板",
            aliases: &["ip", "localip", "本机ip"],
        },
        CmdSpec {
            id: "cmd:settings",
            name: "RustSearch 设置与索引管理",
            desc: "打开设置界面查看 NTFS 服务、快捷键与收藏夹",
            aliases: &["settings", "config", "sz", "设置"],
        },
    ];

    let mut out = Vec::new();
    for c in COMMANDS {
        let matched = c
            .aliases
            .iter()
            .any(|a| *a == q || a.starts_with(&q) || c.name.to_lowercase().contains(&q));
        if matched {
            let exact = c.aliases.iter().any(|a| *a == q);
            out.push(SearchResultItem {
                id: c.id.to_string(),
                kind: "cmd".into(),
                name: c.name.to_string(),
                subtitle: format!("系统命令 · {}", c.desc),
                path: c.id.to_string(),
                is_dir: false,
                score: if exact { 4500 } else { 1550 },
                icon: None,
                is_favorite: false,
                in_scope: false,
                learned: false,
            });
        }
    }
    out
}

pub fn execute_system_command(cmd_id: &str) -> Result<bool, String> {
    // 返回 Ok(true) 表示请求打开设置窗口
    match cmd_id {
        "cmd:terminal" => {
            if Command::new("wt.exe").spawn().is_err() {
                let _ = Command::new("powershell.exe").spawn();
            }
        }
        "cmd:taskmgr" => {
            shell_open("taskmgr.exe", "open")?;
        }
        "cmd:regedit" => {
            shell_open("regedit.exe", "runas")?;
        }
        "cmd:calc" => {
            let _ = Command::new("calc.exe").spawn();
        }
        "cmd:lock" => unsafe {
            let _ = LockWorkStation();
        },
        "cmd:recycle" => unsafe {
            let _ = SHEmptyRecycleBinW(None, PCWSTR::null(), SHERB_NOCONFIRMATION);
        },
        "cmd:ip" => {
            let ip = get_local_ipv4().unwrap_or_else(|| "127.0.0.1".into());
            copy_text_to_clipboard(&ip)?;
        }
        "cmd:settings" => return Ok(true),
        _ => return Err(format!("Unknown command: {cmd_id}")),
    }
    Ok(false)
}

fn get_local_ipv4() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    Some(sock.local_addr().ok()?.ip().to_string())
}

pub fn shell_open(target: &str, verb: &str) -> Result<(), String> {
    let target_w: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let verb_w: Vec<u16> = verb.encode_utf16().chain(std::iter::once(0)).collect();
    let h = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(target_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (h.0 as isize) <= 32 {
        return Err(format!("ShellExecute({verb}) failed for {target}"));
    }
    Ok(())
}

/// 在资源管理器中打开文件/文件夹所在目录并精准选中该条目：
/// 1. 优先调用原生 Win32 Shell API `SHOpenFolderAndSelectItems`（完美支持中文/空格/逗号路径，且能复用已打开的同目录窗口）；
/// 2. 回退使用 `CommandExt::raw_arg` 传入未转义的 `/select,"..."`，彻底避免 Rust `Command::arg` 转义 `\"` 导致 explorer 退回桌面/此电脑。
pub fn reveal_in_explorer(path: &str) -> Result<(), String> {
    let normalized = path.replace('/', "\\");
    let wide: Vec<u16> = normalized.encode_utf16().chain(std::iter::once(0)).collect();

    let shell_ok = unsafe {
        let co_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let item_pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
        let res = if !item_pidl.is_null() {
            let parent_pidl = ILClone(item_pidl);
            let r = if !parent_pidl.is_null() && ILRemoveLastID(Some(parent_pidl)).as_bool() {
                let child_pidl = ILFindLastID(item_pidl) as *const _;
                let children = [child_pidl];
                SHOpenFolderAndSelectItems(parent_pidl, Some(&children), 0).is_ok()
            } else {
                SHOpenFolderAndSelectItems(item_pidl, None, 0).is_ok()
            };
            if !parent_pidl.is_null() {
                ILFree(Some(parent_pidl));
            }
            ILFree(Some(item_pidl));
            r
        } else {
            false
        };
        if co_hr.is_ok() {
            CoUninitialize();
        }
        res
    };

    if shell_ok {
        return Ok(());
    }

    let safe = normalized.replace('"', "");
    Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{safe}\""))
        .spawn()
        .map_err(|e| format!("Failed to reveal in explorer: {e}"))?;
    Ok(())
}

pub fn open_terminal_in_dir(path: &str, is_dir: bool) -> Result<(), String> {
    let dir = if is_dir {
        Path::new(path).to_path_buf()
    } else {
        Path::new(path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| Path::new(".").to_path_buf())
    };
    let dir_str = dir.to_string_lossy().into_owned();
    if Command::new("wt.exe").args(["-d", &dir_str]).spawn().is_ok() {
        return Ok(());
    }
    let escaped = ps_escape(&dir_str);
    Command::new("powershell.exe")
        .args([
            "-NoExit",
            "-Command",
            &format!("Set-Location -LiteralPath '{escaped}'"),
        ])
        .spawn()
        .map_err(|e| format!("Failed to launch terminal: {e}"))?;
    Ok(())
}

/// 用 VS Code 打开文件或文件夹：
/// 1. 优先直接启动已安装的 `Code.exe`（零控制台闪烁，不依赖 PATH）；
/// 2. 其次在 `PATH` 中真实检索 `code.exe` / `code.cmd`，彻底避免 `cmd /C code` 假成功导致兜底分支失效。
pub fn open_in_vscode(path: &str) -> Result<(), String> {
    let mut direct_candidates = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        direct_candidates.push(
            Path::new(&local_app)
                .join("Programs")
                .join("Microsoft VS Code")
                .join("Code.exe"),
        );
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        direct_candidates.push(Path::new(&pf).join("Microsoft VS Code").join("Code.exe"));
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        direct_candidates.push(Path::new(&pf86).join("Microsoft VS Code").join("Code.exe"));
    }
    for exe in direct_candidates {
        if exe.is_file() {
            Command::new(&exe)
                .arg(path)
                .spawn()
                .map_err(|e| format!("启动 VS Code 失败: {e}"))?;
            return Ok(());
        }
    }

    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            let exe = dir.join("code.exe");
            if exe.is_file() {
                Command::new(&exe)
                    .arg(path)
                    .spawn()
                    .map_err(|e| format!("启动 VS Code 失败: {e}"))?;
                return Ok(());
            }
            let cmd = dir.join("code.cmd");
            if cmd.is_file() {
                Command::new("cmd.exe")
                    .args(["/C", &cmd.to_string_lossy(), path])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(|e| format!("启动 VS Code 失败: {e}"))?;
                return Ok(());
            }
        }
    }

    Err("未检测到 VS Code（请确认已安装 VS Code 或将 code 加入 PATH）".into())
}

/// 匹配用户自定义快捷命令（例如 `ssh prod` / `deploy`）。
pub fn match_custom_commands(query: &str, cmds: &[CustomCommand]) -> Vec<SearchResultItem> {
    let trimmed = query.trim();
    if trimmed.is_empty() || cmds.is_empty() {
        return Vec::new();
    }
    let (kw, arg) = match trimmed.split_once(' ') {
        Some((k, rest)) => (k.to_lowercase(), rest.trim()),
        None => (trimmed.to_lowercase(), ""),
    };
    let mut out = Vec::new();
    for c in cmds {
        let ckw = c.keyword.trim().to_lowercase();
        if ckw.is_empty() {
            continue;
        }
        if ckw == kw || (arg.is_empty() && ckw.starts_with(&kw) && kw.len() >= 2) {
            let resolved_args = c.args.replace("{query}", arg);
            let payload = serde_json::json!({
                "program": c.program,
                "args": resolved_args,
            })
            .to_string();
            out.push(SearchResultItem {
                id: format!("custom:{ckw}:{arg}"),
                kind: "custom".into(),
                name: if arg.is_empty() {
                    c.name.clone()
                } else {
                    format!("{}：{}", c.name, arg)
                },
                subtitle: format!("自定义命令 · {} {}", c.program, resolved_args),
                path: payload,
                is_dir: false,
                score: if ckw == kw { 4800 } else { 1500 },
                icon: None,
                is_favorite: false,
                in_scope: false,
                learned: false,
            });
        }
    }
    out
}

pub fn execute_custom_command(payload_json: &str) -> Result<(), String> {
    #[derive(Deserialize)]
    struct CustomPayload {
        program: String,
        args: String,
    }
    let p: CustomPayload = serde_json::from_str(payload_json).map_err(|e| e.to_string())?;
    let prog = p.program.trim();
    if prog.is_empty() {
        return Err("自定义命令程序路径为空".into());
    }
    let args = p.args.trim();

    // 优先使用原生 ShellExecuteW（原生处理带空格路径、参数与 URL，彻底避开 Rust Command::arg 转义 \" 坑）
    let target_w: Vec<u16> = prog.encode_utf16().chain(std::iter::once(0)).collect();
    let params_w: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();
    let h = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target_w.as_ptr()),
            if args.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(params_w.as_ptr())
            },
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (h.0 as isize) > 32 {
        return Ok(());
    }

    // 兜底：若用户填的是 cmd 内建命令，用 raw_arg 原样传递，不转义双引号
    let safe_prog = prog.replace('"', "");
    let raw = if args.is_empty() {
        format!("/C start \"\" \"{safe_prog}\"")
    } else {
        format!("/C start \"\" \"{safe_prog}\" {args}")
    };
    Command::new("cmd.exe")
        .raw_arg(raw)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("执行自定义命令失败: {e}"))?;
    Ok(())
}

/// 快速预览（Quick Look）：支持图片、Markdown/代码/文本（前 16 KB）、以及文件夹内容一览。
pub fn get_file_preview(path: &str) -> FilePreview {
    let p = Path::new(path);
    let title = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string());

    let Ok(meta) = std::fs::metadata(p) else {
        return FilePreview {
            kind: "unsupported".into(),
            title,
            subtitle: "文件不存在或无权限读取".into(),
            data_url: None,
            text: None,
            truncated: false,
            dir_entries: Vec::new(),
        };
    };

    if meta.is_dir() {
        let mut entries = Vec::new();
        if let Ok(rd) = std::fs::read_dir(p) {
            for ent in rd.flatten().take(40) {
                entries.push(DirPreviewEntry {
                    name: ent.file_name().to_string_lossy().into_owned(),
                    is_dir: ent.file_type().map(|t| t.is_dir()).unwrap_or(false),
                });
            }
        }
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
        let count_label = format!("文件夹 · 显示前 {} 项", entries.len());
        return FilePreview {
            kind: "dir".into(),
            title,
            subtitle: count_label,
            data_url: None,
            text: None,
            truncated: false,
            dir_entries: entries,
        };
    }

    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let size_label = format_bytes(meta.len());

    // 1. 图片预览（<= 6 MB）
    let img_mime = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "svg" => Some("image/svg+xml"),
        "ico" => Some("image/x-icon"),
        _ => None,
    };
    if let Some(mime) = img_mime {
        if meta.len() <= 6 * 1024 * 1024 {
            if let Ok(bytes) = std::fs::read(p) {
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                return FilePreview {
                    kind: "image".into(),
                    title,
                    subtitle: format!("图片 · {} · {}", ext.to_uppercase(), size_label),
                    data_url: Some(format!("data:{mime};base64,{b64}")),
                    text: None,
                    truncated: false,
                    dir_entries: Vec::new(),
                };
            }
        }
    }

    // 2. 文本 / 代码 / Markdown 预览（最多读取前 16 KB）
    let is_text_ext = matches!(
        ext.as_str(),
        "md" | "txt"
            | "rs"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "html"
            | "css"
            | "scss"
            | "py"
            | "go"
            | "java"
            | "kt"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "cs"
            | "ps1"
            | "sh"
            | "bat"
            | "cmd"
            | "ini"
            | "conf"
            | "cfg"
            | "log"
            | "csv"
            | "sql"
            | "nsh"
            | "gitignore"
            | "env"
    );
    if is_text_ext {
        if let Ok(mut file) = std::fs::File::open(p) {
            const MAX_BYTES: usize = 16 * 1024;
            let mut buf = vec![0u8; MAX_BYTES.min(meta.len() as usize)];
            if let Ok(n) = file.read(&mut buf) {
                buf.truncate(n);
                let text = String::from_utf8_lossy(&buf).into_owned();
                return FilePreview {
                    kind: "text".into(),
                    title,
                    subtitle: format!("{} · {}", ext.to_uppercase(), size_label),
                    data_url: None,
                    text: Some(text),
                    truncated: meta.len() > MAX_BYTES as u64,
                    dir_entries: Vec::new(),
                };
            }
        }
    }

    FilePreview {
        kind: "unsupported".into(),
        title,
        subtitle: format!(
            "{} · {}（暂不支持此二进制格式预览）",
            if ext.is_empty() { "文件".into() } else { ext.to_uppercase() },
            size_label
        ),
        data_url: None,
        text: None,
        truncated: false,
        dir_entries: Vec::new(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInstallRequest {
    pub asset_name: String,
    pub asset_url: String,
    pub checksums_url: String,
    #[serde(default)]
    pub mirror_prefix: String,
    pub is_portable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInstallResult {
    pub verified_sha256: String,
    pub mode: String, // "nsis" | "portable"
}

pub fn apply_mirror_url(raw_url: &str, mirror_prefix: &str) -> Result<String, String> {
    let url = raw_url.trim();
    if !(url.starts_with("https://github.com/")
        || url.starts_with("https://objects.githubusercontent.com/"))
    {
        return Err("仅允许从 GitHub 官方地址下载更新包".into());
    }
    let mirror = mirror_prefix.trim();
    if mirror.is_empty() {
        return Ok(url.to_string());
    }
    if !mirror.starts_with("https://") {
        return Err("下载镜像前缀必须以 https:// 开头".into());
    }
    let prefix = if mirror.ends_with('/') {
        mirror.to_string()
    } else {
        format!("{mirror}/")
    };
    Ok(format!("{prefix}{url}"))
}

pub fn parse_sha256sums(content: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            let clean_name = name.trim_start_matches('*').to_string();
            map.insert(clean_name, hash.to_ascii_lowercase());
        }
    }
    map
}

fn ps_escape(s: &str) -> String {
    s.replace('\'', "''")
}

pub fn build_portable_swap_script(
    asset_path: &Path,
    extract_dir: &Path,
    install_dir: &Path,
    target_exe: &Path,
    stage_dir: &Path,
) -> String {
    format!(
        "\u{FEFF}$ErrorActionPreference = 'Stop'\n\
         $ProgressPreference = 'SilentlyContinue'\n\
         $zip = '{zip}'\n\
         $ext = '{ext}'\n\
         $dst = '{dst}'\n\
         $exe = [System.IO.Path]::GetFullPath('{exe}')\n\
         $exeName = [System.IO.Path]::GetFileName($exe).Replace(\"'\", \"''\")\n\
         $stage = '{stage}'\n\
         $logPath = Join-Path $stage 'update_error.log'\n\
         function Get-MatchingProcs {{\n\
           try {{\n\
             return @(Get-CimInstance Win32_Process -Filter \"Name='$exeName'\" -ErrorAction SilentlyContinue | Where-Object {{ $_.ExecutablePath -and ([System.IO.Path]::GetFullPath($_.ExecutablePath).Equals($exe, [System.StringComparison]::OrdinalIgnoreCase)) }})\n\
           }} catch {{\n\
             return @()\n\
           }}\n\
         }}\n\
         try {{\n\
           Expand-Archive -LiteralPath $zip -DestinationPath $ext -Force\n\
           $newExe = Join-Path $ext 'rustsearch.exe'\n\
           if (-not (Test-Path -LiteralPath $newExe)) {{ throw '更新包中未找到 rustsearch.exe' }}\n\
           for ($w = 0; $w -lt 20; $w++) {{\n\
             if ((Get-MatchingProcs).Count -eq 0) {{ break }}\n\
             Start-Sleep -Milliseconds 300\n\
           }}\n\
           $stuck = Get-MatchingProcs\n\
           if ($stuck.Count -gt 0) {{\n\
             foreach ($p in $stuck) {{\n\
               Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue\n\
             }}\n\
             for ($w = 0; $w -lt 15; $w++) {{\n\
               if ((Get-MatchingProcs).Count -eq 0) {{ break }}\n\
               Start-Sleep -Milliseconds 250\n\
             }}\n\
           }}\n\
           $copied = $false\n\
           $lastErr = ''\n\
           for ($i = 0; $i -lt 40; $i++) {{\n\
             try {{\n\
               Copy-Item -LiteralPath $newExe -Destination $exe -Force\n\
               if ((Get-Item -LiteralPath $exe).Length -eq (Get-Item -LiteralPath $newExe).Length) {{\n\
                 $copied = $true\n\
                 break\n\
               }}\n\
             }} catch {{\n\
               $lastErr = $_.Exception.Message\n\
               Start-Sleep -Milliseconds 300\n\
             }}\n\
           }}\n\
           if (-not $copied) {{ throw \"无法替换 rustsearch.exe（可能仍被占用）: $lastErr\" }}\n\
           foreach ($f in @('install-service.ps1', 'uninstall-service.ps1', 'uninstall-all.ps1', 'README.md', 'LICENSE')) {{\n\
             $srcF = Join-Path $ext $f\n\
             if (Test-Path -LiteralPath $srcF) {{ Copy-Item -LiteralPath $srcF -Destination (Join-Path $dst $f) -Force -ErrorAction SilentlyContinue }}\n\
           }}\n\
           $newSvc = Join-Path $ext 'rustsearch-service.exe'\n\
           if (Test-Path -LiteralPath $newSvc) {{\n\
             try {{ Copy-Item -LiteralPath $newSvc -Destination (Join-Path $dst 'rustsearch-service.exe') -Force -ErrorAction Stop }} catch {{}}\n\
           }}\n\
           Start-Process -FilePath $exe -WorkingDirectory $dst\n\
           Start-Sleep -Seconds 2\n\
           Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue\n\
         }} catch {{\n\
           $msg = \"RustSearch 自动更新失败: $($_.Exception.Message)\"\n\
           try {{ Set-Content -LiteralPath $logPath -Value $msg -Encoding UTF8 }} catch {{}}\n\
           try {{\n\
             Add-Type -AssemblyName PresentationFramework -ErrorAction SilentlyContinue\n\
             [System.Windows.MessageBox]::Show(\"$msg`n`n更新包已保留在: $stage\", 'RustSearch 更新失败', 'OK', 'Warning') | Out-Null\n\
           }} catch {{}}\n\
           exit 1\n\
         }}\n",
        zip = ps_escape(&asset_path.display().to_string()),
        ext = ps_escape(&extract_dir.display().to_string()),
        dst = ps_escape(&install_dir.display().to_string()),
        exe = ps_escape(&target_exe.display().to_string()),
        stage = ps_escape(&stage_dir.display().to_string()),
    )
}

/// 应用内一键下载更新 + 严格 SHA256SUMS.txt 哈希校验 + 无缝启动 NSIS 安装程序或便携版自动替换脚本（沿用 Windows 系统代理与可选镜像）。
pub fn download_verify_and_stage_update(
    req: &AppUpdateInstallRequest,
) -> Result<AppUpdateInstallResult, String> {
    let asset_name = req.asset_name.trim();
    if asset_name.is_empty()
        || asset_name.contains('/')
        || asset_name.contains('\\')
        || asset_name.contains("..")
        || !asset_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err("无效的更新文件名".into());
    }

    let sums_url = apply_mirror_url(&req.checksums_url, &req.mirror_prefix)?;
    let asset_url = apply_mirror_url(&req.asset_url, &req.mirror_prefix)?;

    let stage_dir = std::env::temp_dir().join("RustSearch-Update");
    let _ = std::fs::remove_dir_all(&stage_dir);
    std::fs::create_dir_all(&stage_dir).map_err(|e| format!("创建临时更新目录失败: {e}"))?;
    let asset_path = stage_dir.join(asset_name);
    let sums_path = stage_dir.join("SHA256SUMS.txt");

    let ps_script = format!(
        "$ErrorActionPreference = 'Stop'; \
         $ProgressPreference = 'SilentlyContinue'; \
         [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 -bor 3072; \
         $headers = @{{ 'User-Agent' = 'RustSearch-Updater/{ver}' }}; \
         Invoke-WebRequest -UseBasicParsing -Headers $headers -Uri '{sums_url}' -OutFile '{sums_dst}'; \
         Invoke-WebRequest -UseBasicParsing -Headers $headers -Uri '{asset_url}' -OutFile '{asset_dst}'; \
         (Get-FileHash -LiteralPath '{asset_dst}' -Algorithm SHA256).Hash.ToLower()",
        ver = env!("CARGO_PKG_VERSION"),
        sums_url = ps_escape(&sums_url),
        sums_dst = ps_escape(&sums_path.display().to_string()),
        asset_url = ps_escape(&asset_url),
        asset_dst = ps_escape(&asset_path.display().to_string()),
    );

    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("拉起下载器失败: {e}"))?;

    if !output.status.success() {
        let _ = std::fs::remove_file(&asset_path);
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "下载更新包失败，请检查网络或加速镜像配置".into()
        } else {
            format!("下载更新包失败: {err}")
        });
    }

    let actual_hash = String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_lowercase();
    if actual_hash.len() != 64 || !actual_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        let _ = std::fs::remove_file(&asset_path);
        return Err("计算安装包 SHA-256 哈希失败，已中止更新".into());
    }

    let sums_text = std::fs::read_to_string(&sums_path)
        .map_err(|e| format!("读取 SHA256SUMS.txt 失败: {e}"))?;
    let sums = parse_sha256sums(&sums_text);
    let Some(expected_hash) = sums.get(asset_name) else {
        let _ = std::fs::remove_file(&asset_path);
        return Err(format!(
            "SHA256SUMS.txt 中未找到 {asset_name} 的校验值，已拒绝执行"
        ));
    };

    if actual_hash != *expected_hash {
        let _ = std::fs::remove_file(&asset_path);
        return Err(format!(
            "安装包 SHA-256 校验失败（期望 {}…，实际 {}…），已拒绝执行",
            &expected_hash[..12],
            &actual_hash[..12]
        ));
    }

    if !req.is_portable {
        if !asset_name.to_ascii_lowercase().ends_with(".exe") {
            return Err("安装模式更新包必须为 .exe 安装程序".into());
        }
        Command::new(&asset_path)
            .arg("/UPDATE")
            .spawn()
            .map_err(|e| format!("启动安装程序失败: {e}"))?;
        Ok(AppUpdateInstallResult {
            verified_sha256: actual_hash,
            mode: "nsis".to_string(),
        })
    } else {
        if !asset_name.to_ascii_lowercase().ends_with(".zip") {
            return Err("便携模式更新包必须为 .zip 压缩包".into());
        }
        let current_exe =
            std::env::current_exe().map_err(|e| format!("获取当前程序路径失败: {e}"))?;
        let install_dir = current_exe
            .parent()
            .ok_or_else(|| "无法定位便携版目录".to_string())?;
        let extract_dir = stage_dir.join("extract");
        let script_path = stage_dir.join("apply_portable_update.ps1");

        let swap_script = build_portable_swap_script(
            &asset_path,
            &extract_dir,
            install_dir,
            &current_exe,
            &stage_dir,
        );
        std::fs::write(&script_path, swap_script)
            .map_err(|e| format!("写入便携版替换脚本失败: {e}"))?;

        Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-WindowStyle",
                "Hidden",
                "-File",
            ])
            .arg(&script_path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("启动便携版更新脚本失败: {e}"))?;

        Ok(AppUpdateInstallResult {
            verified_sha256: actual_hash,
            mode: "portable".to_string(),
        })
    }
}

pub fn open_file_properties(path: &str) -> Result<(), String> {
    let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        lpVerb: w!("properties"),
        lpFile: PCWSTR(path_w.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut sei).map_err(|e| format!("ShellExecuteExW properties failed: {e}"))?;
    }
    Ok(())
}

pub fn move_to_recycle_bin(path: &str) -> Result<(), String> {
    // SHFileOperationW requires double-NUL terminated string
    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);
    wide.push(0);

    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION).0 as u16,
        ..Default::default()
    };

    let ret = unsafe { SHFileOperationW(&mut op) };
    if ret != 0 {
        return Err(format!("移入回收站失败 (code={ret})"));
    }
    Ok(())
}

pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        OpenClipboard(HWND::default()).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let _ = EmptyClipboard();

        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len).map_err(|e| {
            let _ = CloseClipboard();
            format!("GlobalAlloc failed: {e}")
        })?;

        let ptr = GlobalLock(hmem) as *mut u16;
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            let _ = GlobalUnlock(hmem);
            let _ = SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0));
        }
        let _ = CloseClipboard();
    }
    Ok(())
}

/// 将真实文件对象（CF_HDROP）写入系统剪贴板，用户可直接在微信/桌面/资源管理器按 Ctrl+V 粘贴该文件！
pub fn copy_file_to_clipboard(path: &str) -> Result<(), String> {
    set_clipboard_file_drop(path, false)
}

/// 将真实文件对象以「剪切（DROPEFFECT_MOVE）」方式写入剪贴板，粘贴后自动移动文件！
pub fn cut_file_to_clipboard(path: &str) -> Result<(), String> {
    set_clipboard_file_drop(path, true)
}

fn set_clipboard_file_drop(path: &str, is_cut: bool) -> Result<(), String> {
    #[repr(C)]
    struct DropFiles {
        p_files: u32,
        pt_x: i32,
        pt_y: i32,
        f_nc: i32,
        f_wide: i32,
    }

    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);
    wide.push(0); // double NUL

    let header_size = std::mem::size_of::<DropFiles>();
    let total_bytes = header_size + wide.len() * std::mem::size_of::<u16>();

    unsafe {
        OpenClipboard(HWND::default()).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let _ = EmptyClipboard();

        let hmem = GlobalAlloc(GMEM_MOVEABLE, total_bytes).map_err(|e| {
            let _ = CloseClipboard();
            format!("GlobalAlloc failed: {e}")
        })?;

        let ptr = GlobalLock(hmem) as *mut u8;
        if !ptr.is_null() {
            let hdr = DropFiles {
                p_files: header_size as u32,
                pt_x: 0,
                pt_y: 0,
                f_nc: 0,
                f_wide: 1,
            };
            std::ptr::copy_nonoverlapping(
                &hdr as *const DropFiles as *const u8,
                ptr,
                header_size,
            );
            std::ptr::copy_nonoverlapping(
                wide.as_ptr() as *const u8,
                ptr.add(header_size),
                wide.len() * 2,
            );
            let _ = GlobalUnlock(hmem);
            let _ = SetClipboardData(CF_HDROP, HANDLE(hmem.0));
        }

        // 写入 Preferred DropEffect（DROPEFFECT_MOVE = 2 剪切；DROPEFFECT_COPY|LINK = 5 复制）
        let cf_drop_effect = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        if cf_drop_effect != 0 {
            if let Ok(heff) = GlobalAlloc(GMEM_MOVEABLE, 4) {
                let eptr = GlobalLock(heff) as *mut u32;
                if !eptr.is_null() {
                    *eptr = if is_cut { 2 } else { 5 };
                    let _ = GlobalUnlock(heff);
                    let _ = SetClipboardData(cf_drop_effect, HANDLE(heff.0));
                }
            }
        }

        let _ = CloseClipboard();
    }
    Ok(())
}

pub fn is_terminal_window(hwnd: HWND) -> bool {
    let class = get_class_name(hwnd);
    class == "CASCADIA_HOSTING_WINDOW_CLASS" || class == "ConsoleWindowClass"
}

/// 读取剪贴板中的有效本地路径（优先支持资源管理器 Ctrl+C 复制的 CF_HDROP，其次支持纯文本路径、带引号路径与 file:/// 路径）。
/// 返回 `(真实目录或文件路径, is_dir)`；若剪贴板不是合法存在的本地路径则返回 `None`。
pub fn get_clipboard_valid_path() -> Option<(std::path::PathBuf, bool)> {
    // 1. 优先读取资源管理器 Ctrl+C 产生的 CF_HDROP（支持直接复制文件或文件夹）
    if let Some(p) = read_clipboard_first_drop_file() {
        if let Ok(meta) = std::fs::metadata(&p) {
            return Some((p, meta.is_dir()));
        }
    }

    // 2. 回退读取纯文本路径（Ctrl+Shift+C / 手动复制的路径文本）
    let raw = read_clipboard_text()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 320 || trimmed.contains('\n') || trimmed.contains('\r') {
        return None;
    }

    let mut cleaned = trimmed
        .trim_matches('"')
        .trim_matches('\'')
        .trim()
        .to_string();

    if let Some(rest) = cleaned.strip_prefix("file:///") {
        cleaned = rest.replace('/', "\\");
    } else if cleaned.contains('/') && cleaned.as_bytes().get(1) == Some(&b':') {
        cleaned = cleaned.replace('/', "\\");
    }

    // 必须是绝对本地路径（如 E:\...）或 UNC 路径（\\server\share）
    let looks_like_path = (cleaned.len() >= 3
        && cleaned.as_bytes()[0].is_ascii_alphabetic()
        && cleaned.as_bytes()[1] == b':'
        && cleaned.as_bytes()[2] == b'\\')
        || cleaned.starts_with("\\\\");
    if !looks_like_path {
        return None;
    }

    let p = std::path::PathBuf::from(&cleaned);
    let meta = std::fs::metadata(&p).ok()?;
    Some((p, meta.is_dir()))
}

fn read_clipboard_first_drop_file() -> Option<std::path::PathBuf> {
    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_HDROP).ok()?;
            if handle.0.is_null() {
                return None;
            }
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            if count == 0 {
                return None;
            }
            let len = DragQueryFileW(hdrop, 0, None);
            if len == 0 || len > 1024 {
                return None;
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let copied = DragQueryFileW(hdrop, 0, Some(&mut buf));
            if copied == 0 {
                return None;
            }
            let s = String::from_utf16_lossy(&buf[..copied as usize]);
            Some(std::path::PathBuf::from(s))
        })();
        let _ = CloseClipboard();
        result
    }
}

fn read_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            if handle.0.is_null() {
                return None;
            }
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 512 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

fn is_cmd_terminal_title(title: &str) -> bool {
    let lower = title.to_lowercase();
    (lower.contains("command prompt")
        || lower.contains("命令提示符")
        || lower.contains("cmd.exe"))
        && !lower.contains("powershell")
        && !lower.contains("pwsh")
}

pub fn build_terminal_cd_command(target_dir: &Path, is_cmd: bool) -> String {
    if is_cmd {
        format!("cd /d \"{}\"", target_dir.display())
    } else {
        format!("cd \"{}\"", target_dir.display())
    }
}

/// Listary 经典终端 Ctrl+G：后台等待 Ctrl 键松开（必要时补发 Ctrl 抬起），
/// 防止 SendInput 撞上按住的 Ctrl 触发 Ctrl+C/Ctrl+Enter 全屏；同时自动识别 CMD 补 `/d` 跨盘跳转。
pub fn send_cd_to_terminal(target_dir: &Path) {
    let target = target_dir.to_path_buf();
    let is_cmd = unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            false
        } else {
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(fg, &mut buf);
            let title = if len > 0 {
                String::from_utf16_lossy(&buf[..len as usize])
            } else {
                String::new()
            };
            is_cmd_terminal_title(&title)
        }
    };

    std::thread::spawn(move || {
        // 最多等 220ms 让用户自然松开 Ctrl，避免抢发产生 Ctrl+C / Ctrl+Enter
        for _ in 0..15 {
            let ctrl_down = unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0;
            if !ctrl_down {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }

        // 若用户仍未松开 Ctrl，主动发送左右 Ctrl KEYUP 确保后续按键不受修饰键干扰
        if unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0 {
            let release_ctrl = [
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VK_LCONTROL,
                            dwFlags: KEYEVENTF_KEYUP,
                            ..Default::default()
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VK_RCONTROL,
                            dwFlags: KEYEVENTF_KEYUP,
                            ..Default::default()
                        },
                    },
                },
            ];
            unsafe {
                let _ = SendInput(&release_ctrl, std::mem::size_of::<INPUT>() as i32);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        let cmd = build_terminal_cd_command(&target, is_cmd);
        let mut inputs: Vec<INPUT> = Vec::with_capacity(cmd.len() * 2 + 2);

        for u in cmd.encode_utf16() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }

        // Enter
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_RETURN,
                    wScan: 0,
                    dwFlags: Default::default(),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_RETURN,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });

        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    });
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push('%');
                out.push_str(&format!("{other:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_sha256sums_and_mirror() {
        let txt = "a04d69c9557c111589afb5bd7d68d775068e9efbbc60a0a2d6bd2d88c93a97b1  RustSearch_0.2.1_x64-setup.exe\n\
                   ee1f22bac03c835dddec2726e20a1c2ee43e4df1c96f6258e89e44aee543f6aa *RustSearch_0.2.1_x64_portable.zip\n";
        let m = parse_sha256sums(txt);
        assert_eq!(
            m.get("RustSearch_0.2.1_x64_portable.zip").map(String::as_str),
            Some("ee1f22bac03c835dddec2726e20a1c2ee43e4df1c96f6258e89e44aee543f6aa")
        );
        assert_eq!(
            apply_mirror_url(
                "https://github.com/Moebyte/RustSearch/releases/download/v0.2.1/a.zip",
                "https://gh-proxy.com"
            )
            .unwrap(),
            "https://gh-proxy.com/https://github.com/Moebyte/RustSearch/releases/download/v0.2.1/a.zip"
        );
        assert!(apply_mirror_url("https://evil.example/a.zip", "").is_err());
        assert!(apply_mirror_url(
            "https://github.com/Moebyte/RustSearch/releases/download/v0.2.1/a.zip",
            "http://insecure"
        )
        .is_err());
    }

    #[test]
    fn test_portable_swap_script_generation() {
        let script = build_portable_swap_script(
            Path::new("D:\\Temp\\pkg.zip"),
            Path::new("D:\\Temp\\extract"),
            Path::new("D:\\App's\\RustSearch"),
            Path::new("D:\\App's\\RustSearch\\rustsearch.exe"),
            Path::new("D:\\Temp"),
        );
        assert!(script.contains("D:\\App''s\\RustSearch"));
        assert!(script.contains("Stop-Process -Id $p.ProcessId -Force"));
        assert!(script.contains("if (-not $copied)"));
        assert!(script.contains("rustsearch.exe"));
    }

    #[test]
    fn test_terminal_cd_command_and_cmd_detection() {
        assert!(is_cmd_terminal_title("Command Prompt"));
        assert!(is_cmd_terminal_title("管理员: 命令提示符"));
        assert!(is_cmd_terminal_title("C:\\Windows\\system32\\cmd.exe"));
        assert!(!is_cmd_terminal_title("Windows PowerShell"));
        assert!(!is_cmd_terminal_title("pwsh"));

        let p = Path::new("E:\\Projects\\My App");
        assert_eq!(build_terminal_cd_command(p, true), "cd /d \"E:\\Projects\\My App\"");
        assert_eq!(build_terminal_cd_command(p, false), "cd \"E:\\Projects\\My App\"");
    }
}

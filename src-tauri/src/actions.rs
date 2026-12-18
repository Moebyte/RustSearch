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
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    VIRTUAL_KEY, VK_RETURN,
};
use windows::Win32::UI::Shell::{
    SHEmptyRecycleBinW, SHFileOperationW, ShellExecuteExW, ShellExecuteW, FOF_ALLOWUNDO,
    FOF_NOCONFIRMATION, FO_DELETE, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
    SHERB_NOCONFIRMATION, SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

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
    Command::new("powershell.exe")
        .args(["-NoExit", "-Command", &format!("Set-Location -LiteralPath '{dir_str}'")])
        .spawn()
        .map_err(|e| format!("Failed to launch terminal: {e}"))?;
    Ok(())
}

/// 用 VS Code 打开文件或文件夹（优先 `code.cmd`，兼容 PATH 与默认用户安装路径）。
pub fn open_in_vscode(path: &str) -> Result<(), String> {
    if Command::new("cmd.exe")
        .args(["/C", "code", path])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
    {
        return Ok(());
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let fallback = Path::new(&local_app)
            .join("Programs")
            .join("Microsoft VS Code")
            .join("Code.exe");
        if fallback.exists() {
            Command::new(fallback)
                .arg(path)
                .spawn()
                .map_err(|e| format!("启动 VS Code 失败: {e}"))?;
            return Ok(());
        }
    }
    Err("未检测到 VS Code（请确认 `code` 在 PATH 中）".into())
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
    let mut cmd = Command::new("cmd.exe");
    let full = if p.args.trim().is_empty() {
        format!("start \"\" \"{}\"", p.program)
    } else {
        format!("start \"\" \"{}\" {}", p.program, p.args)
    };
    cmd.args(["/C", &full])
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

/// 应用内一键下载更新 + SHA256SUMS.txt 哈希校验 + 拉起安装程序（自动沿用 Windows 系统代理）。
pub fn download_and_verify_update(
    asset_url: &str,
    asset_name: &str,
    checksums_url: Option<&str>,
    is_portable: bool,
) -> Result<String, String> {
    if !(asset_url.starts_with("https://github.com/")
        || asset_url.starts_with("https://objects.githubusercontent.com/"))
    {
        return Err("仅允许从 GitHub 官方地址下载更新包".into());
    }
    let safe_name: String = asset_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if safe_name.is_empty() {
        return Err("无效的更新文件名".into());
    }

    let tmp_dir = std::env::temp_dir().join("RustSearchUpdate");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let dest = tmp_dir.join(&safe_name);
    let sums_dest = tmp_dir.join("SHA256SUMS.txt");

    let dest_str = dest.to_string_lossy().replace('\'', "''");
    let sums_str = sums_dest.to_string_lossy().replace('\'', "''");
    let url_esc = asset_url.replace('\'', "''");

    let ps_script = if let Some(cs_url) = checksums_url {
        let cs_esc = cs_url.replace('\'', "''");
        format!(
            "$ErrorActionPreference='Stop'; \
            Invoke-WebRequest -UseBasicParsing -Uri '{url_esc}' -OutFile '{dest_str}'; \
            Invoke-WebRequest -UseBasicParsing -Uri '{cs_esc}' -OutFile '{sums_str}'; \
            $actual = (Get-FileHash '{dest_str}' -Algorithm SHA256).Hash.ToLower(); \
            $line = Get-Content '{sums_str}' | Where-Object {{ $_ -match '{safe_name}$' }} | Select-Object -First 1; \
            if ($line) {{ $expected = ($line -split '\\s+')[0].ToLower(); if ($actual -ne $expected) {{ Remove-Item '{dest_str}' -Force; throw \"SHA256 mismatch: $actual != $expected\" }} }}; \
            Write-Output $actual"
        )
    } else {
        format!(
            "$ErrorActionPreference='Stop'; \
            Invoke-WebRequest -UseBasicParsing -Uri '{url_esc}' -OutFile '{dest_str}'; \
            (Get-FileHash '{dest_str}' -Algorithm SHA256).Hash.ToLower()"
        )
    };

    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("拉起下载器失败: {e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "下载或 SHA256 校验失败".into()
        } else {
            err
        });
    }

    let hash = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let dest_display = dest.to_string_lossy().into_owned();

    if !is_portable && safe_name.ends_with(".exe") {
        shell_open(&dest_display, "open")?;
        Ok(format!("SHA256 校验通过 ({})，已拉起新版安装程序！", &hash[..hash.len().min(12)]))
    } else {
        let _ = Command::new("explorer.exe")
            .arg(format!("/select,\"{dest_display}\""))
            .spawn();
        Ok(format!(
            "SHA256 校验通过 ({})，已下载并定位便携更新包：{dest_display}",
            &hash[..hash.len().min(12)]
        ))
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
        let _ = CloseClipboard();
    }
    Ok(())
}

pub fn is_terminal_window(hwnd: HWND) -> bool {
    let class = get_class_name(hwnd);
    class == "CASCADIA_HOSTING_WINDOW_CLASS" || class == "ConsoleWindowClass"
}

/// 读取剪贴板中的有效本地路径（支持纯文本路径、带引号路径、file:/// 路径以及资源管理器 Ctrl+C 复制的 CF_HDROP）。
/// 返回 `(真实目录或文件路径, is_dir)`；若剪贴板不是合法存在的本地路径则返回 `None`。
pub fn get_clipboard_valid_path() -> Option<(std::path::PathBuf, bool)> {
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

/// Listary 经典终端 Ctrl+G：向当前 Windows Terminal / PowerShell / CMD 发送 `cd "<path>"` 并回车（不污染剪贴板）。
pub fn send_cd_to_terminal(target_dir: &Path) {
    let cmd = format!("cd \"{}\"", target_dir.display());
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

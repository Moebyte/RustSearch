use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;
use pinyin::ToPinyin;
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultItem {
    pub id: String,
    pub kind: String, // "calc" | "web" | "cmd" | "app" | "dir" | "file"
    pub name: String,
    pub subtitle: String,
    pub path: String,
    pub is_dir: bool,
    pub score: i32,
    pub icon: Option<String>,
    pub is_favorite: bool,
}

#[derive(Debug, Clone)]
struct AppEntry {
    name: String,
    name_lower: String,
    pinyin: String,
    path: String,
    parent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct HistoryRecord {
    count: u32,
    last_used: u64,
}

pub struct LocalCatalog {
    apps: RwLock<Vec<AppEntry>>,
    history: RwLock<HashMap<String, HistoryRecord>>,
}

impl LocalCatalog {
    pub fn new() -> Self {
        let catalog = Self {
            apps: RwLock::new(Vec::new()),
            history: RwLock::new(load_history()),
        };
        catalog.refresh_apps();
        catalog
    }

    pub fn refresh_apps(&self) {
        let mut dirs_to_scan: Vec<PathBuf> = Vec::new();
        if let Ok(pd) = std::env::var("ProgramData") {
            dirs_to_scan.push(
                PathBuf::from(pd)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs"),
            );
        }
        if let Ok(ap) = std::env::var("APPDATA") {
            dirs_to_scan.push(
                PathBuf::from(ap)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs"),
            );
        }

        let mut entries = Vec::new();
        let mut seen = HashMap::new();
        for root in dirs_to_scan {
            collect_shortcuts(&root, 0, &mut entries, &mut seen);
        }
        *self.apps.write() = entries;
    }

    pub fn record_open(&self, path: &str) {
        let key = path.to_lowercase();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        {
            let mut h = self.history.write();
            let rec = h.entry(key).or_default();
            rec.count = rec.count.saturating_add(1);
            rec.last_used = now;
        }
        let snapshot = self.history.read().clone();
        let _ = save_history(&snapshot);
    }

    pub fn frecency_bonus(&self, path: &str) -> i32 {
        let h = self.history.read();
        let Some(rec) = h.get(&path.to_lowercase()) else {
            return 0;
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let age_hours = now.saturating_sub(rec.last_used) / 3600;
        let recency = if age_hours < 24 {
            300
        } else if age_hours < 24 * 7 {
            160
        } else {
            60
        };
        recency + (rec.count.min(40) as i32) * 35
    }

    pub fn search_apps(&self, query: &str, limit: usize) -> Vec<SearchResultItem> {
        let q = query.trim().to_lowercase();
        let apps = self.apps.read();
        let mut hits = Vec::new();

        for app in apps.iter() {
            let base_score = if q.is_empty() {
                let bonus = self.frecency_bonus(&app.path);
                if bonus > 0 {
                    Some(1000 + bonus)
                } else {
                    None
                }
            } else {
                match_score(&q, &app.name_lower, &app.pinyin).map(|s| s + 260)
            };

            if let Some(sc) = base_score {
                let total = sc + self.frecency_bonus(&app.path);
                hits.push(SearchResultItem {
                    id: format!("app:{}", app.path),
                    kind: "app".to_string(),
                    name: app.name.clone(),
                    subtitle: app.parent.clone(),
                    path: app.path.clone(),
                    is_dir: false,
                    score: total,
                    icon: None,
                    is_favorite: false,
                });
            }
        }

        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.name.len().cmp(&b.name.len())));
        hits.truncate(limit);
        hits
    }

    pub fn recent_items(&self, limit: usize) -> Vec<SearchResultItem> {
        let h = self.history.read();
        let mut pairs: Vec<(&String, &HistoryRecord)> = h.iter().collect();
        pairs.sort_by(|a, b| b.1.last_used.cmp(&a.1.last_used));

        let mut items = Vec::new();
        for (path_lower, rec) in pairs.into_iter().take(limit * 2) {
            let p = Path::new(path_lower);
            if !p.exists() {
                continue;
            }
            let is_dir = p.is_dir();
            let name = p
                .file_stem()
                .filter(|_| path_lower.ends_with(".lnk"))
                .or_else(|| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path_lower.clone());
            let parent = p
                .parent()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            let kind = if path_lower.ends_with(".lnk") {
                "app"
            } else if is_dir {
                "dir"
            } else {
                "file"
            };
            items.push(SearchResultItem {
                id: format!("recent:{path_lower}"),
                kind: kind.to_string(),
                name,
                subtitle: parent,
                path: p.to_string_lossy().into_owned(),
                is_dir,
                score: (rec.count as i32) * 10,
                icon: None,
                is_favorite: false,
            });
            if items.len() >= limit {
                break;
            }
        }
        items
    }

    pub fn recent_dirs(&self, limit: usize) -> Vec<PathBuf> {
        let h = self.history.read();
        let mut pairs: Vec<(&String, &HistoryRecord)> = h.iter().collect();
        pairs.sort_by(|a, b| b.1.last_used.cmp(&a.1.last_used));

        let mut dirs_out = Vec::new();
        let mut seen = HashMap::new();
        for (path_str, _) in pairs {
            let p = Path::new(path_str);
            let dir = if p.is_dir() {
                p.to_path_buf()
            } else if let Some(parent) = p.parent() {
                if parent.is_dir() {
                    parent.to_path_buf()
                } else {
                    continue;
                }
            } else {
                continue;
            };
            let key = dir.to_string_lossy().to_lowercase();
            if seen.insert(key, ()).is_none() {
                dirs_out.push(dir);
                if dirs_out.len() >= limit {
                    break;
                }
            }
        }
        dirs_out
    }
}

fn collect_shortcuts(
    dir: &Path,
    depth: usize,
    out: &mut Vec<AppEntry>,
    seen: &mut HashMap<String, ()>,
) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_shortcuts(&path, depth + 1, out, seen);
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if ext != "lnk" && ext != "appref-ms" {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = stem.to_lowercase();
        if lower.contains("uninstall") || lower.contains("卸载") || lower.contains("readme") {
            continue;
        }
        if seen.insert(lower.clone(), ()).is_some() {
            continue;
        }
        let pinyin = extract_pinyin_initials(stem);
        out.push(AppEntry {
            name: stem.to_string(),
            name_lower: lower,
            pinyin,
            parent: "应用程序 · 开始菜单".to_string(),
            path: path.to_string_lossy().into_owned(),
        });
    }
}

fn extract_pinyin_initials(name: &str) -> String {
    if name.is_ascii() {
        return String::new();
    }
    let mut out = String::new();
    for ch in name.chars() {
        if let Some(py) = ch.to_pinyin() {
            if let Some(first) = py.plain().chars().next() {
                out.push(first.to_ascii_lowercase());
            }
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

fn match_score(q: &str, name_lower: &str, pinyin: &str) -> Option<i32> {
    if name_lower == q {
        return Some(2100);
    }
    if name_lower.starts_with(q) {
        return Some(1500 - name_lower.len() as i32 * 2);
    }
    if let Some(pos) = name_lower.find(q) {
        return Some(1050 - pos as i32 * 5 - name_lower.len() as i32);
    }
    if !pinyin.is_empty() {
        if pinyin.starts_with(q) {
            return Some(1300 - pinyin.len() as i32 * 3);
        }
        if let Some(pos) = pinyin.find(q) {
            return Some(900 - pos as i32 * 5);
        }
    }
    let mut qc = q.chars().peekable();
    let mut score = 420;
    for ch in name_lower.chars() {
        if qc.peek() == Some(&ch) {
            qc.next();
            score += 15;
        }
    }
    if qc.peek().is_none() {
        Some(score - name_lower.len() as i32)
    } else {
        None
    }
}

fn load_history() -> HashMap<String, HistoryRecord> {
    let path = AppConfig::history_path();
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_history(map: &HashMap<String, HistoryRecord>) -> Result<(), String> {
    let path = AppConfig::history_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}

/// 轻量内联表达式计算器（支持 `=128*3.14` 或直接输入 `(100+250)/7`）。
pub fn try_eval_calc(query: &str) -> Option<SearchResultItem> {
    let trimmed = query.trim();
    let expr = trimmed.strip_prefix('=').unwrap_or(trimmed).trim();
    if expr.len() < 3 {
        return None;
    }
    let has_op = expr.bytes().any(|b| matches!(b, b'+' | b'-' | b'*' | b'/' | b'^'));
    if !has_op {
        return None;
    }
    if !expr
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'*' | b'/' | b'^' | b'(' | b')' | b'.' | b' '))
    {
        return None;
    }

    let val = eval_expression(expr)?;
    if !val.is_finite() {
        return None;
    }
    let formatted = if (val - val.round()).abs() < 1e-10 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.8}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };

    Some(SearchResultItem {
        id: format!("calc:{formatted}"),
        kind: "calc".to_string(),
        name: formatted.clone(),
        subtitle: format!("{expr} = {formatted} · 回车复制结果"),
        path: formatted,
        is_dir: false,
        score: 999_999,
        icon: None,
        is_favorite: false,
    })
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos] == b' ' {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn parse_expr(&mut self) -> Option<f64> {
        let mut v = self.parse_term()?;
        while let Some(op) = self.peek() {
            if op == b'+' || op == b'-' {
                self.pos += 1;
                let rhs = self.parse_term()?;
                v = if op == b'+' { v + rhs } else { v - rhs };
            } else {
                break;
            }
        }
        Some(v)
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut v = self.parse_power()?;
        while let Some(op) = self.peek() {
            if op == b'*' || op == b'/' {
                self.pos += 1;
                let rhs = self.parse_power()?;
                v = if op == b'*' { v * rhs } else { v / rhs };
            } else {
                break;
            }
        }
        Some(v)
    }

    fn parse_power(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        if self.peek() == Some(b'^') {
            self.pos += 1;
            let exp = self.parse_power()?;
            return Some(base.powf(exp));
        }
        Some(base)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        match self.peek()? {
            b'+' => {
                self.pos += 1;
                self.parse_unary()
            }
            b'-' => {
                self.pos += 1;
                Some(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        if self.peek()? == b'(' {
            self.pos += 1;
            let v = self.parse_expr()?;
            if self.peek() != Some(b')') {
                return None;
            }
            self.pos += 1;
            return Some(v);
        }
        let start = self.pos;
        let mut seen_dot = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_digit() {
                self.pos += 1;
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return None;
        }
        std::str::from_utf8(&self.bytes[start..self.pos])
            .ok()?
            .parse::<f64>()
            .ok()
    }
}

fn eval_expression(expr: &str) -> Option<f64> {
    let mut p = Parser {
        bytes: expr.as_bytes(),
        pos: 0,
    };
    let val = p.parse_expr()?;
    p.skip_ws();
    if p.pos == p.bytes.len() {
        Some(val)
    } else {
        None
    }
}

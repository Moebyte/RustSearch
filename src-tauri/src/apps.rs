use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;
use pinyin::ToPinyinMulti;
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultItem {
    pub id: String,
    pub kind: String, // "calc" | "web" | "cmd" | "custom" | "app" | "dir" | "file"
    pub name: String,
    pub subtitle: String,
    pub path: String,
    pub is_dir: bool,
    pub score: i32,
    pub icon: Option<String>,
    pub is_favorite: bool,
    #[serde(default)]
    pub in_scope: bool,
    #[serde(default)]
    pub learned: bool,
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct QueryTargetRecord {
    path: String,
    kind: String,
    is_dir: bool,
    count: u32,
    last_used: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct HistoryStore {
    #[serde(default)]
    items: HashMap<String, HistoryRecord>,
    #[serde(default)]
    query_bindings: HashMap<String, HashMap<String, QueryTargetRecord>>,
}

pub struct LocalCatalog {
    apps: RwLock<Vec<AppEntry>>,
    history: RwLock<HistoryStore>,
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
        self.record_open_with_query(None, path, "", false);
    }

    /// 记录用户打开行为；若携带有效查询词，同步学习「关键词 -> 选中项」精准绑定！
    pub fn record_open_with_query(
        &self,
        query: Option<&str>,
        path: &str,
        kind: &str,
        is_dir: bool,
    ) {
        let key = path.to_lowercase();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        {
            let mut store = self.history.write();
            let rec = store.items.entry(key.clone()).or_default();
            rec.count = rec.count.saturating_add(1);
            rec.last_used = now;

            // 全局历史记录最多保留 500 条，防止长期无界增长
            if store.items.len() > 500 {
                if let Some(stale_k) = store
                    .items
                    .iter()
                    .filter(|(k, _)| *k != &key)
                    .min_by_key(|(_, v)| (v.count, v.last_used))
                    .map(|(k, _)| k.clone())
                {
                    store.items.remove(&stale_k);
                }
            }

            if let Some(raw_q) = query {
                let q = normalize_learning_query(raw_q);
                if !q.is_empty() {
                    let resolved_kind = if kind.is_empty() {
                        if key.ends_with(".lnk") {
                            "app"
                        } else if is_dir {
                            "dir"
                        } else {
                            "file"
                        }
                    } else {
                        kind
                    };
                    let targets = store.query_bindings.entry(q).or_default();
                    let entry = targets.entry(key).or_insert_with(|| QueryTargetRecord {
                        path: path.to_string(),
                        kind: resolved_kind.to_string(),
                        is_dir,
                        count: 0,
                        last_used: 0,
                    });
                    entry.path = path.to_string();
                    entry.kind = resolved_kind.to_string();
                    entry.is_dir = is_dir;
                    entry.count = entry.count.saturating_add(1);
                    entry.last_used = now;

                    // 每个关键词最多保留 Top 8 条绑定，控制体积
                    if targets.len() > 8 {
                        if let Some(oldest_k) = targets
                            .iter()
                            .min_by_key(|(_, v)| (v.count, v.last_used))
                            .map(|(k, _)| k.clone())
                        {
                            targets.remove(&oldest_k);
                        }
                    }

                    // 全局最多保留 400 个已学习关键词
                    if store.query_bindings.len() > 400 {
                        if let Some(stale_q) = store
                            .query_bindings
                            .iter()
                            .min_by_key(|(_, map)| {
                                map.values().map(|v| v.last_used).max().unwrap_or(0)
                            })
                            .map(|(k, _)| k.clone())
                        {
                            store.query_bindings.remove(&stale_q);
                        }
                    }
                }
            }
        }
        let snapshot = self.history.read().clone();
        let _ = save_history(&snapshot);
    }

    pub fn frecency_bonus(&self, path: &str) -> i32 {
        let store = self.history.read();
        let Some(rec) = store.items.get(&path.to_lowercase()) else {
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

    /// 计算「当前查询词 -> 指定路径」的精准学习加权（精确命中直接稳居顶部，前缀命中温和提权）。
    pub fn query_affinity_bonus(&self, query: &str, path: &str) -> (i32, bool) {
        let q = normalize_learning_query(query);
        if q.is_empty() {
            return (0, false);
        }
        let path_key = path.to_lowercase();
        let store = self.history.read();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        if let Some(targets) = store.query_bindings.get(&q) {
            if let Some(rec) = targets.get(&path_key) {
                let age_days = now.saturating_sub(rec.last_used) / 86_400;
                let recency = if age_days == 0 {
                    600
                } else if age_days <= 7 {
                    360
                } else if age_days <= 30 {
                    180
                } else {
                    60
                };
                let bonus = 4200 + (rec.count.min(30) as i32) * 280 + recency;
                return (bonus, true);
            }
        }

        // 前缀温和提权：曾用 "rusts" 选过某项，下次刚敲 "ru" / "rust" 也能浮到前排
        if q.chars().count() >= 2 {
            let mut best = 0i32;
            for (saved_q, targets) in &store.query_bindings {
                if saved_q.len() > q.len() && saved_q.starts_with(&q) {
                    if let Some(rec) = targets.get(&path_key) {
                        let cand = 900 + (rec.count.min(15) as i32) * 80;
                        if cand > best {
                            best = cand;
                        }
                    }
                }
            }
            if best > 0 {
                return (best, false);
            }
        }

        (0, false)
    }

    /// 把当前查询词精确学习过的现存文件/应用/目录直接作为高优候选注入，防止被海量全盘结果淹没。
    pub fn learned_items_for_query(&self, query: &str, cfg: &AppConfig) -> Vec<SearchResultItem> {
        let q = normalize_learning_query(query);
        if q.is_empty() {
            return Vec::new();
        }
        let store = self.history.read();
        let Some(targets) = store.query_bindings.get(&q) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for rec in targets.values() {
            let p = Path::new(&rec.path);
            if !p.exists() {
                continue;
            }
            let name = p
                .file_stem()
                .filter(|_| rec.kind == "app")
                .or_else(|| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| rec.path.clone());
            let parent = if rec.kind == "app" {
                "应用程序 · 关键词记忆".to_string()
            } else {
                p.parent()
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_default()
            };
            let (affinity, _) = self.query_affinity_bonus(&q, &rec.path);
            let frec = self.frecency_bonus(&rec.path);
            let is_fav = cfg.is_favorite(&rec.path);
            out.push(SearchResultItem {
                id: format!("learned:{}", rec.path),
                kind: rec.kind.clone(),
                name,
                subtitle: parent,
                path: rec.path.clone(),
                is_dir: rec.is_dir,
                score: 1800 + affinity + frec + if is_fav { 500 } else { 0 },
                icon: None,
                is_favorite: is_fav,
                in_scope: false,
                learned: true,
            });
        }
        out
    }

    /// 资源管理器原地「即输即搜」：极速扫描指定目录内的子项并按全拼/首字母/多音字/子序列/1-typo 容错打分。
    pub fn search_directory(
        &self,
        scope_dir: &Path,
        query: &str,
        limit: usize,
        cfg: &AppConfig,
    ) -> Vec<SearchResultItem> {
        let q = query.trim().to_lowercase();
        let Ok(rd) = fs::read_dir(scope_dir) else {
            return Vec::new();
        };

        let mut hits = Vec::new();
        for ent in rd.flatten().take(2000) {
            let path = ent.path();
            let name = ent.file_name().to_string_lossy().into_owned();
            if name.is_empty() {
                continue;
            }
            let is_dir = ent.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let name_lower = name.to_lowercase();

            let base_score = if q.is_empty() {
                Some(if is_dir { 1200 } else { 1000 })
            } else {
                let pinyin = extract_pinyin_index(&name);
                match_score(&q, &name_lower, &pinyin)
            };

            if let Some(sc) = base_score {
                let path_str = path.to_string_lossy().into_owned();
                let (affinity, learned) = self.query_affinity_bonus(&q, &path_str);
                let frec = self.frecency_bonus(&path_str);
                let is_fav = cfg.is_favorite(&path_str);
                let dir_bonus = if is_dir { 120 } else { 0 };
                // 当前目录直出给予 +2800 优先级，确保原地即输即搜最先看到本目录文件！
                let total = 2800 + sc + dir_bonus + affinity + frec + if is_fav { 400 } else { 0 };
                let parent = scope_dir.to_string_lossy().into_owned();
                hits.push(SearchResultItem {
                    id: format!("scope:{path_str}"),
                    kind: if is_dir { "dir" } else { "file" }.to_string(),
                    name,
                    subtitle: parent,
                    path: path_str,
                    is_dir,
                    score: total,
                    icon: None,
                    is_favorite: is_fav,
                    in_scope: true,
                    learned,
                });
            }
        }

        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.name.len().cmp(&b.name.len())));
        hits.truncate(limit);
        hits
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
                let (affinity, learned) = self.query_affinity_bonus(&q, &app.path);
                let total = sc + self.frecency_bonus(&app.path) + affinity;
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
                    in_scope: false,
                    learned,
                });
            }
        }

        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.name.len().cmp(&b.name.len())));
        hits.truncate(limit);
        hits
    }

    pub fn recent_items(&self, limit: usize) -> Vec<SearchResultItem> {
        let store = self.history.read();
        let mut pairs: Vec<(&String, &HistoryRecord)> = store.items.iter().collect();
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
                in_scope: false,
                learned: false,
            });
            if items.len() >= limit {
                break;
            }
        }
        items
    }

    pub fn recent_dirs(&self, limit: usize) -> Vec<PathBuf> {
        let store = self.history.read();
        let mut pairs: Vec<(&String, &HistoryRecord)> = store.items.iter().collect();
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
        let pinyin = extract_pinyin_index(stem);
        out.push(AppEntry {
            name: stem.to_string(),
            name_lower: lower,
            pinyin,
            parent: "应用程序 · 开始菜单".to_string(),
            path: path.to_string_lossy().into_owned(),
        });
    }
}

fn normalize_learning_query(raw: &str) -> String {
    let q = raw.trim().to_lowercase();
    if q.is_empty() || q.chars().count() > 48 {
        return String::new();
    }
    if q.starts_with('=') {
        return String::new();
    }
    q
}

/// 生成「首字母 + 全拼 + 多音字首字母 + 多音字全拼」复合检索串。
pub fn extract_pinyin_index(name: &str) -> String {
    if name.is_ascii() {
        return String::new();
    }
    let mut initials = String::new();
    let mut full = String::new();
    let mut alt_initials = String::new();
    let mut alt_full = String::new();
    let mut has_poly = false;

    for ch in name.chars() {
        if let Some(multi) = ch.to_pinyin_multi() {
            let mut it = multi.into_iter();
            if let Some(first_py) = it.next() {
                let p = first_py.plain().to_ascii_lowercase();
                if let Some(c0) = p.chars().next() {
                    initials.push(c0);
                }
                full.push_str(&p);
                if let Some(second_py) = it.next() {
                    let p2 = second_py.plain().to_ascii_lowercase();
                    if let Some(c1) = p2.chars().next() {
                        alt_initials.push(c1);
                    }
                    alt_full.push_str(&p2);
                    has_poly = true;
                } else {
                    if let Some(c0) = p.chars().next() {
                        alt_initials.push(c0);
                    }
                    alt_full.push_str(&p);
                }
            }
        } else if ch.is_ascii_alphanumeric() {
            let lc = ch.to_ascii_lowercase();
            initials.push(lc);
            full.push(lc);
            alt_initials.push(lc);
            alt_full.push(lc);
        }
    }

    let mut out = String::with_capacity(
        initials.len() + full.len() + alt_initials.len() + alt_full.len() + 3,
    );
    out.push_str(&initials);
    if !full.is_empty() && full != initials {
        out.push('|');
        out.push_str(&full);
    }
    if has_poly && alt_initials != initials {
        out.push('|');
        out.push_str(&alt_initials);
    }
    if has_poly && alt_full != full {
        out.push('|');
        out.push_str(&alt_full);
    }
    out
}

/// 判断两个 ASCII 字符串的 Damerau-Levenshtein 编辑距离是否 ≤ 1（支持 1 次插入/删除/替换/相邻字符换位）。
pub fn is_within_one_typo(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let la = ab.len();
    let lb = bb.len();
    if la < 3 || lb < 3 {
        return false;
    }
    if la.abs_diff(lb) > 1 {
        return false;
    }
    let mut i = 0;
    let mut j = 0;
    let mut edits = 0;
    while i < la && j < lb {
        if ab[i] == bb[j] {
            i += 1;
            j += 1;
        } else {
            edits += 1;
            if edits > 1 {
                return false;
            }
            if la == lb {
                // 相邻字符换位（如 flwobar vs flowbar）
                if i + 1 < la && ab[i] == bb[j + 1] && ab[i + 1] == bb[j] {
                    i += 2;
                    j += 2;
                } else {
                    i += 1;
                    j += 1;
                }
            } else if la > lb {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    if i < la || j < lb {
        edits += 1;
    }
    edits <= 1
}

/// 对名称与拼音串进行综合匹配打分：精确 > 前缀 > 子串 > 拼音/多音字 > 词边界子序列 > 1-typo 拼写容错。
pub fn match_score(q: &str, name_lower: &str, pinyin: &str) -> Option<i32> {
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
        for (idx, seg) in pinyin.split('|').enumerate() {
            if seg.is_empty() {
                continue;
            }
            if seg == q {
                return Some(if idx == 0 { 1650 } else { 1520 });
            }
            if seg.starts_with(q) {
                let base = if idx == 0 { 1320 } else { 1220 };
                return Some(base - seg.len() as i32 * 2);
            }
            if let Some(pos) = seg.find(q) {
                return Some(920 - pos as i32 * 4);
            }
        }
    }

    // 有序子序列匹配（带词边界/连续命中加分，如 rsch -> rustsearch）
    if q.chars().count() >= 2 {
        let mut qc = q.chars().peekable();
        let mut score = 460i32;
        let mut prev_matched = false;
        let mut prev_sep = true;
        for ch in name_lower.chars() {
            let is_sep = matches!(ch, ' ' | '-' | '_' | '.' | '\\' | '/');
            if qc.peek() == Some(&ch) {
                qc.next();
                score += 18;
                if prev_sep {
                    score += 24;
                }
                if prev_matched {
                    score += 14;
                }
                prev_matched = true;
            } else {
                prev_matched = false;
            }
            prev_sep = is_sep;
        }
        if qc.peek().is_none() {
            return Some(score - name_lower.len() as i32);
        }
    }

    // 1-typo 拼写容错匹配（支持对 stem 或前部窗口容错 1 个错字/漏字/多字/相邻换位）
    if q.is_ascii() && q.len() >= 4 && name_lower.is_ascii() {
        let stem = name_lower
            .rsplit_once('.')
            .map(|(s, _)| s)
            .unwrap_or(name_lower);
        if is_within_one_typo(q, stem) || is_within_one_typo(q, name_lower) {
            return Some(620 - name_lower.len() as i32);
        }
        // 也允许查询词与 stem 前缀窗口（长度 q.len()-1..=q.len()+1）距离 ≤ 1
        let max_w = (q.len() + 1).min(stem.len());
        let min_w = q.len().saturating_sub(1);
        for w in min_w..=max_w {
            if w >= 4 && stem.is_char_boundary(w) && is_within_one_typo(q, &stem[..w]) {
                return Some(560 - name_lower.len() as i32);
            }
        }
    }

    None
}

fn load_history() -> HistoryStore {
    let path = AppConfig::history_path();
    let Ok(raw) = fs::read_to_string(path) else {
        return HistoryStore::default();
    };
    if let Ok(store) = serde_json::from_str::<HistoryStore>(&raw) {
        if !store.items.is_empty() || !store.query_bindings.is_empty() {
            return store;
        }
    }
    // 兼容旧版 history.json（平铺 HashMap<String, HistoryRecord>）
    if let Ok(legacy) = serde_json::from_str::<HashMap<String, HistoryRecord>>(&raw) {
        return HistoryStore {
            items: legacy,
            query_bindings: HashMap::new(),
        };
    }
    HistoryStore::default()
}

fn save_history(store: &HistoryStore) -> Result<(), String> {
    let path = AppConfig::history_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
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
        in_scope: false,
        learned: false,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fuzzy_and_typo_matching() {
        assert!(match_score("rsch", "rustsearch", "").is_some());
        assert!(match_score("flwobar", "flowbar", "").is_some());
        assert!(match_score("rustserch", "rustsearch.exe", "").is_some());
        assert!(match_score("typroa", "typora.exe", "").is_some());
        assert!(match_score("totallywrong", "flowbar", "").is_none());

        let py = extract_pinyin_index("重庆论文");
        assert!(match_score("cqlw", "重庆论文", &py).is_some());
        assert!(match_score("zqlw", "重庆论文", &py).is_some());
        assert!(match_score("chongqing", "重庆论文", &py).is_some());
    }

    #[test]
    fn test_query_affinity_learning() {
        let catalog = LocalCatalog {
            apps: RwLock::new(Vec::new()),
            history: RwLock::new(HistoryStore::default()),
        };
        catalog.record_open_with_query(Some("lw"), "E:\\MBA论文\\初稿.docx", "file", false);
        let (exact_bonus, learned) = catalog.query_affinity_bonus("lw", "E:\\MBA论文\\初稿.docx");
        assert!(learned);
        assert!(exact_bonus >= 4200);

        let (prefix_bonus, prefix_learned) =
            catalog.query_affinity_bonus("l", "E:\\MBA论文\\初稿.docx");
        assert!(!prefix_learned);
        assert_eq!(prefix_bonus, 0); // single-char prefix avoids noisy hits

        catalog.record_open_with_query(Some("rustsearch"), "E:\\RustSearch", "dir", true);
        let (p2, _) = catalog.query_affinity_bonus("rust", "E:\\RustSearch");
        assert!(p2 >= 900);
    }
}

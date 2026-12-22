use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// 搜索窗「常驻瞬开」哨兵值（>= 该值时隐藏休眠但不自动退出子进程，随时 <16ms 随按随弹）
pub const KEEP_ALIVE_ALWAYS: u32 = 86_400;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchRule {
    pub keyword: String,
    pub name: String,
    pub url_template: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteItem {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCommand {
    pub keyword: String,
    pub name: String,
    pub program: String,
    pub args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub language: String, // "zh" | "en"
    pub theme: String,    // "system" | "light" | "dark"
    pub auto_start: bool,
    pub double_ctrl_enabled: bool,
    pub double_ctrl_ms: u32,
    pub pause_in_fullscreen: bool,
    pub search_keep_alive_secs: u32, // 0 = 立即退出释放内存; 180 = 3分钟休眠保活(<16ms瞬开)
    pub dialog_dock_enabled: bool,
    pub quick_switch_auto_follow: bool,
    pub clipboard_auto_jump: bool,
    pub clipboard_auto_jump_secs: u32, // 剪贴板复制后多少秒内允许自动跳转（默认 60s，0 = 不限）
    pub dialog_middle_click_menu: bool,
    pub explorer_type_to_search: bool,
    pub terminal_ctrl_g: bool,
    pub max_results: usize,
    pub exclude_patterns: Vec<String>,
    pub extra_watch_dirs: Vec<String>,
    pub web_searches: Vec<WebSearchRule>,
    pub custom_commands: Vec<CustomCommand>,
    pub favorites: Vec<FavoriteItem>,
    pub update_repo: String,
    pub update_mirror: String,
}

pub fn default_web_searches() -> Vec<WebSearchRule> {
    vec![
        WebSearchRule {
            keyword: "g".into(),
            name: "Google 搜索".into(),
            url_template: "https://www.google.com/search?q={query}".into(),
        },
        WebSearchRule {
            keyword: "bd".into(),
            name: "百度搜索".into(),
            url_template: "https://www.baidu.com/s?wd={query}".into(),
        },
        WebSearchRule {
            keyword: "bi".into(),
            name: "Bing 搜索".into(),
            url_template: "https://www.bing.com/search?q={query}".into(),
        },
        WebSearchRule {
            keyword: "gh".into(),
            name: "GitHub 搜索".into(),
            url_template: "https://github.com/search?q={query}".into(),
        },
        WebSearchRule {
            keyword: "zh".into(),
            name: "知乎搜索".into(),
            url_template: "https://www.zhihu.com/search?type=content&q={query}".into(),
        },
        WebSearchRule {
            keyword: "bl".into(),
            name: "Bilibili 搜索".into(),
            url_template: "https://search.bilibili.com/all?keyword={query}".into(),
        },
        WebSearchRule {
            keyword: "tr".into(),
            name: "Google 翻译".into(),
            url_template: "https://translate.google.com/?sl=auto&tl=zh-CN&text={query}".into(),
        },
    ]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: "zh".to_string(),
            theme: "system".to_string(),
            auto_start: false,
            double_ctrl_enabled: true,
            double_ctrl_ms: 380,
            pause_in_fullscreen: true,
            search_keep_alive_secs: 180,
            dialog_dock_enabled: true,
            quick_switch_auto_follow: true,
            clipboard_auto_jump: true,
            clipboard_auto_jump_secs: 60,
            dialog_middle_click_menu: true,
            explorer_type_to_search: true,
            terminal_ctrl_g: true,
            max_results: 24,
            exclude_patterns: vec![
                "\\$recycle.bin\\".to_string(),
                "\\windows\\winsxs\\".to_string(),
            ],
            extra_watch_dirs: Vec::new(),
            web_searches: default_web_searches(),
            custom_commands: Vec::new(),
            favorites: Vec::new(),
            update_repo: "Moebyte/RustSearch".to_string(),
            update_mirror: String::new(),
        }
    }
}

impl AppConfig {
    pub fn is_portable() -> bool {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("portable.txt").exists()))
            .unwrap_or(false)
    }

    pub fn data_dir() -> PathBuf {
        if Self::is_portable() {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    return dir.join("data");
                }
            }
        }
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("RustSearch")
    }

    pub fn config_path() -> PathBuf {
        Self::data_dir().join("config.toml")
    }

    pub fn history_path() -> PathBuf {
        Self::data_dir().join("history.json")
    }

    pub fn sanitize(&mut self) {
        if !matches!(self.language.as_str(), "zh" | "en") {
            self.language = "zh".to_string();
        }
        if !matches!(self.theme.as_str(), "system" | "light" | "dark") {
            self.theme = "system".to_string();
        }
        self.double_ctrl_ms = self.double_ctrl_ms.clamp(180, 700);
        if self.search_keep_alive_secs > 1800 {
            self.search_keep_alive_secs = KEEP_ALIVE_ALWAYS;
        }
        self.clipboard_auto_jump_secs = self.clipboard_auto_jump_secs.min(3600);
        self.max_results = self.max_results.clamp(8, 60);
        if self.web_searches.is_empty() {
            self.web_searches = default_web_searches();
        }
        if self.update_repo.trim().is_empty() {
            self.update_repo = "Moebyte/RustSearch".to_string();
        }
        self.update_mirror = self.update_mirror.trim().to_string();
    }

    pub fn is_favorite(&self, path: &str) -> bool {
        let lower = path.to_lowercase();
        self.favorites.iter().any(|f| f.path.to_lowercase() == lower)
    }

    pub fn toggle_favorite(&mut self, path: &str, is_dir: bool) -> bool {
        let lower = path.to_lowercase();
        if let Some(pos) = self
            .favorites
            .iter()
            .position(|f| f.path.to_lowercase() == lower)
        {
            self.favorites.remove(pos);
            false
        } else {
            let name = std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| path.to_string());
            self.favorites.push(FavoriteItem {
                name,
                path: path.to_string(),
                is_dir,
            });
            true
        }
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let mut cfg = toml::from_str::<AppConfig>(&raw).unwrap_or_default();
        cfg.sanitize();
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create config dir: {e}"))?;
        }
        let encoded =
            toml::to_string_pretty(self).map_err(|e| format!("Failed to serialize config: {e}"))?;
        fs::write(&path, encoded).map_err(|e| format!("Failed to write config: {e}"))
    }
}

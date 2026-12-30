use std::env;
use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::types::SortField;

#[derive(Clone, Debug)]
pub struct RuleTemplate {
    pub name: String,
    pub pattern: String,
    pub keep: String,
}

impl RuleTemplate {
    fn from_json(entry: &Value) -> Option<Self> {
        let name = entry["name"].as_str()?.trim();
        let pattern = entry["match"].as_str()?.trim();
        let keep = entry["keep"].as_str()?.trim();
        if name.is_empty() || name.contains('=') || pattern.is_empty() || keep.is_empty() {
            return None;
        }
        Some(Self { name: name.into(), pattern: pattern.into(), keep: keep.into() })
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub repo_rules: Vec<RuleTemplate>,
    pub acp_command: String,
    pub acp_timeout: u64,
    pub acp_model: String,
    pub commit_prompt: String,
    pub concurrency: usize,
    pub default_sort: SortField,
    pub default_sort_desc: bool,
    pub default_dirty_only: bool,
    pub auto_remote: bool,
    pub sync_output: Option<bool>,
    pub low_bandwidth: bool,
    pub dim_popups: bool,
    pub menu_shadow: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            repo_rules: Vec::new(),
            acp_command: "opencode acp".to_string(),
            acp_timeout: 90,
            acp_model: String::new(),
            commit_prompt: String::new(),
            concurrency: 8,
            default_sort: SortField::Path,
            default_sort_desc: false,
            default_dirty_only: false,
            auto_remote: true,
            sync_output: None,
            low_bandwidth: false,
            dim_popups: false,
            menu_shadow: true,
        }
    }
}

pub fn config_path() -> PathBuf {
    if let Ok(p) = env::var("RGM_CONFIG") {
        let p = p.trim();
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return PathBuf::from(appdata)
                    .join("repo-git-manager")
                    .join("config.json");
            }
        }
    }
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("repo-git-manager").join("config.json");
        }
    }
    if let Ok(home) = env::var("HOME").or_else(|_| env::var("USERPROFILE")) {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join(".config")
                .join("repo-git-manager")
                .join("config.json");
        }
    }
    PathBuf::from(".repo-git-manager-config.json")
}

pub fn display_config_path() -> String {
    let path = config_path();
    let text = path.to_string_lossy().to_string();
    if let Ok(home) = env::var("HOME").or_else(|_| env::var("USERPROFILE")) {
        let home = home.trim_end_matches('/');
        if !home.is_empty() {
            if let Some(rest) = text.strip_prefix(home) {
                return format!("~{}", rest);
            }
        }
    }
    text
}

fn sort_from_str(s: &str) -> Option<SortField> {
    match s {
        "path" => Some(SortField::Path),
        "status" => Some(SortField::Status),
        "changes" => Some(SortField::Changes),
        "behind" => Some(SortField::Behind),
        "ahead" => Some(SortField::Ahead),
        "recent" => Some(SortField::Recent),
        _ => None,
    }
}

fn sort_to_str(f: SortField) -> &'static str {
    match f {
        SortField::Path => "path",
        SortField::Status => "status",
        SortField::Changes => "changes",
        SortField::Behind => "behind",
        SortField::Ahead => "ahead",
        SortField::Recent => "recent",
    }
}

impl Config {
    pub fn load() -> Self {
        let mut cfg = Config::default();
        let path = config_path();
        let Ok(text) = fs::read_to_string(&path) else {
            return cfg;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            return cfg;
        };
        if let Some(rules) = v["repo_rules"].as_array() {
            cfg.repo_rules = rules.iter().filter_map(RuleTemplate::from_json).collect();
        }
        if let Some(s) = v.get("acp_command").and_then(|x| x.as_str()) {
            if !s.trim().is_empty() {
                cfg.acp_command = s.trim().to_string();
            }
        }
        if let Some(n) = v.get("acp_timeout").and_then(|x| x.as_u64()) {
            cfg.acp_timeout = n.clamp(5, 600);
        }
        if let Some(s) = v.get("acp_model").and_then(|x| x.as_str()) {
            cfg.acp_model = s.trim().to_string();
        }
        if let Some(n) = v.get("concurrency").and_then(|x| x.as_u64()) {
            cfg.concurrency = (n as usize).clamp(1, 32);
        }
        if let Some(s) = v.get("default_sort").and_then(|x| x.as_str()) {
            if let Some(f) = sort_from_str(s) {
                cfg.default_sort = f;
            }
        }
        if let Some(b) = v.get("default_sort_desc").and_then(|x| x.as_bool()) {
            cfg.default_sort_desc = b;
        }
        if let Some(b) = v.get("default_dirty_only").and_then(|x| x.as_bool()) {
            cfg.default_dirty_only = b;
        }
        if let Some(b) = v.get("auto_remote").and_then(|x| x.as_bool()) {
            cfg.auto_remote = b;
        }
        cfg.sync_output = v["sync_output"].as_bool();
        cfg.commit_prompt = v["commit_prompt"].as_str().unwrap_or_default().to_string();
        cfg.low_bandwidth = v["low_bandwidth"].as_bool().unwrap_or(cfg.low_bandwidth);
        cfg.dim_popups = v["dim_popups"].as_bool().unwrap_or(cfg.dim_popups);
        cfg.menu_shadow = v["menu_shadow"].as_bool().unwrap_or(cfg.menu_shadow);
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("创建配置目录失败: {}", e))?;
            }
        }
        let value = json!({
            "repo_rules": self.repo_rules.iter().map(|t| json!({
                "name": t.name, "match": t.pattern, "keep": t.keep,
            })).collect::<Vec<_>>(),
            "acp_command": self.acp_command,
            "acp_timeout": self.acp_timeout,
            "acp_model": self.acp_model,
            "commit_prompt": self.commit_prompt,
            "concurrency": self.concurrency,
            "default_sort": sort_to_str(self.default_sort),
            "default_sort_desc": self.default_sort_desc,
            "default_dirty_only": self.default_dirty_only,
            "auto_remote": self.auto_remote,
            "sync_output": self.sync_output,
            "low_bandwidth": self.low_bandwidth,
            "dim_popups": self.dim_popups,
            "menu_shadow": self.menu_shadow,
        });
        let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
        fs::write(&path, format!("{}\n", text)).map_err(|e| format!("写入配置失败: {}", e))
    }

    pub fn effective_acp_command(&self) -> String {
        env::var("RGM_ACP_COMMAND")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.acp_command.trim().to_string())
    }

    pub fn effective_acp_timeout(&self) -> u64 {
        env::var("RGM_ACP_TIMEOUT")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(self.acp_timeout)
            .clamp(5, 600)
    }

    pub fn effective_concurrency(&self) -> usize {
        env::var("RGM_CONCURRENCY")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(self.concurrency)
            .clamp(1, 32)
    }
}

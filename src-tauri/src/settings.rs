use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const DEFAULT_THUMB_CACHE_LIMIT_MB: u64 = 2048;
pub const MAX_RECENT_WORKSPACES: usize = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentWorkspace {
    pub path: String,
    #[serde(default)]
    pub last_opened: i64,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub last_workspace: Option<String>,
    #[serde(default)]
    pub recent_workspaces: Vec<RecentWorkspace>,
    #[serde(default = "default_thumb_cache_limit_mb")]
    pub thumb_cache_limit_mb: u64,
    #[serde(default = "default_watch_workspace")]
    pub watch_workspace: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            last_workspace: None,
            recent_workspaces: Vec::new(),
            thumb_cache_limit_mb: DEFAULT_THUMB_CACHE_LIMIT_MB,
            watch_workspace: true,
        }
    }
}

impl Settings {
    pub fn remember_workspace(&mut self, path: &str, now: i64) {
        self.last_workspace = Some(path.to_string());
        if let Some(entry) = self
            .recent_workspaces
            .iter_mut()
            .find(|entry| entry.path.eq_ignore_ascii_case(path))
        {
            entry.path = path.to_string();
            entry.last_opened = now;
        } else {
            self.recent_workspaces.push(RecentWorkspace {
                path: path.to_string(),
                last_opened: now,
                pinned: false,
            });
        }
        self.trim_recent();
    }

    pub fn recent_sorted(&self) -> Vec<RecentWorkspace> {
        let mut recent = self.recent_workspaces.clone();
        recent.sort_by(|left, right| {
            right
                .pinned
                .cmp(&left.pinned)
                .then(right.last_opened.cmp(&left.last_opened))
                .then(left.path.cmp(&right.path))
        });
        recent
    }

    pub fn remove_recent(&mut self, path: &str) {
        self.recent_workspaces
            .retain(|entry| !entry.path.eq_ignore_ascii_case(path));
        if self
            .last_workspace
            .as_deref()
            .is_some_and(|last| last.eq_ignore_ascii_case(path))
        {
            self.last_workspace = self
                .recent_workspaces
                .iter()
                .max_by_key(|entry| entry.last_opened)
                .map(|entry| entry.path.clone());
        }
    }

    pub fn set_pinned(&mut self, path: &str, pinned: bool) {
        if let Some(entry) = self
            .recent_workspaces
            .iter_mut()
            .find(|entry| entry.path.eq_ignore_ascii_case(path))
        {
            entry.pinned = pinned;
        }
        self.trim_recent();
    }

    fn trim_recent(&mut self) {
        let mut unpinned: Vec<(String, i64)> = self
            .recent_workspaces
            .iter()
            .filter(|entry| !entry.pinned)
            .map(|entry| (entry.path.clone(), entry.last_opened))
            .collect();
        unpinned.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        let keep: HashSet<String> = unpinned
            .into_iter()
            .take(MAX_RECENT_WORKSPACES)
            .map(|(path, _)| path)
            .collect();
        self.recent_workspaces
            .retain(|entry| entry.pinned || keep.contains(&entry.path));
    }
}

fn default_thumb_cache_limit_mb() -> u64 {
    DEFAULT_THUMB_CACHE_LIMIT_MB
}

fn default_watch_workspace() -> bool {
    true
}

pub fn load(path: &Path) -> Settings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|contents| serde_json::from_str(&contents).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, settings: &Settings) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建设置目录失败: {}", parent.display()))?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(settings)?;
    std::fs::write(&temp, bytes).with_context(|| format!("写入设置失败: {}", temp.display()))?;
    if path.exists() {
        std::fs::remove_file(path).with_context(|| format!("替换设置失败: {}", path.display()))?;
    }
    std::fs::rename(&temp, path).with_context(|| format!("保存设置失败: {}", path.display()))?;
    Ok(())
}

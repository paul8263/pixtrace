use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use fs2::FileExt;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Semaphore;

use crate::batch;
use crate::fingerprint;
use crate::index::groups::{self, GroupPage, GroupParams};
use crate::index::query::{self, FilterOptions, SearchParams, SearchResult};
use crate::index::{db, writer};
use crate::indexer::{IndexProgress, Indexer};
use crate::organize;
use crate::paths::{Mode, Paths};
use crate::prompt;
use crate::ratings;
use crate::scanner;
use crate::settings::{self, Settings};
use crate::stats;
use crate::thumbs::{self, CacheStats};
use crate::watcher::WorkspaceWatcher;
use crate::wordcloud;

const PROMPT_TOKEN_LIMIT_CHARS: usize = 20_000;
const READ_POOL_MAX: usize = 4;

fn protocol_concurrency() -> usize {
    std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(2)
        .clamp(2, 8)
}

pub struct Workspace {
    pub root: PathBuf,
    pub db_path: PathBuf,
    pub db: rusqlite::Connection,
    _lock: std::fs::File,
}

struct ReadPoolInner {
    db_path: Option<PathBuf>,
    connections: Vec<Connection>,
}

/// 复用只读连接的简单连接池。读命令不再长期持有 workspace 写锁，
/// 长任务（统计、提示词分析、重复分组）不会阻塞搜索和缩略图查询。
pub struct ReadPool {
    inner: Mutex<ReadPoolInner>,
}

impl Default for ReadPool {
    fn default() -> Self {
        Self::new()
    }
}

impl ReadPool {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(ReadPoolInner {
                db_path: None,
                connections: Vec::new(),
            }),
        }
    }

    pub fn reset(&self, db_path: &Path) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.db_path = Some(db_path.to_path_buf());
            inner.connections.clear();
        }
    }

    fn acquire(&self, db_path: &Path) -> anyhow::Result<Connection> {
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| anyhow::anyhow!("数据库连接池锁已损坏"))?;
            if inner.db_path.as_deref() != Some(db_path) {
                inner.db_path = Some(db_path.to_path_buf());
                inner.connections.clear();
            }
            if let Some(connection) = inner.connections.pop() {
                return Ok(connection);
            }
        }
        db::open_read(db_path)
    }

    fn release(&self, db_path: &Path, connection: Connection) {
        if let Ok(mut inner) = self.inner.lock() {
            if inner.db_path.as_deref() == Some(db_path) && inner.connections.len() < READ_POOL_MAX
            {
                inner.connections.push(connection);
            }
        }
    }

    pub fn with<T>(
        &self,
        db_path: &Path,
        task: impl FnOnce(&Connection) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let connection = self.acquire(db_path)?;
        let result = task(&connection);
        self.release(db_path, connection);
        result
    }
}

pub struct AppState {
    pub paths: Paths,
    pub settings: Mutex<Settings>,
    pub workspace: Mutex<Option<Workspace>>,
    pub read_pool: ReadPool,
    pub workspace_generation: AtomicU64,
    pub protocol_limiter: Arc<Semaphore>,
    pub indexer: Indexer,
    pub exporter: crate::export::Exporter,
    pub rating_snapshot: ratings::RatingSnapshot,
    pub organize_snapshots: organize::OrganizeSnapshotService,
    pub batch: batch::BatchService,
    pub fingerprint: fingerprint::FingerprintService,
    pub stats: stats::StatsService,
    pub wordcloud: wordcloud::WordCloudService,
    pub thumbs: Arc<thumbs::ThumbnailService>,
    pub watcher: WorkspaceWatcher,
    pub rescan_lock: Mutex<()>,
}

impl AppState {
    pub fn new(paths: Paths, settings: Settings) -> Self {
        Self {
            paths,
            settings: Mutex::new(settings),
            workspace: Mutex::new(None),
            read_pool: ReadPool::new(),
            workspace_generation: AtomicU64::new(0),
            protocol_limiter: Arc::new(Semaphore::new(protocol_concurrency())),
            indexer: Indexer::new(),
            exporter: crate::export::Exporter::new(),
            rating_snapshot: ratings::RatingSnapshot::default(),
            organize_snapshots: organize::OrganizeSnapshotService::new(),
            batch: batch::BatchService::default(),
            fingerprint: fingerprint::FingerprintService::default(),
            stats: stats::StatsService::default(),
            wordcloud: wordcloud::WordCloudService::new(),
            thumbs: Arc::new(thumbs::ThumbnailService::new()),
            watcher: WorkspaceWatcher::new(),
            rescan_lock: Mutex::new(()),
        }
    }

    pub fn read_paths(&self) -> Option<(PathBuf, PathBuf)> {
        let workspace = self.workspace.lock().ok()?;
        let workspace = workspace.as_ref()?;
        Some((workspace.root.clone(), workspace.db_path.clone()))
    }

    pub fn workspace_generation(&self) -> u64 {
        self.workspace_generation.load(Ordering::SeqCst)
    }

    pub fn with_read<T>(
        &self,
        task: impl FnOnce(&Connection, &Path) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let (root, db_path) = self
            .read_paths()
            .ok_or_else(|| anyhow::anyhow!("尚未打开工作目录"))?;
        self.read_pool
            .with(&db_path, |connection| task(connection, &root))
    }

    pub fn with_read_opt<T>(
        &self,
        task: impl FnOnce(&Connection, &Path) -> anyhow::Result<T>,
    ) -> anyhow::Result<Option<T>> {
        let Some((root, db_path)) = self.read_paths() else {
            return Ok(None);
        };
        self.read_pool
            .with(&db_path, |connection| task(connection, &root))
            .map(Some)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub mode: String,
    pub data_dir: String,
    pub log_dir: String,
    pub webview_data_dir: String,
    pub settings_file: String,
    pub protocol_base: String,
    pub last_workspace: Option<String>,
    pub warning: Option<String>,
    pub thumb_cache_limit_mb: u64,
    pub watch_workspace: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub root: String,
    pub image_count: u64,
    pub db_path: String,
    pub schema_version: i64,
    pub scanned_at: i64,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentWorkspaceInfo {
    pub path: String,
    pub last_opened: i64,
    pub pinned: bool,
    pub exists: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageDetail {
    pub id: i64,
    pub rel_path: String,
    pub file_size: i64,
    pub mtime_ns: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub format: String,
    pub metadata_source: Option<String>,
    pub parse_status: String,
    pub parse_error: Option<String>,
    pub positive_prompt: Option<String>,
    pub negative_prompt: Option<String>,
    pub positive_tokens: Vec<prompt::tokenize::PromptToken>,
    pub negative_tokens: Vec<prompt::tokenize::PromptToken>,
    pub positive_tokens_truncated: bool,
    pub negative_tokens_truncated: bool,
    pub model_name: Option<String>,
    pub loras: Option<String>,
    pub sampler: Option<String>,
    pub steps: Option<i64>,
    pub cfg: Option<f64>,
    pub seed: Option<i64>,
    pub has_prompt_json: bool,
    pub has_workflow_json: bool,
    pub has_raw_text: bool,
    pub indexed_at: Option<i64>,
    pub stars: Option<i64>,
    pub tags: Vec<organize::TagRef>,
    pub favorite: bool,
    pub album_ids: Vec<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAsset {
    pub kind: String,
    pub text: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteFailure {
    pub id: i64,
    pub rel_path: String,
    pub error: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteResult {
    pub deleted: u64,
    pub failed: Vec<DeleteFailure>,
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    let settings = state.settings.lock().expect("settings lock");
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        mode: match state.paths.mode {
            Mode::Portable => "portable",
            Mode::Installed => "installed",
        }
        .to_string(),
        data_dir: state.paths.data_dir.display().to_string(),
        log_dir: state.paths.log_dir.display().to_string(),
        webview_data_dir: state.paths.webview_data_dir.display().to_string(),
        settings_file: state.paths.settings_file.display().to_string(),
        protocol_base: state.paths.protocol_base.to_string(),
        last_workspace: settings.last_workspace.clone(),
        warning: state.paths.warning.clone(),
        thumb_cache_limit_mb: settings.thumb_cache_limit_mb,
        watch_workspace: settings.watch_workspace,
    }
}

#[tauri::command]
pub fn get_recent_workspaces(state: State<'_, AppState>) -> Vec<RecentWorkspaceInfo> {
    let settings = state.settings.lock().expect("settings lock");
    recent_infos(&settings)
}

#[tauri::command]
pub fn remove_recent_workspace(
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<RecentWorkspaceInfo>, String> {
    let mut settings = state.settings.lock().expect("settings lock");
    settings.remove_recent(&path);
    settings::save(&state.paths.settings_file, &settings).map_err(|error| error.to_string())?;
    Ok(recent_infos(&settings))
}

#[tauri::command]
pub fn set_recent_workspace_pinned(
    state: State<'_, AppState>,
    path: String,
    pinned: bool,
) -> Result<Vec<RecentWorkspaceInfo>, String> {
    let mut settings = state.settings.lock().expect("settings lock");
    settings.set_pinned(&path, pinned);
    settings::save(&state.paths.settings_file, &settings).map_err(|error| error.to_string())?;
    Ok(recent_infos(&settings))
}

fn recent_infos(settings: &Settings) -> Vec<RecentWorkspaceInfo> {
    settings
        .recent_sorted()
        .into_iter()
        .map(|entry| RecentWorkspaceInfo {
            exists: Path::new(&entry.path).is_dir(),
            path: entry.path,
            last_opened: entry.last_opened,
            pinned: entry.pinned,
        })
        .collect()
}

#[tauri::command]
pub async fn get_workspace_state(app: AppHandle) -> Result<Option<WorkspaceInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        get_workspace_state_impl(state)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn get_workspace_state_impl(state: State<'_, AppState>) -> Result<Option<WorkspaceInfo>, String> {
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| "工作区状态锁已损坏".to_string())?;
    match workspace.as_ref() {
        Some(workspace) => workspace_info(workspace)
            .map(Some)
            .map_err(|error| error.to_string()),
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn open_workspace(app: AppHandle, path: String) -> Result<WorkspaceInfo, String> {
    tauri::async_runtime::spawn_blocking(move || open_workspace_impl(&app, PathBuf::from(path)))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn rescan_workspace(app: AppHandle) -> Result<WorkspaceInfo, String> {
    tauri::async_runtime::spawn_blocking(move || rescan_current_impl(&app))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn rebuild_index(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || rebuild_index_impl(&app))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_cache_stats(app: AppHandle) -> Result<CacheStats, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        get_cache_stats_impl(state)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn get_cache_stats_impl(state: State<'_, AppState>) -> Result<CacheStats, String> {
    let limit = state
        .settings
        .lock()
        .map(|settings| settings.thumb_cache_limit_mb)
        .unwrap_or(settings::DEFAULT_THUMB_CACHE_LIMIT_MB)
        .saturating_mul(1024 * 1024);
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| "工作区状态锁已损坏".to_string())?;
    let Some(workspace) = workspace.as_ref() else {
        return Ok(CacheStats {
            limit_bytes: limit,
            ..CacheStats::default()
        });
    };
    cache_stats_for(&state, workspace, limit)
}

fn cache_stats_for(
    state: &AppState,
    workspace: &Workspace,
    limit: u64,
) -> Result<CacheStats, String> {
    let db_bytes = std::fs::metadata(&workspace.db_path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if let Some((thumb_count, thumb_bytes)) = state.thumbs.stats() {
        return Ok(CacheStats {
            thumb_count,
            thumb_bytes,
            db_bytes,
            limit_bytes: limit,
        });
    }
    thumbs::cache_stats(&workspace.root, &workspace.db_path, limit)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn clear_cache(app: AppHandle) -> Result<CacheStats, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        clear_cache_impl(state)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn clear_cache_impl(state: State<'_, AppState>) -> Result<CacheStats, String> {
    let limit = state
        .settings
        .lock()
        .map(|settings| settings.thumb_cache_limit_mb)
        .unwrap_or(settings::DEFAULT_THUMB_CACHE_LIMIT_MB)
        .saturating_mul(1024 * 1024);
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| "工作区状态锁已损坏".to_string())?;
    let Some(workspace) = workspace.as_ref() else {
        return Ok(CacheStats {
            limit_bytes: limit,
            ..CacheStats::default()
        });
    };
    thumbs::clear_cache(&workspace.root).map_err(|error| error.to_string())?;
    state.thumbs.clear();
    crate::diff::clear_cache(&workspace.root).map_err(|error| error.to_string())?;
    cache_stats_for(&state, workspace, limit)
}

#[tauri::command]
pub async fn set_cache_limit(
    state: State<'_, AppState>,
    limit_mb: u64,
) -> Result<CacheStats, String> {
    let limit_mb = limit_mb.clamp(64, 102_400);
    {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "设置锁已损坏".to_string())?;
        settings.thumb_cache_limit_mb = limit_mb;
        settings::save(&state.paths.settings_file, &settings).map_err(|error| error.to_string())?;
    }
    let limit = limit_mb.saturating_mul(1024 * 1024);
    let has_workspace = state
        .workspace
        .lock()
        .map(|workspace| workspace.is_some())
        .unwrap_or(false);
    if !has_workspace {
        return Ok(CacheStats {
            limit_bytes: limit,
            ..CacheStats::default()
        });
    }

    let service = state.thumbs.clone();
    match tauri::async_runtime::spawn_blocking(move || service.evict_blocking(limit)).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!(%error, "thumbnail cache eviction failed"),
        Err(error) => tracing::warn!(%error, "thumbnail cache eviction task failed"),
    }

    let workspace = state
        .workspace
        .lock()
        .map_err(|_| "工作区状态锁已损坏".to_string())?;
    let Some(workspace) = workspace.as_ref() else {
        return Ok(CacheStats {
            limit_bytes: limit,
            ..CacheStats::default()
        });
    };
    cache_stats_for(&state, workspace, limit)
}

#[tauri::command]
pub fn set_watch_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<bool, String> {
    {
        let mut settings = state
            .settings
            .lock()
            .map_err(|_| "设置锁已损坏".to_string())?;
        settings.watch_workspace = enabled;
        settings::save(&state.paths.settings_file, &settings).map_err(|error| error.to_string())?;
    }
    if enabled {
        let root = {
            let workspace = state
                .workspace
                .lock()
                .map_err(|_| "工作区状态锁已损坏".to_string())?;
            workspace.as_ref().map(|workspace| workspace.root.clone())
        };
        if let Some(root) = root {
            state
                .watcher
                .start(app, root)
                .map_err(|error| error.to_string())?;
        }
    } else {
        state.watcher.stop();
    }
    Ok(enabled)
}

#[tauri::command]
pub async fn delete_images(
    app: AppHandle,
    ids: Vec<i64>,
    permanent: bool,
) -> Result<DeleteResult, String> {
    tauri::async_runtime::spawn_blocking(move || delete_images_impl(&app, ids, permanent))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn search_images(app: AppHandle, params: SearchParams) -> Result<SearchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        search_images_impl(state, params)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn search_images_impl(
    state: State<'_, AppState>,
    params: SearchParams,
) -> Result<SearchResult, String> {
    let params = SearchParams {
        model: params.model.filter(|value| !value.is_empty()),
        sampler: params.sampler.filter(|value| !value.is_empty()),
        limit: params.limit.clamp(1, 500),
        ..params
    };
    match state.with_read_opt(|connection, _| query::search(connection, &params)) {
        Ok(Some(result)) => Ok(result),
        Ok(None) => Ok(SearchResult {
            items: Vec::new(),
            total: 0,
            warnings: Vec::new(),
            next_cursor: None,
        }),
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
pub async fn list_image_ids(app: AppHandle, params: SearchParams) -> Result<Vec<i64>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        list_image_ids_impl(state, params)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn list_image_ids_impl(
    state: State<'_, AppState>,
    params: SearchParams,
) -> Result<Vec<i64>, String> {
    let params = SearchParams {
        model: params.model.filter(|value| !value.is_empty()),
        sampler: params.sampler.filter(|value| !value.is_empty()),
        ..params
    };
    match state.with_read_opt(|connection, _| query::list_ids(connection, &params)) {
        Ok(Some(ids)) => Ok(ids),
        Ok(None) => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
pub async fn get_filter_options(app: AppHandle) -> Result<FilterOptions, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        get_filter_options_impl(state)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn get_filter_options_impl(state: State<'_, AppState>) -> Result<FilterOptions, String> {
    let result = state.with_read_opt(|connection, root| {
        let facets_key = stats::filter_facets_key(root);
        let facets = match state.stats.get_filter_facets(&facets_key) {
            Some(cached) => cached,
            None => {
                let facets = query::filter_facets(connection)?;
                state.stats.set_filter_facets(facets_key, facets.clone());
                facets
            }
        };
        let counts_key = stats::filter_ratings_key(root);
        let counts = match state.stats.get_rating_counts(&counts_key) {
            Some(cached) => cached,
            None => {
                let counts = query::rating_counts(connection)?;
                state.stats.set_rating_counts(counts_key, counts.clone());
                counts
            }
        };
        Ok(FilterOptions::from_parts(facets, counts))
    });
    match result {
        Ok(Some(options)) => Ok(options),
        Ok(None) => Ok(FilterOptions::default()),
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
pub async fn list_prompt_groups(app: AppHandle, params: GroupParams) -> Result<GroupPage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        list_prompt_groups_impl(state, params)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn list_prompt_groups_impl(
    state: State<'_, AppState>,
    params: GroupParams,
) -> Result<GroupPage, String> {
    let result = state.with_read_opt(|connection, root| {
        let key = stats::groups_total_key(root, params.multi_seed);
        let total = match state.stats.get_group_total(&key) {
            Some(total) => total,
            None => {
                let total = groups::count_total(connection, params.multi_seed)?;
                state.stats.set_group_total(key, total);
                total
            }
        };
        groups::list_with_total(connection, &params, total)
    });
    match result {
        Ok(Some(page)) => Ok(page),
        Ok(None) => Ok(GroupPage {
            items: Vec::new(),
            total: 0,
        }),
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
pub async fn set_rating(
    app: AppHandle,
    id: i64,
    stars: u8,
) -> Result<ratings::RatingResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let workspace = state
            .workspace
            .lock()
            .map_err(|_| "工作区状态锁已损坏".to_string())?;
        let Some(workspace) = workspace.as_ref() else {
            return Err("尚未打开工作目录".to_string());
        };
        let result = ratings::set(&workspace.db, id, stars).map_err(|error| error.to_string())?;
        let entry = ratings::JournalEntry::from(&result);
        state
            .rating_snapshot
            .record(&workspace.root, &workspace.db_path, &[entry]);
        Ok(result)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn clear_rating(app: AppHandle, id: i64) -> Result<ratings::RatingResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let workspace = state
            .workspace
            .lock()
            .map_err(|_| "工作区状态锁已损坏".to_string())?;
        let Some(workspace) = workspace.as_ref() else {
            return Err("尚未打开工作目录".to_string());
        };
        let result = ratings::clear(&workspace.db, id).map_err(|error| error.to_string())?;
        let entry = ratings::JournalEntry::from(&result);
        state
            .rating_snapshot
            .record(&workspace.root, &workspace.db_path, &[entry]);
        Ok(result)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn get_image_detail(app: AppHandle, id: i64) -> Result<ImageDetail, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        get_image_detail_impl(state, id)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn tokenize_prompt_preview(text: &str) -> (Vec<prompt::tokenize::PromptToken>, bool) {
    let mut chars = text.chars();
    let preview: String = chars.by_ref().take(PROMPT_TOKEN_LIMIT_CHARS).collect();
    let truncated = chars.next().is_some();
    (prompt::tokenize::tokenize_spans(&preview), truncated)
}

fn get_image_detail_impl(state: State<'_, AppState>, id: i64) -> Result<ImageDetail, String> {
    state
        .with_read(|connection, _| {
            let mut detail = connection
                .prepare_cached(
                    "SELECT i.id, i.rel_path, i.file_size, i.mtime_ns, i.width, i.height,
                        i.format, i.parse_status, i.parse_error, i.positive_prompt,
                        i.negative_prompt, i.model_name, i.loras, i.sampler, i.steps,
                        i.cfg, i.seed, i.indexed_at,
                        a.prompt_json IS NOT NULL, a.workflow_json IS NOT NULL,
                        a.raw_text IS NOT NULL,
                        (SELECT stars FROM image_rating WHERE rel_path = i.rel_path),
                        i.metadata_source
                 FROM image i
                 LEFT JOIN image_asset a ON a.image_id = i.id
                 WHERE i.id = ?1 AND i.deleted_at IS NULL",
                )?
                .query_row([id], |row| {
                    Ok(ImageDetail {
                        id: row.get(0)?,
                        rel_path: row.get(1)?,
                        file_size: row.get(2)?,
                        mtime_ns: row.get(3)?,
                        width: row.get(4)?,
                        height: row.get(5)?,
                        format: row.get(6)?,
                        metadata_source: row.get(22)?,
                        parse_status: row.get(7)?,
                        parse_error: row.get(8)?,
                        positive_prompt: row.get(9)?,
                        negative_prompt: row.get(10)?,
                        positive_tokens: Vec::new(),
                        negative_tokens: Vec::new(),
                        positive_tokens_truncated: false,
                        negative_tokens_truncated: false,
                        model_name: row.get(11)?,
                        loras: row.get(12)?,
                        sampler: row.get(13)?,
                        steps: row.get(14)?,
                        cfg: row.get(15)?,
                        seed: row.get(16)?,
                        indexed_at: row.get(17)?,
                        has_prompt_json: row.get(18)?,
                        has_workflow_json: row.get(19)?,
                        has_raw_text: row.get(20)?,
                        stars: row.get(21)?,
                        tags: Vec::new(),
                        favorite: false,
                        album_ids: Vec::new(),
                    })
                })?;
            if let Some(text) = detail.positive_prompt.as_deref() {
                let (tokens, truncated) = tokenize_prompt_preview(text);
                detail.positive_tokens = tokens;
                detail.positive_tokens_truncated = truncated;
            }
            if let Some(text) = detail.negative_prompt.as_deref() {
                let (tokens, truncated) = tokenize_prompt_preview(text);
                detail.negative_tokens = tokens;
                detail.negative_tokens_truncated = truncated;
            }
            match organize::image_organize_by_rel_path(connection, &detail.rel_path) {
                Ok(organize) => {
                    detail.tags = organize.tags;
                    detail.favorite = organize.favorite;
                    detail.album_ids = organize.album_ids;
                }
                Err(error) => tracing::warn!(%error, "image organize lookup failed"),
            }
            Ok(detail)
        })
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_image_asset(app: AppHandle, id: i64, kind: String) -> Result<ImageAsset, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        get_image_asset_impl(state, id, &kind)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn get_image_asset_impl(
    state: State<'_, AppState>,
    id: i64,
    kind: &str,
) -> Result<ImageAsset, String> {
    let column = match kind {
        "prompt" => "prompt_json",
        "workflow" => "workflow_json",
        "raw" => "raw_text",
        _ => return Err(format!("未知的资源类型: {kind}")),
    };
    let query = format!("SELECT {column} FROM image_asset WHERE image_id = ?1");
    let blob: Option<Vec<u8>> = state
        .with_read(|connection, _| {
            connection
                .query_row(&query, [id], |row| row.get(0))
                .map_err(Into::into)
        })
        .map_err(|error| error.to_string())?;
    let text = blob
        .map(|blob| writer::decompress(&blob))
        .transpose()
        .map_err(|error| error.to_string())?
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    Ok(ImageAsset {
        kind: kind.to_string(),
        text,
    })
}

#[tauri::command]
pub fn get_index_progress(state: State<'_, AppState>) -> IndexProgress {
    state.indexer.progress()
}

#[tauri::command]
pub async fn cancel_indexing(app: AppHandle) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        app.state::<AppState>().indexer.stop();
    })
    .await;
}

pub fn acquire_workspace_lock(pixtrace_dir: &Path) -> anyhow::Result<std::fs::File> {
    std::fs::create_dir_all(pixtrace_dir).with_context(|| {
        format!(
            "工作目录不可写，无法创建 .pixtrace: {}",
            pixtrace_dir.display()
        )
    })?;
    let lock_path = pixtrace_dir.join("workspace.lock");
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("创建工作目录锁失败: {}", lock_path.display()))?;
    lock_file.try_lock_exclusive().map_err(|_| {
        anyhow::anyhow!("工作目录已被另一个 PixTrace 实例打开。请先关闭该实例，或选择其他目录。")
    })?;
    let owner = format!("pid={}\nstarted_at={}\n", std::process::id(), now_secs());
    if let Err(error) = std::fs::write(pixtrace_dir.join("workspace.owner"), owner) {
        tracing::warn!(%error, "workspace owner info write failed");
    }
    Ok(lock_file)
}

fn resolve_for_delete(root: &Path, rel_path: &str) -> Option<PathBuf> {
    let relative = Path::new(rel_path);
    if relative.is_absolute() {
        return None;
    }
    let mut path = root.to_path_buf();
    for component in relative.components() {
        match component {
            Component::Normal(part) => path.push(part),
            _ => return None,
        }
    }
    let canonical_root = root.canonicalize().ok()?;
    let parent = path.parent()?.canonicalize().ok()?;
    parent.starts_with(&canonical_root).then_some(path)
}

fn delete_images_impl(
    app: &AppHandle,
    mut ids: Vec<i64>,
    permanent: bool,
) -> anyhow::Result<DeleteResult> {
    ids.sort_unstable();
    ids.dedup();

    let state = app.state::<AppState>();
    let _guard = state
        .rescan_lock
        .lock()
        .map_err(|_| anyhow::anyhow!("索引任务锁已损坏"))?;
    state.indexer.stop();

    let (root, targets) = {
        let workspace = state
            .workspace
            .lock()
            .map_err(|_| anyhow::anyhow!("工作区状态锁已损坏"))?;
        let Some(workspace) = workspace.as_ref() else {
            anyhow::bail!("尚未打开工作目录");
        };
        let mut targets = Vec::with_capacity(ids.len());
        let mut select = workspace
            .db
            .prepare_cached("SELECT rel_path FROM image WHERE id = ?1 AND deleted_at IS NULL")?;
        for id in ids {
            let rel_path = select
                .query_row([id], |row| row.get::<_, String>(0))
                .optional()?;
            if let Some(rel_path) = rel_path {
                targets.push((id, rel_path));
            }
        }
        drop(select);
        (workspace.root.clone(), targets)
    };

    let mut deleted_ids = Vec::new();
    let mut failed = Vec::new();
    for (id, rel_path) in targets {
        let Some(path) = resolve_for_delete(&root, &rel_path) else {
            failed.push(DeleteFailure {
                id,
                rel_path,
                error: "文件不存在或路径无效".to_string(),
            });
            continue;
        };
        let result = if !path.exists() {
            Ok(())
        } else if permanent {
            std::fs::remove_file(&path).map_err(|error| error.to_string())
        } else {
            trash::delete(&path).map_err(|error| error.to_string())
        };
        match result {
            Ok(()) => deleted_ids.push(id),
            Err(error) => failed.push(DeleteFailure {
                id,
                rel_path,
                error,
            }),
        }
    }

    let deleted = deleted_ids.len() as u64;
    let (info, root, db_path, pending) = {
        let mut workspace = state
            .workspace
            .lock()
            .map_err(|_| anyhow::anyhow!("工作区状态锁已损坏"))?;
        let Some(workspace) = workspace.as_mut() else {
            anyhow::bail!("尚未打开工作目录");
        };
        if !deleted_ids.is_empty() {
            let now = now_secs();
            let tx = workspace.db.transaction()?;
            {
                let mut update = tx.prepare_cached(
                    "UPDATE image SET deleted_at = ?1 WHERE id = ?2 AND deleted_at IS NULL",
                )?;
                let mut delete_fts = tx.prepare_cached("DELETE FROM image_fts WHERE rowid = ?1")?;
                for id in &deleted_ids {
                    update.execute(rusqlite::params![now, id])?;
                    delete_fts.execute([id])?;
                }
            }
            tx.execute(
                "INSERT INTO meta(key, value) VALUES('last_scan_at', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![now.to_string()],
            )?;
            tx.commit()?;
        }
        let pending: i64 = workspace.db.query_row(
            "SELECT COUNT(*) FROM image
             WHERE parse_status = 'pending' AND deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        (
            workspace_info(workspace)?,
            workspace.root.clone(),
            workspace.db_path.clone(),
            pending,
        )
    };

    if pending > 0 {
        state.indexer.start(app.clone(), root, db_path);
    }
    if deleted > 0 {
        state.fingerprint.bump_revision();
        crate::revision::bump_image();
        if let Err(error) = app.emit("workspace:changed", &info) {
            tracing::warn!(%error, "workspace change event failed");
        }
        if let Err(error) = app.emit("index:changed", ()) {
            tracing::warn!(%error, "index change event failed");
        }
    }
    Ok(DeleteResult { deleted, failed })
}

fn open_workspace_impl(app: &AppHandle, path: PathBuf) -> anyhow::Result<WorkspaceInfo> {
    let root = path
        .canonicalize()
        .with_context(|| format!("工作目录不存在: {}", path.display()))?;
    if !root.is_dir() {
        anyhow::bail!("不是目录: {}", root.display());
    }

    {
        let state = app.state::<AppState>();
        let same_root = {
            let workspace = state
                .workspace
                .lock()
                .map_err(|_| anyhow::anyhow!("工作区状态锁已损坏"))?;
            workspace
                .as_ref()
                .is_some_and(|workspace| workspace.root == root)
        };
        if same_root {
            return rescan_current_impl(app);
        }
    }

    let state = app.state::<AppState>();
    state.rating_snapshot.flush();
    state.organize_snapshots.flush();
    state.batch.clear_undo();
    state.batch.stop();
    state.fingerprint.stop();
    state.watcher.stop();
    state.indexer.stop();
    let result = open_workspace_after_root(app, root);
    if result.is_err() {
        restart_workspace_services(app);
    }
    result
}

fn open_workspace_after_root(app: &AppHandle, root: PathBuf) -> anyhow::Result<WorkspaceInfo> {
    let state = app.state::<AppState>();
    let _rescan_guard = state
        .rescan_lock
        .lock()
        .map_err(|_| anyhow::anyhow!("索引任务锁已损坏"))?;

    let pixtrace_dir = root.join(".pixtrace");
    let lock_file = acquire_workspace_lock(&pixtrace_dir)?;

    let db_path = pixtrace_dir.join("index.db");
    let mut conn = db::open(&db_path)?;
    let summary = scanner::scan(&root, &mut conn)?;
    match ratings::restore(&mut conn, &root) {
        Ok(restored) if restored > 0 => {
            tracing::info!(restored, "ratings restored from snapshot");
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "rating snapshot restore failed"),
    }
    if let Err(error) = ratings::export(&conn, &root) {
        tracing::warn!(%error, "rating snapshot export failed");
    }
    match organize::restore(&mut conn, &root) {
        Ok(()) => {}
        Err(error) => tracing::warn!(%error, "organize snapshot restore failed"),
    }
    if let Err(error) = organize::export_all(&conn, &root) {
        tracing::warn!(%error, "organize snapshot export failed");
    }

    let stored_parser: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'parser_version'",
            [],
            |row| row.get(0),
        )
        .ok();
    if stored_parser.as_deref() != Some(prompt::PARSER_VERSION) {
        let changed = conn.execute(
            "UPDATE image SET parse_status = 'pending' WHERE deleted_at IS NULL",
            [],
        )?;
        conn.execute(
            "INSERT INTO meta(key, value) VALUES('parser_version', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![prompt::PARSER_VERSION],
        )?;
        if changed > 0 {
            crate::revision::bump_image();
        }
    }

    let now = now_secs();
    conn.execute(
        "INSERT INTO meta(key, value) VALUES('workdir_root', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![display_path(&root)],
    )?;
    conn.execute(
        "INSERT INTO meta(key, value) VALUES('last_scan_at', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![now.to_string()],
    )?;

    let mut info = WorkspaceInfo {
        root: display_path(&root),
        image_count: summary.image_count,
        db_path: db_path.display().to_string(),
        schema_version: db::schema_version(&conn)?,
        scanned_at: now,
        warning: workspace_warning(&root),
    };

    {
        let mut settings = state.settings.lock().expect("settings lock");
        settings.remember_workspace(&info.root, now);
        let _ = settings::save(&state.paths.settings_file, &settings);
    }
    let watch_enabled = state
        .settings
        .lock()
        .map(|settings| settings.watch_workspace)
        .unwrap_or(true);

    *state.workspace.lock().expect("workspace lock") = Some(Workspace {
        root: root.clone(),
        db_path: db_path.clone(),
        db: conn,
        _lock: lock_file,
    });
    state.read_pool.reset(&db_path);
    crate::protocol::clear_root_cache();
    state.workspace_generation.fetch_add(1, Ordering::SeqCst);
    state.fingerprint.bump_revision();
    let thumb_limit = state
        .settings
        .lock()
        .map(|settings| settings.thumb_cache_limit_mb)
        .unwrap_or(settings::DEFAULT_THUMB_CACHE_LIMIT_MB)
        .saturating_mul(1024 * 1024);
    state.thumbs.reset(&root, thumb_limit);
    state.indexer.start(app.clone(), root.clone(), db_path);
    if watch_enabled {
        if let Err(error) = state.watcher.start(app.clone(), root) {
            tracing::warn!(%error, "workspace watcher failed to start");
            info.warning = merge_warning(
                info.warning,
                Some("文件监听启动失败，可使用“重新扫描”手动刷新。".to_string()),
            );
        }
    }

    tracing::info!(
        images = info.image_count,
        changed = summary.changed,
        deleted = summary.deleted,
        "workspace opened"
    );
    Ok(info)
}

fn restart_workspace_services(app: &AppHandle) {
    let state = app.state::<AppState>();
    let target = {
        match state.workspace.lock() {
            Ok(workspace) => workspace
                .as_ref()
                .map(|workspace| (workspace.root.clone(), workspace.db_path.clone())),
            Err(_) => None,
        }
    };
    let Some((root, db_path)) = target else {
        return;
    };
    state.indexer.start(app.clone(), root.clone(), db_path);
    let watch_enabled = state
        .settings
        .lock()
        .map(|settings| settings.watch_workspace)
        .unwrap_or(true);
    if watch_enabled {
        if let Err(error) = state.watcher.start(app.clone(), root) {
            tracing::warn!(%error, "failed to restart workspace services");
        }
    }
}

pub fn rescan_current(app: &AppHandle) -> anyhow::Result<WorkspaceInfo> {
    rescan_current_impl(app)
}

/// 只对监听器报告的路径做增量对账；目录会递归处理，缺失路径按文件/目录删除。
pub fn rescan_paths(app: &AppHandle, paths: Vec<PathBuf>) -> anyhow::Result<WorkspaceInfo> {
    rescan_with(app, |root, conn| scanner::scan_paths(root, conn, &paths))
}

fn rescan_current_impl(app: &AppHandle) -> anyhow::Result<WorkspaceInfo> {
    rescan_with(app, scanner::scan)
}

fn rescan_with<F>(app: &AppHandle, scan: F) -> anyhow::Result<WorkspaceInfo>
where
    F: FnOnce(&Path, &mut Connection) -> anyhow::Result<scanner::ScanSummary>,
{
    let state = app.state::<AppState>();
    let _guard = state
        .rescan_lock
        .lock()
        .map_err(|_| anyhow::anyhow!("索引任务锁已损坏"))?;
    state.indexer.stop();

    let (root, db_path) = {
        let workspace = state
            .workspace
            .lock()
            .map_err(|_| anyhow::anyhow!("工作区状态锁已损坏"))?;
        let Some(workspace) = workspace.as_ref() else {
            anyhow::bail!("尚未打开工作目录");
        };
        (workspace.root.clone(), workspace.db_path.clone())
    };
    let generation = state.workspace_generation();
    let mut conn = db::open(&db_path)?;
    let summary = scan(&root, &mut conn)?;
    let now = now_secs();
    conn.execute(
        "INSERT INTO meta(key, value) VALUES('last_scan_at', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![now.to_string()],
    )?;
    let pending: i64 = conn.query_row(
        "SELECT COUNT(*) FROM image
         WHERE parse_status = 'pending' AND deleted_at IS NULL",
        [],
        |row| row.get(0),
    )?;
    let info = workspace_info_from(&conn, &root, &db_path)?;
    let needs_index = summary.changed > 0 || summary.deleted > 0 || pending > 0;
    drop(conn);

    if state.workspace_generation() != generation {
        anyhow::bail!("工作区已切换，扫描结果已丢弃");
    }
    if summary.changed > 0 || summary.deleted > 0 {
        state.fingerprint.bump_revision();
    }
    if needs_index {
        state.indexer.start(app.clone(), root, db_path);
    }
    if let Err(error) = app.emit("workspace:changed", &info) {
        tracing::warn!(%error, "workspace change event failed");
    }
    Ok(info)
}

fn rebuild_index_impl(app: &AppHandle) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    let _guard = state
        .rescan_lock
        .lock()
        .map_err(|_| anyhow::anyhow!("索引任务锁已损坏"))?;
    state.indexer.stop();
    let (root, db_path) = {
        let workspace = state
            .workspace
            .lock()
            .map_err(|_| anyhow::anyhow!("工作区状态锁已损坏"))?;
        let Some(workspace) = workspace.as_ref() else {
            anyhow::bail!("尚未打开工作目录");
        };
        workspace.db.execute(
            "UPDATE image SET parse_status = 'pending' WHERE deleted_at IS NULL",
            [],
        )?;
        workspace.db.execute("DELETE FROM image_fts", [])?;
        crate::revision::bump_image();
        (workspace.root.clone(), workspace.db_path.clone())
    };
    state.indexer.start(app.clone(), root, db_path);
    Ok(())
}

pub(crate) fn workspace_info(workspace: &Workspace) -> anyhow::Result<WorkspaceInfo> {
    workspace_info_from(&workspace.db, &workspace.root, &workspace.db_path)
}

pub(crate) fn workspace_info_from(
    connection: &Connection,
    root: &Path,
    db_path: &Path,
) -> anyhow::Result<WorkspaceInfo> {
    let scanned_at = connection
        .query_row(
            "SELECT value FROM meta WHERE key = 'last_scan_at'",
            [],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    Ok(WorkspaceInfo {
        root: display_path(root),
        image_count: scanner::count_images(connection)?,
        db_path: db_path.display().to_string(),
        schema_version: db::schema_version(connection)?,
        scanned_at,
        warning: workspace_warning(root),
    })
}

fn workspace_warning(root: &std::path::Path) -> Option<String> {
    let text = display_path(root);
    if text.starts_with(r"\\") {
        Some("当前工作目录位于网络路径，文件监听可能不可靠；可使用“重新扫描”手动刷新。".to_string())
    } else {
        None
    }
}

fn merge_warning(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) => Some(format!("{first} {second}")),
        (Some(first), None) => Some(first),
        (None, Some(second)) => Some(second),
        (None, None) => None,
    }
}

fn display_path(path: &std::path::Path) -> String {
    let text = path.display().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{merge_warning, resolve_for_delete, workspace_warning};
    use std::path::Path;

    #[test]
    fn delete_paths_stay_inside_workspace() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("nested")).unwrap();
        std::fs::write(dir.path().join("nested").join("a.png"), b"x").unwrap();

        let resolved = resolve_for_delete(dir.path(), "nested/a.png").unwrap();
        assert_eq!(resolved, dir.path().join("nested").join("a.png"));
        assert!(resolve_for_delete(dir.path(), "../outside.png").is_none());
        assert!(resolve_for_delete(dir.path(), "/absolute.png").is_none());
    }

    #[test]
    fn delete_paths_allow_missing_files_in_existing_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let resolved = resolve_for_delete(dir.path(), "missing.png").unwrap();
        assert!(!resolved.exists());
    }

    #[test]
    fn network_paths_receive_warning() {
        let warning = workspace_warning(Path::new(r"\\server\share\outputs"));
        assert!(warning.unwrap().contains("网络路径"));
    }

    #[test]
    fn local_paths_have_no_warning() {
        assert!(workspace_warning(Path::new(r"C:\outputs")).is_none());
    }

    #[test]
    fn warnings_are_merged_without_duplicates() {
        assert_eq!(merge_warning(None, None), None);
        assert_eq!(merge_warning(Some("a".into()), None).as_deref(), Some("a"));
        assert_eq!(
            merge_warning(Some("a".into()), Some("b".into())).as_deref(),
            Some("a b")
        );
    }
}

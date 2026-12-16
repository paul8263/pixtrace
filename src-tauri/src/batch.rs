use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::{workspace_info, workspace_info_from, AppState};
use crate::index::db;
use crate::index::query::{self, SearchParams};
use crate::organize;
use crate::ratings;

const CHUNK_SIZE: usize = 1000;

/// 批量任务使用独立的数据库连接，文件删除/移动等慢操作不再长期持有工作区写锁。
struct BatchWorkspace {
    root: PathBuf,
    db_path: PathBuf,
    db: Connection,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum BatchTarget {
    Ids {
        ids: Vec<i64>,
    },
    Query {
        params: Box<SearchParams>,
        #[serde(default)]
        exclude_ids: Vec<i64>,
    },
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BatchProgress {
    pub running: bool,
    pub phase: String,
    pub total: u64,
    pub done: u64,
    pub failed: u64,
    pub canceled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFailure {
    pub id: i64,
    pub rel_path: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    pub applied: u64,
    pub failed: Vec<BatchFailure>,
    pub canceled: bool,
    pub undo_available: bool,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenamePreviewItem {
    pub id: i64,
    pub rel_path: String,
    pub new_rel_path: String,
    pub conflict: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenamePreview {
    pub total: u64,
    pub conflicts: u64,
    pub items: Vec<RenamePreviewItem>,
}

#[derive(Debug, Clone)]
struct ImageRef {
    id: i64,
    rel_path: String,
}

#[derive(Debug)]
struct PathMove {
    from_rel: String,
    to_rel: String,
}

#[derive(Debug)]
enum UndoAction {
    Ratings(Vec<(String, Option<u8>)>),
    Tags(Vec<(String, Vec<i64>)>),
    Favorites(Vec<(String, bool)>),
    AlbumAdded {
        album_id: i64,
        rel_paths: Vec<String>,
    },
    AlbumRemoved {
        album_id: i64,
        rel_paths: Vec<String>,
    },
    Trash {
        rel_paths: Vec<String>,
    },
    Paths(Vec<PathMove>),
}

#[derive(Debug)]
struct UndoEntry {
    label: String,
    action: UndoAction,
}

#[derive(Debug, Default)]
pub struct BatchService {
    progress: Arc<Mutex<BatchProgress>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    undo: Mutex<Option<UndoEntry>>,
}

impl BatchService {
    pub fn begin(&self) -> Option<Arc<AtomicBool>> {
        let mut slot = self.cancel.lock().ok()?;
        if slot.is_some() {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        *slot = Some(flag.clone());
        Some(flag)
    }

    pub fn finish(&self) {
        if let Ok(mut slot) = self.cancel.lock() {
            *slot = None;
        }
    }

    pub fn stop(&self) {
        if let Ok(slot) = self.cancel.lock() {
            if let Some(flag) = slot.as_ref() {
                flag.store(true, Ordering::Relaxed);
            }
        }
    }

    pub fn set_progress(&self, progress: BatchProgress) {
        if let Ok(mut slot) = self.progress.lock() {
            *slot = progress;
        }
    }

    pub fn progress(&self) -> BatchProgress {
        self.progress
            .lock()
            .map(|progress| progress.clone())
            .unwrap_or_default()
    }

    fn set_undo(&self, entry: UndoEntry) {
        if let Ok(mut slot) = self.undo.lock() {
            *slot = Some(entry);
        }
    }

    fn take_undo(&self) -> Option<UndoEntry> {
        self.undo.lock().ok()?.take()
    }

    pub fn clear_undo(&self) {
        if let Ok(mut slot) = self.undo.lock() {
            *slot = None;
        }
    }
}

#[tauri::command]
pub fn cancel_batch(state: State<'_, AppState>) {
    state.batch.stop();
}

#[tauri::command]
pub fn get_batch_progress(state: State<'_, AppState>) -> BatchProgress {
    state.batch.progress()
}

#[tauri::command]
pub async fn batch_set_rating(
    app: AppHandle,
    target: BatchTarget,
    stars: Option<u8>,
) -> Result<BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || batch_set_rating_impl(&app, target, stars))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn batch_set_tags(
    app: AppHandle,
    target: BatchTarget,
    add_tag_ids: Vec<i64>,
    remove_tag_ids: Vec<i64>,
) -> Result<BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        batch_set_tags_impl(&app, target, add_tag_ids, remove_tag_ids)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn batch_set_favorite(
    app: AppHandle,
    target: BatchTarget,
    favorite: bool,
) -> Result<BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || batch_set_favorite_impl(&app, target, favorite))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn batch_add_to_album(
    app: AppHandle,
    target: BatchTarget,
    album_id: i64,
) -> Result<BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || batch_album_impl(&app, target, album_id, true))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn batch_remove_from_album(
    app: AppHandle,
    target: BatchTarget,
    album_id: i64,
) -> Result<BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || batch_album_impl(&app, target, album_id, false))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn batch_delete(
    app: AppHandle,
    target: BatchTarget,
    permanent: bool,
) -> Result<BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || batch_delete_impl(&app, target, permanent))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn undo_last_batch(app: AppHandle) -> Result<BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || undo_last_batch_impl(&app))
        .await
        .map_err(|error| error.to_string())?
}

fn batch_set_rating_impl(
    app: &AppHandle,
    target: BatchTarget,
    stars: Option<u8>,
) -> Result<BatchResult, String> {
    if let Some(stars) = stars {
        if !(1..=5).contains(&stars) {
            return Err("评级必须为 1–5 星".to_string());
        }
    }
    run_batch(
        app,
        "批量评级",
        target,
        RevisionScope::Rating,
        |app, workspace, images, cancel| {
            let mut undo = Vec::with_capacity(images.len());
            let mut journal_entries = Vec::with_capacity(images.len());
            let mut applied = 0u64;
            let mut canceled = false;
            for chunk in images.chunks(CHUNK_SIZE) {
                if cancel.load(Ordering::Relaxed) {
                    canceled = true;
                    break;
                }
                let tx = workspace.db.unchecked_transaction()?;
                let now = now_secs();
                let previous_ratings = prefetch_ratings(&tx, chunk).map_err(string_error)?;
                {
                    let mut upsert = tx.prepare_cached(
                        "INSERT INTO image_rating(rel_path, stars, updated_at)
                         VALUES (?1, ?2, ?3)
                         ON CONFLICT(rel_path) DO UPDATE SET
                           stars = excluded.stars,
                           updated_at = excluded.updated_at",
                    )?;
                    let mut delete =
                        tx.prepare_cached("DELETE FROM image_rating WHERE rel_path = ?1")?;
                    for image in chunk {
                        let previous = previous_ratings.get(&image.rel_path).copied();
                        undo.push((
                            image.rel_path.clone(),
                            previous.and_then(|value| u8::try_from(value).ok()),
                        ));
                        if let Some(stars) = stars {
                            upsert
                                .execute(params![image.rel_path, stars, now])
                                .map_err(string_error)?;
                        } else {
                            delete.execute([&image.rel_path]).map_err(string_error)?;
                        }
                        journal_entries.push(ratings::JournalEntry {
                            rel_path: image.rel_path.clone(),
                            stars,
                            updated_at: now,
                        });
                        applied += 1;
                    }
                }
                tx.commit().map_err(string_error)?;
                if !journal_entries.is_empty() {
                    app.state::<AppState>().rating_snapshot.record(
                        &workspace.root,
                        &workspace.db_path,
                        &journal_entries,
                    );
                    journal_entries.clear();
                }
                update_progress(app, "批量评级", images.len() as u64, applied, 0, false);
            }
            Ok((
                applied,
                Vec::new(),
                canceled,
                Some(UndoAction::Ratings(undo)),
            ))
        },
    )
}

fn batch_set_tags_impl(
    app: &AppHandle,
    target: BatchTarget,
    add_tag_ids: Vec<i64>,
    remove_tag_ids: Vec<i64>,
) -> Result<BatchResult, String> {
    run_batch(
        app,
        "批量标签",
        target,
        RevisionScope::None,
        |app, workspace, images, cancel| {
            let mut add = existing_tag_ids(&workspace.db, &add_tag_ids)?;
            let remove = existing_tag_ids(&workspace.db, &remove_tag_ids)?;
            add.retain(|id| !remove.contains(id));
            let mut undo = Vec::with_capacity(images.len());
            let mut applied = 0u64;
            for chunk in images.chunks(CHUNK_SIZE) {
                if cancel.load(Ordering::Relaxed) {
                    return Ok((applied, Vec::new(), true, Some(UndoAction::Tags(undo))));
                }
                let tx = workspace.db.unchecked_transaction()?;
                let now = now_secs();
                let previous_tags = prefetch_image_tags(&tx, chunk).map_err(string_error)?;
                {
                    let mut delete = tx
                        .prepare_cached("DELETE FROM image_tag WHERE rel_path = ?1 AND tag_id = ?2")
                        .map_err(string_error)?;
                    let mut insert = tx
                        .prepare_cached(
                            "INSERT OR IGNORE INTO image_tag(rel_path, tag_id, created_at)
                             VALUES (?1, ?2, ?3)",
                        )
                        .map_err(string_error)?;
                    for image in chunk {
                        let previous = previous_tags
                            .get(&image.rel_path)
                            .cloned()
                            .unwrap_or_default();
                        undo.push((image.rel_path.clone(), previous));
                        for tag_id in &remove {
                            delete
                                .execute(params![image.rel_path, tag_id])
                                .map_err(string_error)?;
                        }
                        for tag_id in &add {
                            insert
                                .execute(params![image.rel_path, tag_id, now])
                                .map_err(string_error)?;
                        }
                        applied += 1;
                    }
                }
                tx.commit().map_err(string_error)?;
                update_progress(app, "批量标签", images.len() as u64, applied, 0, false);
            }
            organize::export_tags(&workspace.db, &workspace.root).map_err(string_error)?;
            Ok((applied, Vec::new(), false, Some(UndoAction::Tags(undo))))
        },
    )
}

fn batch_set_favorite_impl(
    app: &AppHandle,
    target: BatchTarget,
    favorite: bool,
) -> Result<BatchResult, String> {
    run_batch(
        app,
        "批量收藏",
        target,
        RevisionScope::None,
        |app, workspace, images, cancel| {
            let mut undo = Vec::with_capacity(images.len());
            let mut applied = 0u64;
            for chunk in images.chunks(CHUNK_SIZE) {
                if cancel.load(Ordering::Relaxed) {
                    return Ok((applied, Vec::new(), true, Some(UndoAction::Favorites(undo))));
                }
                let tx = workspace.db.unchecked_transaction()?;
                let now = now_secs();
                let previous_favorites = prefetch_favorites(&tx, chunk).map_err(string_error)?;
                {
                    let mut insert = tx
                        .prepare_cached(
                            "INSERT OR IGNORE INTO image_favorite(rel_path, created_at)
                             VALUES (?1, ?2)",
                        )
                        .map_err(string_error)?;
                    let mut delete =
                        tx.prepare_cached("DELETE FROM image_favorite WHERE rel_path = ?1")?;
                    for image in chunk {
                        let previous = previous_favorites.contains(&image.rel_path);
                        undo.push((image.rel_path.clone(), previous));
                        if favorite {
                            insert
                                .execute(params![image.rel_path, now])
                                .map_err(string_error)?;
                        } else {
                            delete.execute([&image.rel_path]).map_err(string_error)?;
                        }
                        applied += 1;
                    }
                }
                tx.commit().map_err(string_error)?;
                update_progress(app, "批量收藏", images.len() as u64, applied, 0, false);
            }
            organize::export_collections(&workspace.db, &workspace.root).map_err(string_error)?;
            Ok((
                applied,
                Vec::new(),
                false,
                Some(UndoAction::Favorites(undo)),
            ))
        },
    )
}

fn batch_album_impl(
    app: &AppHandle,
    target: BatchTarget,
    album_id: i64,
    add: bool,
) -> Result<BatchResult, String> {
    let label = if add {
        "批量加入相册"
    } else {
        "批量移出相册"
    };
    run_batch(
        app,
        label,
        target,
        RevisionScope::None,
        |app, workspace, images, cancel| {
            let album_exists = workspace
                .db
                .query_row("SELECT 1 FROM album WHERE id = ?1", [album_id], |_| Ok(()))
                .optional()
                .map_err(string_error)?
                .is_some();
            if !album_exists {
                bail!("相册不存在");
            }
            let mut undo = Vec::with_capacity(images.len());
            let mut applied = 0u64;
            for chunk in images.chunks(CHUNK_SIZE) {
                if cancel.load(Ordering::Relaxed) {
                    return Ok((
                        applied,
                        Vec::new(),
                        true,
                        Some(if add {
                            UndoAction::AlbumAdded {
                                album_id,
                                rel_paths: undo,
                            }
                        } else {
                            UndoAction::AlbumRemoved {
                                album_id,
                                rel_paths: undo,
                            }
                        }),
                    ));
                }
                let tx = workspace.db.unchecked_transaction()?;
                let now = now_secs();
                let previous_members =
                    prefetch_album_members(&tx, album_id, chunk).map_err(string_error)?;
                {
                    let mut insert = tx
                        .prepare_cached(
                            "INSERT OR IGNORE INTO album_image(album_id, rel_path, added_at)
                         VALUES (?1, ?2, ?3)",
                        )
                        .map_err(string_error)?;
                    let mut delete = tx
                        .prepare_cached(
                            "DELETE FROM album_image WHERE album_id = ?1 AND rel_path = ?2",
                        )
                        .map_err(string_error)?;
                    for image in chunk {
                        let previous = previous_members.contains(&image.rel_path);
                        if add != previous {
                            undo.push(image.rel_path.clone());
                        }
                        if add {
                            insert
                                .execute(params![album_id, image.rel_path, now])
                                .map_err(string_error)?;
                        } else {
                            delete
                                .execute(params![album_id, image.rel_path])
                                .map_err(string_error)?;
                        }
                        applied += 1;
                    }
                }
                tx.commit().map_err(string_error)?;
                update_progress(app, label, images.len() as u64, applied, 0, false);
            }
            organize::export_collections(&workspace.db, &workspace.root).map_err(string_error)?;
            let action = if add {
                UndoAction::AlbumAdded {
                    album_id,
                    rel_paths: undo,
                }
            } else {
                UndoAction::AlbumRemoved {
                    album_id,
                    rel_paths: undo,
                }
            };
            Ok((applied, Vec::new(), false, Some(action)))
        },
    )
}

#[derive(Clone, Copy)]
enum RevisionScope {
    None,
    Image,
    Rating,
}

const PREFETCH_CHUNK: usize = 500;

fn prefetch_ratings(conn: &Connection, images: &[ImageRef]) -> Result<HashMap<String, i64>> {
    let mut ratings = HashMap::new();
    for chunk in images.chunks(PREFETCH_CHUNK) {
        let sql = format!(
            "SELECT rel_path, stars FROM image_rating WHERE rel_path IN ({})",
            placeholders(chunk.len())
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let rows = statement.query_map(
            params_from_iter(chunk.iter().map(|image| image.rel_path.as_str())),
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )?;
        for row in rows {
            let (rel_path, stars) = row?;
            ratings.insert(rel_path, stars);
        }
    }
    Ok(ratings)
}

fn prefetch_favorites(conn: &Connection, images: &[ImageRef]) -> Result<HashSet<String>> {
    let mut favorites = HashSet::new();
    for chunk in images.chunks(PREFETCH_CHUNK) {
        let sql = format!(
            "SELECT rel_path FROM image_favorite WHERE rel_path IN ({})",
            placeholders(chunk.len())
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let rows = statement.query_map(
            params_from_iter(chunk.iter().map(|image| image.rel_path.as_str())),
            |row| row.get::<_, String>(0),
        )?;
        for row in rows {
            favorites.insert(row?);
        }
    }
    Ok(favorites)
}

fn prefetch_image_tags(
    conn: &Connection,
    images: &[ImageRef],
) -> Result<HashMap<String, Vec<i64>>> {
    let mut tags: HashMap<String, Vec<i64>> = HashMap::new();
    for chunk in images.chunks(PREFETCH_CHUNK) {
        let sql = format!(
            "SELECT rel_path, tag_id FROM image_tag
             WHERE rel_path IN ({}) ORDER BY rel_path, tag_id",
            placeholders(chunk.len())
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let rows = statement.query_map(
            params_from_iter(chunk.iter().map(|image| image.rel_path.as_str())),
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )?;
        for row in rows {
            let (rel_path, tag_id) = row?;
            tags.entry(rel_path).or_default().push(tag_id);
        }
    }
    Ok(tags)
}

fn prefetch_album_members(
    conn: &Connection,
    album_id: i64,
    images: &[ImageRef],
) -> Result<HashSet<String>> {
    let mut members = HashSet::new();
    for chunk in images.chunks(PREFETCH_CHUNK) {
        let sql = format!(
            "SELECT rel_path FROM album_image
             WHERE album_id = ? AND rel_path IN ({})",
            placeholders(chunk.len())
        );
        let mut values = Vec::with_capacity(chunk.len() + 1);
        values.push(Value::Integer(album_id));
        values.extend(
            chunk
                .iter()
                .map(|image| Value::Text(image.rel_path.clone())),
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let rows = statement.query_map(params_from_iter(values.iter()), |row| {
            row.get::<_, String>(0)
        })?;
        for row in rows {
            members.insert(row?);
        }
    }
    Ok(members)
}

fn run_batch<F>(
    app: &AppHandle,
    label: &str,
    target: BatchTarget,
    revision: RevisionScope,
    task: F,
) -> Result<BatchResult, String>
where
    F: FnOnce(
        &AppHandle,
        &BatchWorkspace,
        &[ImageRef],
        Arc<AtomicBool>,
    ) -> Result<(u64, Vec<BatchFailure>, bool, Option<UndoAction>)>,
{
    let state = app.state::<AppState>();
    let Some(cancel) = state.batch.begin() else {
        return Err("已有批量任务正在进行".to_string());
    };
    let _rescan_guard = match state.rescan_lock.lock() {
        Ok(guard) => guard,
        Err(_) => {
            state.batch.finish();
            return Err("索引任务锁已损坏".to_string());
        }
    };
    set_progress(
        app,
        &state,
        BatchProgress {
            running: true,
            phase: format!("准备{label}"),
            total: 0,
            done: 0,
            failed: 0,
            canceled: false,
        },
    );

    let result = (|| -> Result<BatchResult> {
        let (root, db_path) = {
            let workspace = state
                .workspace
                .lock()
                .map_err(|_| anyhow::anyhow!("工作区状态锁已损坏"))?;
            let Some(workspace) = workspace.as_ref() else {
                bail!("尚未打开工作目录");
            };
            (workspace.root.clone(), workspace.db_path.clone())
        };
        let generation = state.workspace_generation();
        let connection = db::open(&db_path)?;
        let images = resolve_target_images(&connection, &target)?;
        let total = images.len() as u64;
        set_progress(
            app,
            &state,
            BatchProgress {
                running: true,
                phase: format!("{label} 0/{total}"),
                total,
                done: 0,
                failed: 0,
                canceled: false,
            },
        );
        let workspace = BatchWorkspace {
            root,
            db_path,
            db: connection,
        };
        let (applied, failed, canceled, undo) = task(app, &workspace, &images, cancel)?;
        if state.workspace_generation() != generation {
            bail!("工作区已切换，批量任务已取消");
        }
        if applied > 0 {
            state.fingerprint.bump_revision();
            match revision {
                RevisionScope::Image => crate::revision::bump_image(),
                RevisionScope::Rating => crate::revision::bump_rating(),
                RevisionScope::None => {}
            }
            if let Some(action) = undo {
                state.batch.set_undo(UndoEntry {
                    label: label.to_string(),
                    action,
                });
            }
        }
        if applied > 0 {
            if let Err(error) = app.emit("index:changed", ()) {
                tracing::warn!(%error, "batch index change event failed");
            }
        }
        Ok(BatchResult {
            applied,
            failed,
            canceled,
            undo_available: applied > 0
                && state
                    .batch
                    .undo
                    .lock()
                    .ok()
                    .is_some_and(|slot| slot.is_some()),
            label: label.to_string(),
        })
    })();

    state.batch.finish();
    match &result {
        Ok(result) => {
            let phase = if result.canceled {
                "已取消".to_string()
            } else {
                format!("{}完成", label)
            };
            set_progress(
                app,
                &state,
                BatchProgress {
                    running: false,
                    phase,
                    total: result.applied + result.failed.len() as u64,
                    done: result.applied,
                    failed: result.failed.len() as u64,
                    canceled: result.canceled,
                },
            );
        }
        Err(error) => {
            set_progress(
                app,
                &state,
                BatchProgress {
                    running: false,
                    phase: format!("{label}失败: {error}"),
                    ..BatchProgress::default()
                },
            );
        }
    }
    result.map_err(|error| error.to_string())
}

fn update_progress(
    app: &AppHandle,
    phase: &str,
    total: u64,
    done: u64,
    failed: u64,
    canceled: bool,
) {
    let state = app.state::<AppState>();
    set_progress(
        app,
        &state,
        BatchProgress {
            running: true,
            phase: format!("{phase} {done}/{total}"),
            total,
            done,
            failed,
            canceled,
        },
    );
}

fn set_progress(app: &AppHandle, state: &AppState, progress: BatchProgress) {
    state.batch.set_progress(progress.clone());
    if let Err(error) = app.emit("batch:progress", progress) {
        tracing::warn!(%error, "batch progress event failed");
    }
}

fn resolve_target_images(conn: &Connection, target: &BatchTarget) -> Result<Vec<ImageRef>> {
    let mut ids = match target {
        BatchTarget::Ids { ids } => ids.clone(),
        BatchTarget::Query {
            params,
            exclude_ids,
        } => {
            let excluded: HashSet<i64> = exclude_ids.iter().copied().collect();
            query::list_ids(conn, params)?
                .into_iter()
                .filter(|id| !excluded.contains(id))
                .collect()
        }
    };
    ids.sort_unstable();
    ids.dedup();
    let mut images = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(500) {
        let placeholders = placeholders(chunk.len());
        let sql = format!(
            "SELECT id, rel_path FROM image
             WHERE deleted_at IS NULL AND id IN ({placeholders})
             ORDER BY rel_path"
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let rows = statement.query_map(params_from_iter(chunk.iter()), |row| {
            Ok(ImageRef {
                id: row.get(0)?,
                rel_path: row.get(1)?,
            })
        })?;
        images.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    images.sort_by(|left, right| left.rel_path.cmp(&right.rel_path));
    Ok(images)
}

pub fn resolve_target_ids(conn: &Connection, target: &BatchTarget) -> Result<Vec<i64>> {
    Ok(resolve_target_images(conn, target)?
        .into_iter()
        .map(|image| image.id)
        .collect())
}

fn existing_tag_ids(conn: &Connection, ids: &[i64]) -> Result<Vec<i64>> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = placeholders(ids.len());
    let sql = format!("SELECT id FROM tag WHERE id IN ({placeholders})");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map(params_from_iter(ids.iter()), |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn placeholders(count: usize) -> String {
    vec!["?"; count].join(",")
}

fn string_error(error: impl ToString) -> anyhow::Error {
    anyhow::anyhow!(error.to_string())
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn undo_last_batch_impl(app: &AppHandle) -> Result<BatchResult, String> {
    let state = app.state::<AppState>();
    let _rescan_guard = state
        .rescan_lock
        .lock()
        .map_err(|_| "索引任务锁已损坏".to_string())?;
    let Some(entry) = state.batch.take_undo() else {
        return Err("没有可撤销的批量操作".to_string());
    };
    let Some(_cancel) = state.batch.begin() else {
        return Err("已有批量任务正在进行".to_string());
    };
    set_progress(
        app,
        &state,
        BatchProgress {
            running: true,
            phase: format!("撤销{}", entry.label),
            total: 0,
            done: 0,
            failed: 0,
            canceled: false,
        },
    );
    let result = (|| -> Result<BatchResult> {
        let (root, db_path) = {
            let workspace = state
                .workspace
                .lock()
                .map_err(|_| anyhow::anyhow!("工作区状态锁已损坏"))?;
            let Some(workspace) = workspace.as_ref() else {
                bail!("尚未打开工作目录");
            };
            (workspace.root.clone(), workspace.db_path.clone())
        };
        let generation = state.workspace_generation();
        let connection = db::open(&db_path)?;
        let workspace = BatchWorkspace {
            root,
            db_path,
            db: connection,
        };
        let needs_workspace = matches!(
            &entry.action,
            UndoAction::Trash { .. } | UndoAction::Paths(_)
        );
        let applied = match entry.action {
            UndoAction::Ratings(entries) => {
                let tx = workspace.db.unchecked_transaction()?;
                let now = now_secs();
                let mut journal_entries = Vec::with_capacity(entries.len());
                {
                    let mut upsert = tx.prepare_cached(
                        "INSERT INTO image_rating(rel_path, stars, updated_at)
                         VALUES (?1, ?2, ?3)
                         ON CONFLICT(rel_path) DO UPDATE SET
                           stars = excluded.stars,
                           updated_at = excluded.updated_at",
                    )?;
                    let mut delete =
                        tx.prepare_cached("DELETE FROM image_rating WHERE rel_path = ?1")?;
                    for (rel_path, stars) in &entries {
                        if let Some(stars) = stars {
                            upsert.execute(params![rel_path, stars, now])?;
                        } else {
                            delete.execute([rel_path])?;
                        }
                        journal_entries.push(ratings::JournalEntry {
                            rel_path: rel_path.clone(),
                            stars: *stars,
                            updated_at: now,
                        });
                    }
                }
                tx.commit()?;
                state
                    .rating_snapshot
                    .record(&workspace.root, &workspace.db_path, &journal_entries);
                entries.len() as u64
            }
            UndoAction::Tags(entries) => {
                let tx = workspace.db.unchecked_transaction()?;
                let now = now_secs();
                {
                    let mut delete =
                        tx.prepare_cached("DELETE FROM image_tag WHERE rel_path = ?1")?;
                    let mut insert = tx.prepare_cached(
                        "INSERT OR IGNORE INTO image_tag(rel_path, tag_id, created_at)
                         VALUES (?1, ?2, ?3)",
                    )?;
                    for (rel_path, tag_ids) in &entries {
                        delete.execute([&rel_path])?;
                        for tag_id in tag_ids {
                            insert.execute(params![rel_path, tag_id, now])?;
                        }
                    }
                }
                tx.commit()?;
                organize::export_tags(&workspace.db, &workspace.root)?;
                entries.len() as u64
            }
            UndoAction::Favorites(entries) => {
                let tx = workspace.db.unchecked_transaction()?;
                let now = now_secs();
                {
                    let mut insert = tx.prepare_cached(
                        "INSERT OR IGNORE INTO image_favorite(rel_path, created_at)
                         VALUES (?1, ?2)",
                    )?;
                    let mut delete =
                        tx.prepare_cached("DELETE FROM image_favorite WHERE rel_path = ?1")?;
                    for (rel_path, favorite) in &entries {
                        if *favorite {
                            insert.execute(params![rel_path, now])?;
                        } else {
                            delete.execute([rel_path])?;
                        }
                    }
                }
                tx.commit()?;
                organize::export_collections(&workspace.db, &workspace.root)?;
                entries.len() as u64
            }
            UndoAction::AlbumAdded {
                album_id,
                rel_paths,
            } => {
                let tx = workspace.db.unchecked_transaction()?;
                {
                    let mut delete = tx.prepare_cached(
                        "DELETE FROM album_image WHERE album_id = ?1 AND rel_path = ?2",
                    )?;
                    for rel_path in &rel_paths {
                        delete.execute(params![album_id, rel_path])?;
                    }
                }
                tx.commit()?;
                organize::export_collections(&workspace.db, &workspace.root)?;
                rel_paths.len() as u64
            }
            UndoAction::AlbumRemoved {
                album_id,
                rel_paths,
            } => {
                let tx = workspace.db.unchecked_transaction()?;
                let now = now_secs();
                {
                    let mut insert = tx.prepare_cached(
                        "INSERT OR IGNORE INTO album_image(album_id, rel_path, added_at)
                         VALUES (?1, ?2, ?3)",
                    )?;
                    for rel_path in &rel_paths {
                        insert.execute(params![album_id, rel_path, now])?;
                    }
                }
                tx.commit()?;
                organize::export_collections(&workspace.db, &workspace.root)?;
                rel_paths.len() as u64
            }
            UndoAction::Trash { rel_paths } => {
                undo_trash(&workspace.root, &workspace.db, &rel_paths)?
            }
            UndoAction::Paths(moves) => undo_path_moves(&workspace, &moves)?,
        };
        if state.workspace_generation() != generation {
            bail!("工作区已切换，撤销任务已取消");
        }
        if applied > 0 {
            state.fingerprint.bump_revision();
            crate::revision::bump();
        }
        if needs_workspace {
            emit_workspace_changed(app, &workspace);
        }
        if let Err(error) = app.emit("index:changed", ()) {
            tracing::warn!(%error, "batch undo index change event failed");
        }
        Ok(BatchResult {
            applied,
            failed: Vec::new(),
            canceled: false,
            undo_available: false,
            label: format!("撤销{}", entry.label),
        })
    })();
    state.batch.finish();
    match &result {
        Ok(result) => set_progress(
            app,
            &state,
            BatchProgress {
                running: false,
                phase: "撤销完成".to_string(),
                total: result.applied,
                done: result.applied,
                failed: 0,
                canceled: false,
            },
        ),
        Err(error) => set_progress(
            app,
            &state,
            BatchProgress {
                running: false,
                phase: format!("撤销失败: {error}"),
                ..BatchProgress::default()
            },
        ),
    }
    result.map_err(|error| error.to_string())
}

fn undo_trash(root: &Path, conn: &Connection, rel_paths: &[String]) -> Result<u64> {
    #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
    {
        use trash::os_limited;
        let items = os_limited::list().context("读取回收站失败")?;
        let mut by_original_path = HashMap::with_capacity(items.len());
        for item in items {
            by_original_path
                .entry(path_key(&item.original_path()))
                .or_insert(item);
        }
        let mut restore = Vec::new();
        let mut restored_rels = Vec::new();
        for rel_path in rel_paths {
            let original = path_key(&root.join(rel_path));
            if let Some(item) = by_original_path.get(&original) {
                restore.push(item.clone());
                restored_rels.push(rel_path.clone());
            }
        }
        if restore.is_empty() {
            bail!("回收站中未找到可恢复的图片");
        }
        os_limited::restore_all(restore.clone()).context("从回收站恢复失败")?;

        if !restored_rels.is_empty() {
            let tx = conn.unchecked_transaction()?;
            {
                let mut select = tx.prepare_cached(
                    "SELECT id, search_positive, search_negative, model_name, loras
                     FROM image WHERE rel_path = ?1",
                )?;
                let mut restore =
                    tx.prepare_cached("UPDATE image SET deleted_at = NULL WHERE id = ?1")?;
                let mut delete_fts = tx.prepare_cached("DELETE FROM image_fts WHERE rowid = ?1")?;
                let mut insert_fts = tx.prepare_cached(
                    "INSERT INTO image_fts(rowid, positive, negative, model, loras)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?;
                for rel_path in &restored_rels {
                    let row = select
                        .query_row([rel_path], |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, Option<String>>(1)?,
                                row.get::<_, Option<String>>(2)?,
                                row.get::<_, Option<String>>(3)?,
                                row.get::<_, Option<String>>(4)?,
                            ))
                        })
                        .optional()?;
                    let Some((id, positive, negative, model, loras)) = row else {
                        continue;
                    };
                    restore.execute([id])?;
                    delete_fts.execute([id])?;
                    insert_fts.execute(params![id, positive, negative, model, loras])?;
                }
            }
            tx.commit()?;
        }
        Ok(restored_rels.len() as u64)
    }
    #[cfg(not(any(target_os = "windows", all(unix, not(target_os = "macos")))))]
    {
        let _ = (root, conn, rel_paths);
        bail!("当前平台不支持从回收站撤销")
    }
}

fn batch_delete_impl(
    app: &AppHandle,
    target: BatchTarget,
    permanent: bool,
) -> Result<BatchResult, String> {
    let state = app.state::<AppState>();
    state.indexer.stop();

    let result = run_batch(
        app,
        "批量删除",
        target,
        RevisionScope::Image,
        |_app, workspace, images, cancel| {
            let mut deleted = Vec::with_capacity(images.len());
            let mut failures = Vec::new();
            let mut canceled = false;
            for image in images {
                if cancel.load(Ordering::Relaxed) {
                    canceled = true;
                    break;
                }
                let path = workspace.root.join(&image.rel_path);
                if !path.exists() {
                    failures.push(BatchFailure {
                        id: image.id,
                        rel_path: image.rel_path.clone(),
                        error: "文件不存在".to_string(),
                    });
                    continue;
                }
                let outcome = if permanent {
                    std::fs::remove_file(&path).map_err(|error| error.to_string())
                } else {
                    trash::delete(&path).map_err(|error| error.to_string())
                };
                match outcome {
                    Ok(()) => deleted.push(image.clone()),
                    Err(error) => failures.push(BatchFailure {
                        id: image.id,
                        rel_path: image.rel_path.clone(),
                        error,
                    }),
                }
            }

            if !deleted.is_empty() {
                let tx = workspace.db.unchecked_transaction()?;
                let now = now_secs();
                {
                    let mut update = tx
                        .prepare_cached(
                            "UPDATE image SET deleted_at = ?1 WHERE id = ?2 AND deleted_at IS NULL",
                        )
                        .map_err(string_error)?;
                    let mut delete_fts = tx
                        .prepare_cached("DELETE FROM image_fts WHERE rowid = ?1")
                        .map_err(string_error)?;
                    for image in &deleted {
                        update
                            .execute(params![now, image.id])
                            .map_err(string_error)?;
                        delete_fts.execute([image.id]).map_err(string_error)?;
                    }
                }
                tx.commit().map_err(string_error)?;
            }

            let undo = if !permanent && !deleted.is_empty() {
                Some(UndoAction::Trash {
                    rel_paths: deleted.iter().map(|image| image.rel_path.clone()).collect(),
                })
            } else {
                None
            };
            Ok((deleted.len() as u64, failures, canceled, undo))
        },
    );

    let _rescan_guard = state
        .rescan_lock
        .lock()
        .map_err(|_| "索引任务锁已损坏".to_string())?;
    let (pending, info) = {
        let workspace = state
            .workspace
            .lock()
            .map_err(|_| "工作区状态锁已损坏".to_string())?;
        let Some(workspace) = workspace.as_ref() else {
            return result;
        };
        let pending: i64 = workspace
            .db
            .query_row(
                "SELECT COUNT(*) FROM image
                 WHERE parse_status = 'pending' AND deleted_at IS NULL",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);
        (pending, workspace_info(workspace).ok())
    };
    if pending > 0 {
        if let Ok(workspace) = state.workspace.lock() {
            if let Some(workspace) = workspace.as_ref() {
                state.indexer.start(
                    app.clone(),
                    workspace.root.clone(),
                    workspace.db_path.clone(),
                );
            }
        }
    }
    if let Some(info) = info {
        if let Err(error) = app.emit("workspace:changed", &info) {
            tracing::warn!(%error, "batch delete workspace event failed");
        }
    }
    result
}

#[tauri::command]
pub async fn batch_move(
    app: AppHandle,
    target: BatchTarget,
    destination: String,
    preserve_relative: bool,
) -> Result<BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        batch_move_impl(&app, target, destination, preserve_relative)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn preview_batch_rename(
    app: AppHandle,
    target: BatchTarget,
    template: String,
) -> Result<RenamePreview, String> {
    tauri::async_runtime::spawn_blocking(move || preview_rename_impl(&app, target, &template))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn batch_rename(
    app: AppHandle,
    target: BatchTarget,
    template: String,
) -> Result<BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || batch_rename_impl(&app, target, &template))
        .await
        .map_err(|error| error.to_string())?
}

fn batch_move_impl(
    app: &AppHandle,
    target: BatchTarget,
    destination: String,
    preserve_relative: bool,
) -> Result<BatchResult, String> {
    let destination = PathBuf::from(destination);
    std::fs::create_dir_all(&destination).map_err(|error| format!("创建目标目录失败: {error}"))?;
    let destination = destination
        .canonicalize()
        .map_err(|error| format!("目标目录无效: {error}"))?;

    run_batch(
        app,
        "批量移动",
        target,
        RevisionScope::Image,
        |app, workspace, images, cancel| {
            if !destination.starts_with(&workspace.root) {
                bail!("目标目录必须位于当前工作区内");
            }
            let destination_rel = destination
                .strip_prefix(&workspace.root)
                .map_err(|_| anyhow::anyhow!("目标目录无效"))?;
            let mut moves = Vec::with_capacity(images.len());
            let mut failures = Vec::new();
            let mut canceled = false;
            for image in images {
                if cancel.load(Ordering::Relaxed) {
                    canceled = true;
                    break;
                }
                let source = workspace.root.join(&image.rel_path);
                if !source.exists() {
                    failures.push(BatchFailure {
                        id: image.id,
                        rel_path: image.rel_path.clone(),
                        error: "文件不存在".to_string(),
                    });
                    continue;
                }
                let file_name = Path::new(&image.rel_path)
                    .file_name()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("image"));
                let desired = if preserve_relative {
                    destination_rel.join(&image.rel_path)
                } else {
                    destination_rel.join(file_name)
                };
                match move_image_file(workspace, image.id, &image.rel_path, Path::new(&desired)) {
                    Ok(new_rel) => moves.push(PathMove {
                        from_rel: image.rel_path.clone(),
                        to_rel: new_rel,
                    }),
                    Err(error) => failures.push(BatchFailure {
                        id: image.id,
                        rel_path: image.rel_path.clone(),
                        error,
                    }),
                }
            }
            if !moves.is_empty() {
                organize::export_all(&workspace.db, &workspace.root).map_err(string_error)?;
                ratings::export(&workspace.db, &workspace.root).map_err(string_error)?;
                emit_workspace_changed(app, workspace);
            }
            Ok((
                moves.len() as u64,
                failures,
                canceled,
                Some(UndoAction::Paths(moves)),
            ))
        },
    )
}

fn preview_rename_impl(
    app: &AppHandle,
    target: BatchTarget,
    template: &str,
) -> Result<RenamePreview, String> {
    let state = app.state::<AppState>();
    state
        .with_read(|connection, root| {
            let images = resolve_target_images(connection, &target)?;
            let mut conflicts = 0u64;
            let mut items = Vec::new();
            for (index, image) in images.iter().enumerate() {
                let new_rel = match rename_rel_path(connection, image, template, index + 1) {
                    Ok(new_rel) => new_rel,
                    Err(error) => {
                        if items.len() < 100 {
                            items.push(RenamePreviewItem {
                                id: image.id,
                                rel_path: image.rel_path.clone(),
                                new_rel_path: String::new(),
                                conflict: false,
                                error: Some(error.to_string()),
                            });
                        }
                        continue;
                    }
                };
                let conflict = rename_conflicts(connection, root, image.id, &new_rel);
                if conflict {
                    conflicts += 1;
                }
                if items.len() < 100 {
                    items.push(RenamePreviewItem {
                        id: image.id,
                        rel_path: image.rel_path.clone(),
                        new_rel_path: new_rel,
                        conflict,
                        error: None,
                    });
                }
            }
            Ok(RenamePreview {
                total: images.len() as u64,
                conflicts,
                items,
            })
        })
        .map_err(|error| error.to_string())
}

fn batch_rename_impl(
    app: &AppHandle,
    target: BatchTarget,
    template: &str,
) -> Result<BatchResult, String> {
    run_batch(
        app,
        "批量重命名",
        target,
        RevisionScope::Image,
        |app, workspace, images, cancel| {
            let mut moves = Vec::with_capacity(images.len());
            let mut failures = Vec::new();
            let mut canceled = false;
            for (index, image) in images.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    canceled = true;
                    break;
                }
                let desired = match rename_rel_path(&workspace.db, image, template, index + 1) {
                    Ok(rel_path) => rel_path,
                    Err(error) => {
                        failures.push(BatchFailure {
                            id: image.id,
                            rel_path: image.rel_path.clone(),
                            error: error.to_string(),
                        });
                        continue;
                    }
                };
                if desired == image.rel_path {
                    continue;
                }
                match move_image_file(workspace, image.id, &image.rel_path, Path::new(&desired)) {
                    Ok(new_rel) => moves.push(PathMove {
                        from_rel: image.rel_path.clone(),
                        to_rel: new_rel,
                    }),
                    Err(error) => failures.push(BatchFailure {
                        id: image.id,
                        rel_path: image.rel_path.clone(),
                        error,
                    }),
                }
            }
            if !moves.is_empty() {
                organize::export_all(&workspace.db, &workspace.root).map_err(string_error)?;
                ratings::export(&workspace.db, &workspace.root).map_err(string_error)?;
                emit_workspace_changed(app, workspace);
            }
            Ok((
                moves.len() as u64,
                failures,
                canceled,
                Some(UndoAction::Paths(moves)),
            ))
        },
    )
}

fn move_image_file(
    workspace: &BatchWorkspace,
    id: i64,
    from_rel: &str,
    desired_rel: &Path,
) -> Result<String, String> {
    let desired_rel = desired_rel.to_string_lossy().replace('\\', "/");
    let destination_rel = unique_rel_path(&workspace.db, &workspace.root, id, &desired_rel);
    let source = workspace.root.join(from_rel);
    let destination = workspace.root.join(&destination_rel);
    move_file(&source, &destination)?;
    let tx = workspace
        .db
        .unchecked_transaction()
        .map_err(|error| error.to_string())?;
    if let Err(error) = migrate_rel_path(&tx, from_rel, &destination_rel) {
        drop(tx);
        let _ = move_file(&destination, &source);
        return Err(error.to_string());
    }
    if let Err(error) = tx.commit() {
        let _ = move_file(&destination, &source);
        return Err(error.to_string());
    }
    Ok(destination_rel)
}

fn move_file(source: &Path, destination: &Path) -> Result<(), String> {
    if source == destination {
        return Ok(());
    }
    if destination.exists() {
        return Err("目标文件已存在".to_string());
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建目标目录失败: {error}"))?;
    }
    match std::fs::rename(source, destination) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(source, destination).map_err(|error| format!("复制文件失败: {error}"))?;
            std::fs::remove_file(source).map_err(|error| format!("删除源文件失败: {error}"))?;
            Ok(())
        }
    }
}

fn migrate_rel_path(conn: &Connection, from_rel: &str, to_rel: &str) -> Result<()> {
    conn.execute(
        "UPDATE image SET rel_path = ?2 WHERE rel_path = ?1",
        params![from_rel, to_rel],
    )?;
    for table in [
        "image_rating",
        "image_tag",
        "image_favorite",
        "album_image",
        "image_fingerprint",
    ] {
        let sql = format!("UPDATE {table} SET rel_path = ?2 WHERE rel_path = ?1");
        conn.execute(&sql, params![from_rel, to_rel])?;
    }
    Ok(())
}

fn unique_rel_path(conn: &Connection, root: &Path, id: i64, desired_rel: &str) -> String {
    let desired = Path::new(desired_rel);
    let parent = desired.parent().unwrap_or_else(|| Path::new(""));
    let stem = desired
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "image".to_string());
    let extension = desired
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default();
    for index in 0..10_000 {
        let candidate = if index == 0 {
            desired_rel.to_string()
        } else {
            parent
                .join(format!("{stem} ({index}){extension}"))
                .to_string_lossy()
                .replace('\\', "/")
        };
        let exists_on_disk = root.join(&candidate).exists();
        let exists_in_db = conn
            .query_row(
                "SELECT 1 FROM image WHERE rel_path = ?1 AND id <> ?2",
                params![candidate, id],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some();
        if !exists_on_disk && !exists_in_db {
            return candidate;
        }
    }
    format!("{stem}-{}{extension}", now_secs())
}

fn rename_conflicts(conn: &Connection, root: &Path, id: i64, rel_path: &str) -> bool {
    root.join(rel_path).exists()
        || conn
            .query_row(
                "SELECT 1 FROM image WHERE rel_path = ?1 AND id <> ?2",
                params![rel_path, id],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
}

fn rename_rel_path(
    conn: &Connection,
    image: &ImageRef,
    template: &str,
    index: usize,
) -> Result<String> {
    let (seed, model, sampler, stars, width, height, mtime_ns) = conn.query_row(
        "SELECT i.seed, i.model_name, i.sampler,
                (SELECT stars FROM image_rating WHERE rel_path = i.rel_path),
                i.width, i.height, i.mtime_ns
         FROM image i WHERE i.id = ?1",
        [image.id],
        |row| {
            Ok((
                row.get::<_, Option<i64>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, i64>(6)?,
            ))
        },
    )?;
    let path = Path::new(&image.rel_path);
    let stem = path
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "image".to_string());
    let extension = path
        .extension()
        .map(|value| format!(".{}", value.to_string_lossy()))
        .unwrap_or_default();
    let mut name = template
        .replace("{name}", &stem)
        .replace("{index}", &index.to_string())
        .replace(
            "{seed}",
            &seed.map(|value| value.to_string()).unwrap_or_default(),
        )
        .replace("{model}", model.as_deref().unwrap_or(""))
        .replace("{sampler}", sampler.as_deref().unwrap_or(""))
        .replace(
            "{stars}",
            &stars.map(|value| value.to_string()).unwrap_or_default(),
        )
        .replace(
            "{width}",
            &width.map(|value| value.to_string()).unwrap_or_default(),
        )
        .replace(
            "{height}",
            &height.map(|value| value.to_string()).unwrap_or_default(),
        )
        .replace("{date}", &format_date(mtime_ns));
    name = sanitize_file_name(&name);
    if name.is_empty() {
        name = stem;
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    Ok(parent
        .join(format!("{name}{extension}"))
        .to_string_lossy()
        .replace('\\', "/"))
}

fn sanitize_file_name(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            output.push('_');
        } else {
            output.push(ch);
        }
    }
    output.trim().trim_end_matches(['.', ' ']).to_string()
}

fn format_date(mtime_ns: i64) -> String {
    let days = mtime_ns.div_euclid(86_400_000_000_000);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}{month:02}{day:02}")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

fn undo_path_moves(workspace: &BatchWorkspace, moves: &[PathMove]) -> Result<u64> {
    let mut restored = 0u64;
    for item in moves.iter().rev() {
        let source = workspace.root.join(&item.to_rel);
        let destination = workspace.root.join(&item.from_rel);
        if !source.exists() {
            continue;
        }
        move_file(&source, &destination).map_err(anyhow::Error::msg)?;
        let tx = workspace.db.unchecked_transaction()?;
        migrate_rel_path(&tx, &item.to_rel, &item.from_rel)?;
        tx.commit()?;
        restored += 1;
    }
    if restored > 0 {
        organize::export_all(&workspace.db, &workspace.root)?;
        ratings::export(&workspace.db, &workspace.root)?;
    }
    Ok(restored)
}

fn path_key(path: &Path) -> String {
    let mut value = path.to_string_lossy().replace('/', "\\");
    if let Some(rest) = value.strip_prefix(r"\\?\") {
        value = rest.to_string();
    }
    value.to_ascii_lowercase()
}

fn emit_workspace_changed(app: &AppHandle, workspace: &BatchWorkspace) {
    if let Ok(info) = workspace_info_from(&workspace.db, &workspace.root, &workspace.db_path) {
        if let Err(error) = app.emit("workspace:changed", &info) {
            tracing::warn!(%error, "workspace change event failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::db;

    fn insert_image(conn: &Connection, rel_path: &str) -> i64 {
        conn.execute(
            "INSERT INTO image(rel_path, file_size, mtime_ns, format, parse_status)
             VALUES (?1, 100, 1, 'png', 'ok')",
            [rel_path],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    #[test]
    fn resolves_id_and_query_targets_with_exclusions() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join("index.db")).unwrap();
        let first = insert_image(&conn, "a.png");
        let second = insert_image(&conn, "b.png");

        let images = resolve_target_images(
            &conn,
            &BatchTarget::Ids {
                ids: vec![first, second, first],
            },
        )
        .unwrap();
        assert_eq!(images.len(), 2);

        let images = resolve_target_images(
            &conn,
            &BatchTarget::Query {
                params: Box::new(SearchParams::default()),
                exclude_ids: vec![first],
            },
        )
        .unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].id, second);
    }

    #[test]
    fn sanitizes_rename_templates_and_formats_dates() {
        assert_eq!(sanitize_file_name("a:b/c*d"), "a_b_c_d");
        assert_eq!(format_date(0), "19700101");
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }

    #[test]
    fn prefetches_batch_state_per_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join("index.db")).unwrap();
        insert_image(&conn, "a.png");
        insert_image(&conn, "b.png");
        insert_image(&conn, "c.png");
        conn.execute(
            "INSERT INTO image_rating(rel_path, stars, updated_at) VALUES ('a.png', 5, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tag(id, name, color, sort_order, created_at)
             VALUES (1, 'one', 'red', 0, 1), (2, 'two', 'blue', 1, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO image_tag(rel_path, tag_id, created_at)
             VALUES ('a.png', 1, 1), ('a.png', 2, 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO image_favorite(rel_path, created_at) VALUES ('b.png', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO album(id, name, created_at, updated_at, sort_order)
             VALUES (7, 'album', 1, 1, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO album_image(album_id, rel_path, added_at) VALUES (7, 'c.png', 1)",
            [],
        )
        .unwrap();

        let images = vec![
            ImageRef {
                id: 1,
                rel_path: "a.png".to_string(),
            },
            ImageRef {
                id: 2,
                rel_path: "b.png".to_string(),
            },
            ImageRef {
                id: 3,
                rel_path: "c.png".to_string(),
            },
        ];

        let ratings = prefetch_ratings(&conn, &images).unwrap();
        assert_eq!(ratings.get("a.png"), Some(&5));
        assert!(!ratings.contains_key("b.png"));

        let favorites = prefetch_favorites(&conn, &images).unwrap();
        assert!(favorites.contains("b.png"));
        assert!(!favorites.contains("a.png"));

        let tags = prefetch_image_tags(&conn, &images).unwrap();
        assert_eq!(tags.get("a.png"), Some(&vec![1, 2]));
        assert!(!tags.contains_key("b.png"));

        let members = prefetch_album_members(&conn, 7, &images).unwrap();
        assert!(members.contains("c.png"));
        assert!(!members.contains("a.png"));
    }
}

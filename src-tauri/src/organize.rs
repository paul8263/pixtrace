use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::commands::AppState;
use crate::index::db;

const SNAPSHOT_VERSION: u32 = 1;
const MAX_TAG_NAME: usize = 40;
const MAX_ALBUM_NAME: usize = 80;
const MAX_QUERY_NAME: usize = 80;
const MAX_QUERY_PARAMS: usize = 256 * 1024;
const TAG_COLORS: &[&str] = &[
    "red", "orange", "amber", "green", "teal", "blue", "violet", "pink", "gray",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagInfo {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub count: u64,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagRef {
    pub id: i64,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumInfo {
    pub id: i64,
    pub name: String,
    pub count: u64,
    pub cover_id: Option<i64>,
    pub sort_order: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQueryInfo {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub params: Value,
    pub color: Option<String>,
    pub pinned: bool,
    pub sort_order: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeOverview {
    pub tags: Vec<TagInfo>,
    pub albums: Vec<AlbumInfo>,
    pub saved_queries: Vec<SavedQueryInfo>,
    pub favorite_count: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageOrganize {
    pub tags: Vec<TagRef>,
    pub favorite: bool,
    pub album_ids: Vec<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SnapshotKind {
    Tags,
    Collections,
    Searches,
}

#[derive(Debug)]
struct SnapshotTask {
    root: PathBuf,
    db_path: PathBuf,
    kinds: Vec<SnapshotKind>,
}

enum SnapshotMessage {
    Schedule {
        root: PathBuf,
        db_path: PathBuf,
        kind: SnapshotKind,
    },
    Flush(mpsc::Sender<()>),
}

/// 组织数据（标签/收藏/相册/保存搜索）的落盘是幂等的全量快照，
/// 连续操作时合并成一次写入，避免每次点标签都重写整个 JSON。
pub struct OrganizeSnapshotService {
    sender: Option<mpsc::Sender<SnapshotMessage>>,
}

impl Default for OrganizeSnapshotService {
    fn default() -> Self {
        Self::new()
    }
}

impl OrganizeSnapshotService {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("pixtrace-organize-snapshot".to_string())
            .spawn(move || snapshot_worker(receiver));
        Self {
            sender: Some(sender),
        }
    }

    pub(crate) fn schedule(&self, root: &Path, db_path: &Path, kind: SnapshotKind) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(SnapshotMessage::Schedule {
                root: root.to_path_buf(),
                db_path: db_path.to_path_buf(),
                kind,
            });
        }
    }

    pub(crate) fn flush(&self) {
        let Some(sender) = &self.sender else {
            return;
        };
        let (ack, wait) = mpsc::channel();
        if sender.send(SnapshotMessage::Flush(ack)).is_ok() {
            let _ = wait.recv_timeout(Duration::from_secs(5));
        }
    }
}

fn snapshot_worker(receiver: mpsc::Receiver<SnapshotMessage>) {
    let mut pending: Option<SnapshotTask> = None;
    loop {
        let message = if pending.is_some() {
            match receiver.recv_timeout(Duration::from_millis(300)) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match receiver.recv() {
                Ok(message) => Some(message),
                Err(_) => break,
            }
        };
        match message {
            Some(SnapshotMessage::Schedule {
                root,
                db_path,
                kind,
            }) => {
                let task = pending.get_or_insert_with(|| SnapshotTask {
                    root: root.clone(),
                    db_path: db_path.clone(),
                    kinds: Vec::new(),
                });
                if task.root != root || task.db_path != db_path {
                    *task = SnapshotTask {
                        root,
                        db_path,
                        kinds: vec![kind],
                    };
                } else if !task.kinds.contains(&kind) {
                    task.kinds.push(kind);
                }
            }
            Some(SnapshotMessage::Flush(ack)) => {
                write_pending_snapshot(&mut pending);
                let _ = ack.send(());
            }
            None => write_pending_snapshot(&mut pending),
        }
    }
    write_pending_snapshot(&mut pending);
}

fn write_pending_snapshot(pending: &mut Option<SnapshotTask>) {
    let Some(task) = pending.take() else {
        return;
    };
    let Ok(conn) = db::open(&task.db_path) else {
        tracing::warn!("组织快照数据库打开失败");
        return;
    };
    for kind in task.kinds {
        if let Err(error) = write_snapshot_kind(&conn, &task.root, kind) {
            tracing::warn!(%error, "组织快照写入失败");
        }
    }
}

fn write_snapshot_kind(conn: &Connection, root: &Path, kind: SnapshotKind) -> Result<()> {
    for (path, bytes) in snapshot_payloads(conn, root, kind)? {
        write_atomic(&path, &bytes)?;
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TagsSnapshot {
    version: u32,
    exported_at: i64,
    tags: Vec<TagSnapshotEntry>,
    assignments: Vec<TagAssignmentSnapshot>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TagSnapshotEntry {
    id: i64,
    name: String,
    color: String,
    sort_order: i64,
    created_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TagAssignmentSnapshot {
    rel_path: String,
    tag_ids: Vec<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollectionsSnapshot {
    version: u32,
    exported_at: i64,
    favorites: Vec<String>,
    albums: Vec<AlbumSnapshotEntry>,
    memberships: Vec<AlbumMembershipSnapshot>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlbumSnapshotEntry {
    id: i64,
    name: String,
    sort_order: i64,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlbumMembershipSnapshot {
    album_id: i64,
    rel_path: String,
    added_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchesSnapshot {
    version: u32,
    exported_at: i64,
    queries: Vec<SavedQuerySnapshotEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedQuerySnapshotEntry {
    id: i64,
    name: String,
    kind: String,
    params: Value,
    color: Option<String>,
    pinned: bool,
    sort_order: i64,
    created_at: i64,
    updated_at: i64,
}

pub fn restore(conn: &mut Connection, root: &Path) -> Result<()> {
    if table_is_empty(conn, "tag")? {
        restore_tags(conn, root)?;
    }
    if table_is_empty(conn, "album")? && table_is_empty(conn, "image_favorite")? {
        restore_collections(conn, root)?;
    }
    if table_is_empty(conn, "saved_query")? {
        restore_searches(conn, root)?;
    }
    Ok(())
}

pub fn export_all(conn: &Connection, root: &Path) -> Result<()> {
    for (path, bytes) in snapshot_payloads(conn, root, SnapshotKind::Tags)? {
        write_atomic(&path, &bytes)?;
    }
    for (path, bytes) in snapshot_payloads(conn, root, SnapshotKind::Collections)? {
        write_atomic(&path, &bytes)?;
    }
    for (path, bytes) in snapshot_payloads(conn, root, SnapshotKind::Searches)? {
        write_atomic(&path, &bytes)?;
    }
    Ok(())
}

pub fn export_tags(conn: &Connection, root: &Path) -> Result<()> {
    for (path, bytes) in snapshot_payloads(conn, root, SnapshotKind::Tags)? {
        write_atomic(&path, &bytes)?;
    }
    Ok(())
}

pub fn export_collections(conn: &Connection, root: &Path) -> Result<()> {
    for (path, bytes) in snapshot_payloads(conn, root, SnapshotKind::Collections)? {
        write_atomic(&path, &bytes)?;
    }
    Ok(())
}

pub fn image_organize_by_rel_path(conn: &Connection, rel_path: &str) -> Result<ImageOrganize> {
    let tags = tags_for_rel_path(conn, rel_path)?;
    let favorite = conn
        .prepare_cached("SELECT 1 FROM image_favorite WHERE rel_path = ?1")?
        .query_row([rel_path], |_| Ok(()))
        .optional()?
        .is_some();
    let mut statement = conn
        .prepare_cached("SELECT album_id FROM album_image WHERE rel_path = ?1 ORDER BY album_id")?;
    let album_ids = statement
        .query_map([rel_path], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(ImageOrganize {
        tags,
        favorite,
        album_ids,
    })
}

#[tauri::command]
pub async fn get_organize_overview(app: AppHandle) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match state.with_read_opt(|conn, _| overview(conn)) {
            Ok(Some(overview)) => Ok(overview),
            Ok(None) => Ok(OrganizeOverview {
                tags: Vec::new(),
                albums: Vec::new(),
                saved_queries: Vec::new(),
                favorite_count: 0,
            }),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn get_image_organize(app: AppHandle, id: i64) -> Result<ImageOrganize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match state.with_read_opt(|conn, _| {
            let rel_path: String = conn
                .query_row(
                    "SELECT rel_path FROM image WHERE id = ?1 AND deleted_at IS NULL",
                    [id],
                    |row| row.get(0),
                )
                .context("图像不存在或已删除")?;
            image_organize_by_rel_path(conn, &rel_path)
        }) {
            Ok(Some(organize)) => Ok(organize),
            Ok(None) => Err("尚未打开工作目录".to_string()),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn create_tag(
    app: AppHandle,
    name: String,
    color: String,
) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Tags, |conn| {
            create_tag_impl(conn, &name, &color)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn update_tag(
    app: AppHandle,
    id: i64,
    name: String,
    color: String,
) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Tags, |conn| {
            update_tag_impl(conn, id, &name, &color)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn delete_tag(app: AppHandle, id: i64) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Tags, |conn| {
            conn.execute("DELETE FROM tag WHERE id = ?1", [id])?;
            Ok(())
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn set_image_tags(
    app: AppHandle,
    ids: Vec<i64>,
    add_tag_ids: Vec<i64>,
    remove_tag_ids: Vec<i64>,
) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Tags, |conn| {
            set_image_tags_impl(conn, &ids, &add_tag_ids, &remove_tag_ids)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn set_favorite(
    app: AppHandle,
    ids: Vec<i64>,
    favorite: bool,
) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Collections, |conn| {
            set_favorite_impl(conn, &ids, favorite)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn create_album(app: AppHandle, name: String) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Collections, |conn| {
            create_album_impl(conn, &name)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn update_album(
    app: AppHandle,
    id: i64,
    name: String,
) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Collections, |conn| {
            update_album_impl(conn, id, &name)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn delete_album(app: AppHandle, id: i64) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Collections, |conn| {
            conn.execute("DELETE FROM album WHERE id = ?1", [id])?;
            Ok(())
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn add_images_to_album(
    app: AppHandle,
    ids: Vec<i64>,
    album_id: i64,
) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Collections, |conn| {
            add_images_to_album_impl(conn, &ids, album_id)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn remove_images_from_album(
    app: AppHandle,
    ids: Vec<i64>,
    album_id: i64,
) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Collections, |conn| {
            remove_images_from_album_impl(conn, &ids, album_id)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn create_saved_query(
    app: AppHandle,
    name: String,
    kind: String,
    params: Value,
    color: Option<String>,
    pinned: bool,
) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Searches, |conn| {
            create_saved_query_impl(conn, &name, &kind, &params, color.as_deref(), pinned)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn update_saved_query(
    app: AppHandle,
    id: i64,
    name: String,
    params: Value,
    color: Option<String>,
    pinned: bool,
) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Searches, |conn| {
            update_saved_query_impl(conn, id, &name, &params, color.as_deref(), pinned)
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn delete_saved_query(app: AppHandle, id: i64) -> Result<OrganizeOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        mutate_overview(&app, SnapshotKind::Searches, |conn| {
            conn.execute("DELETE FROM saved_query WHERE id = ?1", [id])?;
            Ok(())
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

fn with_workspace<T>(
    app: &AppHandle,
    f: impl FnOnce(&Connection, &Path) -> Result<T>,
) -> Result<T> {
    let state = app.state::<AppState>();
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| anyhow::anyhow!("工作区状态锁已损坏"))?;
    let Some(workspace) = workspace.as_ref() else {
        bail!("尚未打开工作目录");
    };
    f(&workspace.db, &workspace.root)
}

fn mutate_overview(
    app: &AppHandle,
    kind: SnapshotKind,
    f: impl FnOnce(&Connection) -> Result<()>,
) -> Result<OrganizeOverview, String> {
    let state = app.state::<AppState>();
    let result = with_workspace(app, |conn, _root| {
        let tx = conn.unchecked_transaction()?;
        f(&tx)?;
        tx.commit()?;
        overview(conn)
    });
    if result.is_ok() {
        if let Ok(workspace) = state.workspace.lock() {
            if let Some(workspace) = workspace.as_ref() {
                state
                    .organize_snapshots
                    .schedule(&workspace.root, &workspace.db_path, kind);
            }
        }
    }
    result.map_err(|error| error.to_string())
}

fn overview(conn: &Connection) -> Result<OrganizeOverview> {
    let mut statement = conn.prepare(
        "SELECT t.id, t.name, t.color, t.sort_order, COUNT(i.id)
         FROM tag t
         LEFT JOIN image_tag it ON it.tag_id = t.id
         LEFT JOIN image i ON i.rel_path = it.rel_path AND i.deleted_at IS NULL
         GROUP BY t.id
         ORDER BY t.sort_order, t.name COLLATE NOCASE",
    )?;
    let tags = statement
        .query_map([], |row| {
            Ok(TagInfo {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                sort_order: row.get(3)?,
                count: row.get::<_, i64>(4)?.max(0) as u64,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut statement = conn.prepare(
        "SELECT a.id, a.name, a.sort_order, a.created_at, a.updated_at,
                COUNT(i.id),
                (SELECT i2.id
                 FROM album_image ai2
                 JOIN image i2 ON i2.rel_path = ai2.rel_path AND i2.deleted_at IS NULL
                 WHERE ai2.album_id = a.id
                 ORDER BY ai2.added_at DESC, i2.id DESC
                 LIMIT 1)
         FROM album a
         LEFT JOIN album_image ai ON ai.album_id = a.id
         LEFT JOIN image i ON i.rel_path = ai.rel_path AND i.deleted_at IS NULL
         GROUP BY a.id
         ORDER BY a.sort_order, a.name COLLATE NOCASE",
    )?;
    let albums = statement
        .query_map([], |row| {
            Ok(AlbumInfo {
                id: row.get(0)?,
                name: row.get(1)?,
                sort_order: row.get(2)?,
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
                count: row.get::<_, i64>(5)?.max(0) as u64,
                cover_id: row.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let favorite_count = conn.query_row(
        "SELECT COUNT(*) FROM image_favorite f
         JOIN image i ON i.rel_path = f.rel_path AND i.deleted_at IS NULL",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    let saved_queries = saved_queries(conn)?;

    Ok(OrganizeOverview {
        tags,
        albums,
        saved_queries,
        favorite_count: favorite_count.max(0) as u64,
    })
}

fn saved_queries(conn: &Connection) -> Result<Vec<SavedQueryInfo>> {
    let mut statement = conn.prepare(
        "SELECT id, name, kind, params_json, color, pinned, sort_order, created_at, updated_at
         FROM saved_query
         ORDER BY pinned DESC, sort_order, name COLLATE NOCASE",
    )?;
    let rows = statement.query_map([], |row| {
        let params_json: String = row.get(3)?;
        Ok(SavedQueryInfo {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            params: serde_json::from_str(&params_json).unwrap_or(Value::Null),
            color: row.get(4)?,
            pinned: row.get::<_, i64>(5)? != 0,
            sort_order: row.get(6)?,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn tags_for_rel_path(conn: &Connection, rel_path: &str) -> Result<Vec<TagRef>> {
    let mut statement = conn.prepare_cached(
        "SELECT t.id, t.name, t.color
         FROM tag t
         JOIN image_tag it ON it.tag_id = t.id
         WHERE it.rel_path = ?1
         ORDER BY t.sort_order, t.name COLLATE NOCASE",
    )?;
    let rows = statement.query_map([rel_path], |row| {
        Ok(TagRef {
            id: row.get(0)?,
            name: row.get(1)?,
            color: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn create_tag_impl(conn: &Connection, name: &str, color: &str) -> Result<()> {
    let name = validate_name(name, MAX_TAG_NAME, "标签名称")?;
    let color = validate_color(color)?;
    conn.execute(
        "INSERT INTO tag(name, color, sort_order, created_at)
         VALUES (?1, ?2, (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM tag), ?3)",
        params![name, color, now_secs()],
    )
    .map_err(map_unique)?;
    Ok(())
}

fn update_tag_impl(conn: &Connection, id: i64, name: &str, color: &str) -> Result<()> {
    let name = validate_name(name, MAX_TAG_NAME, "标签名称")?;
    let color = validate_color(color)?;
    let changed = conn
        .execute(
            "UPDATE tag SET name = ?2, color = ?3 WHERE id = ?1",
            params![id, name, color],
        )
        .map_err(map_unique)?;
    if changed == 0 {
        bail!("标签不存在");
    }
    Ok(())
}

fn set_image_tags_impl(
    conn: &Connection,
    ids: &[i64],
    add_tag_ids: &[i64],
    remove_tag_ids: &[i64],
) -> Result<()> {
    let paths = rel_paths_for_ids(conn, ids)?;
    if paths.is_empty() {
        return Ok(());
    }
    let mut add = existing_tag_ids(conn, add_tag_ids)?;
    let remove = existing_tag_ids(conn, remove_tag_ids)?;
    add.retain(|id| !remove.contains(id));
    let now = now_secs();
    {
        let mut delete =
            conn.prepare_cached("DELETE FROM image_tag WHERE rel_path = ?1 AND tag_id = ?2")?;
        let mut insert = conn.prepare_cached(
            "INSERT OR IGNORE INTO image_tag(rel_path, tag_id, created_at)
             VALUES (?1, ?2, ?3)",
        )?;
        for rel_path in paths {
            for tag_id in &remove {
                delete.execute(params![rel_path, tag_id])?;
            }
            for tag_id in &add {
                insert.execute(params![rel_path, tag_id, now])?;
            }
        }
    }
    Ok(())
}

fn set_favorite_impl(conn: &Connection, ids: &[i64], favorite: bool) -> Result<()> {
    let paths = rel_paths_for_ids(conn, ids)?;
    let now = now_secs();
    {
        let mut insert = conn.prepare_cached(
            "INSERT OR IGNORE INTO image_favorite(rel_path, created_at)
             VALUES (?1, ?2)",
        )?;
        let mut delete = conn.prepare_cached("DELETE FROM image_favorite WHERE rel_path = ?1")?;
        for rel_path in paths {
            if favorite {
                insert.execute(params![rel_path, now])?;
            } else {
                delete.execute([rel_path])?;
            }
        }
    }
    Ok(())
}

fn create_album_impl(conn: &Connection, name: &str) -> Result<()> {
    let name = validate_name(name, MAX_ALBUM_NAME, "相册名称")?;
    let now = now_secs();
    conn.execute(
        "INSERT INTO album(name, created_at, updated_at, sort_order)
         VALUES (?1, ?2, ?2, (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM album))",
        params![name, now],
    )
    .map_err(map_unique)?;
    Ok(())
}

fn update_album_impl(conn: &Connection, id: i64, name: &str) -> Result<()> {
    let name = validate_name(name, MAX_ALBUM_NAME, "相册名称")?;
    let changed = conn
        .execute(
            "UPDATE album SET name = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, name, now_secs()],
        )
        .map_err(map_unique)?;
    if changed == 0 {
        bail!("相册不存在");
    }
    Ok(())
}

fn add_images_to_album_impl(conn: &Connection, ids: &[i64], album_id: i64) -> Result<()> {
    ensure_album(conn, album_id)?;
    let paths = rel_paths_for_ids(conn, ids)?;
    let now = now_secs();
    {
        let mut insert = conn.prepare_cached(
            "INSERT OR IGNORE INTO album_image(album_id, rel_path, added_at)
             VALUES (?1, ?2, ?3)",
        )?;
        for rel_path in paths {
            insert.execute(params![album_id, rel_path, now])?;
        }
    }
    conn.execute(
        "UPDATE album SET updated_at = ?2 WHERE id = ?1",
        params![album_id, now],
    )?;
    Ok(())
}

fn remove_images_from_album_impl(conn: &Connection, ids: &[i64], album_id: i64) -> Result<()> {
    ensure_album(conn, album_id)?;
    let paths = rel_paths_for_ids(conn, ids)?;
    {
        let mut delete =
            conn.prepare_cached("DELETE FROM album_image WHERE album_id = ?1 AND rel_path = ?2")?;
        for rel_path in paths {
            delete.execute(params![album_id, rel_path])?;
        }
    }
    conn.execute(
        "UPDATE album SET updated_at = ?2 WHERE id = ?1",
        params![album_id, now_secs()],
    )?;
    Ok(())
}

fn create_saved_query_impl(
    conn: &Connection,
    name: &str,
    kind: &str,
    params_value: &Value,
    color: Option<&str>,
    pinned: bool,
) -> Result<()> {
    let name = validate_name(name, MAX_QUERY_NAME, "搜索名称")?;
    let kind = validate_kind(kind)?;
    let params_json = encode_params(params_value)?;
    let color = color.map(validate_color).transpose()?;
    let now = now_secs();
    conn.execute(
        "INSERT INTO saved_query(name, kind, params_json, color, pinned, sort_order, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM saved_query), ?6, ?6)",
        params![name, kind, params_json, color, i64::from(pinned), now],
    )?;
    Ok(())
}

fn update_saved_query_impl(
    conn: &Connection,
    id: i64,
    name: &str,
    params_value: &Value,
    color: Option<&str>,
    pinned: bool,
) -> Result<()> {
    let name = validate_name(name, MAX_QUERY_NAME, "搜索名称")?;
    let params_json = encode_params(params_value)?;
    let color = color.map(validate_color).transpose()?;
    let changed = conn.execute(
        "UPDATE saved_query
         SET name = ?2, params_json = ?3, color = ?4, pinned = ?5, updated_at = ?6
         WHERE id = ?1",
        params![id, name, params_json, color, i64::from(pinned), now_secs()],
    )?;
    if changed == 0 {
        bail!("保存的搜索不存在");
    }
    Ok(())
}

fn rel_paths_for_ids(conn: &Connection, ids: &[i64]) -> Result<Vec<String>> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = placeholders(ids.len());
    let sql =
        format!("SELECT rel_path FROM image WHERE deleted_at IS NULL AND id IN ({placeholders})");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map(params_from_iter(ids.iter()), |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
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

fn ensure_album(conn: &Connection, id: i64) -> Result<()> {
    let exists = conn
        .query_row("SELECT 1 FROM album WHERE id = ?1", [id], |_| Ok(()))
        .optional()?
        .is_some();
    if !exists {
        bail!("相册不存在");
    }
    Ok(())
}

fn validate_name(name: &str, max_len: usize, label: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("{label}不能为空");
    }
    if name.chars().count() > max_len {
        bail!("{label}不能超过 {max_len} 个字符");
    }
    Ok(name.to_string())
}

fn validate_color(color: &str) -> Result<String> {
    let color = color.trim().to_ascii_lowercase();
    if !TAG_COLORS.contains(&color.as_str()) {
        bail!("不支持的标签颜色");
    }
    Ok(color)
}

fn validate_kind(kind: &str) -> Result<String> {
    if kind != "search" && kind != "smart_album" {
        bail!("不支持的保存类型");
    }
    Ok(kind.to_string())
}

fn encode_params(value: &Value) -> Result<String> {
    let encoded = serde_json::to_string(value)?;
    if encoded.len() > MAX_QUERY_PARAMS {
        bail!("搜索条件过大");
    }
    Ok(encoded)
}

fn map_unique(error: rusqlite::Error) -> anyhow::Error {
    if error.to_string().contains("UNIQUE") {
        anyhow::anyhow!("名称已存在")
    } else {
        error.into()
    }
}

fn placeholders(count: usize) -> String {
    vec!["?"; count].join(",")
}

fn table_is_empty(conn: &Connection, table: &str) -> Result<bool> {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    let count: i64 = conn.query_row(&sql, [], |row| row.get(0))?;
    Ok(count == 0)
}

fn snapshot_payloads(
    conn: &Connection,
    root: &Path,
    kind: SnapshotKind,
) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let dir = root.join(".pixtrace");
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("创建组织数据目录失败: {}", dir.display()))?;
    let mut payloads = Vec::new();
    match kind {
        SnapshotKind::Tags => {
            payloads.push((dir.join("tags.json"), tags_payload(conn)?));
        }
        SnapshotKind::Collections => {
            payloads.push((dir.join("collections.json"), collections_payload(conn)?));
        }
        SnapshotKind::Searches => {
            payloads.push((dir.join("searches.json"), searches_payload(conn)?));
        }
    }
    Ok(payloads)
}

fn tags_payload(conn: &Connection) -> Result<Vec<u8>> {
    let mut statement = conn.prepare(
        "SELECT id, name, color, sort_order, created_at FROM tag ORDER BY sort_order, id",
    )?;
    let tags = statement
        .query_map([], |row| {
            Ok(TagSnapshotEntry {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                sort_order: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut statement =
        conn.prepare("SELECT rel_path, tag_id FROM image_tag ORDER BY rel_path, tag_id")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    let mut grouped: HashMap<String, Vec<i64>> = HashMap::new();
    for row in rows {
        let (rel_path, tag_id) = row?;
        grouped.entry(rel_path).or_default().push(tag_id);
    }
    let mut assignments: Vec<_> = grouped
        .into_iter()
        .map(|(rel_path, tag_ids)| TagAssignmentSnapshot { rel_path, tag_ids })
        .collect();
    assignments.sort_by(|left, right| left.rel_path.cmp(&right.rel_path));
    let snapshot = TagsSnapshot {
        version: SNAPSHOT_VERSION,
        exported_at: now_secs(),
        tags,
        assignments,
    };
    Ok(serde_json::to_vec_pretty(&snapshot)?)
}

fn collections_payload(conn: &Connection) -> Result<Vec<u8>> {
    let mut statement = conn.prepare("SELECT rel_path FROM image_favorite ORDER BY rel_path")?;
    let favorites = statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    let mut statement = conn.prepare(
        "SELECT id, name, sort_order, created_at, updated_at FROM album ORDER BY sort_order, id",
    )?;
    let albums = statement
        .query_map([], |row| {
            Ok(AlbumSnapshotEntry {
                id: row.get(0)?,
                name: row.get(1)?,
                sort_order: row.get(2)?,
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut statement = conn.prepare(
        "SELECT album_id, rel_path, added_at FROM album_image ORDER BY album_id, rel_path",
    )?;
    let memberships = statement
        .query_map([], |row| {
            Ok(AlbumMembershipSnapshot {
                album_id: row.get(0)?,
                rel_path: row.get(1)?,
                added_at: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let snapshot = CollectionsSnapshot {
        version: SNAPSHOT_VERSION,
        exported_at: now_secs(),
        favorites,
        albums,
        memberships,
    };
    Ok(serde_json::to_vec_pretty(&snapshot)?)
}

fn searches_payload(conn: &Connection) -> Result<Vec<u8>> {
    let mut statement = conn.prepare(
        "SELECT id, name, kind, params_json, color, pinned, sort_order, created_at, updated_at
         FROM saved_query ORDER BY sort_order, id",
    )?;
    let queries = statement
        .query_map([], |row| {
            let params_json: String = row.get(3)?;
            Ok(SavedQuerySnapshotEntry {
                id: row.get(0)?,
                name: row.get(1)?,
                kind: row.get(2)?,
                params: serde_json::from_str(&params_json).unwrap_or(Value::Null),
                color: row.get(4)?,
                pinned: row.get::<_, i64>(5)? != 0,
                sort_order: row.get(6)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let snapshot = SearchesSnapshot {
        version: SNAPSHOT_VERSION,
        exported_at: now_secs(),
        queries,
    };
    Ok(serde_json::to_vec_pretty(&snapshot)?)
}

fn restore_tags(conn: &mut Connection, root: &Path) -> Result<()> {
    let Some(snapshot) = read_snapshot::<TagsSnapshot>(root, "tags.json")? else {
        return Ok(());
    };
    let tx = conn.transaction()?;
    let now = now_secs();
    {
        let mut insert_tag = tx.prepare_cached(
            "INSERT OR IGNORE INTO tag(id, name, color, sort_order, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        let mut insert_assignment = tx.prepare_cached(
            "INSERT OR IGNORE INTO image_tag(rel_path, tag_id, created_at)
             SELECT ?1, ?2, ?3
             WHERE EXISTS (SELECT 1 FROM tag WHERE id = ?2)",
        )?;
        for tag in snapshot.tags {
            insert_tag.execute(params![
                tag.id,
                tag.name,
                tag.color,
                tag.sort_order,
                tag.created_at
            ])?;
        }
        for assignment in snapshot.assignments {
            for tag_id in assignment.tag_ids {
                insert_assignment.execute(params![assignment.rel_path, tag_id, now])?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

fn restore_collections(conn: &mut Connection, root: &Path) -> Result<()> {
    let Some(snapshot) = read_snapshot::<CollectionsSnapshot>(root, "collections.json")? else {
        return Ok(());
    };
    let tx = conn.transaction()?;
    let now = now_secs();
    {
        let mut insert_favorite = tx.prepare_cached(
            "INSERT OR IGNORE INTO image_favorite(rel_path, created_at) VALUES (?1, ?2)",
        )?;
        let mut insert_album = tx.prepare_cached(
            "INSERT OR IGNORE INTO album(id, name, sort_order, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        let mut insert_membership = tx.prepare_cached(
            "INSERT OR IGNORE INTO album_image(album_id, rel_path, added_at)
             SELECT ?1, ?2, ?3
             WHERE EXISTS (SELECT 1 FROM album WHERE id = ?1)",
        )?;
        for rel_path in snapshot.favorites {
            insert_favorite.execute(params![rel_path, now])?;
        }
        for album in snapshot.albums {
            insert_album.execute(params![
                album.id,
                album.name,
                album.sort_order,
                album.created_at,
                album.updated_at
            ])?;
        }
        for membership in snapshot.memberships {
            insert_membership.execute(params![
                membership.album_id,
                membership.rel_path,
                membership.added_at
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn restore_searches(conn: &mut Connection, root: &Path) -> Result<()> {
    let Some(snapshot) = read_snapshot::<SearchesSnapshot>(root, "searches.json")? else {
        return Ok(());
    };
    let tx = conn.transaction()?;
    {
        let mut insert = tx.prepare_cached(
            "INSERT OR IGNORE INTO saved_query(
               id, name, kind, params_json, color, pinned, sort_order, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        for query in snapshot.queries {
            let params_json = serde_json::to_string(&query.params)?;
            insert.execute(params![
                query.id,
                query.name,
                query.kind,
                params_json,
                query.color,
                i64::from(query.pinned),
                query.sort_order,
                query.created_at,
                query.updated_at
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn read_snapshot<T: for<'de> Deserialize<'de>>(root: &Path, name: &str) -> Result<Option<T>> {
    let path = root.join(".pixtrace").join(name);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("读取组织快照失败: {}", path.display()))
        }
    };
    let snapshot = serde_json::from_slice(&bytes)
        .with_context(|| format!("解析组织快照失败: {}", path.display()))?;
    Ok(Some(snapshot))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Ok(existing) = std::fs::read(path) {
        if existing == bytes {
            return Ok(());
        }
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, bytes)
        .with_context(|| format!("写入组织快照失败: {}", temp.display()))?;
    replace_file(&temp, path)
}

fn replace_file(temp: &Path, path: &Path) -> Result<()> {
    if std::fs::rename(temp, path).is_err() {
        let _ = std::fs::remove_file(path);
        std::fs::rename(temp, path)
            .with_context(|| format!("替换组织快照失败: {}", path.display()))?;
    }
    Ok(())
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::db;
    use crate::index::query::{self, SearchParams, TagMode};

    fn insert_image(conn: &Connection, rel_path: &str) -> i64 {
        conn.execute(
            "INSERT INTO image(rel_path, file_size, mtime_ns, format, parse_status)
             VALUES (?1, 100, 1, 'png', 'ok')",
            [rel_path],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn tag_id(conn: &Connection, name: &str) -> i64 {
        conn.query_row("SELECT id FROM tag WHERE name = ?1", [name], |row| {
            row.get(0)
        })
        .unwrap()
    }

    #[test]
    fn organizes_tags_favorites_albums_and_queries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let conn = db::open(&root.join("index.db")).unwrap();
        let first = insert_image(&conn, "a.png");
        let second = insert_image(&conn, "b.png");

        create_tag_impl(&conn, "精选", "amber").unwrap();
        create_tag_impl(&conn, "待修", "red").unwrap();
        let featured = tag_id(&conn, "精选");
        let repair = tag_id(&conn, "待修");
        set_image_tags_impl(&conn, &[first], &[featured], &[]).unwrap();
        set_image_tags_impl(&conn, &[second], &[featured, repair], &[]).unwrap();
        set_favorite_impl(&conn, &[first], true).unwrap();
        create_album_impl(&conn, "角色设计").unwrap();
        let album_id: i64 = conn
            .query_row(
                "SELECT id FROM album WHERE name = '角色设计'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        add_images_to_album_impl(&conn, &[first, second], album_id).unwrap();
        create_saved_query_impl(
            &conn,
            "高星",
            "search",
            &serde_json::json!({"query": "masterpiece", "minRating": 4}),
            None,
            false,
        )
        .unwrap();

        let summary = overview(&conn).unwrap();
        assert_eq!(summary.tags.len(), 2);
        assert_eq!(summary.tags[0].count, 2);
        assert_eq!(summary.albums[0].count, 2);
        assert_eq!(summary.albums[0].cover_id, Some(second));
        assert_eq!(summary.favorite_count, 1);
        assert_eq!(summary.saved_queries.len(), 1);
        assert_eq!(summary.saved_queries[0].params["query"], "masterpiece");

        export_all(&conn, root).unwrap();
        drop(conn);

        let mut restored = db::open(&root.join("index.db")).unwrap();
        restore(&mut restored, root).unwrap();
        let summary = overview(&restored).unwrap();
        assert_eq!(summary.tags.len(), 2);
        assert_eq!(summary.favorite_count, 1);
        assert_eq!(summary.albums[0].count, 2);
        assert_eq!(summary.saved_queries.len(), 1);
        let favorite = image_organize_by_rel_path(&restored, "a.png").unwrap();
        assert!(favorite.favorite);
        assert_eq!(favorite.tags.len(), 1);
        assert_eq!(favorite.album_ids, vec![album_id]);
    }

    #[test]
    fn filters_by_tags_favorites_and_albums() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join("index.db")).unwrap();
        let first = insert_image(&conn, "a.png");
        let second = insert_image(&conn, "b.png");
        create_tag_impl(&conn, "精选", "amber").unwrap();
        create_tag_impl(&conn, "待修", "red").unwrap();
        let featured = tag_id(&conn, "精选");
        let repair = tag_id(&conn, "待修");
        set_image_tags_impl(&conn, &[first], &[featured], &[]).unwrap();
        set_image_tags_impl(&conn, &[second], &[featured, repair], &[]).unwrap();
        set_favorite_impl(&conn, &[first], true).unwrap();
        create_album_impl(&conn, "测试").unwrap();
        let album_id: i64 = conn
            .query_row("SELECT id FROM album WHERE name = '测试'", [], |row| {
                row.get(0)
            })
            .unwrap();
        add_images_to_album_impl(&conn, &[first, second], album_id).unwrap();

        let search = |params: SearchParams| {
            query::search(&conn, &params)
                .unwrap()
                .items
                .into_iter()
                .map(|item| item.rel_path)
                .collect::<Vec<_>>()
        };

        let any = search(SearchParams {
            tag_ids: vec![featured, repair],
            tag_mode: TagMode::Any,
            ..Default::default()
        });
        assert_eq!(any, vec!["a.png", "b.png"]);

        let all = search(SearchParams {
            tag_ids: vec![featured, repair],
            tag_mode: TagMode::All,
            ..Default::default()
        });
        assert_eq!(all, vec!["b.png"]);

        let favorite = search(SearchParams {
            favorite: true,
            ..Default::default()
        });
        assert_eq!(favorite, vec!["a.png"]);

        let album = search(SearchParams {
            album_id: Some(album_id),
            ..Default::default()
        });
        assert_eq!(album, vec!["a.png", "b.png"]);
    }
}

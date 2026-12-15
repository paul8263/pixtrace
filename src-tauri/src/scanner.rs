use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use walkdir::{DirEntry, WalkDir};

const SUPPORTED_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];
const SCAN_BATCH_SIZE: usize = 1_000;

const UPSERT_SQL: &str = "INSERT INTO image (rel_path, file_size, mtime_ns, format, parse_status)
     VALUES (?1, ?2, ?3, ?4, 'pending')
     ON CONFLICT(rel_path) DO UPDATE SET
       file_size = excluded.file_size,
       mtime_ns = excluded.mtime_ns,
       format = excluded.format,
       deleted_at = NULL,
       parse_status = CASE
         WHEN image.deleted_at IS NOT NULL THEN 'pending'
         WHEN image.file_size = excluded.file_size AND image.mtime_ns = excluded.mtime_ns
         THEN image.parse_status ELSE 'pending' END";

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub image_count: u64,
    pub changed: u64,
    pub deleted: u64,
}

#[derive(Debug)]
struct ExistingRow {
    id: i64,
    file_size: i64,
    mtime_ns: i64,
    deleted: bool,
}

struct NewImage {
    rel_path: String,
    file_size: i64,
    mtime_ns: i64,
    extension: String,
}

/// 全量对账。遍历阶段不持有写事务，变更按 `SCAN_BATCH_SIZE` 分批提交，
/// 避免大目录扫描长时间阻塞评级/批量操作。
pub fn scan(root: &Path, conn: &mut Connection) -> Result<ScanSummary> {
    let mut existing: HashMap<String, ExistingRow> = HashMap::new();
    {
        let mut statement =
            conn.prepare("SELECT id, rel_path, file_size, mtime_ns, deleted_at FROM image")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                ExistingRow {
                    id: row.get(0)?,
                    file_size: row.get(2)?,
                    mtime_ns: row.get(3)?,
                    deleted: row.get::<_, Option<i64>>(4)?.is_some(),
                },
            ))
        })?;
        for row in rows {
            let (rel_path, row) = row?;
            existing.insert(rel_path, row);
        }
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut changed = 0u64;
    let mut pending = Vec::with_capacity(SCAN_BATCH_SIZE);

    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !is_skipped(entry))
    {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let Some((rel_path, file_size, mtime_ns, extension)) = entry_file_info(root, &entry) else {
            continue;
        };
        let unchanged = existing.get(&rel_path).is_some_and(|row| {
            !row.deleted && row.file_size == file_size && row.mtime_ns == mtime_ns
        });
        if unchanged {
            seen.insert(rel_path);
            continue;
        }
        changed += 1;
        seen.insert(rel_path.clone());
        pending.push(NewImage {
            rel_path,
            file_size,
            mtime_ns,
            extension,
        });
        if pending.len() >= SCAN_BATCH_SIZE {
            flush_upserts(conn, &mut pending)?;
        }
    }
    flush_upserts(conn, &mut pending)?;

    let mut deleted = 0u64;
    let mut deleted_ids = HashSet::new();
    let now = now_secs();
    let mut pending_ids = Vec::with_capacity(SCAN_BATCH_SIZE);
    for (rel_path, row) in &existing {
        if row.deleted || seen.contains(rel_path) {
            continue;
        }
        pending_ids.push(row.id);
        if pending_ids.len() >= SCAN_BATCH_SIZE {
            flush_deletions(conn, &mut pending_ids, now, &mut deleted_ids, &mut deleted)?;
        }
    }
    flush_deletions(conn, &mut pending_ids, now, &mut deleted_ids, &mut deleted)?;

    if changed > 0 || deleted > 0 {
        crate::revision::bump_image();
    }

    Ok(ScanSummary {
        image_count: count_images(conn)?,
        changed,
        deleted,
    })
}

fn flush_upserts(conn: &mut Connection, pending: &mut Vec<NewImage>) -> Result<()> {
    if pending.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    {
        let mut statement = tx.prepare_cached(UPSERT_SQL)?;
        for item in pending.drain(..) {
            statement.execute(params![
                item.rel_path,
                item.file_size,
                item.mtime_ns,
                item.extension
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn flush_deletions(
    conn: &mut Connection,
    pending: &mut Vec<i64>,
    now: i64,
    deleted_ids: &mut HashSet<i64>,
    deleted: &mut u64,
) -> Result<()> {
    if pending.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    {
        for id in pending.drain(..) {
            mark_deleted(&tx, id, now, deleted_ids, deleted)?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// 只对监听器报告的路径做增量对账。
///
/// 路径可以是文件或目录：目录会递归扫描，缺失路径会按文件/目录前缀标记删除。
pub fn scan_paths(root: &Path, conn: &mut Connection, paths: &[PathBuf]) -> Result<ScanSummary> {
    let tx = conn.transaction()?;
    let now = now_secs();
    let (changed, deleted) = {
        let mut state = ScanPathsState {
            conn: &tx,
            root,
            now,
            seen: HashSet::new(),
            deleted_ids: HashSet::new(),
            changed: 0,
            deleted: 0,
        };

        for path in paths {
            let Some(rel_path) = relative_event_path(root, path) else {
                continue;
            };
            if rel_path
                .split('/')
                .any(|segment| segment.starts_with('.') || segment == "..")
            {
                continue;
            }
            if !state.seen.insert(rel_path.clone()) {
                continue;
            }
            state.process_path(path, &rel_path)?;
        }
        (state.changed, state.deleted)
    };

    tx.commit()?;
    if changed > 0 || deleted > 0 {
        crate::revision::bump_image();
    }

    Ok(ScanSummary {
        image_count: count_images(conn)?,
        changed,
        deleted,
    })
}

struct ScanPathsState<'a> {
    conn: &'a Connection,
    root: &'a Path,
    now: i64,
    seen: HashSet<String>,
    deleted_ids: HashSet<i64>,
    changed: u64,
    deleted: u64,
}

impl ScanPathsState<'_> {
    fn process_path(&mut self, path: &Path, rel_path: &str) -> Result<()> {
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => {
                // 目录被文件替换时，旧文件行也要清掉。
                delete_exact(
                    self.conn,
                    rel_path,
                    self.now,
                    &mut self.deleted_ids,
                    &mut self.deleted,
                )?;
                let mut present = HashSet::new();
                for entry in WalkDir::new(path)
                    .follow_links(false)
                    .into_iter()
                    .filter_entry(|entry| !is_skipped(entry))
                {
                    let Ok(entry) = entry else {
                        continue;
                    };
                    let Some((file_rel_path, file_size, mtime_ns, extension)) =
                        entry_file_info(self.root, &entry)
                    else {
                        continue;
                    };
                    present.insert(file_rel_path.clone());
                    if upsert_if_changed(
                        self.conn,
                        &file_rel_path,
                        file_size,
                        mtime_ns,
                        &extension,
                    )? {
                        self.changed += 1;
                    }
                }
                // 目录事件可能伴随漏掉的子文件删除；按当前磁盘状态对账该子树。
                reconcile_directory(
                    self.conn,
                    rel_path,
                    &present,
                    self.now,
                    &mut self.deleted_ids,
                    &mut self.deleted,
                )?;
            }
            Ok(metadata) if metadata.is_file() => {
                // 文件替换目录时，旧目录下的索引行也要清掉。
                delete_prefix(
                    self.conn,
                    rel_path,
                    self.now,
                    &mut self.deleted_ids,
                    &mut self.deleted,
                )?;
                let Some(extension) = supported_extension(path) else {
                    return Ok(());
                };
                let file_size = metadata.len() as i64;
                let mtime_ns = mtime_ns(&metadata);
                if upsert_if_changed(self.conn, rel_path, file_size, mtime_ns, &extension)? {
                    self.changed += 1;
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                delete_exact(
                    self.conn,
                    rel_path,
                    self.now,
                    &mut self.deleted_ids,
                    &mut self.deleted,
                )?;
                delete_prefix(
                    self.conn,
                    rel_path,
                    self.now,
                    &mut self.deleted_ids,
                    &mut self.deleted,
                )?;
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    path = %path.display(),
                    "incremental scan metadata failed"
                );
            }
        }
        Ok(())
    }
}

fn upsert_if_changed(
    conn: &Connection,
    rel_path: &str,
    file_size: i64,
    mtime_ns: i64,
    extension: &str,
) -> Result<bool> {
    let existing: Option<(i64, i64, Option<i64>)> = conn
        .prepare_cached("SELECT file_size, mtime_ns, deleted_at FROM image WHERE rel_path = ?1")?
        .query_row([rel_path], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    if let Some((existing_size, existing_mtime, deleted_at)) = existing {
        if deleted_at.is_none() && existing_size == file_size && existing_mtime == mtime_ns {
            return Ok(false);
        }
    }
    conn.prepare_cached(UPSERT_SQL)?
        .execute(params![rel_path, file_size, mtime_ns, extension])?;
    Ok(true)
}

fn delete_exact(
    conn: &Connection,
    rel_path: &str,
    now: i64,
    deleted_ids: &mut HashSet<i64>,
    deleted: &mut u64,
) -> Result<()> {
    let id: Option<i64> = conn
        .prepare_cached("SELECT id FROM image WHERE rel_path = ?1 AND deleted_at IS NULL")?
        .query_row([rel_path], |row| row.get(0))
        .optional()?;
    if let Some(id) = id {
        mark_deleted(conn, id, now, deleted_ids, deleted)?;
    }
    Ok(())
}

fn delete_prefix(
    conn: &Connection,
    rel_path: &str,
    now: i64,
    deleted_ids: &mut HashSet<i64>,
    deleted: &mut u64,
) -> Result<()> {
    let ids: Vec<i64> = if rel_path.is_empty() {
        conn.prepare_cached("SELECT id FROM image WHERE deleted_at IS NULL")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        let pattern = format!("{}/%", escape_like(rel_path));
        conn.prepare_cached(
            "SELECT id FROM image WHERE deleted_at IS NULL AND rel_path LIKE ?1 ESCAPE '\\'",
        )?
        .query_map([pattern], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for id in ids {
        mark_deleted(conn, id, now, deleted_ids, deleted)?;
    }
    Ok(())
}

fn reconcile_directory(
    conn: &Connection,
    rel_path: &str,
    present: &HashSet<String>,
    now: i64,
    deleted_ids: &mut HashSet<i64>,
    deleted: &mut u64,
) -> Result<()> {
    let rows: Vec<(i64, String)> = if rel_path.is_empty() {
        conn.prepare_cached("SELECT id, rel_path FROM image WHERE deleted_at IS NULL")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        let pattern = format!("{}/%", escape_like(rel_path));
        conn.prepare_cached(
            "SELECT id, rel_path FROM image
             WHERE deleted_at IS NULL AND rel_path LIKE ?1 ESCAPE '\\'",
        )?
        .query_map([pattern], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, row_rel_path) in rows {
        if present.contains(&row_rel_path) {
            continue;
        }
        mark_deleted(conn, id, now, deleted_ids, deleted)?;
    }
    Ok(())
}

fn mark_deleted(
    conn: &Connection,
    id: i64,
    now: i64,
    deleted_ids: &mut HashSet<i64>,
    deleted: &mut u64,
) -> Result<()> {
    if !deleted_ids.insert(id) {
        return Ok(());
    }
    let changed = conn
        .prepare_cached("UPDATE image SET deleted_at = ?1 WHERE id = ?2 AND deleted_at IS NULL")?
        .execute(params![now, id])?;
    if changed > 0 {
        *deleted += 1;
    }
    conn.prepare_cached("DELETE FROM image_fts WHERE rowid = ?1")?
        .execute([id])?;
    Ok(())
}

fn entry_file_info(root: &Path, entry: &DirEntry) -> Option<(String, i64, i64, String)> {
    if !entry.file_type().is_file() {
        return None;
    }
    let path = entry.path();
    let extension = supported_extension(path)?;
    let rel_path = relative_event_path(root, path)?;
    if rel_path.is_empty() {
        return None;
    }
    let metadata = entry.metadata().ok()?;
    let file_size = metadata.len() as i64;
    let mtime_ns = mtime_ns(&metadata);
    Some((rel_path, file_size, mtime_ns, extension))
}

fn supported_extension(path: &Path) -> Option<String> {
    let extension = path.extension().and_then(|value| value.to_str())?;
    let extension = extension.to_ascii_lowercase();
    SUPPORTED_EXTENSIONS
        .contains(&extension.as_str())
        .then_some(extension)
}

fn mtime_ns(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos() as i64)
        .unwrap_or(0)
}

/// 把监听事件中的绝对路径转换成工作区内的 `/` 分隔相对路径。
///
/// 兼容 Windows 的 `\\?\` / `\\?\UNC\` 前缀以及大小写差异。
pub fn relative_event_path(root: &Path, path: &Path) -> Option<String> {
    if let Ok(relative) = path.strip_prefix(root) {
        return Some(path_to_rel_string(relative));
    }
    let root_text = normalize_text(root);
    let path_text = normalize_text(path);
    let root_text = root_text.trim_end_matches(['\\', '/']);
    if root_text.is_empty() {
        return None;
    }
    let head = path_text.get(..root_text.len())?;
    let matches = if cfg!(windows) {
        head.eq_ignore_ascii_case(root_text)
    } else {
        head == root_text
    };
    if !matches {
        return None;
    }
    let rest = &path_text[root_text.len()..];
    if !rest.starts_with(['\\', '/']) {
        return None;
    }
    let relative = rest.trim_start_matches(['\\', '/']);
    if relative.is_empty() {
        return Some(String::new());
    }
    Some(relative.replace(['\\', '/'], "/"))
}

fn path_to_rel_string(path: &Path) -> String {
    path.to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

fn normalize_text(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else if let Some(rest) = text.strip_prefix("//?/") {
        rest.to_string()
    } else {
        text.to_string()
    }
}

fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

fn is_skipped(entry: &DirEntry) -> bool {
    if entry.depth() == 0 {
        return false;
    }
    let name = entry.file_name().to_string_lossy();
    name == ".pixtrace" || name.starts_with('.')
}

pub fn count_images(conn: &Connection) -> Result<u64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM image WHERE deleted_at IS NULL",
        [],
        |row| row.get(0),
    )?)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

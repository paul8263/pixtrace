use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::index::db;

const SNAPSHOT_VERSION: u32 = 1;
const SNAPSHOT_DELAY: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct RatingSnapshot {
    inner: Arc<SnapshotInner>,
}

#[derive(Default)]
struct SnapshotInner {
    pending: Mutex<Option<PendingSnapshot>>,
    wake: Condvar,
    worker_started: AtomicBool,
}

#[derive(Debug)]
struct PendingSnapshot {
    root: PathBuf,
    db_path: PathBuf,
    generation: u64,
}

impl RatingSnapshot {
    pub fn schedule(&self, root: &Path, db_path: &Path) {
        {
            let Ok(mut pending) = self.inner.pending.lock() else {
                return;
            };
            let generation = pending
                .as_ref()
                .map(|snapshot| snapshot.generation + 1)
                .unwrap_or(1);
            *pending = Some(PendingSnapshot {
                root: root.to_path_buf(),
                db_path: db_path.to_path_buf(),
                generation,
            });
        }
        self.ensure_worker();
        self.inner.wake.notify_one();
    }

    fn ensure_worker(&self) {
        if self.inner.worker_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let inner = Arc::clone(&self.inner);
        let _ = std::thread::Builder::new()
            .name("pixtrace-rating-snapshot".to_string())
            .spawn(move || snapshot_worker(inner));
    }

    pub fn flush(&self) {
        let task = {
            let Ok(mut pending) = self.inner.pending.lock() else {
                return;
            };
            pending.take()
        };
        if let Some(task) = task {
            write_pending(&task);
        }
    }
}

fn snapshot_worker(inner: Arc<SnapshotInner>) {
    loop {
        let mut guard = match inner.pending.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        while guard.is_none() {
            guard = match inner.wake.wait(guard) {
                Ok(guard) => guard,
                Err(_) => return,
            };
        }
        loop {
            let (next, timeout) = match inner.wake.wait_timeout(guard, SNAPSHOT_DELAY) {
                Ok(value) => value,
                Err(_) => return,
            };
            guard = next;
            if timeout.timed_out() {
                break;
            }
        }
        let task = guard.take();
        drop(guard);
        if let Some(task) = task {
            write_pending(&task);
        }
    }
}

fn write_pending(task: &PendingSnapshot) {
    match db::open(&task.db_path) {
        Ok(conn) => {
            if let Err(error) = export(&conn, &task.root) {
                tracing::warn!(%error, "rating snapshot export failed");
            }
        }
        Err(error) => tracing::warn!(%error, "rating snapshot database open failed"),
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    version: u32,
    exported_at: i64,
    ratings: Vec<SnapshotEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotEntry {
    rel_path: String,
    stars: u8,
    updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RatingResult {
    pub id: i64,
    pub rel_path: String,
    pub stars: Option<u8>,
    pub updated_at: i64,
}

pub fn set(conn: &Connection, id: i64, stars: u8) -> Result<RatingResult> {
    if !(1..=5).contains(&stars) {
        bail!("评级必须为 1–5 星");
    }
    let rel_path = image_rel_path(conn, id)?;
    let updated_at = now_secs();
    conn.execute(
        "INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(rel_path) DO UPDATE SET
           stars = excluded.stars,
           updated_at = excluded.updated_at",
        params![rel_path, stars, updated_at],
    )?;
    crate::revision::bump_rating();
    Ok(RatingResult {
        id,
        rel_path,
        stars: Some(stars),
        updated_at,
    })
}

pub fn clear(conn: &Connection, id: i64) -> Result<RatingResult> {
    let rel_path = image_rel_path(conn, id)?;
    let changed = conn.execute(
        "DELETE FROM image_rating WHERE rel_path = ?1",
        params![rel_path],
    )?;
    if changed > 0 {
        crate::revision::bump_rating();
    }
    Ok(RatingResult {
        id,
        rel_path,
        stars: None,
        updated_at: now_secs(),
    })
}

pub fn export(conn: &Connection, root: &Path) -> Result<()> {
    let mut statement =
        conn.prepare("SELECT rel_path, stars, updated_at FROM image_rating ORDER BY rel_path")?;
    let ratings = statement
        .query_map([], |row| {
            Ok(SnapshotEntry {
                rel_path: row.get(0)?,
                stars: row.get(1)?,
                updated_at: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let path = snapshot_path(root);
    if let Ok(existing) = std::fs::read(&path) {
        if let Ok(existing_snapshot) = serde_json::from_slice::<Snapshot>(&existing) {
            if existing_snapshot.version == SNAPSHOT_VERSION
                && snapshot_fingerprint(&existing_snapshot.ratings)
                    == snapshot_fingerprint(&ratings)
            {
                return Ok(());
            }
        }
    }
    let snapshot = Snapshot {
        version: SNAPSHOT_VERSION,
        exported_at: now_secs(),
        ratings,
    };
    let bytes = serde_json::to_vec_pretty(&snapshot)?;
    write_atomic(&path, &bytes)
}

pub fn restore(conn: &mut Connection, root: &Path) -> Result<u64> {
    let path = snapshot_path(root);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => {
            return Err(error).with_context(|| format!("读取评级快照失败: {}", path.display()));
        }
    };
    let snapshot: Snapshot = serde_json::from_slice(&bytes)
        .with_context(|| format!("解析评级快照失败: {}", path.display()))?;
    if snapshot_fingerprint(&snapshot.ratings) == db_ratings_fingerprint(conn)? {
        return Ok(0);
    }
    let tx = conn.transaction()?;
    let mut restored = 0u64;
    {
        let mut statement = tx.prepare_cached(
            "INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(rel_path) DO UPDATE SET
               stars = excluded.stars,
               updated_at = excluded.updated_at
             WHERE excluded.updated_at > image_rating.updated_at",
        )?;
        for entry in snapshot.ratings {
            if !(1..=5).contains(&entry.stars) {
                continue;
            }
            let changed =
                statement.execute(params![entry.rel_path, entry.stars, entry.updated_at])?;
            restored += changed as u64;
        }
    }
    tx.commit()?;
    if restored > 0 {
        crate::revision::bump_rating();
    }
    Ok(restored)
}

fn snapshot_fingerprint(entries: &[SnapshotEntry]) -> String {
    let mut hasher = blake3::Hasher::new();
    for entry in entries {
        hasher.update(entry.rel_path.as_bytes());
        hasher.update(&[0]);
        hasher.update(&i64::from(entry.stars).to_le_bytes());
        hasher.update(&entry.updated_at.to_le_bytes());
    }
    hasher.finalize().to_hex().to_string()
}

fn db_ratings_fingerprint(conn: &Connection) -> Result<String> {
    let mut statement =
        conn.prepare("SELECT rel_path, stars, updated_at FROM image_rating ORDER BY rel_path")?;
    let mut rows = statement.query([])?;
    let mut hasher = blake3::Hasher::new();
    while let Some(row) = rows.next()? {
        let rel_path: String = row.get(0)?;
        let stars: i64 = row.get(1)?;
        let updated_at: i64 = row.get(2)?;
        hasher.update(rel_path.as_bytes());
        hasher.update(&[0]);
        hasher.update(&stars.to_le_bytes());
        hasher.update(&updated_at.to_le_bytes());
    }
    Ok(hasher.finalize().to_hex().to_string())
}

pub fn snapshot_path(root: &Path) -> PathBuf {
    root.join(".pixtrace").join("ratings.json")
}

fn image_rel_path(conn: &Connection, id: i64) -> Result<String> {
    conn.prepare_cached("SELECT rel_path FROM image WHERE id = ?1 AND deleted_at IS NULL")?
        .query_row([id], |row| row.get(0))
        .context("图像不存在或已删除")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Ok(existing) = std::fs::read(path) {
        if existing == bytes {
            return Ok(());
        }
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, bytes)
        .with_context(|| format!("写入评级快照失败: {}", temp.display()))?;
    if std::fs::rename(&temp, path).is_err() {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&temp, path)
            .with_context(|| format!("替换评级快照失败: {}", path.display()))?;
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

    #[test]
    fn flush_writes_pending_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let db_path = root.join(".pixtrace").join("index.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn = db::open(&db_path).unwrap();
        conn.execute(
            "INSERT INTO image_rating(rel_path, stars, updated_at) VALUES ('a.png', 5, 1)",
            [],
        )
        .unwrap();
        drop(conn);

        let snapshot = RatingSnapshot::default();
        snapshot.schedule(root, &db_path);
        snapshot.flush();

        let text = std::fs::read_to_string(snapshot_path(root)).unwrap();
        assert!(text.contains("a.png"));
        assert!(text.contains("\"stars\": 5"));
    }
}

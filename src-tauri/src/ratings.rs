use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::index::db;

const SNAPSHOT_VERSION: u32 = 1;
const COMPACT_DELAY: Duration = Duration::from_secs(30);
const COMPACT_ENTRIES: usize = 512;
static JOURNAL_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
pub struct RatingSnapshot {
    inner: Arc<SnapshotInner>,
}

#[derive(Default)]
struct SnapshotInner {
    pending: Mutex<Option<PendingSnapshot>>,
    last_task: Mutex<Option<PendingSnapshot>>,
    pending_entries: AtomicUsize,
    force_compact: AtomicBool,
    wake: Condvar,
    worker_started: AtomicBool,
}

#[derive(Debug, Clone)]
struct PendingSnapshot {
    root: PathBuf,
    db_path: PathBuf,
    generation: u64,
}

impl RatingSnapshot {
    /// 追加一条或多条评级变化到 journal，并安排后台压缩。
    pub fn record(&self, root: &Path, db_path: &Path, entries: &[JournalEntry]) {
        if entries.is_empty() {
            return;
        }
        if let Err(error) = append_journal(root, entries) {
            tracing::warn!(%error, "评级 journal 写入失败");
        }
        let pending = self
            .inner
            .pending_entries
            .fetch_add(entries.len(), Ordering::SeqCst)
            + entries.len();
        self.schedule(root, db_path);
        if pending >= COMPACT_ENTRIES {
            self.inner.force_compact.store(true, Ordering::SeqCst);
            self.inner.wake.notify_one();
        }
    }

    pub fn schedule(&self, root: &Path, db_path: &Path) {
        let task = {
            let Ok(mut pending) = self.inner.pending.lock() else {
                return;
            };
            let generation = pending
                .as_ref()
                .map(|snapshot| snapshot.generation + 1)
                .unwrap_or(1);
            let task = PendingSnapshot {
                root: root.to_path_buf(),
                db_path: db_path.to_path_buf(),
                generation,
            };
            *pending = Some(task.clone());
            task
        };
        if let Ok(mut last_task) = self.inner.last_task.lock() {
            *last_task = Some(task);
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
        let task = task.or_else(|| {
            self.inner
                .last_task
                .lock()
                .ok()
                .and_then(|last| last.clone())
        });
        if let Some(task) = task {
            compact_task(&self.inner, &task);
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
            let (next, timeout) = match inner.wake.wait_timeout(guard, COMPACT_DELAY) {
                Ok(value) => value,
                Err(_) => return,
            };
            guard = next;
            if timeout.timed_out() || inner.force_compact.load(Ordering::SeqCst) {
                break;
            }
        }
        let task = guard.take();
        drop(guard);
        if let Some(task) = task {
            compact_task(&inner, &task);
        }
    }
}

fn compact_task(inner: &SnapshotInner, task: &PendingSnapshot) {
    // 先清零再导出：导出期间新追加的条目会重新计数，不会被这次清零覆盖。
    inner.pending_entries.store(0, Ordering::SeqCst);
    inner.force_compact.store(false, Ordering::SeqCst);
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotEntry {
    rel_path: String,
    stars: u8,
    updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    pub rel_path: String,
    pub stars: Option<u8>,
    pub updated_at: i64,
}

impl From<&RatingResult> for JournalEntry {
    fn from(result: &RatingResult) -> Self {
        Self {
            rel_path: result.rel_path.clone(),
            stars: result.stars,
            updated_at: result.updated_at,
        }
    }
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
    let _guard = JOURNAL_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("评级 journal 锁已损坏"))?;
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
                clear_journal(root)?;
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
    write_atomic(&path, &bytes)?;
    clear_journal(root)?;
    Ok(())
}

pub fn restore(conn: &mut Connection, root: &Path) -> Result<u64> {
    let _journal_guard = JOURNAL_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("评级 journal 锁已损坏"))?;
    let snapshot = read_snapshot(root)?;
    let journal = read_journal_unlocked(root)?;
    if snapshot.is_none() && journal.is_empty() {
        return Ok(0);
    }
    let db_fingerprint = db_ratings_fingerprint(conn)?;
    if journal.is_empty() {
        if let Some(snapshot) = &snapshot {
            if snapshot_fingerprint(&snapshot.ratings) == db_fingerprint {
                return Ok(0);
            }
        }
    }

    let mut merged: HashMap<String, SnapshotEntry> = snapshot
        .map(|snapshot| {
            snapshot
                .ratings
                .into_iter()
                .map(|entry| (entry.rel_path.clone(), entry))
                .collect()
        })
        .unwrap_or_default();
    let mut journal_paths: HashSet<String> = HashSet::new();
    let mut tombstones: HashMap<String, i64> = HashMap::new();
    for entry in journal {
        match entry.stars {
            Some(stars) if (1..=5).contains(&stars) => {
                merged.insert(
                    entry.rel_path.clone(),
                    SnapshotEntry {
                        rel_path: entry.rel_path.clone(),
                        stars,
                        updated_at: entry.updated_at,
                    },
                );
                journal_paths.insert(entry.rel_path.clone());
                tombstones.remove(&entry.rel_path);
            }
            Some(_) => {}
            None => {
                merged.remove(&entry.rel_path);
                journal_paths.remove(&entry.rel_path);
                tombstones.insert(entry.rel_path, entry.updated_at);
            }
        }
    }

    let tx = conn.transaction()?;
    let mut restored = 0u64;
    {
        let mut upsert_snapshot = tx.prepare_cached(
            "INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(rel_path) DO UPDATE SET
               stars = excluded.stars,
               updated_at = excluded.updated_at
             WHERE excluded.updated_at > image_rating.updated_at",
        )?;
        let mut upsert_journal = tx.prepare_cached(
            "INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(rel_path) DO UPDATE SET
               stars = excluded.stars,
               updated_at = excluded.updated_at
             WHERE excluded.updated_at >= image_rating.updated_at",
        )?;
        let mut delete =
            tx.prepare_cached("DELETE FROM image_rating WHERE rel_path = ?1 AND updated_at <= ?2")?;
        for entry in merged.values() {
            let statement = if journal_paths.contains(&entry.rel_path) {
                &mut upsert_journal
            } else {
                &mut upsert_snapshot
            };
            let changed =
                statement.execute(params![&entry.rel_path, entry.stars, entry.updated_at])?;
            restored += changed as u64;
        }
        for (rel_path, updated_at) in tombstones {
            let changed = delete.execute(params![rel_path, updated_at])?;
            restored += changed as u64;
        }
    }
    tx.commit()?;
    if restored > 0 {
        crate::revision::bump_rating();
    }
    Ok(restored)
}

fn read_snapshot(root: &Path) -> Result<Option<Snapshot>> {
    let path = snapshot_path(root);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("读取评级快照失败: {}", path.display()));
        }
    };
    let snapshot = serde_json::from_slice(&bytes)
        .with_context(|| format!("解析评级快照失败: {}", path.display()))?;
    Ok(Some(snapshot))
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

pub fn journal_path(root: &Path) -> PathBuf {
    root.join(".pixtrace").join("ratings.journal")
}

pub fn append_journal(root: &Path, entries: &[JournalEntry]) -> Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let _guard = JOURNAL_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("评级 journal 锁已损坏"))?;
    let path = journal_path(root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建评级 journal 目录失败: {}", parent.display()))?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("打开评级 journal 失败: {}", path.display()))?;
    for entry in entries {
        let line = serde_json::to_string(entry).context("序列化评级 journal 条目失败")?;
        writeln!(file, "{line}").context("写入评级 journal 失败")?;
    }
    file.flush().context("刷新评级 journal 失败")?;
    Ok(())
}

fn read_journal_unlocked(root: &Path) -> Result<Vec<JournalEntry>> {
    let path = journal_path(root);
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("读取评级 journal 失败: {}", path.display()));
        }
    };
    let mut entries = Vec::new();
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else {
            continue;
        };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<JournalEntry>(&line) {
            Ok(entry) => entries.push(entry),
            Err(error) => {
                tracing::warn!(%error, "跳过损坏的评级 journal 条目");
            }
        }
    }
    Ok(entries)
}

fn clear_journal(root: &Path) -> Result<()> {
    match std::fs::remove_file(journal_path(root)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            Err(error).with_context(|| format!("清理评级 journal 失败: {}", root.display()))
        }
    }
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

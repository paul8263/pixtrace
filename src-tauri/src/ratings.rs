use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::index::db;

const SNAPSHOT_VERSION: u32 = 1;
const SNAPSHOT_DELAY: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub struct RatingSnapshot {
    pending: Arc<Mutex<Option<PendingSnapshot>>>,
}

#[derive(Debug)]
struct PendingSnapshot {
    root: PathBuf,
    db_path: PathBuf,
    generation: u64,
}

impl RatingSnapshot {
    pub fn schedule(&self, root: &Path, db_path: &Path) {
        let generation = {
            let Ok(mut pending) = self.pending.lock() else {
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
            generation
        };

        let shared = Arc::clone(&self.pending);
        std::thread::spawn(move || {
            std::thread::sleep(SNAPSHOT_DELAY);
            let task = {
                let Ok(mut pending) = shared.lock() else {
                    return;
                };
                if pending
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.generation == generation)
                {
                    pending.take()
                } else {
                    None
                }
            };
            if let Some(task) = task {
                write_pending(&task);
            }
        });
    }

    pub fn flush(&self) {
        let task = {
            let Ok(mut pending) = self.pending.lock() else {
                return;
            };
            pending.take()
        };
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
    Ok(RatingResult {
        id,
        rel_path,
        stars: Some(stars),
        updated_at,
    })
}

pub fn clear(conn: &Connection, id: i64) -> Result<RatingResult> {
    let rel_path = image_rel_path(conn, id)?;
    conn.execute(
        "DELETE FROM image_rating WHERE rel_path = ?1",
        params![rel_path],
    )?;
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
    let snapshot = Snapshot {
        version: SNAPSHOT_VERSION,
        exported_at: now_secs(),
        ratings,
    };
    let bytes = serde_json::to_vec_pretty(&snapshot)?;
    write_atomic(&snapshot_path(root), &bytes)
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
    let tx = conn.transaction()?;
    let mut restored = 0u64;
    for entry in snapshot.ratings {
        if !(1..=5).contains(&entry.stars) {
            continue;
        }
        let changed = tx.execute(
            "INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(rel_path) DO UPDATE SET
               stars = excluded.stars,
               updated_at = excluded.updated_at
             WHERE excluded.updated_at > image_rating.updated_at",
            params![entry.rel_path, entry.stars, entry.updated_at],
        )?;
        restored += changed as u64;
    }
    tx.commit()?;
    Ok(restored)
}

pub fn snapshot_path(root: &Path) -> PathBuf {
    root.join(".pixtrace").join("ratings.json")
}

fn image_rel_path(conn: &Connection, id: i64) -> Result<String> {
    conn.query_row(
        "SELECT rel_path FROM image WHERE id = ?1 AND deleted_at IS NULL",
        [id],
        |row| row.get(0),
    )
    .context("图像不存在或已删除")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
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

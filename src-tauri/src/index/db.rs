use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use rusqlite::{Connection, OpenFlags};

pub const SCHEMA_VERSION: i64 = 7;

const SCHEMA_V1: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS image (
  id               INTEGER PRIMARY KEY,
  rel_path         TEXT    NOT NULL UNIQUE,
  file_size        INTEGER NOT NULL,
  mtime_ns         INTEGER NOT NULL,
  width            INTEGER,
  height           INTEGER,
  format           TEXT    NOT NULL DEFAULT 'png',
  parse_status     TEXT    NOT NULL DEFAULT 'pending',
  parse_error      TEXT,
  positive_prompt  TEXT,
  negative_prompt  TEXT,
  prompt_hash      TEXT,
  search_positive  TEXT,
  search_negative  TEXT,
  model_name       TEXT,
  loras            TEXT,
  sampler          TEXT,
  steps            INTEGER,
  cfg              REAL,
  seed             INTEGER,
  indexed_at       INTEGER,
  deleted_at       INTEGER
);

CREATE INDEX IF NOT EXISTS idx_image_prompt_hash
  ON image(prompt_hash) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_image_mtime
  ON image(mtime_ns) WHERE deleted_at IS NULL;

CREATE TABLE IF NOT EXISTS image_asset (
  image_id      INTEGER PRIMARY KEY REFERENCES image(id) ON DELETE CASCADE,
  prompt_json   BLOB,
  workflow_json BLOB,
  raw_text      BLOB
);

CREATE TABLE IF NOT EXISTS image_rating (
  rel_path   TEXT PRIMARY KEY,
  stars      INTEGER NOT NULL CHECK (stars BETWEEN 1 AND 5),
  updated_at INTEGER NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS image_fts USING fts5(
  positive,
  negative,
  model,
  loras,
  tokenize = 'unicode61 remove_diacritics 2'
);
"#;

const SCHEMA_V2: &str = r#"
CREATE INDEX IF NOT EXISTS idx_image_model
  ON image(model_name) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_image_sampler
  ON image(sampler) WHERE deleted_at IS NULL;
"#;

const SCHEMA_V3: &str = r#"
ALTER TABLE image ADD COLUMN metadata_source TEXT;
"#;

const SCHEMA_V4: &str = r#"
CREATE INDEX IF NOT EXISTS idx_image_format
  ON image(format) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_image_parse_status
  ON image(parse_status) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_image_steps
  ON image(steps) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_image_cfg
  ON image(cfg) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_image_seed
  ON image(seed) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_image_width
  ON image(width) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_image_height
  ON image(height) WHERE deleted_at IS NULL;
"#;

const SCHEMA_V5: &str = r#"
CREATE TABLE IF NOT EXISTS tag (
  id         INTEGER PRIMARY KEY,
  name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
  color      TEXT NOT NULL,
  sort_order INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS image_tag (
  rel_path   TEXT NOT NULL,
  tag_id     INTEGER NOT NULL REFERENCES tag(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (rel_path, tag_id)
);

CREATE INDEX IF NOT EXISTS idx_image_tag_tag
  ON image_tag(tag_id, rel_path);

CREATE TABLE IF NOT EXISTS album (
  id         INTEGER PRIMARY KEY,
  name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  sort_order INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS album_image (
  album_id  INTEGER NOT NULL REFERENCES album(id) ON DELETE CASCADE,
  rel_path  TEXT NOT NULL,
  added_at  INTEGER NOT NULL,
  PRIMARY KEY (album_id, rel_path)
);

CREATE INDEX IF NOT EXISTS idx_album_image_rel
  ON album_image(rel_path, album_id);

CREATE TABLE IF NOT EXISTS image_favorite (
  rel_path   TEXT PRIMARY KEY,
  created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS saved_query (
  id          INTEGER PRIMARY KEY,
  name        TEXT NOT NULL,
  kind        TEXT NOT NULL,
  params_json TEXT NOT NULL,
  color       TEXT,
  pinned      INTEGER NOT NULL DEFAULT 0,
  sort_order  INTEGER NOT NULL DEFAULT 0,
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
);
"#;

const SCHEMA_V6: &str = r#"
CREATE TABLE IF NOT EXISTS image_fingerprint (
  rel_path        TEXT PRIMARY KEY,
  content_hash    TEXT,
  dhash           INTEGER,
  hash_version    INTEGER NOT NULL,
  hashed_mtime_ns INTEGER NOT NULL,
  hashed_size     INTEGER NOT NULL,
  computed_at     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_fingerprint_content
  ON image_fingerprint(content_hash);

CREATE INDEX IF NOT EXISTS idx_fingerprint_dhash
  ON image_fingerprint(dhash);
"#;

const SCHEMA_V7: &str = r#"
UPDATE image
SET has_workflow = CASE WHEN EXISTS (
  SELECT 1 FROM image_asset a
  WHERE a.image_id = image.id AND a.workflow_json IS NOT NULL
) THEN 1 ELSE 0 END;

CREATE INDEX IF NOT EXISTS idx_image_has_workflow
  ON image(has_workflow) WHERE deleted_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_image_mtime_path
  ON image(mtime_ns DESC, rel_path ASC) WHERE deleted_at IS NULL;
"#;

pub fn open(path: &Path) -> Result<Connection> {
    let conn =
        Connection::open(path).with_context(|| format!("打开数据库失败: {}", path.display()))?;
    configure(&conn)?;
    migrate(&conn)?;
    Ok(conn)
}

/// 打开一个只用于读取的连接。WAL 模式下读写连接可以并发，
/// 这样统计、搜索、缩略图查询等读操作不必持有工作区写锁。
pub fn open_read(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("打开只读数据库连接失败: {}", path.display()))?;
    configure_read(&conn)?;
    Ok(conn)
}

fn configure(conn: &Connection) -> Result<()> {
    if conn
        .query_row("PRAGMA journal_mode=WAL", [], |row| row.get::<_, String>(0))
        .is_err()
    {
        let _ = conn.query_row("PRAGMA journal_mode=DELETE", [], |row| {
            row.get::<_, String>(0)
        });
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    apply_common_pragmas(conn, 64_000)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(())
}

fn configure_read(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    apply_common_pragmas(conn, 16_000)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(())
}

fn apply_common_pragmas(conn: &Connection, cache_kb: i64) -> Result<()> {
    conn.pragma_update(None, "cache_size", -cache_kb)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    // 256 MiB mmap，让反复扫描/排序少走 syscall；不支持时 SQLite 会忽略。
    let _ = conn.pragma_update(None, "mmap_size", 268_435_456i64);
    Ok(())
}

pub fn migrate(conn: &Connection) -> Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > SCHEMA_VERSION {
        bail!("索引版本 {} 高于当前程序支持的 {}", version, SCHEMA_VERSION);
    }
    if version < SCHEMA_VERSION {
        if version < 1 {
            conn.execute_batch(SCHEMA_V1)?;
        }
        if version < 2 {
            conn.execute_batch(SCHEMA_V2)?;
        }
        if version < 3 {
            conn.execute_batch(SCHEMA_V3)?;
        }
        if version < 4 {
            conn.execute_batch(SCHEMA_V4)?;
        }
        if version < 5 {
            conn.execute_batch(SCHEMA_V5)?;
        }
        if version < 6 {
            conn.execute_batch(SCHEMA_V6)?;
        }
        if version < 7 {
            let has_workflow_column: i64 = conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('image') WHERE name = 'has_workflow'",
                [],
                |row| row.get(0),
            )?;
            if has_workflow_column == 0 {
                conn.execute_batch(
                    "ALTER TABLE image ADD COLUMN has_workflow INTEGER NOT NULL DEFAULT 0;",
                )?;
            }
            conn.execute_batch(SCHEMA_V7)?;
        }
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    Ok(())
}

pub fn schema_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

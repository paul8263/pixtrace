use pixtrace_lib::index::db;

#[test]
fn creates_schema_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.db");

    let conn = db::open(&path).unwrap();
    assert_eq!(db::schema_version(&conn).unwrap(), db::SCHEMA_VERSION);
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM image", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
    drop(conn);

    let conn = db::open(&path).unwrap();
    assert_eq!(db::schema_version(&conn).unwrap(), db::SCHEMA_VERSION);
}

#[test]
fn migrates_v2_database_with_metadata_source_column() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.db");

    let conn = db::open(&path).unwrap();
    conn.execute_batch(
        "ALTER TABLE image DROP COLUMN metadata_source;
         PRAGMA user_version = 2;",
    )
    .unwrap();
    drop(conn);

    let conn = db::open(&path).unwrap();
    assert_eq!(db::schema_version(&conn).unwrap(), db::SCHEMA_VERSION);
    let columns: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('image') WHERE name = 'metadata_source'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(columns, 1);
    let workflow_columns: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('image') WHERE name = 'has_workflow'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(workflow_columns, 1);
    let indexes: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master
             WHERE type = 'index' AND name IN (
               'idx_image_steps', 'idx_image_format',
               'idx_image_has_workflow', 'idx_image_mtime_path'
             )",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexes, 4);
}

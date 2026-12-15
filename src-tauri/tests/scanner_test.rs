use pixtrace_lib::index::db;
use pixtrace_lib::scanner;

#[test]
fn scans_supported_images_and_skips_internal_directory() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".pixtrace")).unwrap();
    std::fs::create_dir_all(dir.path().join("nested")).unwrap();
    std::fs::write(dir.path().join("a.png"), b"x").unwrap();
    std::fs::write(dir.path().join("nested").join("b.JPG"), b"x").unwrap();
    std::fs::write(dir.path().join("c.txt"), b"x").unwrap();
    std::fs::write(dir.path().join(".pixtrace").join("d.png"), b"x").unwrap();

    let db_path = dir.path().join(".pixtrace").join("index.db");
    let mut conn = db::open(&db_path).unwrap();
    let summary = scanner::scan(dir.path(), &mut conn).unwrap();

    assert_eq!(summary.image_count, 2);
    assert_eq!(summary.changed, 2);

    let mut statement = conn
        .prepare("SELECT rel_path FROM image ORDER BY rel_path")
        .unwrap();
    let paths: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(paths, vec!["a.png".to_string(), "nested/b.JPG".to_string()]);
}

#[test]
fn second_scan_reports_no_changes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.png"), b"x").unwrap();
    std::fs::write(dir.path().join("b.webp"), b"x").unwrap();

    let db_path = dir.path().join(".pixtrace").join("index.db");
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let mut conn = db::open(&db_path).unwrap();

    let first = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(first.image_count, 2);
    assert_eq!(first.changed, 2);

    let second = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(second.image_count, 2);
    assert_eq!(second.changed, 0);
}

#[test]
fn marks_missing_files_deleted_and_restores_them() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.png"), b"x").unwrap();
    std::fs::write(dir.path().join("b.png"), b"y").unwrap();

    let db_path = dir.path().join(".pixtrace").join("index.db");
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let mut conn = db::open(&db_path).unwrap();
    let first = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(first.image_count, 2);

    std::fs::remove_file(dir.path().join("a.png")).unwrap();
    let second = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(second.image_count, 1);
    assert_eq!(second.deleted, 1);

    let deleted_at: Option<i64> = conn
        .query_row(
            "SELECT deleted_at FROM image WHERE rel_path = 'a.png'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(deleted_at.is_some());

    std::fs::write(dir.path().join("a.png"), b"restored").unwrap();
    let third = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(third.image_count, 2);
    let status: String = conn
        .query_row(
            "SELECT parse_status FROM image WHERE rel_path = 'a.png'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "pending");
}

#[test]
fn modified_files_are_marked_pending_again() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.png"), b"x").unwrap();
    let db_path = dir.path().join(".pixtrace").join("index.db");
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let mut conn = db::open(&db_path).unwrap();
    scanner::scan(dir.path(), &mut conn).unwrap();
    conn.execute("UPDATE image SET parse_status = 'ok'", [])
        .unwrap();

    std::fs::write(dir.path().join("a.png"), b"changed content").unwrap();
    let second = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(second.changed, 1);
    let status: String = conn
        .query_row(
            "SELECT parse_status FROM image WHERE rel_path = 'a.png'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "pending");
}

#[test]
fn full_scan_handles_more_than_one_batch() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..1_100 {
        std::fs::write(dir.path().join(format!("file-{index:04}.png")), b"x").unwrap();
    }
    let db_path = dir.path().join(".pixtrace").join("index.db");
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let mut conn = db::open(&db_path).unwrap();

    let first = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(first.image_count, 1_100);
    assert_eq!(first.changed, 1_100);

    let second = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(second.image_count, 1_100);
    assert_eq!(second.changed, 0);
    assert_eq!(second.deleted, 0);

    for index in 0..1_100 {
        std::fs::remove_file(dir.path().join(format!("file-{index:04}.png"))).unwrap();
    }
    let third = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(third.image_count, 0);
    assert_eq!(third.deleted, 1_100);
}

#[test]
fn incremental_scan_handles_100_added_modified_and_deleted_files() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..300 {
        std::fs::write(dir.path().join(format!("file-{index:03}.png")), b"x").unwrap();
    }

    let db_path = dir.path().join(".pixtrace").join("index.db");
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let mut conn = db::open(&db_path).unwrap();
    let first = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(first.image_count, 300);
    assert_eq!(first.changed, 300);
    conn.execute("UPDATE image SET parse_status = 'ok'", [])
        .unwrap();

    for index in 0..100 {
        std::fs::write(
            dir.path().join(format!("file-{index:03}.png")),
            b"changed content",
        )
        .unwrap();
    }
    for index in 300..400 {
        std::fs::write(dir.path().join(format!("file-{index:03}.png")), b"x").unwrap();
    }
    for index in 100..200 {
        std::fs::remove_file(dir.path().join(format!("file-{index:03}.png"))).unwrap();
    }

    let second = scanner::scan(dir.path(), &mut conn).unwrap();
    assert_eq!(second.image_count, 300);
    assert_eq!(second.changed, 200);
    assert_eq!(second.deleted, 100);

    let pending: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM image
             WHERE parse_status = 'pending' AND deleted_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pending, 200);
    let deleted: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM image WHERE deleted_at IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(deleted, 100);
    let untouched: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM image
             WHERE parse_status = 'ok' AND deleted_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(untouched, 100);
}

fn setup_scan(dir: &tempfile::TempDir) -> rusqlite::Connection {
    let db_path = dir.path().join(".pixtrace").join("index.db");
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let mut conn = db::open(&db_path).unwrap();
    scanner::scan(dir.path(), &mut conn).unwrap();
    conn.execute("UPDATE image SET parse_status = 'ok'", [])
        .unwrap();
    conn
}

#[test]
fn incremental_scan_only_touches_reported_paths() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.png"), b"a").unwrap();
    std::fs::write(dir.path().join("b.png"), b"b").unwrap();
    let mut conn = setup_scan(&dir);

    std::fs::write(dir.path().join("a.png"), b"changed").unwrap();
    let summary = scanner::scan_paths(dir.path(), &mut conn, &[dir.path().join("a.png")]).unwrap();

    assert_eq!(summary.image_count, 2);
    assert_eq!(summary.changed, 1);
    assert_eq!(summary.deleted, 0);
    let status = |rel_path: &str| -> String {
        conn.query_row(
            "SELECT parse_status FROM image WHERE rel_path = ?1",
            [rel_path],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(status("a.png"), "pending");
    assert_eq!(status("b.png"), "ok");
}

#[test]
fn incremental_scan_reports_no_changes_for_unchanged_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.png"), b"a").unwrap();
    let mut conn = setup_scan(&dir);

    let summary = scanner::scan_paths(dir.path(), &mut conn, &[dir.path().join("a.png")]).unwrap();

    assert_eq!(summary.image_count, 1);
    assert_eq!(summary.changed, 0);
    assert_eq!(summary.deleted, 0);
}

#[test]
fn incremental_scan_adds_new_directory() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = setup_scan(&dir);
    std::fs::create_dir_all(dir.path().join("new")).unwrap();
    std::fs::write(dir.path().join("new").join("a.png"), b"a").unwrap();
    std::fs::write(dir.path().join("new").join("b.png"), b"b").unwrap();

    let summary = scanner::scan_paths(dir.path(), &mut conn, &[dir.path().join("new")]).unwrap();

    assert_eq!(summary.image_count, 2);
    assert_eq!(summary.changed, 2);
    assert_eq!(summary.deleted, 0);
}

#[test]
fn incremental_scan_marks_deleted_directory() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("nested")).unwrap();
    std::fs::write(dir.path().join("nested").join("a.png"), b"a").unwrap();
    std::fs::write(dir.path().join("nested").join("b.png"), b"b").unwrap();
    std::fs::write(dir.path().join("top.png"), b"t").unwrap();
    let mut conn = setup_scan(&dir);

    std::fs::remove_dir_all(dir.path().join("nested")).unwrap();
    let summary = scanner::scan_paths(dir.path(), &mut conn, &[dir.path().join("nested")]).unwrap();

    assert_eq!(summary.image_count, 1);
    assert_eq!(summary.changed, 0);
    assert_eq!(summary.deleted, 2);
    let deleted: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM image
             WHERE deleted_at IS NOT NULL AND rel_path LIKE 'nested/%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(deleted, 2);
}

#[test]
fn incremental_scan_handles_directory_rename() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("old")).unwrap();
    std::fs::write(dir.path().join("old").join("a.png"), b"a").unwrap();
    let mut conn = setup_scan(&dir);

    std::fs::rename(dir.path().join("old"), dir.path().join("new")).unwrap();
    let summary = scanner::scan_paths(
        dir.path(),
        &mut conn,
        &[dir.path().join("old"), dir.path().join("new")],
    )
    .unwrap();

    assert_eq!(summary.image_count, 1);
    assert_eq!(summary.changed, 1);
    assert_eq!(summary.deleted, 1);
    let rel_path: String = conn
        .query_row(
            "SELECT rel_path FROM image WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rel_path, "new/a.png");
}

#[test]
fn incremental_scan_restores_deleted_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.png"), b"a").unwrap();
    let mut conn = setup_scan(&dir);

    std::fs::remove_file(dir.path().join("a.png")).unwrap();
    scanner::scan_paths(dir.path(), &mut conn, &[dir.path().join("a.png")]).unwrap();
    std::fs::write(dir.path().join("a.png"), b"restored").unwrap();

    let summary = scanner::scan_paths(dir.path(), &mut conn, &[dir.path().join("a.png")]).unwrap();
    assert_eq!(summary.image_count, 1);
    assert_eq!(summary.changed, 1);
    let (status, deleted_at): (String, Option<i64>) = conn
        .query_row(
            "SELECT parse_status, deleted_at FROM image WHERE rel_path = 'a.png'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(status, "pending");
    assert!(deleted_at.is_none());
}

#[test]
fn incremental_scan_reconciles_directory_subtree() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("nested")).unwrap();
    std::fs::write(dir.path().join("nested").join("a.png"), b"a").unwrap();
    std::fs::write(dir.path().join("nested").join("b.png"), b"b").unwrap();
    let mut conn = setup_scan(&dir);

    // 只收到目录事件时，目录内漏掉的删除也要被对账掉。
    std::fs::remove_file(dir.path().join("nested").join("b.png")).unwrap();
    let summary = scanner::scan_paths(dir.path(), &mut conn, &[dir.path().join("nested")]).unwrap();
    assert_eq!(summary.image_count, 1);
    assert_eq!(summary.deleted, 1);
    let rel_path: String = conn
        .query_row(
            "SELECT rel_path FROM image WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rel_path, "nested/a.png");
}

#[test]
fn incremental_scan_reconciles_recreated_directory_in_any_event_order() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("nested")).unwrap();
    std::fs::write(dir.path().join("nested").join("a.png"), b"a").unwrap();
    let mut conn = setup_scan(&dir);

    std::fs::remove_dir_all(dir.path().join("nested")).unwrap();
    std::fs::create_dir_all(dir.path().join("nested")).unwrap();
    std::fs::write(dir.path().join("nested").join("b.png"), b"b").unwrap();

    // 文件事件先到、目录事件后到，也不能把刚恢复的 b.png 删掉。
    let summary = scanner::scan_paths(
        dir.path(),
        &mut conn,
        &[
            dir.path().join("nested").join("b.png"),
            dir.path().join("nested"),
        ],
    )
    .unwrap();
    assert_eq!(summary.image_count, 1);
    assert_eq!(summary.deleted, 1);
    let rel_path: String = conn
        .query_row(
            "SELECT rel_path FROM image WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rel_path, "nested/b.png");
}

#[test]
fn relative_event_paths_are_workspace_relative() {
    let root = std::path::Path::new(r"C:\workspace");
    assert_eq!(
        scanner::relative_event_path(root, std::path::Path::new(r"C:\workspace\nested\a.png")),
        Some("nested/a.png".to_string())
    );
    assert_eq!(
        scanner::relative_event_path(root, std::path::Path::new(r"C:\workspace")),
        Some(String::new())
    );
    assert_eq!(
        scanner::relative_event_path(root, std::path::Path::new(r"C:\workspace2\a.png")),
        None
    );
}

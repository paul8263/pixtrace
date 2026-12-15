use pixtrace_lib::index::{db, writer};
use pixtrace_lib::prompt::{Extracted, ParseStatus};
use pixtrace_lib::ratings;
use pixtrace_lib::revision;
use pixtrace_lib::scanner;

#[test]
fn data_changes_bump_revision() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join(".pixtrace").join("index.db");
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let mut conn = db::open(&db_path).unwrap();
    conn.execute(
        "INSERT INTO image(rel_path, file_size, mtime_ns, format, parse_status)
         VALUES ('a.png', 1, 1, 'png', 'pending')",
        [],
    )
    .unwrap();
    let id: i64 = conn
        .query_row("SELECT id FROM image WHERE rel_path = 'a.png'", [], |row| {
            row.get(0)
        })
        .unwrap();

    let before = revision::current();
    writer::write_batch(
        &mut conn,
        &[writer::ParsedImage {
            id,
            width: Some(512),
            height: Some(512),
            status: ParseStatus::Ok.as_str(),
            parse_error: None,
            extracted: Extracted {
                positive: Some("masterpiece".to_string()),
                negative: Some("lowres".to_string()),
                model: Some("sdxl".to_string()),
                sampler: Some("euler".to_string()),
                steps: Some(24),
                cfg: Some(7.0),
                seed: Some(1),
                width: Some(512),
                height: Some(512),
                status: ParseStatus::Ok,
                ..Extracted::default()
            },
            prompt_json: None,
            workflow_json: None,
            raw_text: None,
            metadata_source: Some("png-text".to_string()),
            indexed_at: 1,
        }],
    )
    .unwrap();
    assert!(revision::current() > before);

    let before = revision::current();
    ratings::set(&conn, id, 5).unwrap();
    assert!(revision::current() > before);

    let before = revision::current();
    ratings::clear(&conn, id).unwrap();
    assert!(revision::current() > before);

    let before = revision::current();
    std::fs::write(dir.path().join("b.png"), b"x").unwrap();
    scanner::scan(dir.path(), &mut conn).unwrap();
    assert!(revision::current() > before);
}

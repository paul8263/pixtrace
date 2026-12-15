//! P0 优化的人工基准测试。
//!
//! 这些测试默认忽略，避免拖慢普通 `cargo test`。运行方式：
//!
//! ```text
//! cargo test --release --test p0_bench -- --ignored --nocapture
//! ```
//!
//! 覆盖：
//! - PNG 元数据解析：大 IDAT 时不再整文件读取。
//! - 监听增量对账：单文件变更 vs 全量扫描。
//! - 评级快照：相同快照跳过恢复 vs 真正恢复。
//! - `write_batch`：预编译语句批量写入吞吐。

use std::time::{Duration, Instant};

use pixtrace_lib::index::{db, writer};
use pixtrace_lib::metadata::png;
use pixtrace_lib::prompt::{Extracted, ParseStatus};
use pixtrace_lib::ratings;
use pixtrace_lib::scanner;
use rusqlite::params;

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 12);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out
}

fn build_png(prompt: &str, idat_size: usize) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&1024u32.to_be_bytes());
    ihdr.extend_from_slice(&1024u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);

    let mut text = Vec::new();
    text.extend_from_slice(b"prompt");
    text.push(0);
    text.extend_from_slice(prompt.as_bytes());

    let mut bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
    bytes.extend_from_slice(&chunk(b"IHDR", &ihdr));
    bytes.extend_from_slice(&chunk(b"tEXt", &text));
    bytes.extend_from_slice(&chunk(b"IDAT", &vec![0u8; idat_size]));
    bytes.extend_from_slice(&chunk(b"IEND", &[]));
    bytes
}

fn average<F: FnMut()>(iterations: u32, mut task: F) -> Duration {
    let start = Instant::now();
    for _ in 0..iterations {
        task();
    }
    start.elapsed() / iterations
}

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_png_metadata_skips_image_data() {
    const IDAT_SIZE: usize = 8 * 1024 * 1024;
    const ITERATIONS: u32 = 20;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.png");
    std::fs::write(
        &path,
        build_png(
            r#"{"1":{"class_type":"CLIPTextEncode","inputs":{"text":"masterpiece, 1girl"}}}"#,
            IDAT_SIZE,
        ),
    )
    .unwrap();

    let meta = png::parse(&path).unwrap();
    assert!(meta.text("prompt").is_some());

    let full_read = average(ITERATIONS, || {
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() > IDAT_SIZE);
    });
    let metadata_parse = average(ITERATIONS, || {
        let meta = png::parse(&path).unwrap();
        assert!(meta.text("prompt").is_some());
    });

    println!(
        "PNG metadata (8 MiB IDAT): full read {:?}/iter, parse {:?}/iter, speedup {:.1}x",
        full_read,
        metadata_parse,
        full_read.as_secs_f64() / metadata_parse.as_secs_f64().max(f64::EPSILON)
    );
}

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_incremental_scan_vs_full_scan() {
    const FILES: usize = 2_000;
    const ITERATIONS: u32 = 5;
    let dir = tempfile::tempdir().unwrap();
    for index in 0..FILES {
        std::fs::write(dir.path().join(format!("file-{index:04}.png")), b"x").unwrap();
    }
    let db_path = dir.path().join(".pixtrace").join("index.db");
    std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
    let mut conn = db::open(&db_path).unwrap();
    scanner::scan(dir.path(), &mut conn).unwrap();

    let target = dir.path().join("file-0000.png");
    let mut full_counter = 0usize;
    let full = average(ITERATIONS, || {
        full_counter += 1;
        std::fs::write(&target, vec![b'f'; full_counter]).unwrap();
        scanner::scan(dir.path(), &mut conn).unwrap();
    });
    let mut incremental_counter = 10usize;
    let incremental = average(ITERATIONS, || {
        incremental_counter += 1;
        std::fs::write(&target, vec![b'i'; incremental_counter]).unwrap();
        let summary =
            scanner::scan_paths(dir.path(), &mut conn, std::slice::from_ref(&target)).unwrap();
        assert_eq!(summary.changed, 1);
    });

    println!(
        "scan ({} files): full {:?}/iter, incremental {:?}/iter, speedup {:.1}x",
        FILES,
        full,
        incremental,
        full.as_secs_f64() / incremental.as_secs_f64().max(f64::EPSILON)
    );
}

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_ratings_snapshot_restore() {
    const RATINGS: i64 = 20_000;
    const WARM_ITERATIONS: u32 = 5;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".pixtrace")).unwrap();
    let mut conn = db::open(&dir.path().join(".pixtrace").join("index.db")).unwrap();
    {
        let tx = conn.transaction().unwrap();
        let mut insert = tx
            .prepare("INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)")
            .unwrap();
        for index in 0..RATINGS {
            insert
                .execute(params![
                    format!("file-{index:06}.png"),
                    (index % 5) + 1,
                    1_700_000_000 + index
                ])
                .unwrap();
        }
        drop(insert);
        tx.commit().unwrap();
    }
    ratings::export(&conn, dir.path()).unwrap();

    let warm = average(WARM_ITERATIONS, || {
        let restored = ratings::restore(&mut conn, dir.path()).unwrap();
        assert_eq!(restored, 0);
    });

    conn.execute("DELETE FROM image_rating", []).unwrap();
    let start = Instant::now();
    let restored = ratings::restore(&mut conn, dir.path()).unwrap();
    let cold = start.elapsed();
    assert_eq!(restored, RATINGS as u64);

    println!(
        "ratings restore ({} entries): warm {:?}/iter, cold {:?}, speedup {:.1}x",
        RATINGS,
        warm,
        cold,
        cold.as_secs_f64() / warm.as_secs_f64().max(f64::EPSILON)
    );
}

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_write_batch() {
    const ITEMS: i64 = 10_000;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".pixtrace")).unwrap();
    let mut conn = db::open(&dir.path().join(".pixtrace").join("index.db")).unwrap();
    {
        let tx = conn.transaction().unwrap();
        let mut insert = tx
            .prepare(
                "INSERT INTO image(id, rel_path, file_size, mtime_ns, format, parse_status)
                 VALUES (?1, ?2, ?3, ?4, 'png', 'pending')",
            )
            .unwrap();
        for index in 0..ITEMS {
            insert
                .execute(params![
                    index + 1,
                    format!("file-{index:06}.png"),
                    1024,
                    1_700_000_000 + index
                ])
                .unwrap();
        }
        drop(insert);
        tx.commit().unwrap();
    }

    let items: Vec<writer::ParsedImage> = (0..ITEMS)
        .map(|index| writer::ParsedImage {
            id: index + 1,
            width: Some(512),
            height: Some(512),
            status: ParseStatus::Ok.as_str(),
            parse_error: None,
            extracted: Extracted {
                positive: Some(format!("masterpiece, 1girl, scene {}", index % 100)),
                negative: Some("lowres, blurry".to_string()),
                model: Some("sdxl".to_string()),
                sampler: Some("euler".to_string()),
                steps: Some(24),
                cfg: Some(7.0),
                seed: Some(index),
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
        })
        .collect();

    let start = Instant::now();
    writer::write_batch(&mut conn, &items).unwrap();
    let elapsed = start.elapsed();

    let indexed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM image WHERE parse_status = 'ok'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexed, ITEMS);

    println!(
        "write_batch ({} items): {:?}, {:.0} items/s",
        ITEMS,
        elapsed,
        ITEMS as f64 / elapsed.as_secs_f64().max(f64::EPSILON)
    );
}

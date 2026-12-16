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
//! - 数据修订号：全表聚合 vs O(1) 计数器。
//! - 搜索 COUNT：带/不带评级 join。
//! - 扫描写锁：扫描期间并发评级写入的延迟。

use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use pixtrace_lib::index::{db, query, writer};
use pixtrace_lib::metadata::png;
use pixtrace_lib::prompt::{Extracted, ParseStatus};
use pixtrace_lib::ratings;
use pixtrace_lib::revision;
use pixtrace_lib::scanner;
use rusqlite::{params, params_from_iter};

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

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_revision_key_aggregates() {
    const ROWS: i64 = 20_000;
    const ITERATIONS: u32 = 20;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".pixtrace")).unwrap();
    let mut conn = db::open(&dir.path().join(".pixtrace").join("index.db")).unwrap();
    {
        let tx = conn.transaction().unwrap();
        let mut image = tx
            .prepare(
                "INSERT INTO image(id, rel_path, file_size, mtime_ns, format, parse_status, indexed_at)
                 VALUES (?1, ?2, 1, 1, 'png', 'ok', ?3)",
            )
            .unwrap();
        let mut rating = tx
            .prepare(
                "INSERT INTO image_rating(rel_path, stars, updated_at)
                 VALUES (?1, ?2, ?3)",
            )
            .unwrap();
        for index in 0..ROWS {
            let rel_path = format!("file-{index:06}.png");
            image.execute(params![index + 1, rel_path, index]).unwrap();
            rating
                .execute(params![
                    format!("file-{index:06}.png"),
                    (index % 5) + 1,
                    index
                ])
                .unwrap();
        }
        drop(image);
        drop(rating);
        tx.commit().unwrap();
    }

    let aggregates = average(ITERATIONS, || {
        let (total, max_indexed): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(MAX(indexed_at), 0)
                 FROM image WHERE deleted_at IS NULL",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let (rated, rating_sum, max_updated): (i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(stars), 0), COALESCE(MAX(updated_at), 0)
                 FROM image_rating",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        let _ = format!("workspace|{total}|{max_indexed}|{rated}|{rating_sum}|{max_updated}");
    });
    let counter = average(ITERATIONS, || {
        let _ = format!("workspace|{}", revision::current());
    });

    println!(
        "revision key ({} rows): aggregate {:?}/iter, counter {:?}/iter, speedup {:.0}x",
        ROWS,
        aggregates,
        counter,
        aggregates.as_secs_f64() / counter.as_secs_f64().max(f64::EPSILON)
    );
}

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_search_count_rating_join() {
    const ROWS: i64 = 20_000;
    const ITERATIONS: u32 = 10;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".pixtrace")).unwrap();
    let mut conn = db::open(&dir.path().join(".pixtrace").join("index.db")).unwrap();
    {
        let tx = conn.transaction().unwrap();
        let mut image = tx
            .prepare(
                "INSERT INTO image(id, rel_path, file_size, mtime_ns, format, parse_status)
                 VALUES (?1, ?2, 1024, 1, 'png', 'ok')",
            )
            .unwrap();
        let mut fts = tx
            .prepare(
                "INSERT INTO image_fts(rowid, positive, negative, model, loras)
                 VALUES (?1, 'masterpiece', '', 'sdxl', '')",
            )
            .unwrap();
        let mut rating = tx
            .prepare("INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)")
            .unwrap();
        for index in 0..ROWS {
            let rel_path = format!("file-{index:06}.png");
            image.execute(params![index + 1, rel_path]).unwrap();
            fts.execute([index + 1]).unwrap();
            rating
                .execute(params![
                    format!("file-{index:06}.png"),
                    (index % 5) + 1,
                    index
                ])
                .unwrap();
        }
        drop(image);
        drop(fts);
        drop(rating);
        tx.commit().unwrap();
    }

    let count_without_join = average(ITERATIONS, || {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM image i
                 JOIN image_fts ON image_fts.rowid = i.id
                 WHERE i.deleted_at IS NULL AND image_fts MATCH 'masterpiece'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, ROWS);
    });
    let count_with_join = average(ITERATIONS, || {
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM image i
                 JOIN image_fts ON image_fts.rowid = i.id
                 LEFT JOIN image_rating r ON r.rel_path = i.rel_path
                 WHERE i.deleted_at IS NULL AND image_fts MATCH 'masterpiece'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, ROWS);
    });

    println!(
        "search count ({} rows): without rating join {:?}/iter, with join {:?}/iter, saved {:.1}%",
        ROWS,
        count_without_join,
        count_with_join,
        (1.0 - count_without_join.as_secs_f64() / count_with_join.as_secs_f64().max(f64::EPSILON))
            * 100.0
    );
}

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_scan_lock_latency() {
    const FILES: usize = 10_000;
    let dir = tempfile::tempdir().unwrap();
    for index in 0..FILES {
        std::fs::write(dir.path().join(format!("file-{index:05}.png")), b"x").unwrap();
    }
    std::fs::create_dir_all(dir.path().join(".pixtrace")).unwrap();
    let db_path = dir.path().join(".pixtrace").join("index.db");
    // 先完成建库/迁移，避免两个连接并发首次迁移。
    drop(db::open(&db_path).unwrap());
    let scan_root = dir.path().to_path_buf();
    let scan_db = db_path.clone();
    let barrier = Arc::new(Barrier::new(2));
    let scan_barrier = barrier.clone();
    let scan = thread::spawn(move || {
        let mut conn = db::open(&scan_db).unwrap();
        scan_barrier.wait();
        let start = Instant::now();
        let summary = scanner::scan(&scan_root, &mut conn).unwrap();
        (summary, start.elapsed())
    });

    let rating_conn = db::open(&db_path).unwrap();
    barrier.wait();
    let mut writes = 0u64;
    let mut max_latency = Duration::ZERO;
    let mut index = 0i64;
    while !scan.is_finished() {
        let start = Instant::now();
        rating_conn
            .execute(
                "INSERT INTO image_rating(rel_path, stars, updated_at)
                 VALUES (?1, 5, ?2)
                 ON CONFLICT(rel_path) DO UPDATE SET
                   stars = excluded.stars,
                   updated_at = excluded.updated_at",
                params![format!("rating-{index:06}.png"), index],
            )
            .unwrap();
        max_latency = max_latency.max(start.elapsed());
        writes += 1;
        index += 1;
        thread::sleep(Duration::from_millis(2));
    }
    let (summary, scan_elapsed) = scan.join().unwrap();
    assert_eq!(summary.image_count, FILES as u64);

    println!(
        "scan lock ({} files): scan {:?}, concurrent rating writes {}, max latency {:?}",
        FILES, scan_elapsed, writes, max_latency
    );
}

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_filter_options_split() {
    const ROWS: i64 = 20_000;
    const ITERATIONS: u32 = 10;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".pixtrace")).unwrap();
    let mut conn = db::open(&dir.path().join(".pixtrace").join("index.db")).unwrap();
    {
        let tx = conn.transaction().unwrap();
        let mut image = tx
            .prepare(
                "INSERT INTO image(id, rel_path, file_size, mtime_ns, format, parse_status,
                                   model_name, sampler, loras)
                 VALUES (?1, ?2, 1024, 1, 'png', 'ok', ?3, ?4, ?5)",
            )
            .unwrap();
        let mut rating = tx
            .prepare("INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)")
            .unwrap();
        for index in 0..ROWS {
            let rel_path = format!("file-{index:06}.png");
            image
                .execute(params![
                    index + 1,
                    rel_path,
                    format!("model-{}", index % 4),
                    format!("sampler-{}", index % 3),
                    format!("lora-{}:0.8", index % 5)
                ])
                .unwrap();
            rating
                .execute(params![
                    format!("file-{index:06}.png"),
                    (index % 5) + 1,
                    index
                ])
                .unwrap();
        }
        drop(image);
        drop(rating);
        tx.commit().unwrap();
    }

    let facets = average(ITERATIONS, || {
        query::filter_facets(&conn).unwrap();
    });
    let counts = average(ITERATIONS, || {
        query::rating_counts(&conn).unwrap();
    });
    let full = average(ITERATIONS, || {
        query::filter_options(&conn).unwrap();
    });

    println!(
        "filter options ({} rows): full {:?}/iter, facets {:?}/iter, rating counts {:?}/iter; \
         rating-only refresh avoids {:.0}%",
        ROWS,
        full,
        facets,
        counts,
        (1.0 - counts.as_secs_f64() / full.as_secs_f64().max(f64::EPSILON)) * 100.0
    );
}

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_batch_prefetch() {
    const ROWS: i64 = 20_000;
    const PREFETCH_CHUNK: usize = 500;
    const ITERATIONS: u32 = 5;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".pixtrace")).unwrap();
    let mut conn = db::open(&dir.path().join(".pixtrace").join("index.db")).unwrap();
    let rel_paths: Vec<String> = (0..ROWS)
        .map(|index| format!("file-{index:06}.png"))
        .collect();
    {
        let tx = conn.transaction().unwrap();
        let mut rating = tx
            .prepare("INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)")
            .unwrap();
        for (index, rel_path) in rel_paths.iter().enumerate() {
            rating
                .execute(params![rel_path, (index % 5) + 1, index as i64])
                .unwrap();
        }
        drop(rating);
        tx.commit().unwrap();
    }

    let per_row = average(ITERATIONS, || {
        let mut statement = conn
            .prepare_cached("SELECT stars FROM image_rating WHERE rel_path = ?1")
            .unwrap();
        let mut count = 0;
        for rel_path in &rel_paths {
            let _: i64 = statement.query_row([rel_path], |row| row.get(0)).unwrap();
            count += 1;
        }
        assert_eq!(count, ROWS);
    });
    let prefetched = average(ITERATIONS, || {
        let mut count = 0;
        for chunk in rel_paths.chunks(PREFETCH_CHUNK) {
            let sql = format!(
                "SELECT rel_path, stars FROM image_rating WHERE rel_path IN ({})",
                vec!["?"; chunk.len()].join(",")
            );
            let mut statement = conn.prepare_cached(&sql).unwrap();
            let rows = statement
                .query_map(
                    params_from_iter(chunk.iter().map(|value| value.as_str())),
                    |row| row.get::<_, String>(0),
                )
                .unwrap();
            for row in rows {
                row.unwrap();
                count += 1;
            }
        }
        assert_eq!(count, ROWS);
    });

    println!(
        "batch prefetch ({} rows): per-row {:?}/iter, prefetch {:?}/iter, speedup {:.0}x",
        ROWS,
        per_row,
        prefetched,
        per_row.as_secs_f64() / prefetched.as_secs_f64().max(f64::EPSILON)
    );
}

#[test]
#[ignore = "run with cargo test --release --test p0_bench -- --ignored --nocapture"]
fn bench_ratings_journal_vs_export() {
    const ROWS: i64 = 20_000;
    const ENTRIES: usize = 100;
    const ITERATIONS: u32 = 5;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".pixtrace")).unwrap();
    let mut conn = db::open(&dir.path().join(".pixtrace").join("index.db")).unwrap();
    {
        let tx = conn.transaction().unwrap();
        let mut rating = tx
            .prepare("INSERT INTO image_rating(rel_path, stars, updated_at) VALUES (?1, ?2, ?3)")
            .unwrap();
        for index in 0..ROWS {
            rating
                .execute(params![
                    format!("file-{index:06}.png"),
                    (index % 5) + 1,
                    index
                ])
                .unwrap();
        }
        drop(rating);
        tx.commit().unwrap();
    }
    ratings::export(&conn, dir.path()).unwrap();

    let entries: Vec<ratings::JournalEntry> = (0..ENTRIES)
        .map(|index| ratings::JournalEntry {
            rel_path: format!("journal-{index:04}.png"),
            stars: Some(((index % 5) + 1) as u8),
            updated_at: index as i64,
        })
        .collect();
    let append = average(ITERATIONS, || {
        let _ = std::fs::remove_file(ratings::journal_path(dir.path()));
        ratings::append_journal(dir.path(), &entries).unwrap();
    });
    let full_export = average(ITERATIONS, || {
        let _ = std::fs::remove_file(ratings::snapshot_path(dir.path()));
        ratings::export(&conn, dir.path()).unwrap();
    });

    println!(
        "ratings journal: append {} entries {:?}/iter, full export {} rows {:?}/iter, speedup {:.0}x",
        ENTRIES,
        append,
        ROWS,
        full_export,
        full_export.as_secs_f64() / append.as_secs_f64().max(f64::EPSILON)
    );
}

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use image::imageops::FilterType;
use image::ImageReader;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::AppState;

const HASH_VERSION: i64 = 1;
const HASH_CHUNK: usize = 1 << 20;
const SCAN_BATCH: usize = 50;
const MAX_GROUP_ITEMS: usize = 200;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FingerprintProgress {
    pub running: bool,
    pub phase: String,
    pub total: u64,
    pub done: u64,
    pub failed: u64,
    pub canceled: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FingerprintSummary {
    pub total_images: u64,
    pub fingerprinted: u64,
    pub missing: u64,
    pub exact_groups: u64,
    pub variant_groups: u64,
    pub reclaimable_bytes: u64,
    pub running: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateItem {
    pub id: i64,
    pub rel_path: String,
    pub file_size: i64,
    pub mtime_ns: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub stars: Option<i64>,
    pub model_name: Option<String>,
    pub parse_status: String,
    pub dhash: Option<String>,
    pub distance: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub kind: String,
    pub key: String,
    pub count: u64,
    pub total_bytes: u64,
    pub reclaimable_bytes: u64,
    pub keep_id: i64,
    pub items: Vec<DuplicateItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicatePage {
    pub items: Vec<DuplicateGroup>,
    pub total: u64,
}

type SimilarGroupCache = Arc<Mutex<HashMap<u32, (u64, Arc<Vec<DuplicateGroup>>)>>>;

#[derive(Debug, Default)]
pub struct FingerprintService {
    progress: Arc<Mutex<FingerprintProgress>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    revision: Arc<AtomicU64>,
    similar_cache: SimilarGroupCache,
    summary_cache: Mutex<Option<(String, FingerprintSummary)>>,
}

impl FingerprintService {
    pub fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::SeqCst);
    }

    fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    fn summary_key(&self) -> String {
        format!("{}|{}", self.revision(), crate::revision::image_revision())
    }

    pub fn summary_cached(&self, conn: &Connection) -> Result<FingerprintSummary> {
        let key = self.summary_key();
        if let Ok(cache) = self.summary_cache.lock() {
            if let Some((cached_key, summary)) = cache.as_ref() {
                if cached_key == &key {
                    return Ok(summary.clone());
                }
            }
        }
        let summary = summary(conn)?;
        if let Ok(mut cache) = self.summary_cache.lock() {
            *cache = Some((key, summary.clone()));
        }
        Ok(summary)
    }

    fn similar_groups_cached(
        &self,
        conn: &Connection,
        threshold: u32,
    ) -> Result<Arc<Vec<DuplicateGroup>>> {
        let revision = self.revision();
        if let Ok(cache) = self.similar_cache.lock() {
            if let Some((cached_revision, groups)) = cache.get(&threshold) {
                if *cached_revision == revision {
                    return Ok(groups.clone());
                }
            }
        }
        let groups = Arc::new(compute_similar_groups(conn, threshold)?);
        if let Ok(mut cache) = self.similar_cache.lock() {
            if cache.len() >= 4 {
                cache.clear();
            }
            cache.insert(threshold, (revision, groups.clone()));
        }
        Ok(groups)
    }

    pub fn begin(&self) -> Option<Arc<AtomicBool>> {
        let mut slot = self.cancel.lock().ok()?;
        if slot.is_some() {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        *slot = Some(flag.clone());
        Some(flag)
    }

    pub fn finish(&self) {
        if let Ok(mut slot) = self.cancel.lock() {
            *slot = None;
        }
    }

    pub fn stop(&self) {
        if let Ok(slot) = self.cancel.lock() {
            if let Some(flag) = slot.as_ref() {
                flag.store(true, Ordering::Relaxed);
            }
        }
    }

    pub fn set_progress(&self, progress: FingerprintProgress) {
        if let Ok(mut slot) = self.progress.lock() {
            *slot = progress;
        }
    }

    pub fn progress(&self) -> FingerprintProgress {
        self.progress
            .lock()
            .map(|progress| progress.clone())
            .unwrap_or_default()
    }
}

#[tauri::command]
pub async fn start_fingerprint_scan(app: AppHandle, force: bool) -> Result<bool, String> {
    let state = app.state::<AppState>();
    let Some(cancel) = state.fingerprint.begin() else {
        return Ok(false);
    };
    let handle = app.clone();
    std::thread::spawn(move || run_scan(handle, cancel, force));
    Ok(true)
}

#[tauri::command]
pub fn cancel_fingerprint_scan(state: State<'_, AppState>) {
    state.fingerprint.stop();
}

#[tauri::command]
pub fn get_fingerprint_progress(state: State<'_, AppState>) -> FingerprintProgress {
    state.fingerprint.progress()
}

#[tauri::command]
pub async fn get_fingerprint_summary(app: AppHandle) -> Result<FingerprintSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let running = state.fingerprint.progress().running;
        match state.with_read_opt(|conn, _| state.fingerprint.summary_cached(conn)) {
            Ok(Some(summary)) => Ok(FingerprintSummary { running, ..summary }),
            Ok(None) => Ok(FingerprintSummary {
                running,
                ..FingerprintSummary::default()
            }),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn list_exact_duplicate_groups(
    app: AppHandle,
    offset: Option<u32>,
    limit: Option<u32>,
) -> Result<DuplicatePage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match state.with_read_opt(|conn, _| {
            let total = state.fingerprint.summary_cached(conn)?.exact_groups;
            exact_groups_with_total(
                conn,
                offset.unwrap_or(0) as usize,
                limit.unwrap_or(20) as usize,
                total,
            )
        }) {
            Ok(Some(page)) => Ok(page),
            Ok(None) => Ok(DuplicatePage {
                items: Vec::new(),
                total: 0,
            }),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn list_similar_duplicate_groups(
    app: AppHandle,
    threshold: Option<u32>,
    offset: Option<u32>,
    limit: Option<u32>,
) -> Result<DuplicatePage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let threshold = threshold.unwrap_or(6).min(64);
        match state.with_read_opt(|conn, _| {
            let groups = state.fingerprint.similar_groups_cached(conn, threshold)?;
            let total = groups.len() as u64;
            let items = groups
                .iter()
                .skip(offset.unwrap_or(0) as usize)
                .take(limit.unwrap_or(20) as usize)
                .cloned()
                .collect();
            Ok(DuplicatePage { items, total })
        }) {
            Ok(Some(page)) => Ok(page),
            Ok(None) => Ok(DuplicatePage {
                items: Vec::new(),
                total: 0,
            }),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn list_prompt_variant_groups(
    app: AppHandle,
    offset: Option<u32>,
    limit: Option<u32>,
) -> Result<DuplicatePage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match state.with_read_opt(|conn, _| {
            let total = state.fingerprint.summary_cached(conn)?.variant_groups;
            variant_groups_with_total(
                conn,
                offset.unwrap_or(0) as usize,
                limit.unwrap_or(20) as usize,
                total,
            )
        }) {
            Ok(Some(page)) => Ok(page),
            Ok(None) => Ok(DuplicatePage {
                items: Vec::new(),
                total: 0,
            }),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn find_similar_images(
    app: AppHandle,
    image_id: i64,
    threshold: Option<u32>,
    limit: Option<u32>,
) -> Result<Vec<DuplicateItem>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match state.with_read_opt(|conn, _| {
            find_similar(
                conn,
                image_id,
                threshold.unwrap_or(6).min(64),
                limit.unwrap_or(100) as usize,
            )
        }) {
            Ok(Some(items)) => Ok(items),
            Ok(None) => Ok(Vec::new()),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

fn run_scan(app: AppHandle, cancel: Arc<AtomicBool>, force: bool) {
    let state = app.state::<AppState>();
    let (root, candidates) = match state.with_read(|connection, root| {
        let mut statement = connection.prepare(
            "SELECT i.rel_path, i.mtime_ns, i.file_size,
                    f.content_hash, f.hash_version, f.hashed_mtime_ns, f.hashed_size
             FROM image i
             LEFT JOIN image_fingerprint f ON f.rel_path = i.rel_path
             WHERE i.deleted_at IS NULL
             ORDER BY i.rel_path",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, Option<i64>>(6)?,
            ))
        })?;
        let mut candidates = Vec::new();
        for row in rows {
            let (
                rel_path,
                mtime_ns,
                file_size,
                content_hash,
                hash_version,
                hashed_mtime,
                hashed_size,
            ) = row?;
            if force
                || content_hash.is_none()
                || hash_version != Some(HASH_VERSION)
                || hashed_mtime != Some(mtime_ns)
                || hashed_size != Some(file_size)
            {
                candidates.push((rel_path, mtime_ns, file_size));
            }
        }
        Ok((root.to_path_buf(), candidates))
    }) {
        Ok(value) => value,
        Err(error) => {
            finish_scan(
                &app,
                &state,
                &format!("准备指纹扫描失败: {error}"),
                0,
                0,
                false,
            );
            return;
        }
    };

    let total = candidates.len() as u64;
    if total == 0 {
        finish_scan(&app, &state, "指纹已是最新", 0, 0, false);
        return;
    }
    let expected_root = root.clone();
    set_progress(
        &app,
        &state,
        FingerprintProgress {
            running: true,
            phase: format!("计算指纹 0/{total}"),
            total,
            done: 0,
            failed: 0,
            canceled: false,
        },
    );

    let workers = fingerprint_workers().min(candidates.len()).max(1);
    let next = AtomicUsize::new(0);
    let (sender, receiver) =
        mpsc::sync_channel::<(usize, Result<Option<(String, Option<i64>)>>)>(workers * 4);
    let (done, failed) = std::thread::scope(|scope| {
        for _ in 0..workers {
            let sender = sender.clone();
            let next = &next;
            let cancel = &cancel;
            let root = &root;
            let candidates = &candidates;
            scope.spawn(move || {
                let mut hash_buffer = vec![0u8; HASH_CHUNK];
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    let Some((rel_path, _, _)) = candidates.get(index) else {
                        break;
                    };
                    let path = root.join(rel_path);
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        fingerprint_file(&path, cancel, &mut hash_buffer)
                    }))
                    .map_err(|_| anyhow::anyhow!("指纹计算任务崩溃"))
                    .and_then(|result| result);
                    if sender.send((index, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);

        let mut batch = Vec::with_capacity(SCAN_BATCH);
        let mut done = 0u64;
        let mut failed = 0u64;
        for (index, result) in receiver {
            done += 1;
            match result {
                Ok(Some((content_hash, dhash))) => {
                    let (rel_path, mtime_ns, file_size) = &candidates[index];
                    batch.push((rel_path.clone(), content_hash, dhash, *mtime_ns, *file_size));
                }
                Ok(None) => {}
                Err(error) => {
                    let (rel_path, _, _) = &candidates[index];
                    tracing::warn!(
                        %error,
                        path = %root.join(rel_path).display(),
                        "fingerprint failed"
                    );
                    failed += 1;
                }
            }
            if batch.len() >= SCAN_BATCH {
                if let Err(error) = flush_fingerprints(&state, &mut batch, &expected_root) {
                    tracing::warn!(%error, "fingerprint batch write failed");
                    failed += batch.len() as u64;
                    batch.clear();
                }
                set_progress(
                    &app,
                    &state,
                    FingerprintProgress {
                        running: true,
                        phase: format!("计算指纹 {done}/{total}"),
                        total,
                        done,
                        failed,
                        canceled: false,
                    },
                );
            }
        }
        if let Err(error) = flush_fingerprints(&state, &mut batch, &expected_root) {
            tracing::warn!(%error, "fingerprint final write failed");
            failed += batch.len() as u64;
        }
        (done, failed)
    });
    let canceled = cancel.load(Ordering::Relaxed);
    finish_scan(&app, &state, "指纹扫描完成", done, failed, canceled);
}

fn flush_fingerprints(
    state: &AppState,
    batch: &mut Vec<(String, String, Option<i64>, i64, i64)>,
    expected_root: &Path,
) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| anyhow::anyhow!("工作区状态锁已损坏"))?;
    let Some(workspace) = workspace.as_ref() else {
        bail!("尚未打开工作目录");
    };
    if workspace.root != expected_root {
        bail!("工作区已切换，取消指纹扫描");
    }
    let tx = workspace.db.unchecked_transaction()?;
    let now = now_secs();
    {
        let mut statement = tx.prepare_cached(
            "INSERT INTO image_fingerprint(
               rel_path, content_hash, dhash, hash_version,
               hashed_mtime_ns, hashed_size, computed_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(rel_path) DO UPDATE SET
               content_hash = excluded.content_hash,
               dhash = excluded.dhash,
               hash_version = excluded.hash_version,
               hashed_mtime_ns = excluded.hashed_mtime_ns,
               hashed_size = excluded.hashed_size,
               computed_at = excluded.computed_at",
        )?;
        for (rel_path, content_hash, dhash, mtime_ns, file_size) in batch.drain(..) {
            statement.execute(params![
                rel_path,
                content_hash,
                dhash,
                HASH_VERSION,
                mtime_ns,
                file_size,
                now
            ])?;
        }
    }
    tx.commit()?;
    state.fingerprint.bump_revision();
    Ok(())
}

fn finish_scan(
    app: &AppHandle,
    state: &AppState,
    phase: &str,
    done: u64,
    failed: u64,
    canceled: bool,
) {
    state.fingerprint.finish();
    set_progress(
        app,
        state,
        FingerprintProgress {
            running: false,
            phase: phase.to_string(),
            total: done,
            done,
            failed,
            canceled,
        },
    );
}

fn set_progress(app: &AppHandle, state: &AppState, progress: FingerprintProgress) {
    state.fingerprint.set_progress(progress.clone());
    if let Err(error) = app.emit("fingerprint:progress", progress) {
        tracing::warn!(%error, "fingerprint progress event failed");
    }
}

fn fingerprint_workers() -> usize {
    std::thread::available_parallelism()
        .map(|value| (value.get() / 2).clamp(1, 4))
        .unwrap_or(2)
}

fn fingerprint_file(
    path: &Path,
    cancel: &AtomicBool,
    buffer: &mut [u8],
) -> Result<Option<(String, Option<i64>)>> {
    let Some(content_hash) = hash_file(path, cancel, buffer)? else {
        return Ok(None);
    };
    let dhash = match compute_dhash(path) {
        Ok(hash) => Some(hash as i64),
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "dhash failed");
            None
        }
    };
    Ok(Some((content_hash, dhash)))
}

fn hash_file(path: &Path, cancel: &AtomicBool, buffer: &mut [u8]) -> Result<Option<String>> {
    let mut file = File::open(path).with_context(|| format!("打开文件失败: {}", path.display()))?;
    let mut hasher = blake3::Hasher::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let read = file.read(buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(Some(hasher.finalize().to_hex().to_string()))
}

fn compute_dhash(path: &Path) -> Result<u64> {
    let image = ImageReader::open(path)
        .with_context(|| format!("打开图片失败: {}", path.display()))?
        .with_guessed_format()?
        .decode()?;
    let gray = image.to_luma8();
    let small = image::imageops::resize(&gray, 9, 8, FilterType::Triangle);
    let mut hash = 0u64;
    let mut bit = 0;
    for y in 0..8 {
        for x in 0..8 {
            if small.get_pixel(x + 1, y)[0] > small.get_pixel(x, y)[0] {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    Ok(hash)
}

fn summary(conn: &Connection) -> Result<FingerprintSummary> {
    let total_images: i64 = conn.query_row(
        "SELECT COUNT(*) FROM image WHERE deleted_at IS NULL",
        [],
        |row| row.get(0),
    )?;
    let fingerprinted: i64 = conn.query_row(
        "SELECT COUNT(*) FROM image_fingerprint f
         JOIN image i ON i.rel_path = f.rel_path AND i.deleted_at IS NULL",
        [],
        |row| row.get(0),
    )?;
    let exact_groups: i64 = conn.query_row(
        "SELECT COUNT(*) FROM (
           SELECT f.content_hash
           FROM image_fingerprint f
           JOIN image i ON i.rel_path = f.rel_path AND i.deleted_at IS NULL
           WHERE f.content_hash IS NOT NULL
           GROUP BY f.content_hash
           HAVING COUNT(*) > 1
         )",
        [],
        |row| row.get(0),
    )?;
    let variant_groups: i64 = conn.query_row(
        "SELECT COUNT(*) FROM (
           SELECT prompt_hash
           FROM image
           WHERE deleted_at IS NULL AND prompt_hash IS NOT NULL AND seed IS NOT NULL
           GROUP BY prompt_hash
           HAVING COUNT(DISTINCT seed) > 1
         )",
        [],
        |row| row.get(0),
    )?;
    let reclaimable_bytes: i64 = conn.query_row(
        "SELECT COALESCE(SUM(duplicate_size), 0) FROM (
           SELECT SUM(i.file_size) - MAX(i.file_size) AS duplicate_size
           FROM image_fingerprint f
           JOIN image i ON i.rel_path = f.rel_path AND i.deleted_at IS NULL
           WHERE f.content_hash IS NOT NULL
           GROUP BY f.content_hash
           HAVING COUNT(*) > 1
         )",
        [],
        |row| row.get(0),
    )?;
    Ok(FingerprintSummary {
        total_images: total_images.max(0) as u64,
        fingerprinted: fingerprinted.max(0) as u64,
        missing: (total_images - fingerprinted).max(0) as u64,
        exact_groups: exact_groups.max(0) as u64,
        variant_groups: variant_groups.max(0) as u64,
        reclaimable_bytes: reclaimable_bytes.max(0) as u64,
        running: false,
    })
}

#[cfg(test)]
fn exact_groups(conn: &Connection, offset: usize, limit: usize) -> Result<DuplicatePage> {
    let total = exact_total(conn)?;
    exact_groups_with_total(conn, offset, limit, total)
}

#[cfg(test)]
fn exact_total(conn: &Connection) -> Result<u64> {
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM (
           SELECT f.content_hash
           FROM image_fingerprint f
           JOIN image i ON i.rel_path = f.rel_path AND i.deleted_at IS NULL
           WHERE f.content_hash IS NOT NULL
           GROUP BY f.content_hash
           HAVING COUNT(*) > 1
         )",
        [],
        |row| row.get(0),
    )?;
    Ok(total.max(0) as u64)
}

fn exact_groups_with_total(
    conn: &Connection,
    offset: usize,
    limit: usize,
    total: u64,
) -> Result<DuplicatePage> {
    let limit = limit.clamp(1, 100);
    let mut statement = conn.prepare(
        "SELECT f.content_hash
         FROM image_fingerprint f
         JOIN image i ON i.rel_path = f.rel_path AND i.deleted_at IS NULL
         WHERE f.content_hash IS NOT NULL
         GROUP BY f.content_hash
         HAVING COUNT(*) > 1
         ORDER BY SUM(i.file_size) DESC, f.content_hash
         LIMIT ?1 OFFSET ?2",
    )?;
    let hashes = statement
        .query_map(params![limit as i64, offset as i64], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut groups = Vec::new();
    for hash in hashes {
        let items = load_items(conn, "f.content_hash = ?1", hash.clone(), MAX_GROUP_ITEMS)?;
        if items.len() < 2 {
            continue;
        }
        groups.push(make_group("exact", hash, items));
    }
    Ok(DuplicatePage {
        items: groups,
        total,
    })
}

#[cfg(test)]
fn similar_groups(
    conn: &Connection,
    threshold: u32,
    offset: usize,
    limit: usize,
) -> Result<DuplicatePage> {
    let groups = compute_similar_groups(conn, threshold)?;
    let total = groups.len() as u64;
    let items = groups
        .into_iter()
        .skip(offset)
        .take(limit.clamp(1, 100))
        .collect();
    Ok(DuplicatePage { items, total })
}

fn compute_similar_groups(conn: &Connection, threshold: u32) -> Result<Vec<DuplicateGroup>> {
    let candidates = load_similar_candidates(conn)?;
    let mut union = UnionFind::new(candidates.len());
    let mut nodes = Vec::with_capacity(candidates.len());
    if let Some(first) = candidates.first() {
        nodes.push(BkNode {
            hash: first.hash,
            index: 0,
            children: Vec::new(),
        });
        for (index, candidate) in candidates.iter().enumerate().skip(1) {
            insert_bk(&mut nodes, 0, candidate.hash, index);
        }
        for (index, candidate) in candidates.iter().enumerate() {
            let mut neighbors = Vec::new();
            search_bk(&nodes, 0, candidate.hash, threshold, &mut neighbors);
            for neighbor in neighbors {
                if neighbor > index {
                    union.union(index, neighbor);
                }
            }
        }
    }
    let mut grouped: HashMap<usize, Vec<usize>> = HashMap::new();
    for index in 0..candidates.len() {
        grouped.entry(union.find(index)).or_default().push(index);
    }
    let candidate_by_id: HashMap<i64, usize> = candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| (candidate.item.id, index))
        .collect();
    let mut groups: Vec<DuplicateGroup> = grouped
        .into_values()
        .filter(|indices| indices.len() > 1)
        .map(|indices| {
            let items: Vec<DuplicateItem> = indices
                .iter()
                .map(|index| candidates[*index].item.clone())
                .collect();
            let mut group = make_group("similar", String::new(), items);
            group.key = group
                .items
                .iter()
                .map(|item| item.id)
                .min()
                .map(|id| format!("similar-{id}"))
                .unwrap_or_default();
            if let Some(keep_hash) = candidate_by_id
                .get(&group.keep_id)
                .map(|index| candidates[*index].hash)
            {
                for item in &mut group.items {
                    if let Some(index) = candidate_by_id.get(&item.id) {
                        item.distance = Some(hamming(keep_hash, candidates[*index].hash));
                    }
                }
            }
            group
        })
        .collect();
    groups.sort_by(|left, right| {
        right
            .reclaimable_bytes
            .cmp(&left.reclaimable_bytes)
            .then(right.count.cmp(&left.count))
    });
    Ok(groups)
}

fn variant_groups_with_total(
    conn: &Connection,
    offset: usize,
    limit: usize,
    total: u64,
) -> Result<DuplicatePage> {
    let limit = limit.clamp(1, 100);
    let mut statement = conn.prepare(
        "SELECT prompt_hash
         FROM image
         WHERE deleted_at IS NULL AND prompt_hash IS NOT NULL AND seed IS NOT NULL
         GROUP BY prompt_hash
         HAVING COUNT(DISTINCT seed) > 1
         ORDER BY COUNT(*) DESC, prompt_hash
         LIMIT ?1 OFFSET ?2",
    )?;
    let hashes = statement
        .query_map(params![limit as i64, offset as i64], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut groups = Vec::new();
    for hash in hashes {
        let items = load_items(conn, "i.prompt_hash = ?1", hash.clone(), MAX_GROUP_ITEMS)?;
        if items.len() > 1 {
            groups.push(make_group("variant", hash, items));
        }
    }
    Ok(DuplicatePage {
        items: groups,
        total,
    })
}

fn find_similar(
    conn: &Connection,
    image_id: i64,
    threshold: u32,
    limit: usize,
) -> Result<Vec<DuplicateItem>> {
    let source: Option<(u64, DuplicateItem)> = conn
        .query_row(
            "SELECT f.dhash, i.id, i.rel_path, i.file_size, i.mtime_ns, i.width, i.height,
                    r.stars, i.model_name, i.parse_status
             FROM image_fingerprint f
             JOIN image i ON i.rel_path = f.rel_path AND i.deleted_at IS NULL
             LEFT JOIN image_rating r ON r.rel_path = i.rel_path
             WHERE i.id = ?1 AND f.dhash IS NOT NULL",
            [image_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)? as u64,
                    DuplicateItem {
                        id: row.get(1)?,
                        rel_path: row.get(2)?,
                        file_size: row.get(3)?,
                        mtime_ns: row.get(4)?,
                        width: row.get(5)?,
                        height: row.get(6)?,
                        stars: row.get(7)?,
                        model_name: row.get(8)?,
                        parse_status: row.get(9)?,
                        dhash: Some(format_hash(row.get::<_, i64>(0)? as u64)),
                        distance: None,
                    },
                ))
            },
        )
        .optional()?;
    let Some((source_hash, _)) = source else {
        return Ok(Vec::new());
    };
    let candidates = load_similar_candidates(conn)?;
    let mut items: Vec<DuplicateItem> = candidates
        .into_iter()
        .filter(|candidate| candidate.item.id != image_id)
        .filter_map(|candidate| {
            let distance = hamming(source_hash, candidate.hash);
            if distance > threshold {
                return None;
            }
            let mut item = candidate.item;
            item.distance = Some(distance);
            Some(item)
        })
        .collect();
    items.sort_by(|left, right| {
        left.distance
            .cmp(&right.distance)
            .then(right.stars.unwrap_or(0).cmp(&left.stars.unwrap_or(0)))
            .then(right.file_size.cmp(&left.file_size))
    });
    items.truncate(limit.clamp(1, 200));
    Ok(items)
}

fn load_items(
    conn: &Connection,
    condition: &str,
    value: String,
    limit: usize,
) -> Result<Vec<DuplicateItem>> {
    let sql = format!(
        "SELECT i.id, i.rel_path, i.file_size, i.mtime_ns, i.width, i.height,
                r.stars, i.model_name, i.parse_status, f.dhash
         FROM image i
         JOIN image_fingerprint f ON f.rel_path = i.rel_path
         LEFT JOIN image_rating r ON r.rel_path = i.rel_path
         WHERE i.deleted_at IS NULL AND {condition}
         ORDER BY COALESCE(r.stars, 0) DESC,
                  (COALESCE(i.width, 0) * COALESCE(i.height, 0)) DESC,
                  i.file_size DESC, i.mtime_ns DESC
         LIMIT ?2"
    );
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(rusqlite::params![value, limit as i64], |row| {
        Ok(DuplicateItem {
            id: row.get(0)?,
            rel_path: row.get(1)?,
            file_size: row.get(2)?,
            mtime_ns: row.get(3)?,
            width: row.get(4)?,
            height: row.get(5)?,
            stars: row.get(6)?,
            model_name: row.get(7)?,
            parse_status: row.get(8)?,
            dhash: row
                .get::<_, Option<i64>>(9)?
                .map(|hash| format_hash(hash as u64)),
            distance: None,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn make_group(kind: &str, key: String, mut items: Vec<DuplicateItem>) -> DuplicateGroup {
    items.sort_by(|left, right| {
        right
            .stars
            .unwrap_or(0)
            .cmp(&left.stars.unwrap_or(0))
            .then(
                (right.width.unwrap_or(0) * right.height.unwrap_or(0))
                    .cmp(&(left.width.unwrap_or(0) * left.height.unwrap_or(0))),
            )
            .then(right.file_size.cmp(&left.file_size))
            .then(right.mtime_ns.cmp(&left.mtime_ns))
    });
    let keep_id = items.first().map(|item| item.id).unwrap_or(0);
    let total_bytes = items
        .iter()
        .map(|item| item.file_size.max(0) as u64)
        .sum::<u64>();
    let keep_size = items
        .first()
        .map(|item| item.file_size.max(0) as u64)
        .unwrap_or(0);
    DuplicateGroup {
        kind: kind.to_string(),
        key,
        count: items.len() as u64,
        total_bytes,
        reclaimable_bytes: total_bytes.saturating_sub(keep_size),
        keep_id,
        items,
    }
}

#[derive(Clone)]
struct SimilarCandidate {
    hash: u64,
    item: DuplicateItem,
}

fn load_similar_candidates(conn: &Connection) -> Result<Vec<SimilarCandidate>> {
    let mut statement = conn.prepare(
        "SELECT i.id, i.rel_path, i.file_size, i.mtime_ns, i.width, i.height,
                r.stars, i.model_name, i.parse_status, f.dhash
         FROM image i
         JOIN image_fingerprint f ON f.rel_path = i.rel_path
         LEFT JOIN image_rating r ON r.rel_path = i.rel_path
         WHERE i.deleted_at IS NULL AND f.dhash IS NOT NULL",
    )?;
    let rows = statement.query_map([], |row| {
        let hash = row.get::<_, i64>(9)? as u64;
        Ok(SimilarCandidate {
            hash,
            item: DuplicateItem {
                id: row.get(0)?,
                rel_path: row.get(1)?,
                file_size: row.get(2)?,
                mtime_ns: row.get(3)?,
                width: row.get(4)?,
                height: row.get(5)?,
                stars: row.get(6)?,
                model_name: row.get(7)?,
                parse_status: row.get(8)?,
                dhash: Some(format_hash(hash)),
                distance: None,
            },
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

struct BkNode {
    hash: u64,
    index: usize,
    children: Vec<(u32, usize)>,
}

fn insert_bk(nodes: &mut Vec<BkNode>, node_index: usize, hash: u64, index: usize) {
    let distance = hamming(nodes[node_index].hash, hash);
    if let Some((_, child)) = nodes[node_index]
        .children
        .iter()
        .find(|(edge, _)| *edge == distance)
    {
        let child = *child;
        insert_bk(nodes, child, hash, index);
    } else {
        let new_index = nodes.len();
        nodes.push(BkNode {
            hash,
            index,
            children: Vec::new(),
        });
        nodes[node_index].children.push((distance, new_index));
    }
}

fn search_bk(nodes: &[BkNode], node_index: usize, hash: u64, threshold: u32, out: &mut Vec<usize>) {
    let distance = hamming(nodes[node_index].hash, hash);
    if distance <= threshold {
        out.push(nodes[node_index].index);
    }
    let min = distance.saturating_sub(threshold);
    let max = distance.saturating_add(threshold);
    for (edge, child) in &nodes[node_index].children {
        if *edge >= min && *edge <= max {
            search_bk(nodes, *child, hash, threshold, out);
        }
    }
}

fn hamming(left: u64, right: u64) -> u32 {
    (left ^ right).count_ones()
}

fn format_hash(hash: u64) -> String {
    format!("{hash:016x}")
}

struct UnionFind {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl UnionFind {
    fn new(size: usize) -> Self {
        Self {
            parent: (0..size).collect(),
            rank: vec![0; size],
        }
    }

    fn find(&mut self, value: usize) -> usize {
        if self.parent[value] != value {
            let root = self.find(self.parent[value]);
            self.parent[value] = root;
        }
        self.parent[value]
    }

    fn union(&mut self, left: usize, right: usize) {
        let left = self.find(left);
        let right = self.find(right);
        if left == right {
            return;
        }
        if self.rank[left] < self.rank[right] {
            self.parent[left] = right;
        } else if self.rank[left] > self.rank[right] {
            self.parent[right] = left;
        } else {
            self.parent[right] = left;
            self.rank[left] += 1;
        }
    }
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
    use crate::index::db;

    fn insert_image(conn: &Connection, rel_path: &str, size: i64) -> i64 {
        conn.execute(
            "INSERT INTO image(rel_path, file_size, mtime_ns, width, height, format, parse_status)
             VALUES (?1, ?2, 1, 512, 512, 'png', 'ok')",
            params![rel_path, size],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn insert_fingerprint(conn: &Connection, rel_path: &str, content: &str, dhash: u64) {
        conn.execute(
            "INSERT INTO image_fingerprint(
               rel_path, content_hash, dhash, hash_version,
               hashed_mtime_ns, hashed_size, computed_at
             ) VALUES (?1, ?2, ?3, ?4, 1, 100, 1)",
            params![rel_path, content, dhash as i64, HASH_VERSION],
        )
        .unwrap();
    }

    #[test]
    fn hamming_and_bk_tree_find_near_hashes() {
        assert_eq!(hamming(0, 0), 0);
        assert_eq!(hamming(0, 0b111), 3);
        let mut nodes = vec![BkNode {
            hash: 0,
            index: 0,
            children: Vec::new(),
        }];
        insert_bk(&mut nodes, 0, 1, 1);
        insert_bk(&mut nodes, 0, u64::MAX, 2);
        let mut found = Vec::new();
        search_bk(&nodes, 0, 0, 1, &mut found);
        assert!(found.contains(&0));
        assert!(found.contains(&1));
        assert!(!found.contains(&2));
    }

    #[test]
    fn groups_exact_and_similar_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(&dir.path().join("index.db")).unwrap();
        insert_image(&conn, "a.png", 100);
        insert_image(&conn, "b.png", 80);
        insert_image(&conn, "c.png", 120);
        insert_fingerprint(&conn, "a.png", "same", 0);
        insert_fingerprint(&conn, "b.png", "same", 1);
        insert_fingerprint(&conn, "c.png", "other", u64::MAX);

        let exact = exact_groups(&conn, 0, 20).unwrap();
        assert_eq!(exact.total, 1);
        assert_eq!(exact.items[0].count, 2);

        let similar = similar_groups(&conn, 1, 0, 20).unwrap();
        assert_eq!(similar.total, 1);
        assert_eq!(similar.items[0].count, 2);
    }

    #[test]
    fn fingerprints_file_and_respects_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([10, 20, 30, 255]))
            .save(&path)
            .unwrap();

        let cancel = AtomicBool::new(false);
        let mut buffer = vec![0u8; HASH_CHUNK];
        let first = fingerprint_file(&path, &cancel, &mut buffer)
            .unwrap()
            .expect("fingerprint");
        let second = fingerprint_file(&path, &cancel, &mut buffer)
            .unwrap()
            .expect("fingerprint");
        assert_eq!(first, second);
        assert!(first.1.is_some());
        assert!((1..=4).contains(&fingerprint_workers()));

        cancel.store(true, Ordering::Relaxed);
        assert!(fingerprint_file(&path, &cancel, &mut buffer)
            .unwrap()
            .is_none());
    }
}

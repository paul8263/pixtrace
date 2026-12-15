use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result};
use filetime::FileTime;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, GenericImageView, ImageReader};
use serde::Serialize;
use tokio::sync::{mpsc, oneshot};
use walkdir::WalkDir;

pub const GRID_THUMB_SIZE: u32 = 320;
pub const MAX_THUMB_SIZE: u32 = 1024;
const ENFORCE_INTERVAL: Duration = Duration::from_secs(60);
const THUMB_QUEUE_CAPACITY: usize = 512;
const LRU_RUNTIME_SEQ_BASE: u64 = 1_000_000_000;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static LAST_ENFORCE: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub thumb_count: u64,
    pub thumb_bytes: u64,
    pub db_bytes: u64,
    pub limit_bytes: u64,
}

pub fn cache_dir(root: &Path) -> PathBuf {
    root.join(".pixtrace").join("cache").join("thumbs")
}

pub fn thumb_path(
    root: &Path,
    rel_path: &str,
    file_size: i64,
    mtime_ns: i64,
    size: u32,
) -> PathBuf {
    let key = blake3::hash(format!("{rel_path}|{file_size}|{mtime_ns}|{size}").as_bytes())
        .to_hex()
        .to_string();
    let prefix = &key[..2];
    cache_dir(root).join(prefix).join(format!("{key}.webp"))
}

pub fn ensure_thumb(
    root: &Path,
    source: &Path,
    rel_path: &str,
    file_size: i64,
    mtime_ns: i64,
    size: u32,
    limit_bytes: u64,
) -> Result<PathBuf> {
    let cache_path = generate_thumb(root, source, rel_path, file_size, mtime_ns, size)?;
    touch(&cache_path);
    maybe_enforce_limit(root, limit_bytes);
    Ok(cache_path)
}

fn generate_thumb(
    root: &Path,
    source: &Path,
    rel_path: &str,
    file_size: i64,
    mtime_ns: i64,
    size: u32,
) -> Result<PathBuf> {
    let size = size.clamp(64, MAX_THUMB_SIZE);
    let cache_path = thumb_path(root, rel_path, file_size, mtime_ns, size);
    if cache_path.exists() {
        return Ok(cache_path);
    }

    let image = ImageReader::open(source)
        .with_context(|| format!("打开图像失败: {}", source.display()))?
        .with_guessed_format()?
        .decode()
        .with_context(|| format!("解码图像失败: {}", source.display()))?;
    let has_alpha = image.color().has_alpha();
    let thumbnail = image.thumbnail(size, size);
    let (width, height) = thumbnail.dimensions();

    if let Some(parent) = cache_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建缩略图目录失败: {}", parent.display()))?;
    }

    let temp_path = cache_path.with_file_name(format!(
        ".{}.{}.{}.tmp",
        cache_path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("thumb"),
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));

    {
        let file = File::create(&temp_path)
            .with_context(|| format!("创建缩略图失败: {}", temp_path.display()))?;
        let mut writer = BufWriter::new(file);
        let encoder = WebPEncoder::new_lossless(&mut writer);
        if has_alpha {
            let rgba = thumbnail.to_rgba8();
            encoder
                .encode(rgba.as_raw(), width, height, ExtendedColorType::Rgba8)
                .context("编码 WebP 缩略图失败")?;
        } else {
            let rgb = thumbnail.to_rgb8();
            encoder
                .encode(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
                .context("编码 WebP 缩略图失败")?;
        }
        writer.flush()?;
    }

    if let Err(error) = fs::rename(&temp_path, &cache_path) {
        let _ = fs::remove_file(&temp_path);
        if !cache_path.exists() {
            return Err(error).context("保存缩略图失败");
        }
    }

    Ok(cache_path)
}

#[derive(Debug, Clone)]
pub struct ThumbRequest {
    pub root: PathBuf,
    pub source: PathBuf,
    pub rel_path: String,
    pub file_size: i64,
    pub mtime_ns: i64,
    pub size: u32,
    pub limit_bytes: u64,
}

struct ThumbJob {
    key: String,
    root: PathBuf,
    source: PathBuf,
    rel_path: String,
    file_size: i64,
    mtime_ns: i64,
    size: u32,
    limit_bytes: u64,
    generation: u64,
}

struct LruEntry {
    path: PathBuf,
    size: u64,
    seq: u64,
}

struct LruState {
    entries: HashMap<String, LruEntry>,
    order: BTreeMap<u64, String>,
    total_bytes: u64,
    next_seq: u64,
    initialized: bool,
}

impl LruState {
    fn new_for_workspace() -> Self {
        Self {
            entries: HashMap::new(),
            order: BTreeMap::new(),
            total_bytes: 0,
            next_seq: LRU_RUNTIME_SEQ_BASE,
            initialized: false,
        }
    }

    fn new_initialized() -> Self {
        Self {
            initialized: true,
            ..Self::new_for_workspace()
        }
    }

    fn touch(&mut self, path: &Path, size: u64) {
        let key = path.to_string_lossy().to_string();
        if let Some(previous) = self.entries.get(&key) {
            self.order.remove(&previous.seq);
            self.total_bytes = self.total_bytes.saturating_sub(previous.size);
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.entries.insert(
            key.clone(),
            LruEntry {
                path: path.to_path_buf(),
                size,
                seq,
            },
        );
        self.order.insert(seq, key);
        self.total_bytes = self.total_bytes.saturating_add(size);
    }

    fn insert_initial(&mut self, path: &Path, size: u64, seq: u64) {
        let key = path.to_string_lossy().to_string();
        if self.entries.contains_key(&key) {
            return;
        }
        self.entries.insert(
            key.clone(),
            LruEntry {
                path: path.to_path_buf(),
                size,
                seq,
            },
        );
        self.order.insert(seq, key);
        self.total_bytes = self.total_bytes.saturating_add(size);
    }

    fn reinsert_recent(&mut self, key: &str, entry: LruEntry) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.entries.insert(
            key.to_string(),
            LruEntry {
                path: entry.path,
                size: entry.size,
                seq,
            },
        );
        self.order.insert(seq, key.to_string());
        self.total_bytes = self.total_bytes.saturating_add(entry.size);
    }
}

type ThumbWaiters = Vec<oneshot::Sender<Result<PathBuf, String>>>;
type InflightMap = HashMap<String, ThumbWaiters>;

struct ThumbInner {
    sender: mpsc::Sender<ThumbJob>,
    inflight: Mutex<InflightMap>,
    lru: Mutex<LruState>,
    generation: AtomicU64,
    last_enforce: Mutex<Option<Instant>>,
    last_limit: AtomicU64,
    #[cfg(test)]
    generated: AtomicU64,
}

impl ThumbInner {
    fn finish(&self, key: &str, result: Result<PathBuf, String>) {
        let waiters = self
            .inflight
            .lock()
            .ok()
            .and_then(|mut inflight| inflight.remove(key));
        if let Some(waiters) = waiters {
            for waiter in waiters {
                let _ = waiter.send(result.clone());
            }
        }
    }

    fn fail_all(&self, message: &str) {
        let pending = self
            .inflight
            .lock()
            .ok()
            .map(|mut inflight| std::mem::take(&mut *inflight));
        if let Some(pending) = pending {
            for waiters in pending.into_values() {
                for waiter in waiters {
                    let _ = waiter.send(Err(message.to_string()));
                }
            }
        }
    }

    fn evict_to_limit(&self, limit_bytes: u64, generation: u64) -> Result<u64> {
        let mut evicted = 0u64;
        let mut attempts = 0usize;
        loop {
            if self.generation.load(Ordering::SeqCst) != generation {
                return Ok(evicted);
            }
            let candidate = {
                let mut lru = self
                    .lru
                    .lock()
                    .map_err(|_| anyhow::anyhow!("缩略图 LRU 锁已损坏"))?;
                if !lru.initialized || lru.total_bytes <= limit_bytes {
                    return Ok(evicted);
                }
                let Some((seq, key)) = lru
                    .order
                    .iter()
                    .next()
                    .map(|(seq, key)| (*seq, key.clone()))
                else {
                    return Ok(evicted);
                };
                let Some(entry) = lru.entries.remove(&key) else {
                    lru.order.remove(&seq);
                    continue;
                };
                lru.order.remove(&seq);
                lru.total_bytes = lru.total_bytes.saturating_sub(entry.size);
                (key, entry)
            };
            attempts += 1;
            if attempts > 100_000 {
                return Ok(evicted);
            }
            let (key, entry) = candidate;
            match fs::remove_file(&entry.path) {
                Ok(()) => evicted += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => evicted += 1,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        path = %entry.path.display(),
                        "thumbnail cache eviction failed"
                    );
                    if let Ok(mut lru) = self.lru.lock() {
                        lru.reinsert_recent(&key, entry);
                    }
                }
            }
        }
    }
}

/// 缩略图专用服务：有界工作池 + 同 key single-flight + 内存 LRU。
pub struct ThumbnailService {
    inner: Arc<ThumbInner>,
}

impl Default for ThumbnailService {
    fn default() -> Self {
        Self::new()
    }
}

impl ThumbnailService {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel(THUMB_QUEUE_CAPACITY);
        let inner = Arc::new(ThumbInner {
            sender,
            inflight: Mutex::new(HashMap::new()),
            lru: Mutex::new(LruState::new_for_workspace()),
            generation: AtomicU64::new(0),
            last_enforce: Mutex::new(None),
            last_limit: AtomicU64::new(0),
            #[cfg(test)]
            generated: AtomicU64::new(0),
        });
        let receiver = Arc::new(Mutex::new(receiver));
        for index in 0..thumbnail_workers() {
            let worker_inner = Arc::clone(&inner);
            let worker_receiver = Arc::clone(&receiver);
            let _ = std::thread::Builder::new()
                .name(format!("pixtrace-thumb-{index}"))
                .spawn(move || thumbnail_worker(worker_inner, worker_receiver));
        }
        Self { inner }
    }

    /// 请求缩略图。相同 key 的并发请求只会生成一次。
    pub async fn ensure(&self, request: ThumbRequest) -> Result<PathBuf, String> {
        let size = request.size.clamp(64, MAX_THUMB_SIZE);
        let cache_path = thumb_path(
            &request.root,
            &request.rel_path,
            request.file_size,
            request.mtime_ns,
            size,
        );
        self.inner
            .last_limit
            .store(request.limit_bytes, Ordering::Relaxed);
        if let Ok(metadata) = fs::metadata(&cache_path) {
            if metadata.is_file() {
                if let Ok(mut lru) = self.inner.lru.lock() {
                    lru.touch(&cache_path, metadata.len());
                }
                touch_with_metadata(&cache_path, &metadata);
                return Ok(cache_path);
            }
        }

        let key = format!(
            "{}|{}|{}|{}|{}",
            request.root.display(),
            request.rel_path,
            request.file_size,
            request.mtime_ns,
            size
        );
        let generation = self.inner.generation.load(Ordering::SeqCst);
        let (receiver, leader) = {
            let mut inflight = self
                .inner
                .inflight
                .lock()
                .map_err(|_| "缩略图任务锁已损坏".to_string())?;
            if let Some(waiters) = inflight.get_mut(&key) {
                let (sender, receiver) = oneshot::channel();
                waiters.push(sender);
                (receiver, false)
            } else {
                let (sender, receiver) = oneshot::channel();
                inflight.insert(key.clone(), vec![sender]);
                (receiver, true)
            }
        };

        if leader {
            let job = ThumbJob {
                key: key.clone(),
                root: request.root,
                source: request.source,
                rel_path: request.rel_path,
                file_size: request.file_size,
                mtime_ns: request.mtime_ns,
                size,
                limit_bytes: request.limit_bytes,
                generation,
            };
            if self.inner.sender.send(job).await.is_err() {
                self.inner
                    .finish(&key, Err("缩略图工作队列已关闭".to_string()));
            }
        }

        receiver.await.map_err(|_| "缩略图任务已取消".to_string())?
    }

    /// 工作区切换时清理 inflight / LRU，并后台重建缓存索引。
    pub fn reset(&self, root: &Path, limit_bytes: u64) {
        let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.inner.last_limit.store(limit_bytes, Ordering::Relaxed);
        self.inner.fail_all("工作区已切换");
        if let Ok(mut lru) = self.inner.lru.lock() {
            *lru = LruState::new_for_workspace();
        }
        let inner = Arc::clone(&self.inner);
        let root = root.to_path_buf();
        let _ = std::thread::Builder::new()
            .name("pixtrace-thumb-lru-init".to_string())
            .spawn(move || initialize_lru(inner, root, generation));
    }

    /// 缓存目录被清空后同步重置索引。
    pub fn clear(&self) {
        self.inner.generation.fetch_add(1, Ordering::SeqCst);
        self.inner.fail_all("缩略图缓存已清理");
        if let Ok(mut lru) = self.inner.lru.lock() {
            *lru = LruState::new_initialized();
        }
    }

    /// 已初始化时返回 (文件数, 字节数)。
    pub fn stats(&self) -> Option<(u64, u64)> {
        let lru = self.inner.lru.lock().ok()?;
        if !lru.initialized {
            return None;
        }
        Some((lru.entries.len() as u64, lru.total_bytes))
    }

    /// 同步执行一次淘汰，供设置上限时立即生效。
    pub fn evict_blocking(&self, limit_bytes: u64) -> Result<u64> {
        self.inner.last_limit.store(limit_bytes, Ordering::Relaxed);
        let generation = self.inner.generation.load(Ordering::SeqCst);
        self.inner.evict_to_limit(limit_bytes, generation)
    }
}

fn thumbnail_workers() -> usize {
    std::thread::available_parallelism()
        .map(|value| (value.get() / 2).clamp(2, 4))
        .unwrap_or(2)
}

fn thumbnail_worker(inner: Arc<ThumbInner>, receiver: Arc<Mutex<mpsc::Receiver<ThumbJob>>>) {
    loop {
        let job = {
            let mut receiver = match receiver.lock() {
                Ok(receiver) => receiver,
                Err(_) => return,
            };
            match receiver.blocking_recv() {
                Some(job) => job,
                None => return,
            }
        };

        if inner.generation.load(Ordering::SeqCst) != job.generation {
            inner.finish(&job.key, Err("工作区已切换".to_string()));
            continue;
        }

        #[cfg(test)]
        inner.generated.fetch_add(1, Ordering::SeqCst);

        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            generate_thumb(
                &job.root,
                &job.source,
                &job.rel_path,
                job.file_size,
                job.mtime_ns,
                job.size,
            )
        }))
        .map_err(|_| "缩略图生成任务崩溃".to_string())
        .and_then(|result| result.map_err(|error| error.to_string()));

        if inner.generation.load(Ordering::SeqCst) != job.generation {
            inner.finish(&job.key, Err("工作区已切换".to_string()));
            continue;
        }

        if let Ok(path) = &result {
            if let Ok(metadata) = fs::metadata(path) {
                if let Ok(mut lru) = inner.lru.lock() {
                    lru.touch(path, metadata.len());
                }
            }
            schedule_eviction(&inner, job.limit_bytes);
        }
        inner.finish(&job.key, result);
    }
}

fn schedule_eviction(inner: &Arc<ThumbInner>, limit_bytes: u64) {
    let now = Instant::now();
    {
        let Ok(mut last) = inner.last_enforce.lock() else {
            return;
        };
        if last.is_some_and(|value| now.duration_since(value) < ENFORCE_INTERVAL) {
            return;
        }
        *last = Some(now);
    }
    let inner = Arc::clone(inner);
    let generation = inner.generation.load(Ordering::SeqCst);
    let _ = std::thread::Builder::new()
        .name("pixtrace-thumb-evict".to_string())
        .spawn(move || {
            if let Err(error) = inner.evict_to_limit(limit_bytes, generation) {
                tracing::warn!(%error, "thumbnail cache eviction failed");
            }
        });
}

fn initialize_lru(inner: Arc<ThumbInner>, root: PathBuf, generation: u64) {
    let dir = cache_dir(&root);
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    if dir.exists() {
        for entry in WalkDir::new(&dir).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() {
                continue;
            }
            if entry.path().extension().and_then(|value| value.to_str()) != Some("webp") {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            files.push((
                entry.into_path(),
                metadata.len(),
                metadata.modified().unwrap_or(UNIX_EPOCH),
            ));
        }
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    if inner.generation.load(Ordering::SeqCst) != generation {
        return;
    }
    {
        let Ok(mut lru) = inner.lru.lock() else {
            return;
        };
        if inner.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        for (index, (path, size, _)) in files.into_iter().enumerate() {
            lru.insert_initial(&path, size, index as u64);
        }
        lru.initialized = true;
    }
    let limit_bytes = inner.last_limit.load(Ordering::Relaxed);
    if limit_bytes > 0 {
        if let Err(error) = inner.evict_to_limit(limit_bytes, generation) {
            tracing::warn!(%error, "thumbnail cache eviction failed");
        }
    }
}

pub fn cache_stats(root: &Path, db_path: &Path, limit_bytes: u64) -> Result<CacheStats> {
    let mut thumb_count = 0u64;
    let mut thumb_bytes = 0u64;
    let dir = cache_dir(root);
    if dir.exists() {
        for entry in WalkDir::new(&dir).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            thumb_count += 1;
            thumb_bytes = thumb_bytes.saturating_add(metadata.len());
        }
    }
    let db_bytes = fs::metadata(db_path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    Ok(CacheStats {
        thumb_count,
        thumb_bytes,
        db_bytes,
        limit_bytes,
    })
}

pub fn clear_cache(root: &Path) -> Result<()> {
    let dir = cache_dir(root);
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .with_context(|| format!("清理缩略图缓存失败: {}", dir.display()))?;
    }
    Ok(())
}

pub fn enforce_limit(root: &Path, limit_bytes: u64) -> Result<u64> {
    let dir = cache_dir(root);
    if !dir.exists() {
        return Ok(0);
    }
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total = 0u64;
    for entry in WalkDir::new(&dir).into_iter().filter_map(Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let size = metadata.len();
        let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
        total = total.saturating_add(size);
        files.push((entry.into_path(), size, modified));
    }
    if total <= limit_bytes {
        return Ok(0);
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    let mut evicted = 0u64;
    for (path, size, _) in files {
        if total <= limit_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
            evicted += 1;
        }
    }
    Ok(evicted)
}

fn maybe_enforce_limit(root: &Path, limit_bytes: u64) {
    let now = Instant::now();
    if let Ok(mut last) = LAST_ENFORCE.lock() {
        if last.is_some_and(|value| now.duration_since(value) < ENFORCE_INTERVAL) {
            return;
        }
        *last = Some(now);
    }
    // 不在缩略图请求线程里遍历整个缓存目录，避免偶发卡顿。
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        if let Err(error) = enforce_limit(&root, limit_bytes) {
            tracing::warn!(%error, "thumbnail cache eviction failed");
        }
    });
}

fn touch(path: &Path) {
    if let Ok(metadata) = fs::metadata(path) {
        touch_with_metadata(path, &metadata);
    }
}

fn touch_with_metadata(path: &Path, metadata: &fs::Metadata) {
    if let Ok(modified) = metadata.modified() {
        if modified
            .elapsed()
            .is_ok_and(|age| age < Duration::from_secs(3600))
        {
            return;
        }
    }
    let _ = filetime::set_file_mtime(path, FileTime::now());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_orders_entries_by_last_touch() {
        let mut lru = LruState::new_initialized();
        let first = PathBuf::from("first.webp");
        let second = PathBuf::from("second.webp");
        lru.touch(&first, 10);
        lru.touch(&second, 20);
        lru.touch(&first, 10);
        assert_eq!(lru.total_bytes, 30);
        assert_eq!(lru.entries.len(), 2);
        let oldest = lru.order.values().next().unwrap();
        assert!(oldest.ends_with("second.webp"));
    }

    #[tokio::test]
    async fn single_flight_generates_once_for_concurrent_requests() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([20, 40, 80, 255]))
            .save(&source)
            .unwrap();
        let service = ThumbnailService::new();
        let request = || ThumbRequest {
            root: dir.path().to_path_buf(),
            source: source.clone(),
            rel_path: "source.png".to_string(),
            file_size: 1,
            mtime_ns: 2,
            size: 160,
            limit_bytes: 10 * 1024 * 1024,
        };
        let (left, right) = tokio::join!(service.ensure(request()), service.ensure(request()));
        let left = left.expect("first thumbnail");
        let right = right.expect("second thumbnail");
        assert_eq!(left, right);
        assert!(left.exists());
        assert_eq!(service.inner.generated.load(Ordering::SeqCst), 1);
    }
}

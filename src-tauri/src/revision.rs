use std::sync::atomic::{AtomicU64, Ordering};

static IMAGE_REVISION: AtomicU64 = AtomicU64::new(0);
static RATING_REVISION: AtomicU64 = AtomicU64::new(0);
static DATA_REVISION: AtomicU64 = AtomicU64::new(0);

/// 图片集合、元数据或 FTS 变化。
pub fn bump_image() {
    IMAGE_REVISION.fetch_add(1, Ordering::SeqCst);
    DATA_REVISION.fetch_add(1, Ordering::SeqCst);
}

/// 评级变化。
pub fn bump_rating() {
    RATING_REVISION.fetch_add(1, Ordering::SeqCst);
    DATA_REVISION.fetch_add(1, Ordering::SeqCst);
}

/// 同时可能影响图片与评级的写操作（如撤销）。
pub fn bump() {
    bump_image();
    bump_rating();
}

pub fn image_revision() -> u64 {
    IMAGE_REVISION.load(Ordering::SeqCst)
}

pub fn rating_revision() -> u64 {
    RATING_REVISION.load(Ordering::SeqCst)
}

/// 图片或评级任一变化都会递增；用于统计、词表、提示词洞察等组合缓存。
pub fn current() -> u64 {
    DATA_REVISION.load(Ordering::SeqCst)
}

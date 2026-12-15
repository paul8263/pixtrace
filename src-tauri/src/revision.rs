use std::sync::atomic::{AtomicU64, Ordering};

static DATA_REVISION: AtomicU64 = AtomicU64::new(0);

/// 递增数据修订号。所有会改变统计、筛选选项、词表或提示词洞察缓存的写操作
/// 提交后都应调用一次。
pub fn bump() {
    DATA_REVISION.fetch_add(1, Ordering::SeqCst);
}

/// 当前数据修订号。缓存 key 只需要比较它，不再做全表聚合。
pub fn current() -> u64 {
    DATA_REVISION.load(Ordering::SeqCst)
}

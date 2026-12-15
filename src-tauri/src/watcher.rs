use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use tauri::AppHandle;

use crate::scanner::relative_event_path;

const DEBOUNCE: Duration = Duration::from_secs(2);
const MAX_INCREMENTAL_PATHS: usize = 512;

#[derive(Default)]
struct WatchBatch {
    paths: HashSet<PathBuf>,
    overflow: bool,
}

pub struct WorkspaceWatcher {
    watcher: Mutex<Option<RecommendedWatcher>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl Default for WorkspaceWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceWatcher {
    pub fn new() -> Self {
        Self {
            watcher: Mutex::new(None),
            cancel: Mutex::new(None),
            handle: Mutex::new(None),
        }
    }

    pub fn start(&self, app: AppHandle, root: PathBuf) -> Result<()> {
        self.stop();

        let filter_root = root.clone();
        let batch = Arc::new(Mutex::new(WatchBatch::default()));
        let handler_batch = batch.clone();
        let (sender, receiver) = mpsc::sync_channel::<()>(1);
        let handler = move |result: notify::Result<Event>| {
            match &result {
                Ok(event) => {
                    let relevant: Vec<&Path> = event
                        .paths
                        .iter()
                        .filter(|path| is_relevant_event_path(&filter_root, path))
                        .map(PathBuf::as_path)
                        .collect();
                    if relevant.is_empty() {
                        return;
                    }
                    let Ok(mut batch) = handler_batch.lock() else {
                        return;
                    };
                    if batch.overflow {
                        // 已经决定全量对账，不再累积路径。
                    } else if batch.paths.len() + relevant.len() > MAX_INCREMENTAL_PATHS {
                        batch.overflow = true;
                        batch.paths.clear();
                    } else {
                        for path in relevant {
                            batch.paths.insert(path.to_path_buf());
                        }
                    }
                }
                Err(_) => {
                    if let Ok(mut batch) = handler_batch.lock() {
                        batch.overflow = true;
                        batch.paths.clear();
                    }
                }
            }
            let _ = sender.try_send(());
        };
        let mut watcher =
            RecommendedWatcher::new(handler, Config::default()).context("创建文件监听器失败")?;
        watcher
            .watch(&root, RecursiveMode::Recursive)
            .with_context(|| format!("监听工作目录失败: {}", root.display()))?;

        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker_app = app.clone();
        let worker_batch = batch.clone();
        let handle = std::thread::Builder::new()
            .name("pixtrace-watcher".to_string())
            .spawn(move || {
                let mut pending = false;
                let mut last_event = Instant::now();
                loop {
                    if worker_cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    match receiver.recv_timeout(Duration::from_millis(200)) {
                        Ok(()) => {
                            pending = true;
                            last_event = Instant::now();
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if pending && last_event.elapsed() >= DEBOUNCE {
                                pending = false;
                                let batch = {
                                    let Ok(mut batch) = worker_batch.lock() else {
                                        break;
                                    };
                                    std::mem::take(&mut *batch)
                                };
                                let result = if batch.overflow || batch.paths.is_empty() {
                                    crate::commands::rescan_current(&worker_app)
                                } else {
                                    let paths: Vec<PathBuf> = batch.paths.into_iter().collect();
                                    match crate::commands::rescan_paths(&worker_app, paths) {
                                        Ok(info) => Ok(info),
                                        Err(error) => {
                                            tracing::warn!(
                                                %error,
                                                "incremental watcher rescan failed; falling back to full scan"
                                            );
                                            crate::commands::rescan_current(&worker_app)
                                        }
                                    }
                                };
                                if let Err(error) = result {
                                    tracing::warn!(%error, "watcher rescan failed");
                                }
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .context("启动文件监听线程失败")?;

        *self.watcher.lock().expect("watcher lock") = Some(watcher);
        *self.cancel.lock().expect("watcher cancel lock") = Some(cancel);
        *self.handle.lock().expect("watcher handle lock") = Some(handle);
        tracing::info!(root = %root.display(), "workspace watcher started");
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(cancel) = self.cancel.lock().expect("watcher cancel lock").take() {
            cancel.store(true, Ordering::SeqCst);
        }
        self.watcher.lock().expect("watcher lock").take();
        if let Some(handle) = self.handle.lock().expect("watcher handle lock").take() {
            let _ = handle.join();
        }
    }
}

pub fn is_watched_path(root: &Path, path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    if !matches!(
        extension.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp"
    ) {
        return false;
    }
    is_relevant_path(root, path)
}

/// 监听器需要接收图片、目录以及可能的伴生文件事件；
/// 真正的类型/扩展名过滤交给增量对账。
pub fn is_relevant_path(root: &Path, path: &Path) -> bool {
    let Some(relative) = relative_event_path(root, path) else {
        return false;
    };
    !relative
        .split('/')
        .any(|segment| segment.starts_with('.') || segment == "..")
}

/// 已存在的非图片文件（如 `.txt` 伴生文件）不会改变索引，直接忽略；
/// 目录和已删除路径仍需交给增量对账处理。
fn is_relevant_event_path(root: &Path, path: &Path) -> bool {
    if !is_relevant_path(root, path) {
        return false;
    }
    match std::fs::metadata(path) {
        Ok(metadata) => metadata.is_dir() || is_watched_path(root, path),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::{is_relevant_event_path, is_relevant_path, is_watched_path};
    use std::path::Path;

    #[test]
    fn watches_supported_images_inside_root() {
        let root = Path::new(r"C:\workspace");
        assert!(is_watched_path(root, Path::new(r"C:\workspace\a.png")));
        assert!(is_watched_path(
            root,
            Path::new(r"C:\workspace\nested\b.JPG")
        ));
        assert!(is_watched_path(
            root,
            Path::new(r"C:\workspace\nested\c.webp")
        ));
    }

    #[test]
    fn ignores_internal_cache_and_other_extensions() {
        let root = Path::new(r"C:\workspace");
        assert!(!is_watched_path(
            root,
            Path::new(r"C:\workspace\.pixtrace\cache\a.webp")
        ));
        assert!(!is_watched_path(root, Path::new(r"C:\workspace\a.txt")));
        assert!(!is_watched_path(root, Path::new(r"C:\workspace2\a.png")));
    }

    #[test]
    fn workspace_paths_are_relevant() {
        let root = Path::new(r"C:\workspace");
        assert!(is_relevant_path(root, Path::new(r"C:\workspace\a.png")));
        assert!(is_relevant_path(root, Path::new(r"C:\workspace\nested")));
        assert!(is_relevant_path(root, Path::new(r"C:\workspace\a.txt")));
        assert!(!is_relevant_path(
            root,
            Path::new(r"C:\workspace\.pixtrace\cache\a.webp")
        ));
        assert!(!is_relevant_path(
            root,
            Path::new(r"C:\workspace\.hidden\a.png")
        ));
        assert!(!is_relevant_path(root, Path::new(r"C:\workspace2\a.png")));
    }

    #[test]
    fn event_paths_ignore_existing_sidecar_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"x").unwrap();
        std::fs::write(dir.path().join("a.png"), b"x").unwrap();
        std::fs::create_dir_all(dir.path().join("nested")).unwrap();

        assert!(!is_relevant_event_path(
            dir.path(),
            &dir.path().join("a.txt")
        ));
        assert!(is_relevant_event_path(
            dir.path(),
            &dir.path().join("a.png")
        ));
        assert!(is_relevant_event_path(
            dir.path(),
            &dir.path().join("nested")
        ));
        assert!(is_relevant_event_path(
            dir.path(),
            &dir.path().join("missing.txt")
        ));
    }
}

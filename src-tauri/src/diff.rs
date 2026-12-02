use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use image::imageops::FilterType;
use image::{ImageFormat, ImageReader, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::commands::AppState;
use crate::protocol::resolve_under_root;

const DIFF_VERSION: u32 = 1;
const MAX_DIMENSION: u32 = 2048;
const MAX_CACHE_ENTRIES: usize = 64;
const DIFF_THRESHOLD: u8 = 4;
const AMPLIFY: f32 = 3.0;
const ASPECT_TOLERANCE: f64 = 0.005;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiffMeta {
    key: String,
    width: u32,
    height: u32,
    diff_ratio: f64,
    identical: bool,
    aspect_mismatch: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareDiffResult {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub diff_ratio: f64,
    pub identical: bool,
    pub aspect_mismatch: bool,
    pub cached: bool,
}

impl CompareDiffResult {
    fn from_meta(meta: DiffMeta, cached: bool) -> Self {
        Self {
            key: meta.key,
            width: meta.width,
            height: meta.height,
            diff_ratio: meta.diff_ratio,
            identical: meta.identical,
            aspect_mismatch: meta.aspect_mismatch,
            cached,
        }
    }
}

#[derive(Debug)]
struct ImageRef {
    path: PathBuf,
    rel_path: String,
    file_size: i64,
    mtime_ns: i64,
}

struct DiffOutput {
    image: RgbaImage,
    diff_ratio: f64,
    aspect_mismatch: bool,
}

pub fn cache_dir(root: &Path) -> PathBuf {
    root.join(".pixtrace").join("cache").join("diffs")
}

pub fn is_valid_key(key: &str) -> bool {
    (32..=64).contains(&key.len()) && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn clear_cache(root: &Path) -> Result<()> {
    let dir = cache_dir(root);
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .with_context(|| format!("清理差异图缓存失败: {}", dir.display()))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn get_compare_diff(
    app: AppHandle,
    a_id: i64,
    b_id: i64,
) -> Result<CompareDiffResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (root, a, b) = lookup_images(&app, a_id, b_id)?;
        compute_cached(&root, a_id, &a, b_id, &b).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn lookup_images(
    app: &AppHandle,
    a_id: i64,
    b_id: i64,
) -> Result<(PathBuf, ImageRef, ImageRef), String> {
    let state = app.state::<AppState>();
    let (root, a, b) = {
        let workspace = state
            .workspace
            .lock()
            .map_err(|_| "工作区状态锁已损坏".to_string())?;
        let Some(workspace) = workspace.as_ref() else {
            return Err("尚未打开工作目录".to_string());
        };
        (
            workspace.root.clone(),
            query_image(&workspace.db, a_id)?,
            query_image(&workspace.db, b_id)?,
        )
    };

    let a_path = resolve_under_root(&root, &a.rel_path)
        .ok_or_else(|| format!("图片路径无效: {}", a.rel_path))?;
    let b_path = resolve_under_root(&root, &b.rel_path)
        .ok_or_else(|| format!("图片路径无效: {}", b.rel_path))?;
    Ok((
        root,
        ImageRef { path: a_path, ..a },
        ImageRef { path: b_path, ..b },
    ))
}

fn query_image(conn: &rusqlite::Connection, id: i64) -> Result<ImageRef, String> {
    conn.query_row(
        "SELECT rel_path, file_size, mtime_ns FROM image
         WHERE id = ?1 AND deleted_at IS NULL",
        [id],
        |row| {
            Ok(ImageRef {
                path: PathBuf::new(),
                rel_path: row.get(0)?,
                file_size: row.get(1)?,
                mtime_ns: row.get(2)?,
            })
        },
    )
    .map_err(|_| format!("图片不存在: {id}"))
}

fn compute_cached(
    root: &Path,
    a_id: i64,
    a: &ImageRef,
    b_id: i64,
    b: &ImageRef,
) -> Result<CompareDiffResult> {
    let key = cache_key(a_id, a, b_id, b);
    let dir = cache_dir(root);
    let image_path = dir.join(format!("{key}.png"));
    let meta_path = dir.join(format!("{key}.json"));

    if image_path.exists() {
        if let Ok(text) = fs::read_to_string(&meta_path) {
            if let Ok(meta) = serde_json::from_str::<DiffMeta>(&text) {
                if meta.key == key && meta.width > 0 && meta.height > 0 {
                    return Ok(CompareDiffResult::from_meta(meta, true));
                }
            }
        }
    }

    fs::create_dir_all(&dir)
        .with_context(|| format!("创建差异图缓存目录失败: {}", dir.display()))?;

    let a_image = load_rgba(&a.path)?;
    let b_image = load_rgba(&b.path)?;
    let output = compute_diff(&a_image, &b_image, MAX_DIMENSION)?;
    let width = output.image.width();
    let height = output.image.height();
    let identical = output.diff_ratio == 0.0;

    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(output.image)
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .context("编码差异图失败")?;
    write_atomic(&image_path, &bytes)?;

    let meta = DiffMeta {
        key,
        width,
        height,
        diff_ratio: output.diff_ratio,
        identical,
        aspect_mismatch: output.aspect_mismatch,
    };
    let meta_bytes = serde_json::to_vec(&meta).context("序列化差异图信息失败")?;
    write_atomic(&meta_path, &meta_bytes)?;
    prune_cache(&dir);
    Ok(CompareDiffResult::from_meta(meta, false))
}

fn prune_cache(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("png"))
        .filter_map(|path| {
            let modified = fs::metadata(&path).ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect();
    if files.len() <= MAX_CACHE_ENTRIES {
        return;
    }
    files.sort_by_key(|left| left.0);
    let remove_count = files.len() - MAX_CACHE_ENTRIES;
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(path.with_extension("json"));
    }
}

fn cache_key(a_id: i64, a: &ImageRef, b_id: i64, b: &ImageRef) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(
        format!(
            "diff-v{DIFF_VERSION}|{a_id}|{}|{}|{b_id}|{}|{}|{MAX_DIMENSION}",
            a.mtime_ns, a.file_size, b.mtime_ns, b.file_size
        )
        .as_bytes(),
    );
    hasher.finalize().to_hex().to_string()
}

fn load_rgba(path: &Path) -> Result<RgbaImage> {
    let image = ImageReader::open(path)
        .with_context(|| format!("打开图像失败: {}", path.display()))?
        .with_guessed_format()
        .context("识别图像格式失败")?
        .decode()
        .with_context(|| format!("解码图像失败: {}", path.display()))?;
    Ok(image.to_rgba8())
}

fn compute_diff(a: &RgbaImage, b: &RgbaImage, max_dimension: u32) -> Result<DiffOutput> {
    if a.width() == 0 || a.height() == 0 || b.width() == 0 || b.height() == 0 {
        return Err(anyhow!("图片尺寸无效"));
    }

    let a_aspect = f64::from(a.width()) / f64::from(a.height());
    let b_aspect = f64::from(b.width()) / f64::from(b.height());
    let aspect_mismatch = (a_aspect - b_aspect).abs() / a_aspect.max(b_aspect) > ASPECT_TOLERANCE;

    let a_area = u64::from(a.width()) * u64::from(a.height());
    let b_area = u64::from(b.width()) * u64::from(b.height());
    let (base_width, base_height) = if a_area >= b_area {
        (a.width(), a.height())
    } else {
        (b.width(), b.height())
    };
    let limit = max_dimension.max(1);
    let scale = (f64::from(limit) / f64::from(base_width.max(base_height))).min(1.0);
    let width = ((f64::from(base_width) * scale).round() as u32).max(1);
    let height = ((f64::from(base_height) * scale).round() as u32).max(1);

    let a_resized = resize_to(a, width, height);
    let b_resized = resize_to(b, width, height);
    let mut output = RgbaImage::new(width, height);
    let mut different = 0u64;

    for (x, y, pixel) in output.enumerate_pixels_mut() {
        let pa = a_resized.get_pixel(x, y);
        let pb = b_resized.get_pixel(x, y);
        let raw = pa[0]
            .abs_diff(pb[0])
            .max(pa[1].abs_diff(pb[1]))
            .max(pa[2].abs_diff(pb[2]))
            .max(pa[3].abs_diff(pb[3]));
        if raw > DIFF_THRESHOLD {
            different += 1;
        }
        let value = if raw <= DIFF_THRESHOLD {
            0
        } else {
            (f32::from(raw - DIFF_THRESHOLD) / f32::from(255 - DIFF_THRESHOLD) * 255.0 * AMPLIFY)
                .min(255.0) as u8
        };
        *pixel = Rgba([
            value,
            (f32::from(value) * 0.35) as u8,
            (f32::from(value) * 0.1) as u8,
            255,
        ]);
    }

    let total = u64::from(width) * u64::from(height);
    Ok(DiffOutput {
        image: output,
        diff_ratio: different as f64 / total as f64,
        aspect_mismatch,
    })
}

fn resize_to(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    if image.width() == width && image.height() == height {
        image.clone()
    } else {
        image::imageops::resize(image, width, height, FilterType::Triangle)
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "diff".to_string());
    let temp_path = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&temp_path, bytes)
        .with_context(|| format!("写入差异图缓存失败: {}", temp_path.display()))?;
    match fs::rename(&temp_path, path) {
        Ok(()) => Ok(()),
        Err(_) if path.exists() => {
            let _ = fs::remove_file(&temp_path);
            Ok(())
        }
        Err(error) => Err(anyhow!("保存差异图缓存失败 {}: {error}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, color: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(width, height, Rgba(color))
    }

    #[test]
    fn identical_images_have_no_diff() {
        let image = solid(8, 8, [10, 20, 30, 255]);
        let output = compute_diff(&image, &image, 2048).unwrap();
        assert_eq!(output.diff_ratio, 0.0);
        assert!(!output.aspect_mismatch);
        assert!(output.image.pixels().all(|pixel| pixel[0] == 0));
    }

    #[test]
    fn changed_pixel_is_highlighted() {
        let a = solid(4, 4, [10, 20, 30, 255]);
        let mut b = a.clone();
        b.put_pixel(1, 1, Rgba([255, 20, 30, 255]));
        let output = compute_diff(&a, &b, 2048).unwrap();
        assert_eq!(output.diff_ratio, 1.0 / 16.0);
        assert!(output.image.get_pixel(1, 1)[0] > 0);
        assert_eq!(output.image.get_pixel(0, 0)[0], 0);
    }

    #[test]
    fn aspect_mismatch_is_reported() {
        let a = solid(4, 2, [10, 20, 30, 255]);
        let b = solid(2, 4, [10, 20, 30, 255]);
        let output = compute_diff(&a, &b, 2048).unwrap();
        assert!(output.aspect_mismatch);
        assert_eq!(output.image.dimensions(), (4, 2));
    }

    #[test]
    fn large_images_are_capped() {
        let a = solid(4000, 2000, [0, 0, 0, 255]);
        let b = solid(4000, 2000, [0, 0, 0, 255]);
        let output = compute_diff(&a, &b, 2048).unwrap();
        assert_eq!(output.image.dimensions(), (2048, 1024));
    }

    #[test]
    fn cache_is_written_and_reused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let a_path = root.join("a.png");
        let b_path = root.join("b.png");
        solid(4, 4, [10, 20, 30, 255]).save(&a_path).unwrap();
        let mut b = solid(4, 4, [10, 20, 30, 255]);
        b.put_pixel(1, 1, Rgba([255, 20, 30, 255]));
        b.save(&b_path).unwrap();
        let a = ImageRef {
            path: a_path,
            rel_path: "a.png".to_string(),
            file_size: 1,
            mtime_ns: 1,
        };
        let b = ImageRef {
            path: b_path,
            rel_path: "b.png".to_string(),
            file_size: 1,
            mtime_ns: 1,
        };

        let first = compute_cached(root, 1, &a, 2, &b).unwrap();
        assert!(!first.cached);
        assert!(first.diff_ratio > 0.0);
        assert!(cache_dir(root).join(format!("{}.png", first.key)).exists());
        assert!(cache_dir(root).join(format!("{}.json", first.key)).exists());

        let second = compute_cached(root, 1, &a, 2, &b).unwrap();
        assert!(second.cached);
        assert_eq!(first.key, second.key);

        clear_cache(root).unwrap();
        assert!(!cache_dir(root).exists());
    }

    #[test]
    fn cache_keys_are_hex_and_bounded() {
        assert!(is_valid_key(&"a".repeat(64)));
        assert!(!is_valid_key("../outside"));
        assert!(!is_valid_key("abc"));
    }
}

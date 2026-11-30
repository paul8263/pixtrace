use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::codecs::png::PngEncoder;
use image::imageops::overlay;
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use tauri::{AppHandle, Manager};

use crate::commands::AppState;
use crate::export::load_image_oriented;
use crate::protocol::resolve_under_root;

const MAX_CLIPBOARD_PIXELS: u64 = 40_000_000;
const CONTACT_SHEET_GAP: u32 = 8;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[tauri::command]
pub fn copy_text(text: String) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
    clipboard.set_text(text).map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn copy_image(app: AppHandle, id: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || copy_image_impl(&app, id))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn reveal_image(app: AppHandle, id: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || reveal_image_impl(&app, id))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn export_contact_sheet(
    app: AppHandle,
    ids: Vec<i64>,
    output_path: String,
    columns: u32,
    cell_size: u32,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        export_contact_sheet_impl(&app, ids, PathBuf::from(output_path), columns, cell_size)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn image_path(app: &AppHandle, id: i64) -> Result<PathBuf, String> {
    let state = app.state::<AppState>();
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| "工作区状态锁已损坏".to_string())?;
    let Some(workspace) = workspace.as_ref() else {
        return Err("尚未打开工作目录".to_string());
    };
    let rel_path: String = workspace
        .db
        .query_row(
            "SELECT rel_path FROM image WHERE id = ?1 AND deleted_at IS NULL",
            [id],
            |row| row.get(0),
        )
        .map_err(|_| "图片不存在或已删除".to_string())?;
    resolve_under_root(&workspace.root, &rel_path).ok_or_else(|| "图片路径无效".to_string())
}

fn copy_image_impl(app: &AppHandle, id: i64) -> Result<(), String> {
    let path = image_path(app, id)?;
    let image = load_image_oriented(&path).map_err(|error| error.to_string())?;
    if u64::from(image.width()) * u64::from(image.height()) > MAX_CLIPBOARD_PIXELS {
        return Err("图片尺寸过大，无法复制到剪贴板".to_string());
    }
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
    clipboard
        .set_image(arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: std::borrow::Cow::Owned(rgba.into_raw()),
        })
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn reveal_image_impl(app: &AppHandle, id: i64) -> Result<(), String> {
    let path = image_path(app, id)?;
    if !path.exists() {
        return Err("图片文件不存在".to_string());
    }
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .map_err(|error| error.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("当前平台暂不支持在文件管理器中定位".to_string())
    }
}

fn export_contact_sheet_impl(
    app: &AppHandle,
    ids: Vec<i64>,
    output_path: PathBuf,
    columns: u32,
    cell_size: u32,
) -> Result<String, String> {
    if !(2..=64).contains(&ids.len()) {
        return Err("联系表需要选择 2–64 张图片".to_string());
    }
    let columns = columns.clamp(1, 8);
    let cell_size = cell_size.clamp(64, 1024);
    let paths: Vec<PathBuf> = ids
        .iter()
        .filter_map(|id| image_path(app, *id).ok())
        .collect();
    if paths.is_empty() {
        return Err("没有可用的图片".to_string());
    }
    compose_contact_sheet(&paths, &output_path, columns, cell_size)
}

fn compose_contact_sheet(
    paths: &[PathBuf],
    output_path: &Path,
    columns: u32,
    cell_size: u32,
) -> Result<String, String> {
    let rows = (paths.len() as u32).div_ceil(columns);
    let width = columns * cell_size + (columns + 1) * CONTACT_SHEET_GAP;
    let height = rows * cell_size + (rows + 1) * CONTACT_SHEET_GAP;
    let mut canvas = RgbaImage::from_pixel(width, height, Rgba([24, 24, 28, 255]));

    for (index, path) in paths.iter().enumerate() {
        let image = match load_image_oriented(path) {
            Ok(image) => image,
            Err(_) => continue,
        };
        let thumbnail = image.thumbnail(cell_size, cell_size).to_rgba8();
        let column = index as u32 % columns;
        let row = index as u32 / columns;
        let x = CONTACT_SHEET_GAP
            + column * (cell_size + CONTACT_SHEET_GAP)
            + (cell_size - thumbnail.width()) / 2;
        let y = CONTACT_SHEET_GAP
            + row * (cell_size + CONTACT_SHEET_GAP)
            + (cell_size - thumbnail.height()) / 2;
        overlay(&mut canvas, &thumbnail, i64::from(x), i64::from(y));
    }

    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = temp_path(output_path);
    let result = (|| -> Result<(), String> {
        let file = File::create(&temp).map_err(|error| error.to_string())?;
        let mut writer = BufWriter::new(file);
        PngEncoder::new(&mut writer)
            .write_image(canvas.as_raw(), width, height, ExtendedColorType::Rgba8)
            .map_err(|error| error.to_string())?;
        writer.flush().map_err(|error| error.to_string())?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    if output_path.exists() {
        if let Err(error) = std::fs::remove_file(output_path) {
            let _ = std::fs::remove_file(&temp);
            return Err(error.to_string());
        }
    }
    if let Err(error) = std::fs::rename(&temp, output_path) {
        let _ = std::fs::remove_file(&temp);
        return Err(error.to_string());
    }
    Ok(output_path.display().to_string())
}

fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("contact-sheet.png");
    path.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_contact_sheet_grid() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        for index in 0..3 {
            let path = dir.path().join(format!("image-{index}.png"));
            let image = image::RgbImage::from_fn(80, 60, |x, y| {
                image::Rgb([(x * 3) as u8, (y * 4) as u8, (index * 60) as u8])
            });
            image.save(&path).unwrap();
            paths.push(path);
        }
        let output = dir.path().join("sheet.png");
        compose_contact_sheet(&paths, &output, 2, 64).unwrap();
        let sheet = image::open(output).unwrap();
        assert_eq!(sheet.width(), 2 * 64 + 3 * CONTACT_SHEET_GAP);
        assert_eq!(sheet.height(), 2 * 64 + 3 * CONTACT_SHEET_GAP);
    }
}

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader};
use rusqlite::params_from_iter;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::batch::{self, BatchTarget};
use crate::commands::AppState;
use crate::protocol::resolve_under_root;

const MIN_SCALE_PERCENT: u32 = 10;
const MAX_SCALE_PERCENT: u32 = 100;
const JPEG_QUALITY: u8 = 95;
const QUERY_CHUNK: usize = 500;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub running: bool,
    pub total: u64,
    pub done: u64,
    pub failed: u64,
    pub phase: String,
    pub current: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFailure {
    pub id: i64,
    pub rel_path: String,
    pub error: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub exported: u64,
    pub failed: Vec<ExportFailure>,
    pub canceled: bool,
    pub output_dir: String,
    pub metadata_file: Option<String>,
}

struct ExportSettings<'a> {
    scale_percent: u32,
    include_metadata: bool,
    metadata_format: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MetadataRecord {
    id: i64,
    rel_path: String,
    positive_prompt: Option<String>,
    negative_prompt: Option<String>,
    model: Option<String>,
    loras: Option<String>,
    sampler: Option<String>,
    steps: Option<i64>,
    cfg: Option<f64>,
    seed: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
    format: String,
    parse_status: String,
    metadata_source: Option<String>,
}

impl MetadataRecord {
    fn from_row(row: &ExportRow) -> Self {
        Self {
            id: row.id,
            rel_path: row.rel_path.clone(),
            positive_prompt: row.positive_prompt.clone(),
            negative_prompt: row.negative_prompt.clone(),
            model: row.model_name.clone(),
            loras: row.loras.clone(),
            sampler: row.sampler.clone(),
            steps: row.steps,
            cfg: row.cfg,
            seed: row.seed,
            width: row.width,
            height: row.height,
            format: row.format.clone(),
            parse_status: row.parse_status.clone(),
            metadata_source: row.metadata_source.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportManifestEntry {
    id: i64,
    rel_path: String,
    output_path: Option<String>,
    exported: bool,
    error: Option<String>,
    positive_prompt: Option<String>,
    negative_prompt: Option<String>,
    model: Option<String>,
    loras: Option<String>,
    sampler: Option<String>,
    steps: Option<i64>,
    cfg: Option<f64>,
    seed: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
    format: String,
    parse_status: String,
    metadata_source: Option<String>,
}

pub struct Exporter {
    progress: Arc<Mutex<ExportProgress>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    last_emit: Mutex<Option<(Instant, String)>>,
}

impl Default for Exporter {
    fn default() -> Self {
        Self::new()
    }
}

impl Exporter {
    pub fn new() -> Self {
        Self {
            progress: Arc::new(Mutex::new(ExportProgress::default())),
            cancel: Mutex::new(None),
            last_emit: Mutex::new(None),
        }
    }

    fn begin(&self) -> Option<Arc<AtomicBool>> {
        let mut slot = self.cancel.lock().ok()?;
        if slot.is_some() {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        *slot = Some(flag.clone());
        Some(flag)
    }

    fn finish(&self) {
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
}

#[tauri::command]
pub async fn export_images_target(
    app: AppHandle,
    target: BatchTarget,
    output_dir: String,
    scale_percent: u32,
    include_metadata: bool,
    metadata_format: String,
) -> Result<ExportResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let ids = {
            let state = app.state::<AppState>();
            let workspace = state
                .workspace
                .lock()
                .map_err(|_| "工作区状态锁已损坏".to_string())?;
            let Some(workspace) = workspace.as_ref() else {
                return Err("尚未打开工作目录".to_string());
            };
            batch::resolve_target_ids(&workspace.db, &target).map_err(|error| error.to_string())?
        };
        export_images_impl(
            &app,
            ids,
            PathBuf::from(output_dir),
            scale_percent,
            include_metadata,
            metadata_format,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn export_images(
    app: AppHandle,
    ids: Vec<i64>,
    output_dir: String,
    scale_percent: u32,
    include_metadata: bool,
    metadata_format: String,
) -> Result<ExportResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        export_images_impl(
            &app,
            ids,
            PathBuf::from(output_dir),
            scale_percent,
            include_metadata,
            metadata_format,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn cancel_export(state: State<'_, AppState>) {
    state.exporter.stop();
}

#[tauri::command]
pub async fn export_metadata(
    app: AppHandle,
    ids: Vec<i64>,
    output_path: String,
    format: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        export_metadata_impl(&app, ids, PathBuf::from(output_path), &format)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn export_metadata_target(
    app: AppHandle,
    target: BatchTarget,
    output_path: String,
    format: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let ids = {
            let state = app.state::<AppState>();
            let workspace = state
                .workspace
                .lock()
                .map_err(|_| "工作区状态锁已损坏".to_string())?;
            let Some(workspace) = workspace.as_ref() else {
                return Err("尚未打开工作目录".to_string());
            };
            batch::resolve_target_ids(&workspace.db, &target).map_err(|error| error.to_string())?
        };
        export_metadata_impl(&app, ids, PathBuf::from(output_path), &format)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn export_images_impl(
    app: &AppHandle,
    ids: Vec<i64>,
    output_dir: PathBuf,
    scale_percent: u32,
    include_metadata: bool,
    metadata_format: String,
) -> Result<ExportResult, String> {
    if ids.is_empty() {
        return Err("没有需要导出的图片".to_string());
    }
    if !(MIN_SCALE_PERCENT..=MAX_SCALE_PERCENT).contains(&scale_percent) {
        return Err(format!(
            "缩放比例需在 {MIN_SCALE_PERCENT}% 到 {MAX_SCALE_PERCENT}% 之间"
        ));
    }
    let metadata_format = metadata_format.to_ascii_lowercase();
    if include_metadata && !matches!(metadata_format.as_str(), "json" | "csv") {
        return Err("元数据清单格式仅支持 JSON 或 CSV".to_string());
    }
    let state = app.state::<AppState>();
    let Some(cancel) = state.exporter.begin() else {
        return Err("已有导出任务正在进行".to_string());
    };

    set_progress(app, &state.exporter, |progress| {
        *progress = ExportProgress {
            running: true,
            total: ids.len() as u64,
            phase: "准备导出".to_string(),
            ..ExportProgress::default()
        };
    });

    let result = run_export(
        app,
        &state,
        &cancel,
        &ids,
        &output_dir,
        ExportSettings {
            scale_percent,
            include_metadata,
            metadata_format: &metadata_format,
        },
    );
    state.exporter.finish();

    match &result {
        Ok(result) => {
            let phase = if result.canceled {
                "已取消".to_string()
            } else if result.failed.is_empty() {
                "导出完成".to_string()
            } else {
                "导出完成（有失败项）".to_string()
            };
            set_progress(app, &state.exporter, |progress| {
                progress.running = false;
                progress.phase = phase;
                progress.current = None;
            });
        }
        Err(error) => {
            set_progress(app, &state.exporter, |progress| {
                progress.running = false;
                progress.phase = format!("导出失败: {error}");
                progress.current = None;
            });
        }
    }
    result
}

fn run_export(
    app: &AppHandle,
    state: &State<'_, AppState>,
    cancel: &AtomicBool,
    ids: &[i64],
    output_dir: &Path,
    settings: ExportSettings<'_>,
) -> Result<ExportResult, String> {
    fs::create_dir_all(output_dir)
        .with_context(|| format!("创建导出目录失败: {}", output_dir.display()))
        .map_err(|error| error.to_string())?;
    if !output_dir
        .metadata()
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
    {
        return Err("导出路径不是目录".to_string());
    }

    let (root, rows) = load_rows(state, ids)?;
    let mut exported = 0u64;
    let mut failures = Vec::new();
    let mut entries = Vec::new();
    let mut canceled = false;

    for (index, id) in ids.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }

        let Some(row) = rows.get(id) else {
            let error = "图片不存在或已删除".to_string();
            failures.push(ExportFailure {
                id: *id,
                rel_path: String::new(),
                error: error.clone(),
            });
            entries.push(ExportManifestEntry {
                id: *id,
                rel_path: String::new(),
                output_path: None,
                exported: false,
                error: Some(error),
                positive_prompt: None,
                negative_prompt: None,
                model: None,
                loras: None,
                sampler: None,
                steps: None,
                cfg: None,
                seed: None,
                width: None,
                height: None,
                format: String::new(),
                parse_status: String::new(),
                metadata_source: None,
            });
            set_progress(app, &state.exporter, |progress| {
                progress.done = index as u64 + 1;
                progress.failed = failures.len() as u64;
                progress.current = None;
            });
            continue;
        };

        set_progress(app, &state.exporter, |progress| {
            progress.done = index as u64;
            progress.failed = failures.len() as u64;
            progress.current = Some(row.rel_path.clone());
        });

        let result = export_row(&root, row, output_dir, settings.scale_percent);
        let (success, output_path, error) = match result {
            Ok(path) => {
                exported += 1;
                (true, Some(relative_display(output_dir, &path)), None)
            }
            Err(error) => {
                let message = error.to_string();
                failures.push(ExportFailure {
                    id: row.id,
                    rel_path: row.rel_path.clone(),
                    error: message.clone(),
                });
                (false, None, Some(message))
            }
        };
        entries.push(ExportManifestEntry {
            id: row.id,
            rel_path: row.rel_path.clone(),
            output_path,
            exported: success,
            error,
            positive_prompt: row.positive_prompt.clone(),
            negative_prompt: row.negative_prompt.clone(),
            model: row.model_name.clone(),
            loras: row.loras.clone(),
            sampler: row.sampler.clone(),
            steps: row.steps,
            cfg: row.cfg,
            seed: row.seed,
            width: row.width,
            height: row.height,
            format: row.format.clone(),
            parse_status: row.parse_status.clone(),
            metadata_source: row.metadata_source.clone(),
        });

        set_progress(app, &state.exporter, |progress| {
            progress.done = index as u64 + 1;
            progress.failed = failures.len() as u64;
            progress.current = None;
        });
    }

    let metadata_file = if settings.include_metadata && !entries.is_empty() {
        Some(write_manifest(
            output_dir,
            settings.metadata_format,
            &entries,
        )?)
    } else {
        None
    };

    Ok(ExportResult {
        exported,
        failed: failures,
        canceled,
        output_dir: output_dir.display().to_string(),
        metadata_file,
    })
}

fn relative_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn write_manifest(
    output_dir: &Path,
    format: &str,
    entries: &[ExportManifestEntry],
) -> Result<String, String> {
    let extension = match format {
        "json" => "json",
        "csv" => "csv",
        other => return Err(format!("不支持的元数据清单格式: {other}")),
    };
    let path = unique_destination(&output_dir.join(format!("pixtrace-export.{extension}")));
    let bytes = if extension == "json" {
        serde_json::to_vec_pretty(entries).map_err(|error| error.to_string())?
    } else {
        manifest_csv(entries)
    };
    write_bytes_atomic(&path, &bytes).map_err(|error| error.to_string())?;
    Ok(path.display().to_string())
}

fn export_metadata_impl(
    app: &AppHandle,
    ids: Vec<i64>,
    output_path: PathBuf,
    format: &str,
) -> Result<String, String> {
    let format = format.to_ascii_lowercase();
    if !matches!(format.as_str(), "json" | "csv") {
        return Err("元数据清单格式仅支持 JSON 或 CSV".to_string());
    }
    let state = app.state::<AppState>();
    let (_, rows) = load_rows(&state, &ids)?;
    let records: Vec<MetadataRecord> = ids
        .iter()
        .filter_map(|id| rows.get(id))
        .map(MetadataRecord::from_row)
        .collect();
    let bytes = if format == "json" {
        serde_json::to_vec_pretty(&records).map_err(|error| error.to_string())?
    } else {
        metadata_csv(&records)
    };
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    write_bytes_atomic(&output_path, &bytes).map_err(|error| error.to_string())?;
    Ok(output_path.display().to_string())
}

fn metadata_csv(entries: &[MetadataRecord]) -> Vec<u8> {
    let mut output = String::from("\u{feff}");
    output.push_str(
        "id,rel_path,positive_prompt,negative_prompt,model,loras,sampler,steps,cfg,seed,width,height,format,parse_status,metadata_source\n",
    );
    for entry in entries {
        let fields = [
            entry.id.to_string(),
            entry.rel_path.clone(),
            entry.positive_prompt.clone().unwrap_or_default(),
            entry.negative_prompt.clone().unwrap_or_default(),
            entry.model.clone().unwrap_or_default(),
            entry.loras.clone().unwrap_or_default(),
            entry.sampler.clone().unwrap_or_default(),
            entry
                .steps
                .map(|value| value.to_string())
                .unwrap_or_default(),
            entry.cfg.map(|value| value.to_string()).unwrap_or_default(),
            entry
                .seed
                .map(|value| value.to_string())
                .unwrap_or_default(),
            entry
                .width
                .map(|value| value.to_string())
                .unwrap_or_default(),
            entry
                .height
                .map(|value| value.to_string())
                .unwrap_or_default(),
            entry.format.clone(),
            entry.parse_status.clone(),
            entry.metadata_source.clone().unwrap_or_default(),
        ];
        output.push_str(
            &fields
                .iter()
                .map(|value| csv_escape(value))
                .collect::<Vec<_>>()
                .join(","),
        );
        output.push('\n');
    }
    output.into_bytes()
}
fn manifest_csv(entries: &[ExportManifestEntry]) -> Vec<u8> {
    let mut output = String::from("\u{feff}");
    output.push_str(
        "id,rel_path,output_path,exported,error,positive_prompt,negative_prompt,model,loras,sampler,steps,cfg,seed,width,height,format,parse_status,metadata_source\n",
    );
    for entry in entries {
        let fields = [
            entry.id.to_string(),
            entry.rel_path.clone(),
            entry.output_path.clone().unwrap_or_default(),
            entry.exported.to_string(),
            entry.error.clone().unwrap_or_default(),
            entry.positive_prompt.clone().unwrap_or_default(),
            entry.negative_prompt.clone().unwrap_or_default(),
            entry.model.clone().unwrap_or_default(),
            entry.loras.clone().unwrap_or_default(),
            entry.sampler.clone().unwrap_or_default(),
            entry
                .steps
                .map(|value| value.to_string())
                .unwrap_or_default(),
            entry.cfg.map(|value| value.to_string()).unwrap_or_default(),
            entry
                .seed
                .map(|value| value.to_string())
                .unwrap_or_default(),
            entry
                .width
                .map(|value| value.to_string())
                .unwrap_or_default(),
            entry
                .height
                .map(|value| value.to_string())
                .unwrap_or_default(),
            entry.format.clone(),
            entry.parse_status.clone(),
            entry.metadata_source.clone().unwrap_or_default(),
        ];
        output.push_str(
            &fields
                .iter()
                .map(|value| csv_escape(value))
                .collect::<Vec<_>>()
                .join(","),
        );
        output.push('\n');
    }
    output.into_bytes()
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = temp_path(path);
    let result = (|| -> Result<()> {
        let mut file =
            File::create(&temp).with_context(|| format!("创建临时文件失败: {}", temp.display()))?;
        file.write_all(bytes)
            .with_context(|| format!("写入文件失败: {}", path.display()))?;
        file.flush()?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = replace_file(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| format!("保存文件失败: {}", path.display()));
    }
    Ok(())
}

fn replace_file(source: &Path, destination: &Path) -> std::io::Result<()> {
    if destination.exists() {
        fs::remove_file(destination)?;
    }
    fs::rename(source, destination)
}

struct ExportRow {
    id: i64,
    rel_path: String,
    format: String,
    positive_prompt: Option<String>,
    negative_prompt: Option<String>,
    model_name: Option<String>,
    loras: Option<String>,
    sampler: Option<String>,
    steps: Option<i64>,
    cfg: Option<f64>,
    seed: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
    parse_status: String,
    metadata_source: Option<String>,
}

fn load_rows(
    state: &State<'_, AppState>,
    ids: &[i64],
) -> Result<(PathBuf, HashMap<i64, ExportRow>), String> {
    state
        .with_read(|connection, root| {
            let mut rows = HashMap::new();
            for chunk in ids.chunks(QUERY_CHUNK) {
                let placeholders = std::iter::repeat("?")
                    .take(chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT id, rel_path, format, positive_prompt, negative_prompt,
                            model_name, loras, sampler, steps, cfg, seed, width, height,
                            parse_status, metadata_source
                     FROM image
                     WHERE id IN ({placeholders}) AND deleted_at IS NULL"
                );
                let mut statement = connection.prepare_cached(&sql)?;
                let mapped = statement.query_map(params_from_iter(chunk.iter()), |row| {
                    Ok(ExportRow {
                        id: row.get(0)?,
                        rel_path: row.get(1)?,
                        format: row.get(2)?,
                        positive_prompt: row.get(3)?,
                        negative_prompt: row.get(4)?,
                        model_name: row.get(5)?,
                        loras: row.get(6)?,
                        sampler: row.get(7)?,
                        steps: row.get(8)?,
                        cfg: row.get(9)?,
                        seed: row.get(10)?,
                        width: row.get(11)?,
                        height: row.get(12)?,
                        parse_status: row.get(13)?,
                        metadata_source: row.get(14)?,
                    })
                })?;
                for row in mapped {
                    let row = row?;
                    rows.insert(row.id, row);
                }
            }
            Ok((root.to_path_buf(), rows))
        })
        .map_err(|error| error.to_string())
}

fn export_row(
    root: &Path,
    row: &ExportRow,
    output_dir: &Path,
    scale_percent: u32,
) -> Result<PathBuf> {
    let source = resolve_under_root(root, &row.rel_path)
        .with_context(|| format!("图片路径无效: {}", row.rel_path))?;
    let relative = Path::new(&row.rel_path);
    if relative.is_absolute()
        || !relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        bail!("图片相对路径无效: {}", row.rel_path);
    }
    let destination = unique_destination(&output_dir.join(relative));
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建导出子目录失败: {}", parent.display()))?;
    }
    export_image(&source, &destination, &row.format, scale_percent)
        .with_context(|| format!("导出 {} 失败", row.rel_path))?;
    Ok(destination)
}

pub fn load_image_oriented(source: &Path) -> Result<DynamicImage> {
    let mut decoder = ImageReader::open(source)
        .with_context(|| format!("打开图片失败: {}", source.display()))?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

pub fn export_image(
    source: &Path,
    destination: &Path,
    format: &str,
    scale_percent: u32,
) -> Result<()> {
    let mut image = load_image_oriented(source)?;

    if scale_percent < MAX_SCALE_PERCENT {
        let width = scaled_dimension(image.width(), scale_percent);
        let height = scaled_dimension(image.height(), scale_percent);
        image = image.resize_exact(width, height, FilterType::Lanczos3);
    }

    write_image(&image, destination, format)
}

fn scaled_dimension(value: u32, scale_percent: u32) -> u32 {
    ((value as f64 * scale_percent as f64) / 100.0)
        .round()
        .max(1.0) as u32
}

fn write_image(image: &DynamicImage, destination: &Path, format: &str) -> Result<()> {
    let temp = temp_path(destination);
    let result = (|| -> Result<()> {
        let file =
            File::create(&temp).with_context(|| format!("创建临时文件失败: {}", temp.display()))?;
        let mut writer = BufWriter::new(file);
        match format {
            "png" => {
                let rgba = image.to_rgba8();
                PngEncoder::new(&mut writer).write_image(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )?;
            }
            "jpg" | "jpeg" => {
                let rgb = image.to_rgb8();
                let mut encoder = JpegEncoder::new_with_quality(&mut writer, JPEG_QUALITY);
                encoder.encode_image(&rgb)?;
            }
            "webp" => {
                let rgba = image.to_rgba8();
                WebPEncoder::new_lossless(&mut writer).write_image(
                    rgba.as_raw(),
                    rgba.width(),
                    rgba.height(),
                    ExtendedColorType::Rgba8,
                )?;
            }
            other => bail!("不支持的导出格式: {other}"),
        }
        writer
            .flush()
            .with_context(|| format!("写入导出图片失败: {}", destination.display()))?;
        Ok(())
    })();

    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, destination) {
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| format!("保存导出图片失败: {}", destination.display()));
    }
    Ok(())
}

fn temp_path(destination: &Path) -> PathBuf {
    let name = destination
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("export");
    destination.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn unique_destination(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("export");
    let extension = path.extension().and_then(|value| value.to_str());
    for index in 1u32.. {
        let name = match extension {
            Some(extension) => format!("{stem} ({index}).{extension}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!("unique destination loop is unbounded")
}

fn set_progress(app: &AppHandle, exporter: &Exporter, update: impl FnOnce(&mut ExportProgress)) {
    let Ok(mut progress) = exporter.progress.lock() else {
        return;
    };
    update(&mut progress);
    let snapshot = progress.clone();
    drop(progress);

    let should_emit = {
        let Ok(mut last) = exporter.last_emit.lock() else {
            return;
        };
        let due = last.as_ref().map_or(true, |(at, phase)| {
            phase != &snapshot.phase || at.elapsed() >= Duration::from_millis(100)
        });
        if !snapshot.running || due {
            *last = Some((Instant::now(), snapshot.phase.clone()));
            true
        } else {
            false
        }
    };
    if should_emit {
        let _ = app.emit("export:progress", snapshot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_chunk(keyword: &str, value: &str) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(keyword.as_bytes());
        data.push(0);
        data.extend_from_slice(value.as_bytes());
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
        chunk.extend_from_slice(b"tEXt");
        chunk.extend_from_slice(&data);
        let mut crc_input = b"tEXt".to_vec();
        crc_input.extend_from_slice(&data);
        chunk.extend_from_slice(&crc32fast::hash(&crc_input).to_be_bytes());
        chunk
    }

    fn inject_png_text(bytes: &[u8], keyword: &str, value: &str) -> Vec<u8> {
        let mut out = bytes[0..8].to_vec();
        let mut cursor = 8;
        let mut inserted = false;
        while cursor + 8 <= bytes.len() {
            let length = u32::from_be_bytes(bytes[cursor..cursor + 4].try_into().unwrap()) as usize;
            let kind = &bytes[cursor + 4..cursor + 8];
            let end = cursor + 12 + length;
            if !inserted && kind == b"IDAT" {
                out.extend_from_slice(&text_chunk(keyword, value));
                inserted = true;
            }
            out.extend_from_slice(&bytes[cursor..end]);
            cursor = end;
        }
        out.extend_from_slice(&bytes[cursor..]);
        out
    }

    fn exif_with_orientation_and_comment(text: &str, orientation: u16) -> Vec<u8> {
        let payload = [b"ASCII\0\0\0".as_slice(), text.as_bytes()].concat();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"II");
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&0x0112u16.to_le_bytes());
        bytes.extend_from_slice(&3u16.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[orientation as u8, 0, 0, 0]);
        bytes.extend_from_slice(&0x9286u16.to_le_bytes());
        bytes.extend_from_slice(&7u16.to_le_bytes());
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&38u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&payload);
        bytes
    }

    fn jpeg_with_exif(original: &[u8], tiff: &[u8]) -> Vec<u8> {
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(tiff);
        let mut bytes = original[0..2].to_vec();
        bytes.extend_from_slice(&[0xff, 0xe1]);
        bytes.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        bytes.extend_from_slice(&app1);
        bytes.extend_from_slice(&original[2..]);
        bytes
    }

    fn webp_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(data);
        if data.len() % 2 == 1 {
            bytes.push(0);
        }
        bytes
    }

    fn webp_with_chunks(original: &[u8], chunks: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = original[0..12].to_vec();
        for chunk in chunks {
            bytes.extend_from_slice(chunk);
        }
        bytes.extend_from_slice(&original[12..]);
        let size = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn strips_jpeg_metadata_and_applies_orientation() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.jpg");
        let image = image::RgbImage::from_fn(4, 2, |x, y| {
            image::Rgb([(x * 40) as u8, (y * 80) as u8, 120])
        });
        image.save(&source).unwrap();
        let tiff = exif_with_orientation_and_comment(
            "masterpiece, 1girl\nNegative prompt: lowres\nSteps: 20",
            6,
        );
        let with_exif = jpeg_with_exif(&fs::read(&source).unwrap(), &tiff);
        fs::write(&source, &with_exif).unwrap();

        let destination = dir.path().join("exported.jpg");
        export_image(&source, &destination, "jpg", 100).unwrap();

        let exported = image::open(&destination).unwrap();
        assert_eq!((exported.width(), exported.height()), (2, 4));
        let metadata = crate::metadata::jpeg::parse(&destination).unwrap();
        assert!(metadata.texts.is_empty());
        assert!(metadata.sources.is_empty());
        assert_eq!(fs::read(&source).unwrap(), with_exif);
    }

    #[test]
    fn strips_webp_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.webp");
        let image = image::RgbImage::from_fn(8, 6, |x, y| {
            image::Rgb([(x * 20) as u8, (y * 30) as u8, 90])
        });
        image.save(&source).unwrap();
        let tiff = exif_with_orientation_and_comment("Steps: 20, Sampler: euler", 1);
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend_from_slice(&tiff);
        let xmp = br#"<rdf:Description xmlns:pix="https://pixtrace.local/schema/"
            pix:prompt="{&quot;1&quot;:{&quot;class_type&quot;:&quot;KSampler&quot;}}"/>"#;
        let vp8x = [0x0c, 0, 0, 0, 7, 0, 0, 5, 0, 0];
        let with_metadata = webp_with_chunks(
            &fs::read(&source).unwrap(),
            &[
                webp_chunk(b"VP8X", &vp8x),
                webp_chunk(b"EXIF", &exif),
                webp_chunk(b"XMP ", xmp),
            ],
        );
        fs::write(&source, &with_metadata).unwrap();

        let destination = dir.path().join("exported.webp");
        export_image(&source, &destination, "webp", 50).unwrap();

        let exported = image::open(&destination).unwrap();
        assert_eq!((exported.width(), exported.height()), (4, 3));
        let metadata = crate::metadata::webp::parse(&destination).unwrap();
        assert!(metadata.texts.is_empty());
        assert!(metadata.sources.is_empty());
    }

    #[test]
    fn rejects_concurrent_exports_and_supports_cancel() {
        let exporter = Exporter::new();
        let flag = exporter.begin().expect("first export");
        assert!(exporter.begin().is_none());
        exporter.stop();
        assert!(flag.load(Ordering::Relaxed));
        exporter.finish();
        assert!(exporter.begin().is_some());
    }

    #[test]
    fn scales_and_strips_png_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.png");
        let image = image::RgbImage::from_fn(96, 64, |x, y| {
            image::Rgb([(x * 2) as u8, (y * 3) as u8, 128])
        });
        image.save(&source).unwrap();
        let with_text = inject_png_text(
            &fs::read(&source).unwrap(),
            "parameters",
            "masterpiece, 1girl\nSteps: 20",
        );
        fs::write(&source, &with_text).unwrap();

        let destination = dir.path().join("exported.png");
        export_image(&source, &destination, "png", 50).unwrap();

        let exported = image::open(&destination).unwrap();
        assert_eq!(exported.width(), 48);
        assert_eq!(exported.height(), 32);
        let metadata = crate::metadata::png::parse(&destination).unwrap();
        assert!(metadata.texts.is_empty());
        assert!(metadata.sources.is_empty());
        assert_eq!(fs::read(&source).unwrap(), with_text);
    }

    #[test]
    fn avoids_overwriting_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("image.png");
        fs::write(&existing, b"existing").unwrap();
        assert_eq!(
            unique_destination(&existing),
            dir.path().join("image (1).png")
        );
    }

    #[test]
    fn writes_json_and_csv_manifests() {
        let dir = tempfile::tempdir().unwrap();
        let entries = vec![ExportManifestEntry {
            id: 1,
            rel_path: "a.png".to_string(),
            output_path: Some("a.png".to_string()),
            exported: true,
            error: None,
            positive_prompt: Some("masterpiece, 1girl".to_string()),
            negative_prompt: Some("lowres".to_string()),
            model: Some("model.safetensors".to_string()),
            loras: None,
            sampler: Some("euler".to_string()),
            steps: Some(20),
            cfg: Some(7.0),
            seed: Some(42),
            width: Some(512),
            height: Some(768),
            format: "png".to_string(),
            parse_status: "ok".to_string(),
            metadata_source: Some("png-text".to_string()),
        }];
        let json = write_manifest(dir.path(), "json", &entries).unwrap();
        let json_text = fs::read_to_string(json).unwrap();
        assert!(json_text.contains("\"positivePrompt\""));
        assert!(json_text.contains("masterpiece, 1girl"));

        let csv = write_manifest(dir.path(), "csv", &entries).unwrap();
        let csv_text = fs::read_to_string(csv).unwrap();
        assert!(csv_text.starts_with('\u{feff}'));
        assert!(csv_text.contains("positive_prompt"));
        assert!(csv_text.contains("\"masterpiece, 1girl\""));
    }

    #[test]
    fn metadata_csv_escapes_prompts() {
        let records = vec![MetadataRecord {
            id: 7,
            rel_path: "a.png".to_string(),
            positive_prompt: Some("line one\nline \"two\"".to_string()),
            negative_prompt: None,
            model: None,
            loras: None,
            sampler: None,
            steps: None,
            cfg: None,
            seed: None,
            width: None,
            height: None,
            format: "png".to_string(),
            parse_status: "ok".to_string(),
            metadata_source: None,
        }];
        let text = String::from_utf8(metadata_csv(&records)).unwrap();
        assert!(text.contains("\"line one\nline \"\"two\"\"\""));
    }
}

pub mod exif;
pub mod jpeg;
pub mod png;
pub mod webp;
pub mod xmp;

use std::fs;
use std::path::Path;

use anyhow::Result;

pub const MAX_TEXT_CHUNK: usize = 32 * 1024 * 1024;
const MAX_CLASSIFY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct TextChunk {
    pub keyword: String,
    pub value: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct ImageMetadata {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub texts: Vec<TextChunk>,
    pub truncated: bool,
    pub sources: Vec<String>,
}

impl ImageMetadata {
    pub fn text(&self, keyword: &str) -> Option<&[u8]> {
        self.texts
            .iter()
            .find(|chunk| chunk.keyword.eq_ignore_ascii_case(keyword))
            .map(|chunk| chunk.value.as_slice())
    }

    pub fn add_source(&mut self, source: &str) {
        if !self.sources.iter().any(|item| item == source) {
            self.sources.push(source.to_string());
        }
    }

    pub fn push_text(&mut self, source: &str, keyword: &str, value: Vec<u8>) {
        if value.is_empty() {
            return;
        }
        self.add_source(source);
        self.texts.push(TextChunk {
            keyword: keyword.to_string(),
            value,
        });
    }

    pub fn prepend_text(&mut self, source: &str, keyword: &str, value: Vec<u8>) {
        if value.is_empty() {
            return;
        }
        self.add_source(source);
        self.texts.insert(
            0,
            TextChunk {
                keyword: keyword.to_string(),
                value,
            },
        );
    }

    pub fn source_label(&self) -> Option<String> {
        if self.sources.is_empty() {
            None
        } else {
            Some(self.sources.join(","))
        }
    }
}

pub fn parse(path: &Path, format: &str) -> Result<ImageMetadata> {
    let mut meta = match format {
        "png" => png::parse(path)?,
        "jpg" | "jpeg" => jpeg::parse(path)?,
        "webp" => webp::parse(path)?,
        _ => dimensions_only(path)?,
    };
    if meta.width.is_none() || meta.height.is_none() {
        if let Ok(dimensions) = dimensions_only(path) {
            meta.width = meta.width.or(dimensions.width);
            meta.height = meta.height.or(dimensions.height);
        }
    }
    Ok(meta)
}

pub fn read_sidecar(path: &Path) -> Option<Vec<u8>> {
    let mut candidates = vec![path.with_extension("txt")];
    if let Some(name) = path.file_name().and_then(|value| value.to_str()) {
        candidates.push(path.with_file_name(format!("{name}.txt")));
    }
    for candidate in candidates {
        let Ok(metadata) = fs::metadata(&candidate) else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > MAX_TEXT_CHUNK as u64 {
            continue;
        }
        if let Ok(bytes) = fs::read(&candidate) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

pub fn looks_like_metadata(text: &str) -> bool {
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    trimmed.starts_with('{') || trimmed.contains("Negative prompt:") || trimmed.contains("Steps:")
}

pub fn classify_text(text: &str) -> &'static str {
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.len() <= MAX_CLASSIFY_BYTES && trimmed.starts_with('{') {
        if let Ok(serde_json::Value::Object(object)) = serde_json::from_str(trimmed) {
            if object.contains_key("nodes") || object.contains_key("links") {
                return "workflow";
            }
            if object
                .values()
                .any(|value| value.get("class_type").is_some())
            {
                return "prompt";
            }
            if object.contains_key("positive_prompt")
                || object.contains_key("negative_prompt")
                || object.contains_key("generation_mode")
            {
                return "invokeai_metadata";
            }
            if object.contains_key("prompt")
                && (object.contains_key("uc")
                    || object.contains_key("steps")
                    || object.contains_key("sampler"))
            {
                return "comment";
            }
        }
    }
    "parameters"
}

fn dimensions_only(path: &Path) -> Result<ImageMetadata> {
    let dimensions = image::ImageReader::open(path)?
        .with_guessed_format()?
        .into_dimensions()?;
    Ok(ImageMetadata {
        width: Some(dimensions.0),
        height: Some(dimensions.1),
        ..ImageMetadata::default()
    })
}

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{bail, Context, Result};

use super::{exif, xmp, ImageMetadata, MAX_TEXT_CHUNK};

pub fn parse(path: &Path) -> Result<ImageMetadata> {
    let file = File::open(path).with_context(|| format!("打开 WebP 失败: {}", path.display()))?;
    let file_len = file
        .metadata()
        .with_context(|| format!("读取 WebP 文件信息失败: {}", path.display()))?
        .len();
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut meta = ImageMetadata::default();

    let mut header = [0u8; 12];
    reader.read_exact(&mut header)?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WEBP" {
        bail!("不是 WebP 文件");
    }

    loop {
        let mut chunk_header = [0u8; 8];
        match reader.read_exact(&mut chunk_header) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(error.into()),
        }
        let kind = &chunk_header[0..4];
        let size = u32::from_le_bytes([
            chunk_header[4],
            chunk_header[5],
            chunk_header[6],
            chunk_header[7],
        ]) as usize;

        match kind {
            b"VP8X" => {
                if !read_payload(&mut reader, size, &mut meta, file_len, |payload, meta| {
                    if payload.len() >= 10 {
                        meta.width = Some(1 + read_u24(&payload[4..7]));
                        meta.height = Some(1 + read_u24(&payload[7..10]));
                    }
                }) {
                    break;
                }
            }
            b"VP8 " => {
                if !read_payload(&mut reader, size, &mut meta, file_len, |payload, meta| {
                    if payload.len() >= 10 && payload[3..6] == [0x9d, 0x01, 0x2a] {
                        meta.width =
                            Some((u16::from_le_bytes([payload[6], payload[7]]) & 0x3fff) as u32);
                        meta.height =
                            Some((u16::from_le_bytes([payload[8], payload[9]]) & 0x3fff) as u32);
                    }
                }) {
                    break;
                }
            }
            b"VP8L" => {
                if !read_payload(&mut reader, size, &mut meta, file_len, |payload, meta| {
                    if payload.len() >= 5 && payload[0] == 0x2f {
                        let bits =
                            u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]);
                        meta.width = Some(1 + (bits & 0x3fff));
                        meta.height = Some(1 + ((bits >> 14) & 0x3fff));
                    }
                }) {
                    break;
                }
            }
            b"EXIF" => {
                if size > MAX_TEXT_CHUNK {
                    if !skip(&mut reader, size, file_len) {
                        meta.truncated = true;
                        break;
                    }
                } else {
                    let mut payload = vec![0u8; size];
                    if reader.read_exact(&mut payload).is_err() {
                        meta.truncated = true;
                        break;
                    }
                    let tiff = payload.strip_prefix(b"Exif\0\0").unwrap_or(&payload);
                    let chunks = exif::parse(tiff);
                    if !chunks.is_empty() {
                        meta.add_source("webp-exif");
                        meta.texts.extend(chunks);
                    }
                }
            }
            b"XMP " => {
                if size > MAX_TEXT_CHUNK {
                    if !skip(&mut reader, size, file_len) {
                        meta.truncated = true;
                        break;
                    }
                } else {
                    let mut payload = vec![0u8; size];
                    if reader.read_exact(&mut payload).is_err() {
                        meta.truncated = true;
                        break;
                    }
                    let chunks = xmp::parse(&payload);
                    if !chunks.is_empty() {
                        meta.add_source("webp-xmp");
                        meta.texts.extend(chunks);
                    }
                }
            }
            _ => {
                if !skip(&mut reader, size, file_len) {
                    meta.truncated = true;
                    break;
                }
            }
        }

        if size % 2 == 1 && !skip(&mut reader, 1, file_len) {
            meta.truncated = true;
            break;
        }
    }

    Ok(meta)
}

fn read_payload<R, F>(
    reader: &mut R,
    size: usize,
    meta: &mut ImageMetadata,
    file_len: u64,
    handle: F,
) -> bool
where
    R: Read + Seek,
    F: FnOnce(&[u8], &mut ImageMetadata),
{
    const HEADER_LIMIT: usize = 16;
    let read_len = size.min(HEADER_LIMIT);
    let mut payload = vec![0u8; read_len];
    if reader.read_exact(&mut payload).is_err() {
        meta.truncated = true;
        return false;
    }
    handle(&payload, meta);
    if size > read_len && !skip(reader, size - read_len, file_len) {
        meta.truncated = true;
        return false;
    }
    true
}

fn read_u24(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0])
}

fn skip<R: Read + Seek>(reader: &mut R, length: usize, file_len: u64) -> bool {
    if length == 0 {
        return true;
    }
    let Ok(current) = reader.stream_position() else {
        return false;
    };
    let Some(target) = current.checked_add(length as u64) else {
        return false;
    };
    if target > file_len {
        let _ = reader.seek(SeekFrom::Start(file_len));
        return false;
    }
    reader.seek(SeekFrom::Start(target)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiff_with_user_comment(text: &str) -> Vec<u8> {
        let comment = [b"ASCII\0\0\0".as_slice(), text.as_bytes()].concat();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"II");
        bytes.extend_from_slice(&42u16.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&0x9286u16.to_le_bytes());
        bytes.extend_from_slice(&7u16.to_le_bytes());
        bytes.extend_from_slice(&(comment.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&26u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&comment);
        bytes
    }

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(data);
        if data.len() % 2 == 1 {
            bytes.push(0);
        }
        bytes
    }

    fn riff(chunks: Vec<Vec<u8>>) -> Vec<u8> {
        let body: Vec<u8> = chunks.concat();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
        bytes.extend_from_slice(b"WEBP");
        bytes.extend_from_slice(&body);
        bytes
    }

    fn parse_bytes(bytes: &[u8]) -> ImageMetadata {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.webp");
        std::fs::write(&path, bytes).unwrap();
        parse(&path).unwrap()
    }

    #[test]
    fn reads_vp8x_dimensions_and_metadata() {
        let tiff = tiff_with_user_comment(
            "masterpiece, 1girl\nNegative prompt: lowres\nSteps: 20, Sampler: euler",
        );
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend_from_slice(&tiff);
        let xmp = br#"<rdf:Description
  xmlns:pix="https://pixtrace.local/schema/"
  pix:prompt="{&quot;1&quot;:{&quot;class_type&quot;:&quot;KSampler&quot;}}"
  pix:workflow="{&quot;nodes&quot;:[],&quot;links&quot;:[]}"/>"#;
        let vp8x = [0u8, 0, 0, 0, 0x3f, 0, 0, 0x1f, 0, 0];
        let meta = parse_bytes(&riff(vec![
            chunk(b"VP8X", &vp8x),
            chunk(b"EXIF", &exif),
            chunk(b"XMP ", xmp),
        ]));
        assert_eq!(meta.width, Some(64));
        assert_eq!(meta.height, Some(32));
        assert!(meta.sources.iter().any(|source| source == "webp-exif"));
        assert!(meta.sources.iter().any(|source| source == "webp-xmp"));
        assert!(meta.text("parameters").is_some());
        assert!(meta.text("prompt").is_some());
        assert!(meta.text("workflow").is_some());
    }
}

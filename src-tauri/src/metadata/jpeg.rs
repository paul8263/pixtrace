use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{bail, Context, Result};

use super::{classify_text, exif, looks_like_metadata, xmp, ImageMetadata, MAX_TEXT_CHUNK};

const XMP_PREFIX: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

pub fn parse(path: &Path) -> Result<ImageMetadata> {
    let file = File::open(path).with_context(|| format!("打开 JPEG 失败: {}", path.display()))?;
    let file_len = file
        .metadata()
        .with_context(|| format!("读取 JPEG 文件信息失败: {}", path.display()))?
        .len();
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut signature = [0u8; 2];
    reader.read_exact(&mut signature)?;
    if signature != [0xff, 0xd8] {
        bail!("不是 JPEG 文件");
    }

    let mut meta = ImageMetadata::default();
    loop {
        let marker = match next_marker(&mut reader) {
            Ok(Some(marker)) => marker,
            Ok(None) => {
                meta.truncated = true;
                break;
            }
            Err(_) => {
                meta.truncated = true;
                break;
            }
        };
        match marker {
            0xd8 | 0x00 | 0xd0..=0xd7 => continue,
            0xd9 | 0xda => break,
            _ => {}
        }

        let length = match read_u16_be(&mut reader) {
            Ok(length) => length as usize,
            Err(_) => {
                meta.truncated = true;
                break;
            }
        };
        if length < 2 {
            meta.truncated = true;
            break;
        }
        let payload_len = length - 2;

        match marker {
            0xe1 => {
                if payload_len > MAX_TEXT_CHUNK {
                    if skip(&mut reader, payload_len, file_len).is_err() {
                        meta.truncated = true;
                    }
                    continue;
                }
                let mut payload = vec![0u8; payload_len];
                if reader.read_exact(&mut payload).is_err() {
                    meta.truncated = true;
                    break;
                }
                parse_app1(&payload, &mut meta);
            }
            0xfe => {
                if payload_len > MAX_TEXT_CHUNK {
                    if skip(&mut reader, payload_len, file_len).is_err() {
                        meta.truncated = true;
                    }
                    continue;
                }
                let mut payload = vec![0u8; payload_len];
                if reader.read_exact(&mut payload).is_err() {
                    meta.truncated = true;
                    break;
                }
                let text = decode_text(&payload);
                if looks_like_metadata(&text) {
                    meta.push_text("jpeg-comment", classify_text(&text), text.into_bytes());
                }
            }
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                if payload_len < 5 {
                    if skip(&mut reader, payload_len, file_len).is_err() {
                        meta.truncated = true;
                    }
                    continue;
                }
                let mut header = [0u8; 5];
                if reader.read_exact(&mut header).is_err() {
                    meta.truncated = true;
                    break;
                }
                let height = u16::from_be_bytes([header[1], header[2]]);
                let width = u16::from_be_bytes([header[3], header[4]]);
                if width > 0 && height > 0 {
                    meta.width = Some(width as u32);
                    meta.height = Some(height as u32);
                }
                if skip(&mut reader, payload_len - 5, file_len).is_err() {
                    meta.truncated = true;
                    break;
                }
            }
            _ => {
                if skip(&mut reader, payload_len, file_len).is_err() {
                    meta.truncated = true;
                    break;
                }
            }
        }
    }

    Ok(meta)
}

fn parse_app1(payload: &[u8], meta: &mut ImageMetadata) {
    if let Some(tiff) = payload.strip_prefix(b"Exif\0\0") {
        for chunk in exif::parse(tiff) {
            meta.push_text("jpeg-exif", &chunk.keyword, chunk.value);
        }
    } else if let Some(packet) = payload.strip_prefix(XMP_PREFIX) {
        for chunk in xmp::parse(packet) {
            meta.push_text("jpeg-xmp", &chunk.keyword, chunk.value);
        }
    }
}

fn next_marker<R: Read>(reader: &mut R) -> io::Result<Option<u8>> {
    loop {
        let mut byte = [0u8; 1];
        match reader.read_exact(&mut byte) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(error) => return Err(error),
        }
        if byte[0] != 0xff {
            continue;
        }
        loop {
            let mut next = [0u8; 1];
            reader.read_exact(&mut next)?;
            if next[0] == 0xff || next[0] == 0x00 {
                continue;
            }
            return Ok(Some(next[0]));
        }
    }
}

fn read_u16_be<R: Read>(reader: &mut R) -> io::Result<u16> {
    let mut bytes = [0u8; 2];
    reader.read_exact(&mut bytes)?;
    Ok(u16::from_be_bytes(bytes))
}

fn decode_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_end_matches('\0').trim().to_string(),
        Err(_) => bytes
            .iter()
            .map(|byte| *byte as char)
            .collect::<String>()
            .trim_end_matches('\0')
            .trim()
            .to_string(),
    }
}

fn skip<R: Read + Seek>(reader: &mut R, length: usize, file_len: u64) -> io::Result<()> {
    if length == 0 {
        return Ok(());
    }
    let current = reader.stream_position()?;
    let target = current
        .checked_add(length as u64)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "JPEG 数据长度溢出"))?;
    if target > file_len {
        reader.seek(SeekFrom::Start(file_len))?;
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "JPEG 数据被截断",
        ));
    }
    reader.seek(SeekFrom::Start(target))?;
    Ok(())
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

    fn jpeg_with_app1(app1: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8];
        bytes.extend_from_slice(&[0xff, 0xe1]);
        bytes.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        bytes.extend_from_slice(app1);
        bytes.extend_from_slice(&[0xff, 0xc0]);
        bytes.extend_from_slice(&11u16.to_be_bytes());
        bytes.extend_from_slice(&[8, 0, 64, 0, 128, 1, 1, 0x11, 0]);
        bytes.extend_from_slice(&[0xff, 0xda]);
        bytes
    }

    fn parse_bytes(bytes: &[u8]) -> ImageMetadata {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.jpg");
        std::fs::write(&path, bytes).unwrap();
        parse(&path).unwrap()
    }

    #[test]
    fn reads_exif_user_comment_and_dimensions() {
        let tiff = tiff_with_user_comment(
            "masterpiece, 1girl\nNegative prompt: lowres\nSteps: 20, Sampler: euler",
        );
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let meta = parse_bytes(&jpeg_with_app1(&app1));
        assert_eq!(meta.width, Some(128));
        assert_eq!(meta.height, Some(64));
        assert!(meta.sources.iter().any(|source| source == "jpeg-exif"));
        let parameters = meta.text("parameters").expect("parameters");
        assert!(String::from_utf8_lossy(parameters).contains("masterpiece"));
    }

    #[test]
    fn reads_xmp_prompt_and_workflow() {
        let packet = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description xmlns:pix="https://pixtrace.local/schema/"
  pix:prompt="{&quot;1&quot;:{&quot;class_type&quot;:&quot;KSampler&quot;,&quot;inputs&quot;:{}}}"
  pix:workflow="{&quot;nodes&quot;:[],&quot;links&quot;:[]}"/>
</rdf:RDF></x:xmpmeta>"#;
        let mut app1 = XMP_PREFIX.to_vec();
        app1.extend_from_slice(packet);
        let meta = parse_bytes(&jpeg_with_app1(&app1));
        assert!(meta.sources.iter().any(|source| source == "jpeg-xmp"));
        assert!(meta.text("prompt").is_some());
        assert!(meta.text("workflow").is_some());
    }
}

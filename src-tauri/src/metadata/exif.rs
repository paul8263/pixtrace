use super::{classify_text, TextChunk};

const TAG_IMAGE_DESCRIPTION: u16 = 0x010e;
const TAG_EXIF_IFD: u16 = 0x8769;
const TAG_USER_COMMENT: u16 = 0x9286;
const TAG_XP_COMMENT: u16 = 0x9c9c;

const MAX_EXIF_VALUE: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Endian {
    Little,
    Big,
}

impl Endian {
    fn u16(self, bytes: &[u8]) -> u16 {
        match self {
            Endian::Little => u16::from_le_bytes([bytes[0], bytes[1]]),
            Endian::Big => u16::from_be_bytes([bytes[0], bytes[1]]),
        }
    }

    fn u32(self, bytes: &[u8]) -> u32 {
        match self {
            Endian::Little => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            Endian::Big => u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        }
    }
}

pub fn parse(tiff: &[u8]) -> Vec<TextChunk> {
    let mut chunks = Vec::new();
    if tiff.len() < 8 {
        return chunks;
    }
    let endian = match &tiff[0..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return chunks,
    };
    if endian.u16(&tiff[2..4]) != 42 {
        return chunks;
    }
    let offset = endian.u32(&tiff[4..8]) as usize;
    parse_ifd(tiff, offset, endian, 0, &mut chunks);
    chunks
}

fn parse_ifd(
    tiff: &[u8],
    offset: usize,
    endian: Endian,
    depth: usize,
    chunks: &mut Vec<TextChunk>,
) {
    if depth > 2 || offset + 2 > tiff.len() {
        return;
    }
    let count = endian.u16(&tiff[offset..offset + 2]) as usize;
    let entries_start = offset + 2;
    let Some(entries_end) = entries_start.checked_add(count.saturating_mul(12)) else {
        return;
    };
    if entries_end > tiff.len() {
        return;
    }

    let mut exif_offset = None;
    for index in 0..count {
        let entry = entries_start + index * 12;
        let tag = endian.u16(&tiff[entry..entry + 2]);
        let kind = endian.u16(&tiff[entry + 2..entry + 4]);
        let value_count = endian.u32(&tiff[entry + 4..entry + 8]) as usize;
        let Some(size) = type_size(kind).and_then(|size| size.checked_mul(value_count)) else {
            continue;
        };
        if size > MAX_EXIF_VALUE {
            continue;
        }
        let value = if size <= 4 {
            &tiff[entry + 8..entry + 8 + size]
        } else {
            let value_offset = endian.u32(&tiff[entry + 8..entry + 12]) as usize;
            let Some(end) = value_offset.checked_add(size) else {
                continue;
            };
            if end > tiff.len() {
                continue;
            }
            &tiff[value_offset..end]
        };

        match tag {
            TAG_EXIF_IFD => {
                exif_offset = first_uint(value, kind, endian);
            }
            TAG_IMAGE_DESCRIPTION => {
                let text = decode_ascii(value);
                push_external(chunks, &text);
            }
            TAG_USER_COMMENT => {
                let text = decode_user_comment(value, endian);
                push_external(chunks, &text);
            }
            TAG_XP_COMMENT => {
                let text = decode_utf16(value, Endian::Little);
                push_external(chunks, &text);
            }
            _ => {}
        }
    }

    if let Some(next) = exif_offset {
        parse_ifd(tiff, next, endian, depth + 1, chunks);
    }
}

fn push_external(chunks: &mut Vec<TextChunk>, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let keyword = classify_text(text);
    if chunks
        .iter()
        .any(|chunk| chunk.keyword == keyword && chunk.value == text.as_bytes())
    {
        return;
    }
    chunks.push(TextChunk {
        keyword: keyword.to_string(),
        value: text.as_bytes().to_vec(),
    });
}

fn type_size(kind: u16) -> Option<usize> {
    match kind {
        1 | 2 | 7 => Some(1),
        3 => Some(2),
        4 | 9 => Some(4),
        5 | 10 => Some(8),
        _ => None,
    }
}

fn first_uint(value: &[u8], kind: u16, endian: Endian) -> Option<usize> {
    match kind {
        3 if value.len() >= 2 => Some(endian.u16(value) as usize),
        4 if value.len() >= 4 => Some(endian.u32(value) as usize),
        _ => None,
    }
}

fn decode_ascii(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    decode_utf8_or_latin1(&bytes[..end])
}

fn decode_user_comment(bytes: &[u8], endian: Endian) -> String {
    if bytes.len() < 8 {
        return decode_utf8_or_latin1(bytes);
    }
    let code = &bytes[..8];
    let rest = &bytes[8..];
    if code.starts_with(b"UNICODE") {
        decode_utf16(rest, endian)
    } else if code.starts_with(b"ASCII")
        || code.starts_with(b"JIS")
        || code.iter().all(|byte| *byte == 0)
    {
        decode_utf8_or_latin1(rest)
    } else {
        decode_utf8_or_latin1(bytes)
    }
}

fn decode_utf16(bytes: &[u8], endian: Endian) -> String {
    let (bytes, endian) = if bytes.starts_with(&[0xfe, 0xff]) {
        (&bytes[2..], Endian::Big)
    } else if bytes.starts_with(&[0xff, 0xfe]) {
        (&bytes[2..], Endian::Little)
    } else {
        (bytes, endian)
    };
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| endian.u16(chunk))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .trim()
        .to_string()
}

fn decode_utf8_or_latin1(bytes: &[u8]) -> String {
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
        bytes.extend_from_slice(&TAG_USER_COMMENT.to_le_bytes());
        bytes.extend_from_slice(&7u16.to_le_bytes());
        bytes.extend_from_slice(&(comment.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&26u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&comment);
        bytes
    }

    #[test]
    fn reads_user_comment_parameters() {
        let tiff = tiff_with_user_comment(
            "masterpiece, 1girl\nNegative prompt: lowres\nSteps: 20, Sampler: euler",
        );
        let chunks = parse(&tiff);
        let parameters = chunks
            .iter()
            .find(|chunk| chunk.keyword == "parameters")
            .expect("parameters chunk");
        assert!(String::from_utf8_lossy(&parameters.value).contains("masterpiece"));
    }

    #[test]
    fn rejects_invalid_tiff() {
        assert!(parse(b"not exif").is_empty());
    }
}

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use pixtrace_lib::metadata;
use pixtrace_lib::metadata::png;
use pixtrace_lib::prompt;

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 12);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out
}

fn ihdr(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(&width.to_be_bytes());
    data.extend_from_slice(&height.to_be_bytes());
    data.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &data)
}

fn text(keyword: &str, value: &str) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(keyword.as_bytes());
    data.push(0);
    data.extend_from_slice(value.as_bytes());
    chunk(b"tEXt", &data)
}

fn compressed_text(keyword: &str, value: &str) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(value.as_bytes()).unwrap();
    let compressed = encoder.finish().unwrap();
    let mut data = Vec::new();
    data.extend_from_slice(keyword.as_bytes());
    data.push(0);
    data.push(0);
    data.extend_from_slice(&compressed);
    chunk(b"zTXt", &data)
}

fn itxt(keyword: &str, value: &str, compressed: bool) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(keyword.as_bytes());
    data.push(0);
    data.push(if compressed { 1 } else { 0 });
    data.push(0);
    data.push(0);
    data.push(0);
    if compressed {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(value.as_bytes()).unwrap();
        data.extend_from_slice(&encoder.finish().unwrap());
    } else {
        data.extend_from_slice(value.as_bytes());
    }
    chunk(b"iTXt", &data)
}

fn write_png(parts: &[Vec<u8>]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
    for part in parts {
        bytes.extend_from_slice(part);
    }
    std::fs::write(dir.path().join("test.png"), bytes).unwrap();
    dir
}

#[test]
fn reads_text_chunks_around_idat() {
    let dir = write_png(&[
        ihdr(640, 480),
        text("prompt", r#"{"1":{"class_type":"KSampler"}}"#),
        chunk(b"IDAT", &vec![0u8; 300_000]),
        compressed_text("workflow", r#"{"nodes":[]}"#),
        itxt("parameters", "Steps: 20", false),
        chunk(b"IEND", &[]),
    ]);

    let meta = png::parse(&dir.path().join("test.png")).unwrap();
    assert_eq!(meta.width, Some(640));
    assert_eq!(meta.height, Some(480));
    assert!(!meta.truncated);
    assert_eq!(
        meta.text("prompt").map(String::from_utf8_lossy),
        Some(r#"{"1":{"class_type":"KSampler"}}"#.into())
    );
    assert_eq!(
        meta.text("workflow").map(String::from_utf8_lossy),
        Some(r#"{"nodes":[]}"#.into())
    );
    assert_eq!(
        meta.text("parameters").map(String::from_utf8_lossy),
        Some("Steps: 20".into())
    );
}

#[test]
fn reads_utf8_itxt_text() {
    let dir = write_png(&[
        ihdr(512, 512),
        itxt("prompt", "一只在月光下的猫", false),
        chunk(b"IEND", &[]),
    ]);
    let meta = png::parse(&dir.path().join("test.png")).unwrap();
    assert_eq!(
        meta.text("prompt").map(String::from_utf8_lossy),
        Some("一只在月光下的猫".into())
    );
}

#[test]
fn reads_compressed_itxt() {
    let dir = write_png(&[
        ihdr(1, 1),
        itxt("prompt", "compressed text", true),
        chunk(b"IEND", &[]),
    ]);
    let meta = png::parse(&dir.path().join("test.png")).unwrap();
    assert_eq!(
        meta.text("prompt").map(String::from_utf8_lossy),
        Some("compressed text".into())
    );
}

#[test]
fn truncated_file_does_not_panic() {
    let mut bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
    bytes.extend_from_slice(&ihdr(10, 10));
    bytes.extend_from_slice(&text("prompt", "partial"));
    bytes.truncate(bytes.len() - 3);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("truncated.png");
    std::fs::write(&path, bytes).unwrap();

    let result = png::parse(&path);
    if let Ok(meta) = result {
        assert!(meta.truncated || meta.text("prompt").is_some());
    }
}

#[test]
fn rejects_non_png() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("not.png");
    std::fs::write(&path, b"hello").unwrap();
    assert!(png::parse(&path).is_err());
}

#[test]
fn ignores_corrupt_compressed_chunk() {
    let mut data = Vec::new();
    data.extend_from_slice(b"prompt");
    data.push(0);
    data.push(0);
    data.extend_from_slice(b"not zlib data");
    let dir = write_png(&[ihdr(2, 2), chunk(b"zTXt", &data), chunk(b"IEND", &[])]);
    let meta = png::parse(&dir.path().join("test.png")).unwrap();
    assert_eq!(meta.width, Some(2));
    assert!(meta.text("prompt").is_none());
}

#[test]
fn reads_txt_sidecar() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("image.jpg");
    std::fs::write(&image, b"not needed").unwrap();
    std::fs::write(
        dir.path().join("image.txt"),
        b"masterpiece, 1girl\nNegative prompt: lowres\nSteps: 20",
    )
    .unwrap();
    let sidecar = metadata::read_sidecar(&image).expect("sidecar");
    assert!(String::from_utf8_lossy(&sidecar).contains("masterpiece"));
}

#[test]
fn reads_real_jpeg_and_webp_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let image = image::RgbImage::from_fn(48, 32, |x, y| {
        image::Rgb([(x * 5) as u8, (y * 7) as u8, 128])
    });

    let jpeg = dir.path().join("sample.jpg");
    image.save(&jpeg).unwrap();
    let jpeg_meta = metadata::parse(&jpeg, "jpg").unwrap();
    assert_eq!(jpeg_meta.width, Some(48));
    assert_eq!(jpeg_meta.height, Some(32));

    let webp = dir.path().join("sample.webp");
    image.save(&webp).unwrap();
    let webp_meta = metadata::parse(&webp, "webp").unwrap();
    assert_eq!(webp_meta.width, Some(48));
    assert_eq!(webp_meta.height, Some(32));
}

fn tiff_user_comment(text: &str) -> Vec<u8> {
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

fn jpeg_with_app1(original: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut bytes = original[0..2].to_vec();
    bytes.extend_from_slice(&[0xff, 0xe1]);
    bytes.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes.extend_from_slice(&original[2..]);
    bytes
}

fn riff_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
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
fn reads_real_jpeg_and_webp_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let image = image::RgbImage::from_fn(48, 32, |x, y| {
        image::Rgb([(x * 5) as u8, (y * 7) as u8, 128])
    });

    let jpeg = dir.path().join("sample.jpg");
    image.save(&jpeg).unwrap();
    let tiff = tiff_user_comment(
        "masterpiece, 1girl\nNegative prompt: lowres, bad hands\nSteps: 20, Sampler: euler, CFG scale: 7, Seed: 123",
    );
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff);
    let bytes = jpeg_with_app1(&std::fs::read(&jpeg).unwrap(), &app1);
    std::fs::write(&jpeg, bytes).unwrap();

    let meta = metadata::parse(&jpeg, "jpg").unwrap();
    assert_eq!(meta.width, Some(48));
    assert_eq!(meta.height, Some(32));
    assert!(meta.sources.iter().any(|source| source == "jpeg-exif"));
    let extracted = prompt::extract(&meta);
    assert_eq!(extracted.positive.as_deref(), Some("masterpiece, 1girl"));
    assert_eq!(extracted.negative.as_deref(), Some("lowres, bad hands"));
    assert_eq!(extracted.steps, Some(20));
    assert_eq!(extracted.cfg, Some(7.0));
    assert_eq!(extracted.seed, Some(123));

    let webp = dir.path().join("sample.webp");
    image.save(&webp).unwrap();
    let xmp = br#"<rdf:Description
      xmlns:pix="https://pixtrace.local/schema/"
      pix:prompt="{&quot;1&quot;:{&quot;class_type&quot;:&quot;CLIPTextEncode&quot;,&quot;inputs&quot;:{&quot;text&quot;:&quot;a cat&quot;}}}"
      pix:workflow="{&quot;nodes&quot;:[],&quot;links&quot;:[]}"/>"#;
    let bytes = webp_with_chunks(&std::fs::read(&webp).unwrap(), &[riff_chunk(b"XMP ", xmp)]);
    std::fs::write(&webp, bytes).unwrap();

    let meta = metadata::parse(&webp, "webp").unwrap();
    assert_eq!(meta.width, Some(48));
    assert_eq!(meta.height, Some(32));
    assert!(meta.sources.iter().any(|source| source == "webp-xmp"));
    assert!(meta.text("prompt").is_some());
    assert!(meta.text("workflow").is_some());
    let extracted = prompt::extract(&meta);
    assert_eq!(extracted.positive.as_deref(), Some("a cat"));
}

//! Images and packaging shared by the DOCX, ODT and EPUB writers.

use base64::Engine;
use std::io::Write;
use zip::write::SimpleFileOptions;

/// An image embedded from a `data:` URL. Images that point at files or the
/// web are never fetched: packaged formats show their alt text instead.
pub struct Image {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
    pub mime: &'static str,
    /// Pixel size, when the header could be read.
    pub size: Option<(u32, u32)>,
}

pub fn decode_data_url(url: &str) -> Option<Image> {
    let rest = url.strip_prefix("data:")?;
    let (head, data) = rest.split_once(',')?;
    if !head.ends_with(";base64") {
        return None;
    }
    let cleaned: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .ok()?;
    let (ext, mime, size) = sniff(&bytes)?;
    Some(Image {
        bytes,
        ext,
        mime,
        size,
    })
}

/// Extension, MIME type and pixel size.
type Sniffed = (&'static str, &'static str, Option<(u32, u32)>);

/// Format and pixel size from the file header (PNG, JPEG, GIF; SVG without size).
fn sniff(b: &[u8]) -> Option<Sniffed> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.len() >= 24 {
        let w = u32::from_be_bytes(b[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(b[20..24].try_into().ok()?);
        return Some(("png", "image/png", Some((w, h))));
    }
    if b.starts_with(b"GIF8") && b.len() >= 10 {
        let w = u16::from_le_bytes([b[6], b[7]]) as u32;
        let h = u16::from_le_bytes([b[8], b[9]]) as u32;
        return Some(("gif", "image/gif", Some((w, h))));
    }
    if b.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = b[i + 1];
            let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
                let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
                let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
                return Some(("jpeg", "image/jpeg", Some((w, h))));
            }
            i += 2 + len;
        }
        return Some(("jpeg", "image/jpeg", None));
    }
    let head = String::from_utf8_lossy(&b[..b.len().min(512)]);
    if head.contains("<svg") {
        return Some(("svg", "image/svg+xml", None));
    }
    None
}

/// Display size in points: pixels at 96 dpi, at most `max_w` wide.
pub fn display_points(size: Option<(u32, u32)>, max_w: f64) -> (f64, f64) {
    let (w, h) = size.unwrap_or((400, 300));
    let (mut w, mut h) = (w.max(1) as f64 * 0.75, h.max(1) as f64 * 0.75);
    if w > max_w {
        h *= max_w / w;
        w = max_w;
    }
    (w, h)
}

/// A ZIP package being written.
pub struct Package {
    zip: zip::ZipWriter<std::io::Cursor<Vec<u8>>>,
}

impl Package {
    pub fn new() -> Self {
        Package {
            zip: zip::ZipWriter::new(std::io::Cursor::new(Vec::new())),
        }
    }

    /// Store a file uncompressed (the `mimetype` entry of ODT and EPUB).
    pub fn stored(&mut self, name: &str, data: &[u8]) {
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        self.zip.start_file(name, opts).expect("in-memory zip");
        self.zip.write_all(data).expect("in-memory zip");
    }

    pub fn file(&mut self, name: &str, data: &[u8]) {
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        self.zip.start_file(name, opts).expect("in-memory zip");
        self.zip.write_all(data).expect("in-memory zip");
    }

    pub fn finish(self) -> Vec<u8> {
        self.zip.finish().expect("in-memory zip").into_inner()
    }
}

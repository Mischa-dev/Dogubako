//! PDF page rendering in our own process, on the pure-Rust `hayro` renderer.
//!
//! This replaces Poppler's `pdftoppm`/`pdftocairo` for `pdf.to_images` on the
//! desktop, the server, the CLI and in the browser edition. Poppler stays
//! available as a fallback for one release: set `DOGUBAKO_PDF_RENDERER=poppler`.

use dogubako_core::prelude::*;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::{TRANSPARENT, WHITE};
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::vello_cpu::Pixmap;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use image::{DynamicImage, ImageEncoder, RgbaImage};
use std::path::Path;
use std::sync::Arc;

/// Which renderer `pdf.to_images` uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renderer {
    Builtin,
    Poppler,
}

impl Renderer {
    /// The built-in renderer unless `DOGUBAKO_PDF_RENDERER=poppler` asks for
    /// the old engine (kept for one release while the new one settles).
    pub fn current() -> Self {
        if cfg!(target_os = "wasi") {
            return Renderer::Builtin;
        }
        match std::env::var("DOGUBAKO_PDF_RENDERER") {
            Ok(v) if v.eq_ignore_ascii_case("poppler") => Renderer::Poppler,
            _ => Renderer::Builtin,
        }
    }
}

/// An opened PDF. Cheap to clone: the bytes are shared.
#[derive(Clone)]
pub struct Document {
    data: Arc<Vec<u8>>,
    name: String,
}

impl Document {
    pub fn open(path: &Path, name: &str) -> ToolResult<Self> {
        let data = Arc::new(std::fs::read(path)?);
        let doc = Document {
            data,
            name: name.to_string(),
        };
        doc.load()?;
        Ok(doc)
    }

    /// Parse the document. Each thread parses its own copy (parsing is lazy,
    /// so this is cheap) because the render cache borrows from it.
    pub fn load(&self) -> ToolResult<Pdf> {
        Pdf::new(self.data.clone()).map_err(|e| match e {
            LoadPdfError::Decryption(_) => ToolError::input(format!(
                "{}: the PDF is password protected; remove the password first with PDF Password (task: Remove a password)",
                self.name
            )),
            LoadPdfError::Invalid => ToolError::input(format!(
                "{}: not a readable PDF (it may be damaged; try pdf.repair)",
                self.name
            )),
        })
    }
}

/// Page sizes in points as rendered (crop box, after /Rotate).
pub fn page_sizes(pdf: &Pdf) -> Vec<(f32, f32)> {
    pdf.pages().iter().map(|p| p.render_dimensions()).collect()
}

/// Pixel size of a page at `dpi`, the way the renderer sizes its canvas.
pub fn pixel_size((w, h): (f32, f32), dpi: f32) -> (u32, u32) {
    let s = dpi / 72.0;
    (((w * s) as u32).max(1), ((h * s) as u32).max(1))
}

/// How a page image is written.
#[derive(Debug, Clone, Copy)]
pub struct Encoding {
    pub format: Format,
    pub dpi: u32,
    pub quality: u8,
    pub grayscale: bool,
    pub transparent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Tiff,
}

impl Format {
    pub fn parse(s: &str) -> Self {
        match s {
            "jpeg" | "jpg" => Format::Jpeg,
            "tiff" | "tif" => Format::Tiff,
            _ => Format::Png,
        }
    }
}

/// Render one page (1-based) and encode it.
pub fn render_page<'a>(
    pdf: &'a Pdf,
    cache: &RenderCache<'a>,
    page: u32,
    enc: &Encoding,
) -> ToolResult<Vec<u8>> {
    let pages = pdf.pages();
    let pg = pages
        .get((page - 1) as usize)
        .ok_or_else(|| ToolError::input(format!("page {page} does not exist")))?;
    let scale = enc.dpi as f32 / 72.0;
    let transparent = enc.transparent && enc.format == Format::Png;
    let settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: if transparent { TRANSPARENT } else { WHITE },
    };
    let pixmap = render(
        pg,
        cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &settings,
    );
    encode(pixmap, enc, transparent)
}

fn encode(pixmap: Pixmap, enc: &Encoding, transparent: bool) -> ToolResult<Vec<u8>> {
    let (w, h) = (pixmap.width() as u32, pixmap.height() as u32);
    let rgba = pixmap.take_rgba8(ImageAlphaType::Alpha);
    let img = RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| ToolError::failed("the renderer returned a malformed image"))?;
    let img = DynamicImage::ImageRgba8(img);
    let img = match (enc.grayscale, transparent) {
        (true, true) => DynamicImage::ImageLumaA8(img.to_luma_alpha8()),
        (true, false) => DynamicImage::ImageLuma8(img.to_luma8()),
        (false, true) => img,
        (false, false) => DynamicImage::ImageRgb8(img.to_rgb8()),
    };
    let mut out = Vec::new();
    let err =
        |e: image::ImageError| ToolError::failed(format!("could not encode the page image: {e}"));
    match enc.format {
        Format::Png => {
            let mut writer = std::io::Cursor::new(&mut out);
            image::codecs::png::PngEncoder::new_with_quality(
                &mut writer,
                image::codecs::png::CompressionType::Default,
                image::codecs::png::FilterType::Adaptive,
            )
            .write_image(img.as_bytes(), w, h, img.color().into())
            .map_err(err)?;
            set_png_dpi(&mut out, enc.dpi);
        }
        Format::Jpeg => {
            let mut e = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, enc.quality);
            e.set_pixel_density(image::codecs::jpeg::PixelDensity::dpi(
                enc.dpi.min(u16::MAX as u32) as u16,
            ));
            e.encode_image(&img).map_err(err)?;
        }
        Format::Tiff => {
            let mut writer = std::io::Cursor::new(&mut out);
            image::codecs::tiff::TiffEncoder::new(&mut writer)
                .write_image(img.as_bytes(), w, h, img.color().into())
                .map_err(err)?;
        }
    }
    Ok(out)
}

/// Insert a pHYs chunk after IHDR so viewers and printers know the DPI, as
/// pdftoppm's PNGs do.
fn set_png_dpi(png: &mut Vec<u8>, dpi: u32) {
    // Signature (8) + IHDR chunk (4 len + 4 type + 13 data + 4 crc).
    const AFTER_IHDR: usize = 8 + 25;
    if png.len() < AFTER_IHDR || &png[12..16] != b"IHDR" {
        return;
    }
    let ppm = (dpi as f64 / 0.0254).round() as u32;
    let mut chunk = Vec::with_capacity(21);
    chunk.extend_from_slice(&9u32.to_be_bytes());
    let body_start = chunk.len();
    chunk.extend_from_slice(b"pHYs");
    chunk.extend_from_slice(&ppm.to_be_bytes());
    chunk.extend_from_slice(&ppm.to_be_bytes());
    chunk.push(1); // unit: metre
    let crc = crc32(&chunk[body_start..]);
    chunk.extend_from_slice(&crc.to_be_bytes());
    png.splice(AFTER_IHDR..AFTER_IHDR, chunk);
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// How many pages to render at once: one per core (at most 8), fewer when
/// the pages are large, so a high-DPI run can't hold gigabytes of pixels.
pub fn workers(jobs: usize, largest_page_pixels: u64) -> usize {
    if cfg!(target_os = "wasi") {
        return 1;
    }
    const BUDGET_BYTES: u64 = 1 << 30;
    let cores = std::env::var("DOGUBAKO_BATCH_WORKERS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    // RGBA canvas plus its encoded copy.
    let per_page = largest_page_pixels.saturating_mul(8).max(1);
    let fit = (BUDGET_BYTES / per_page).max(1) as usize;
    cores.min(8).min(fit).min(jobs).max(1)
}

/// Render `jobs` (document index, 1-based page) and hand each encoded image
/// to `sink` in job order. Work runs on up to `workers` threads.
pub fn render_jobs<S>(
    ctx: &ToolContext,
    docs: &[Document],
    jobs: &[(usize, u32)],
    enc: &Encoding,
    workers: usize,
    mut sink: S,
) -> ToolResult<()>
where
    S: FnMut(usize, Vec<u8>) -> ToolResult<()>,
{
    let total = jobs.len();
    let report = |k: usize| {
        let (d, pg) = jobs[k];
        ctx.progress(
            k as f32 / total as f32,
            format!("{} page {pg}", docs[d].name),
        );
    };
    if workers <= 1 {
        let mut open: Option<(usize, Pdf)> = None;
        for (k, &(d, pg)) in jobs.iter().enumerate() {
            ctx.check_cancelled()?;
            report(k);
            if open.as_ref().map(|o| o.0) != Some(d) {
                open = Some((d, docs[d].load()?));
            }
            let pdf = &open.as_ref().unwrap().1;
            let cache = RenderCache::new();
            let bytes = render_page(pdf, &cache, pg, enc)?;
            sink(k, bytes)?;
        }
        return Ok(());
    }
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (tx, rx) = mpsc::sync_channel::<(usize, ToolResult<Vec<u8>>)>(workers * 2);
    std::thread::scope(|s| -> ToolResult<()> {
        for _ in 0..workers {
            let tx = tx.clone();
            let (next, stop) = (&next, &stop);
            s.spawn(move || {
                let mut open: Option<(usize, Pdf)> = None;
                loop {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= total {
                        break;
                    }
                    let (d, pg) = jobs[k];
                    let r = ctx.check_cancelled().and_then(|_| {
                        if open.as_ref().map(|o| o.0) != Some(d) {
                            open = Some((d, docs[d].load()?));
                        }
                        let pdf = &open.as_ref().unwrap().1;
                        let cache = RenderCache::new();
                        render_page(pdf, &cache, pg, enc)
                    });
                    if tx.send((k, r)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        // Deliver results in job order, holding early finishers until their turn.
        let mut pending: std::collections::BTreeMap<usize, Vec<u8>> = Default::default();
        let mut want = 0;
        let mut result = Ok(());
        for (k, r) in rx.iter() {
            match r {
                Ok(_) if result.is_err() => {}
                Ok(bytes) => {
                    pending.insert(k, bytes);
                    while let Some(bytes) = pending.remove(&want) {
                        report(want);
                        if let Err(e) = sink(want, bytes) {
                            result = Err(e);
                            stop.store(true, Ordering::Relaxed);
                            break;
                        }
                        want += 1;
                    }
                }
                Err(e) => {
                    // Keep the first error; keep draining so no worker blocks on send.
                    if result.is_ok() {
                        result = Err(e);
                    }
                    stop.store(true, Ordering::Relaxed);
                }
            }
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_dpi_chunk_follows_ihdr_and_keeps_png_valid() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::new(3, 2));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        set_png_dpi(&mut png, 300);
        assert_eq!(&png[37..41], b"pHYs");
        assert_eq!(u32::from_be_bytes(png[41..45].try_into().unwrap()), 11811);
        let back = image::load_from_memory(&png).unwrap();
        assert_eq!((back.width(), back.height()), (3, 2));
    }

    #[test]
    fn crc_matches_known_value() {
        assert_eq!(crc32(b"IEND"), 0xae42_6082);
    }

    #[test]
    fn workers_shrink_for_huge_pages() {
        std::env::set_var("DOGUBAKO_BATCH_WORKERS", "8");
        assert_eq!(workers(100, 1_000_000), 8);
        assert_eq!(workers(3, 1_000_000), 3);
        assert_eq!(workers(100, 100_000_000), 1);
        std::env::remove_var("DOGUBAKO_BATCH_WORKERS");
    }
}

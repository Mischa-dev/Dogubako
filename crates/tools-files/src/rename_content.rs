//! Names from what a file says: the first date and the first line of its
//! text, for Batch Rename's `{doc_date}` and `{first_line}` ("rename my scans
//! by date and shop"). Text comes from PDFs (their text layer, so scans that
//! were OCR'd count) and plain-text files. Images need OCR first.

use std::path::Path;

/// Files bigger than this are not read for their text.
const MAX_BYTES: u64 = 50 * 1024 * 1024;
/// `{first_line}` is cut to this many characters.
const MAX_LINE: usize = 40;

/// The text of `path`, if it is a PDF or a text file.
pub fn text_of(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_BYTES {
        return Err("too big to read".into());
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if ext == "pdf" || bytes.starts_with(b"%PDF-") {
        return dogubako_pdf_text::extract_all(bytes, dogubako_pdf_text::Mode::Reading).map_err(
            |e| match e {
                dogubako_pdf_text::OpenError::Password => "the PDF needs a password".to_string(),
                dogubako_pdf_text::OpenError::Invalid => "not a readable PDF".to_string(),
            },
        );
    }
    if matches!(ext.as_str(), "txt" | "text" | "md" | "csv" | "eml") {
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    Err("only PDFs, pictures and text files are read".into())
}

/// Read the pictures among `sources`, and PDFs with no text layer, with OCR
/// (Tesseract). Returns the text (or why it couldn't be read) for each such
/// file, and a note for the whole run when the OCR engine is missing.
pub fn ocr_pictures(
    ctx: &dogubako_core::prelude::ToolContext,
    sources: &[std::path::PathBuf],
) -> (
    std::collections::HashMap<std::path::PathBuf, Result<String, String>>,
    Option<String>,
) {
    let mut texts = std::collections::HashMap::new();
    let scans: Vec<&std::path::PathBuf> = sources
        .iter()
        .filter(|p| {
            is_picture(p) || (is_pdf(p) && text_of(p).map(|t| !has_text(&t)).unwrap_or(false))
        })
        .collect();
    if scans.is_empty() {
        return (texts, None);
    }
    {
        if ctx.command("tesseract").is_err() {
            let n = scans.len();
            for p in scans {
                texts.insert(
                    p.clone(),
                    Err("it is a scan, and reading scans needs the OCR engine (Tesseract), which is not installed".into()),
                );
            }
            let note = format!(
                "{n} file(s) are scans with no text in them. Install the OCR engine, Tesseract \
                 (Settings > Dependencies, or `dogubako deps`), to read their date and shop."
            );
            return (texts, Some(note));
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return (texts, None);
        };
        for (i, p) in scans.iter().enumerate() {
            ctx.progress(
                i as f32 / scans.len() as f32,
                format!(
                    "reading {} with OCR",
                    p.file_name().unwrap_or_default().to_string_lossy()
                ),
            );
            texts.insert((*p).clone(), handle.block_on(ocr_one(ctx, p, i)));
        }
        (texts, None)
    }
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .map(|e| e.eq_ignore_ascii_case("pdf"))
        .unwrap_or(false)
}

async fn ocr_one(
    ctx: &dogubako_core::prelude::ToolContext,
    path: &Path,
    i: usize,
) -> Result<String, String> {
    let input = if is_pdf(path) {
        let pgm = first_page_pgm(path, 300.0)?;
        let tmp = ctx.temp_path(&format!("ocr-{i}.pgm"));
        std::fs::write(&tmp, pgm).map_err(|e| e.to_string())?;
        tmp
    } else {
        path.to_path_buf()
    };
    let out = ctx
        .command("tesseract")
        .map_err(|e| e.to_string())?
        .readable(&input)
        .arg(&input)
        .arg("stdout")
        .args(["-l", "eng", "--psm", "4"])
        .run()
        .await;
    if is_pdf(path) {
        let _ = std::fs::remove_file(&input);
    }
    let text = out
        .map_err(|e| format!("OCR could not read it ({e})"))?
        .stdout_text();
    if has_text(&text) {
        Ok(text)
    } else {
        Err("OCR found no readable text in it".into())
    }
}

/// Picture formats Tesseract reads.
pub fn is_picture(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" | "gif" | "pnm" | "pgm" | "ppm"
    )
}

/// Whether extracted text is enough to name a file by (a scanned PDF often
/// has no text layer at all, or only a few stray characters).
pub fn has_text(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphanumeric()).count() >= 4
}

/// The first page of a PDF as a grayscale PGM image Tesseract can read.
pub fn first_page_pgm(path: &Path, dpi: f32) -> Result<Vec<u8>, String> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::vello_cpu::peniko::ImageAlphaType;
    use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
    let data = std::sync::Arc::new(std::fs::read(path).map_err(|e| e.to_string())?);
    let pdf = Pdf::new(data).map_err(|_| "not a readable PDF".to_string())?;
    let pages = pdf.pages();
    let page = pages.first().ok_or("the PDF has no pages")?;
    let scale = dpi / 72.0;
    let settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let cache = RenderCache::new();
    let pixmap = render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &settings,
    );
    let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let rgba = pixmap.take_rgba8(ImageAlphaType::Alpha);
    let mut out = format!("P5\n{w} {h}\n255\n").into_bytes();
    out.reserve(w * h);
    for px in rgba.as_chunks::<4>().0 {
        let l = (px[0] as u32 * 299 + px[1] as u32 * 587 + px[2] as u32 * 114) / 1000;
        out.push(l as u8);
    }
    Ok(out)
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

fn ymd(y: i32, m: u32, d: u32) -> Option<String> {
    chrono::NaiveDate::from_ymd_opt(y, m, d).map(|dt| dt.format("%Y-%m-%d").to_string())
}

fn year(s: &str) -> Option<i32> {
    let y: i32 = s.parse().ok()?;
    Some(if s.len() == 2 { 2000 + y } else { y })
}

/// The first date in `text`, as YYYY-MM-DD. Understands 2026-12-30,
/// 12/30/2026 and 30.12.2026 (month first unless the first number can't be a
/// month), 30 Dec 2026 and Dec 30, 2026.
pub fn first_date(text: &str) -> Option<String> {
    let re = regex::Regex::new(
        r"(?ix)
        \b(?P<iy>\d{4})-(?P<im>\d{1,2})-(?P<id>\d{1,2})\b
      | \b(?P<a>\d{1,2})[/.](?P<b>\d{1,2})[/.](?P<y>\d{4}|\d{2})\b
      | \b(?P<dd>\d{1,2})\s+(?P<mn>[a-z]{3})[a-z]*\.?,?\s+(?P<yy>\d{4})\b
      | \b(?P<mn2>[a-z]{3})[a-z]*\.?\s+(?P<dd2>\d{1,2}),?\s+(?P<yy2>\d{4})\b",
    )
    .ok()?;
    let month = |s: &str| {
        let l = s.to_lowercase();
        MONTHS
            .iter()
            .position(|m| l.starts_with(m))
            .map(|i| i as u32 + 1)
    };
    for c in re.captures_iter(text) {
        let found = if let (Some(y), Some(m), Some(d)) = (c.name("iy"), c.name("im"), c.name("id"))
        {
            ymd(
                y.as_str().parse().ok()?,
                m.as_str().parse().ok()?,
                d.as_str().parse().ok()?,
            )
        } else if let (Some(a), Some(b), Some(y)) = (c.name("a"), c.name("b"), c.name("y")) {
            let (a, b): (u32, u32) = (a.as_str().parse().ok()?, b.as_str().parse().ok()?);
            let y = year(y.as_str())?;
            // Month first (US receipts) unless that can't be a date.
            ymd(y, a, b).or_else(|| ymd(y, b, a))
        } else if let (Some(d), Some(m), Some(y)) = (c.name("dd"), c.name("mn"), c.name("yy")) {
            ymd(
                y.as_str().parse().ok()?,
                month(m.as_str())?,
                d.as_str().parse().ok()?,
            )
        } else if let (Some(m), Some(d), Some(y)) = (c.name("mn2"), c.name("dd2"), c.name("yy2")) {
            ymd(
                y.as_str().parse().ok()?,
                month(m.as_str())?,
                d.as_str().parse().ok()?,
            )
        } else {
            None
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The first line with a letter in it, made safe for a file name: letters,
/// digits, spaces, `-`, `&` and `'` kept, the rest dropped, runs of spaces
/// joined, cut to 40 characters. On a receipt this is usually the shop.
pub fn first_line(text: &str) -> Option<String> {
    let line = text
        .lines()
        .map(str::trim)
        // Two letters at least: OCR often reads specks as a stray "a" or "|".
        .find(|l| l.chars().filter(|c| c.is_alphabetic()).count() >= 2)?;
    let cleaned: String = line
        .chars()
        .map(|c| match c {
            '\u{2019}' | '\u{2018}' => '\'',
            c if c.is_alphanumeric() || matches!(c, '-' | '&' | '\'') => c,
            _ => ' ',
        })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = joined.chars().take(MAX_LINE).collect();
    let cut = cut.trim().to_string();
    (!cut.is_empty()).then_some(cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_in_receipt_formats() {
        assert_eq!(
            first_date("SAFEWAY\n12/30/2026 14:02").as_deref(),
            Some("2026-12-30")
        );
        assert_eq!(
            first_date("Date: 2026-12-30").as_deref(),
            Some("2026-12-30")
        );
        assert_eq!(first_date("30.12.2026").as_deref(), Some("2026-12-30"));
        assert_eq!(first_date("Rechnung vom 30. Dez 2026").as_deref(), None);
        assert_eq!(
            first_date("Sold 30 Dec 2026").as_deref(),
            Some("2026-12-30")
        );
        assert_eq!(
            first_date("December 30, 2026").as_deref(),
            Some("2026-12-30")
        );
        assert_eq!(first_date("01/02/27").as_deref(), Some("2027-01-02"));
        // Not a date: phone numbers and totals are skipped.
        assert_eq!(
            first_date("Tel 555-0100\nTotal 12.50\n1/5/2027").as_deref(),
            Some("2027-01-05")
        );
        assert_eq!(first_date("no date here"), None);
    }

    #[test]
    fn first_line_is_filename_safe() {
        assert_eq!(
            first_line("\n  TRADER JOE'S #123 \n").as_deref(),
            Some("TRADER JOE'S 123")
        );
        assert_eq!(
            first_line("12/30\nSafeway / Boulder").as_deref(),
            Some("Safeway Boulder")
        );
        assert_eq!(
            first_line("TRADER JOE\u{2019}S").as_deref(),
            Some("TRADER JOE'S")
        );
        assert_eq!(first_line("1234\n5678"), None);
        assert_eq!(first_line(&"x".repeat(90)).map(|s| s.len()), Some(40));
    }
}

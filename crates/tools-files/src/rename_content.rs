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
    Err("only PDFs and text files are read (run OCR on images first)".into())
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
        .find(|l| l.chars().any(char::is_alphabetic))?;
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

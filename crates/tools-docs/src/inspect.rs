//! What Poppler's `pdfinfo` and `pdffonts` reported, read with lopdf.

use crate::common::*;
use dogubako_core::prelude::*;
use lopdf::{Dictionary, Object, ObjectId};
use std::collections::BTreeSet;
use std::path::Path;

/// Everything `pdf.info` shows about a document.
pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![info()]
}

fn info() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.info", "PDF Info", Category::Pdf)
        .describe("Inspect a PDF: page count and sizes, PDF version, metadata, encryption, fonts, forms and more")
        .keywords(&["properties", "metadata", "pages", "fonts", "encryption", "version", "inspect", "pdfinfo"])
        .param(pdf_input())
        .output(OutputKind::Data)
        .timeout(300);
    sync_tool(spec, |_ctx, p| {
        let f = p.file("input")?;
        let r = report(&f.path)?;
        let mut info = serde_json::Map::new();
        for (k, v) in &r.fields {
            let key = k.to_lowercase().replace([' ', '-'], "_");
            if !key.starts_with("page_") {
                info.insert(key, Value::String(v.clone()));
            }
        }
        let mut size_counts: Vec<(String, usize)> = vec![];
        for (_, w, h, rot) in &r.pages {
            let label = format!(
                "{:.0} × {:.0} pt ({:.0} × {:.0} mm){}",
                w,
                h,
                w / 72.0 * 25.4,
                h / 72.0 * 25.4,
                if *rot != 0 {
                    format!(", rotated {rot}°")
                } else {
                    String::new()
                }
            );
            match size_counts.iter_mut().find(|(l, _)| *l == label) {
                Some(e) => e.1 += 1,
                None => size_counts.push((label, 1)),
            }
        }
        let fonts: Vec<Value> = r.fonts.iter().take(500).map(|row| json!(row)).collect();
        let data = json!({
            "file": f.name,
            "file_size": human_size(f.size()),
            "pages": r.pages.len(),
            "pdf_version": info.get("pdf_version"),
            "title": info.get("title"),
            "author": info.get("author"),
            "subject": info.get("subject"),
            "keywords": info.get("keywords"),
            "creator": info.get("creator"),
            "producer": info.get("producer"),
            "created": info.get("creationdate"),
            "modified": info.get("moddate"),
            "encrypted": info.get("encrypted"),
            "encryption": r.encryption,
            "linearized": info.get("optimized"),
            "tagged": info.get("tagged"),
            "forms": info.get("form"),
            "javascript": info.get("javascript"),
            "page_sizes": size_counts.iter().map(|(l, c)| json!({"size": l, "pages": c})).collect::<Vec<_>>(),
            "table": {"columns": ["Font", "Type", "Encoding", "Embedded", "Subset", "Unicode"], "rows": fonts},
            "pdfinfo": info,
        });
        Ok(ToolOutput::data(data))
    })
}

pub struct Report {
    /// `pdfinfo -isodates` fields, in its order and with its key names.
    pub fields: Vec<(&'static str, String)>,
    /// `(page, width, height, rotation)` in points, crop box unrotated.
    pub pages: Vec<(u32, f64, f64, i64)>,
    /// `[name, type, encoding, embedded, subset, unicode]` per font.
    pub fonts: Vec<[String; 6]>,
    /// `qpdf --show-encryption` lines.
    pub encryption: Vec<String>,
}

const INFO_KEYS: [(&[u8], &str); 8] = [
    (b"Title", "Title"),
    (b"Subject", "Subject"),
    (b"Keywords", "Keywords"),
    (b"Author", "Author"),
    (b"Creator", "Creator"),
    (b"Producer", "Producer"),
    (b"CreationDate", "CreationDate"),
    (b"ModDate", "ModDate"),
];

pub fn report(path: &Path) -> ToolResult<Report> {
    let opts = lopdf::LoadOptions {
        max_decompressed_size: Some(512 * 1024 * 1024),
        ..Default::default()
    };
    let doc = lopdf::Document::load_with_options(path, opts)
        .map_err(|e| ToolError::invalid("input", format!("not a readable PDF: {e}")))?;
    if doc.is_encrypted() {
        return Err(ToolError::invalid(
            "input",
            "the PDF requires a password to open; it cannot be inspected without it",
        ));
    }
    let enc = match &doc.encryption_state {
        Some(state) => Some(state.encode().ctx("reading the encryption")?),
        None => None,
    };
    let encryption = match &enc {
        Some(d) => encryption_lines(d),
        None => vec!["File is not encrypted".into()],
    };
    let catalog = doc.catalog().ok();
    let cat = |k: &[u8]| catalog.and_then(|c| c.get(k).ok()).map(|o| deref(&doc, o));
    let info = doc
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|o| deref_dict(&doc, o));

    let mut fields: Vec<(&'static str, String)> = vec![];
    if let Some(info) = info {
        for (key, label) in INFO_KEYS {
            let Ok(v) = info.get(key) else { continue };
            let Object::String(b, _) = deref(&doc, v) else {
                continue;
            };
            let text = decode_text(b);
            let text = if label.ends_with("Date") {
                iso_date(&text).unwrap_or(text)
            } else {
                text
            };
            fields.push((label, text));
        }
    }
    let standard: [&[u8]; 9] = [
        b"Title",
        b"Author",
        b"Subject",
        b"Keywords",
        b"Creator",
        b"Producer",
        b"CreationDate",
        b"ModDate",
        b"Trapped",
    ];
    let custom = info.is_some_and(|d| d.iter().any(|(k, _)| !standard.contains(&k.as_slice())));
    let yes = |b: bool| if b { "yes" } else { "no" }.to_string();
    fields.push(("Custom Metadata", yes(custom)));
    fields.push((
        "Metadata Stream",
        yes(matches!(cat(b"Metadata"), Some(Object::Stream(_)))),
    ));
    let mark = cat(b"MarkInfo").and_then(|o| match o {
        Object::Dictionary(d) => Some(d),
        _ => None,
    });
    let flag = |k: &[u8]| {
        mark.and_then(|d| d.get(k).ok())
            .and_then(|o| deref(&doc, o).as_bool().ok())
            .unwrap_or(false)
    };
    fields.push(("Tagged", yes(flag(b"Marked"))));
    fields.push(("UserProperties", yes(flag(b"UserProperties"))));
    fields.push(("Suspects", yes(flag(b"Suspects"))));
    let form = match cat(b"AcroForm").and_then(|o| deref_dict(&doc, o)) {
        Some(f) if f.has(b"XFA") => "XFA",
        Some(f)
            if f.get(b"Fields")
                .ok()
                .and_then(|o| deref(&doc, o).as_array().ok())
                .is_some_and(|a| !a.is_empty()) =>
        {
            "AcroForm"
        }
        _ => "none",
    };
    fields.push(("Form", form.into()));
    fields.push(("JavaScript", yes(has_javascript(&doc))));

    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    fields.push(("Pages", page_ids.len().to_string()));
    fields.push((
        "Encrypted",
        match &enc {
            None => "no".into(),
            Some(d) => pdfinfo_encryption(d),
        },
    ));
    let pages: Vec<(u32, f64, f64, i64)> = page_ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let g = PageGeom::of(&doc, *id);
            (i as u32 + 1, g.w as f64, g.h as f64, g.rotate as i64)
        })
        .collect();
    if let Some((_, w, h, rot)) = pages.first() {
        fields.push(("Page size", page_size_label(*w, *h)));
        fields.push(("Page rot", rot.to_string()));
    }
    let bytes = std::fs::read(path)?;
    fields.push(("File size", format!("{} bytes", bytes.len())));
    fields.push(("Optimized", yes(is_linearized(&bytes))));
    fields.push(("PDF version", doc.version.clone()));

    let fonts = fonts(&doc, &page_ids);
    Ok(Report {
        fields,
        pages,
        fonts,
        encryption,
    })
}

/// `D:YYYYMMDDHHmmSS+HH'mm'` as `pdfinfo -isodates` prints it.
fn iso_date(s: &str) -> Option<String> {
    let s = s.trim();
    let s = s.strip_prefix("D:").unwrap_or(s);
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 4 {
        return None;
    }
    let part = |a: usize, b: usize, default: &str| -> String {
        digits.get(a..b).unwrap_or(default).to_string()
    };
    let mut out = format!(
        "{}-{}-{}T{}:{}:{}",
        part(0, 4, "0000"),
        part(4, 6, "01"),
        part(6, 8, "01"),
        part(8, 10, "00"),
        part(10, 12, "00"),
        part(12, 14, "00")
    );
    let tz = &s[digits.len()..];
    match tz.chars().next() {
        Some('Z') => out.push('Z'),
        Some(sign @ ('+' | '-')) => {
            let nums: Vec<String> = tz[1..]
                .split(|c: char| !c.is_ascii_digit())
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect();
            let hh = nums.first().cloned().unwrap_or_default();
            if hh.len() == 2 {
                out.push(sign);
                out.push_str(&hh);
                match nums.get(1) {
                    Some(mm) if mm.len() == 2 && mm != "00" => {
                        out.push(':');
                        out.push_str(mm);
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    Some(out)
}

/// The paper name pdfinfo appends, when the size matches one.
fn page_size_label(w: f64, h: f64) -> String {
    let fmt = |v: f64| {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    let mut label = format!("{} x {} pts", fmt(w), fmt(h));
    let (a, b) = (w.min(h), w.max(h));
    let near = |x: f64, y: f64| (a - x).abs() < 1.0 && (b - y).abs() < 1.0;
    let name = if near(612.0, 792.0) {
        Some("letter".to_string())
    } else if near(612.0, 1008.0) {
        Some("legal".to_string())
    } else {
        // ISO A sizes: A0 is 841 x 1189 mm, each next one halves the long side.
        let (mut short, mut long) = (841.0_f64, 1189.0_f64);
        (0..=6).find_map(|i| {
            if i > 0 {
                (short, long) = ((long / 2.0).floor(), short);
            }
            let pt = |mm: f64| mm * 72.0 / 25.4;
            near(pt(short), pt(long)).then(|| format!("A{i}"))
        })
    };
    if let Some(n) = name {
        label.push_str(&format!(" ({n})"));
    }
    label
}

/// Whether the file starts with a linearization dictionary whose length
/// matches the file.
fn is_linearized(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(1024)];
    let Some(at) = head.windows(11).position(|w| w == b"/Linearized") else {
        return false;
    };
    let rest = &head[at..];
    let Some(l) = rest
        .windows(3)
        .position(|w| w[0] == b'/' && w[1] == b'L' && !w[2].is_ascii_alphabetic())
    else {
        return false;
    };
    let num: String = rest[l + 2..]
        .iter()
        .skip_while(|c| c.is_ascii_whitespace())
        .take_while(|c| c.is_ascii_digit())
        .map(|&c| c as char)
        .collect();
    num.parse::<usize>().is_ok_and(|n| n == bytes.len())
}

/// Any JavaScript action anywhere in the document.
fn has_javascript(doc: &lopdf::Document) -> bool {
    let is_js = |d: &Dictionary| {
        d.get(b"S")
            .and_then(Object::as_name)
            .is_ok_and(|n| n == b"JavaScript")
    };
    if let Ok(cat) = doc.catalog() {
        if let Some(names) = cat.get(b"Names").ok().and_then(|o| deref_dict(doc, o)) {
            if names.has(b"JavaScript") {
                return true;
            }
        }
    }
    doc.objects.values().any(|o| match o {
        Object::Dictionary(d) => {
            is_js(d)
                || d.iter()
                    .any(|(_, v)| matches!(v, Object::Dictionary(inner) if is_js(inner)))
        }
        _ => false,
    })
}

/// pdfinfo's `yes (print:… copy:… change:… addNotes:… algorithm:…)`.
fn pdfinfo_encryption(enc: &Dictionary) -> String {
    let p = enc.get(b"P").and_then(Object::as_i64).unwrap_or(-1);
    let bit = |n: u32| if (p >> (n - 1)) & 1 == 1 { "yes" } else { "no" };
    let v = enc.get(b"V").and_then(Object::as_i64).unwrap_or(0);
    let algorithm = if v >= 4 {
        let filter = enc
            .get(b"StmF")
            .and_then(Object::as_name)
            .unwrap_or(b"Identity");
        let cfm = enc
            .get(b"CF")
            .and_then(Object::as_dict)
            .and_then(|cf| cf.get(filter))
            .and_then(Object::as_dict)
            .and_then(|f| f.get(b"CFM"))
            .and_then(Object::as_name);
        match cfm {
            Ok(b"AESV2") => "AES",
            Ok(b"AESV3") => "AES-256",
            Ok(b"None") => "none",
            _ => "RC4",
        }
    } else {
        "RC4"
    };
    format!(
        "yes (print:{} copy:{} change:{} addNotes:{} algorithm:{algorithm})",
        bit(3),
        bit(5),
        bit(4),
        bit(6)
    )
}

/// qpdf's wording for an encryption dictionary opened with the empty password.
pub(crate) fn encryption_lines(enc: &Dictionary) -> Vec<String> {
    let int = |k: &[u8]| enc.get(k).and_then(Object::as_i64).ok();
    let v = int(b"V").unwrap_or(0);
    let r = int(b"R").unwrap_or(0);
    let p = int(b"P").unwrap_or(-1);
    // Permission bits are numbered from 1 (PDF 32000 table 22).
    let bit = |n: u32| (p >> (n - 1)) & 1 == 1;
    let old = r < 3;
    let allowed = |b: bool| if b { "allowed" } else { "not allowed" };
    let mut out = vec![
        format!("R = {r}"),
        format!("P = {p}"),
        "User password = ".to_string(),
        "Supplied password is user password".to_string(),
        format!(
            "extract for accessibility: {}",
            allowed(if old { bit(5) } else { bit(10) })
        ),
        format!("extract for any purpose: {}", allowed(bit(5))),
        format!("print low resolution: {}", allowed(bit(3))),
        format!(
            "print high resolution: {}",
            allowed(bit(3) && (old || bit(12)))
        ),
        format!(
            "modify document assembly: {}",
            allowed(if old { bit(4) } else { bit(11) })
        ),
        format!(
            "modify forms: {}",
            allowed(if old { bit(6) } else { bit(9) })
        ),
        format!("modify annotations: {}", allowed(bit(6))),
        format!("modify other: {}", allowed(bit(4))),
        format!(
            "modify anything: {}",
            allowed(bit(4) && bit(6) && (old || (bit(9) && bit(11))))
        ),
    ];
    if v >= 4 {
        let method = |name: &[u8]| -> &'static str {
            if name == b"Identity" {
                return "none";
            }
            let cfm = enc
                .get(b"CF")
                .and_then(Object::as_dict)
                .and_then(|cf| cf.get(name))
                .and_then(Object::as_dict)
                .and_then(|f| f.get(b"CFM"))
                .and_then(Object::as_name);
            match cfm {
                Ok(b"V2") => "RC4",
                Ok(b"AESV2") => "AESv2",
                Ok(b"AESV3") => "AESv3",
                Ok(b"None") => "none",
                _ => "unknown",
            }
        };
        let name = |k: &[u8], default: &[u8]| -> Vec<u8> {
            enc.get(k)
                .and_then(Object::as_name)
                .map(<[u8]>::to_vec)
                .unwrap_or_else(|_| default.to_vec())
        };
        let stream = name(b"StmF", b"Identity");
        out.push(format!("stream encryption method: {}", method(&stream)));
        out.push(format!(
            "string encryption method: {}",
            method(&name(b"StrF", b"Identity"))
        ));
        out.push(format!(
            "file encryption method: {}",
            method(&name(b"EFF", &stream))
        ));
    }
    out
}

/// The fonts pages, their form XObjects and their annotations use, in the
/// order pdffonts lists them.
fn fonts(doc: &lopdf::Document, pages: &[ObjectId]) -> Vec<[String; 6]> {
    let mut seen_fonts: BTreeSet<ObjectId> = BTreeSet::new();
    let mut seen_res: BTreeSet<ObjectId> = BTreeSet::new();
    let mut rows = vec![];
    for &page in pages {
        let mut stack: Vec<&Object> = vec![];
        if let Some(r) = inherited(doc, page, b"Resources") {
            stack.push(r);
        }
        if let Some(annots) = doc
            .get_dictionary(page)
            .ok()
            .and_then(|p| p.get(b"Annots").ok())
            .and_then(|o| deref(doc, o).as_array().ok())
        {
            // Like Poppler: the resources of the normal appearance in its
            // current state.
            for a in annots {
                let Some(annot) = deref_dict(doc, a) else {
                    continue;
                };
                let Some(normal) = annot
                    .get(b"AP")
                    .ok()
                    .and_then(|o| deref_dict(doc, o))
                    .and_then(|ap| ap.get(b"N").ok())
                    .map(|o| deref(doc, o))
                else {
                    continue;
                };
                let appearance = match normal {
                    Object::Stream(s) => Some(&s.dict),
                    Object::Dictionary(states) => annot
                        .get(b"AS")
                        .ok()
                        .and_then(|o| deref(doc, o).as_name().ok())
                        .and_then(|state| states.get(state).ok())
                        .and_then(|o| deref_dict(doc, o)),
                    _ => None,
                };
                if let Some(r) = appearance.and_then(|d| d.get(b"Resources").ok()) {
                    stack.push(r);
                }
            }
        }
        while let Some(res_obj) = stack.pop() {
            if let Object::Reference(id) = res_obj {
                if !seen_res.insert(*id) {
                    continue;
                }
            }
            let Some(res) = deref_dict(doc, res_obj) else {
                continue;
            };
            if let Some(fonts) = res.get(b"Font").ok().and_then(|o| deref_dict(doc, o)) {
                for (_, f) in fonts.iter() {
                    let Object::Reference(id) = f else { continue };
                    if !seen_fonts.insert(*id) {
                        continue;
                    }
                    if let Some(d) = deref_dict(doc, f) {
                        rows.push(font_row(doc, d));
                        if let Ok(r) = d.get(b"Resources") {
                            stack.push(r);
                        }
                    }
                }
            }
            for sub in [b"XObject".as_slice(), b"Pattern"] {
                if let Some(xs) = res.get(sub).ok().and_then(|o| deref_dict(doc, o)) {
                    for (_, x) in xs.iter() {
                        if let Some(r) = deref_dict(doc, x).and_then(|d| d.get(b"Resources").ok()) {
                            stack.push(r);
                        }
                    }
                }
            }
        }
    }
    rows
}

fn font_row(doc: &lopdf::Document, font: &Dictionary) -> [String; 6] {
    let name_of = |d: &Dictionary, k: &[u8]| -> Option<String> {
        d.get(k)
            .ok()
            .and_then(|o| deref(doc, o).as_name().ok())
            .map(|n| String::from_utf8_lossy(n).to_string())
    };
    let subtype = name_of(font, b"Subtype").unwrap_or_default();
    let base = name_of(font, b"BaseFont");
    // A Type 0 font describes its glyphs in its descendant.
    let desc_font = if subtype == "Type0" {
        font.get(b"DescendantFonts")
            .ok()
            .and_then(|o| deref(doc, o).as_array().ok())
            .and_then(|a| a.first())
            .and_then(|o| deref_dict(doc, o))
    } else {
        None
    };
    let described = desc_font.unwrap_or(font);
    let descriptor = described
        .get(b"FontDescriptor")
        .ok()
        .and_then(|o| deref_dict(doc, o));
    let file3 = descriptor
        .and_then(|d| d.get(b"FontFile3").ok())
        .and_then(|o| deref_dict(doc, o))
        .and_then(|d| name_of(d, b"Subtype"));
    let embedded = subtype == "Type3"
        || descriptor
            .is_some_and(|d| d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3"));
    let kind = match subtype.as_str() {
        "Type1" | "MMType1" => match file3.as_deref() {
            Some("Type1C") => "Type 1C",
            Some("OpenType") => "Type 1C (OT)",
            _ => "Type 1",
        },
        "TrueType" => match file3.as_deref() {
            Some("OpenType") => "TrueType (OT)",
            _ => "TrueType",
        },
        "Type3" => "Type 3",
        "Type0" => match desc_font.and_then(|d| name_of(d, b"Subtype")).as_deref() {
            Some("CIDFontType2") => match file3.as_deref() {
                Some("OpenType") => "CID TrueType (OT)",
                _ => "CID TrueType",
            },
            _ => match file3.as_deref() {
                Some("CIDFontType0C") => "CID Type 0C",
                Some("OpenType") => "CID Type 0C (OT)",
                _ => "CID Type 0",
            },
        },
        _ => "unknown",
    }
    .to_string();
    let encoding = match font.get(b"Encoding").ok().map(|o| deref(doc, o)) {
        Some(Object::Name(n)) => {
            let n = String::from_utf8_lossy(n).to_string();
            n.strip_suffix("Encoding").map(str::to_string).unwrap_or(n)
        }
        Some(Object::Dictionary(_)) | Some(Object::Stream(_)) => "Custom".into(),
        _ if subtype == "Type3" || embedded => "Builtin".into(),
        _ => match base.as_deref() {
            Some("Symbol") | Some("ZapfDingbats") => "Builtin".into(),
            _ => "Standard".into(),
        },
    };
    // Type 3 fonts have no BaseFont; Poppler shows their /Name.
    let name = base
        .clone()
        .or_else(|| name_of(font, b"Name"))
        .unwrap_or_else(|| "[none]".into());
    let subset = base.as_deref().is_some_and(|b| {
        b.len() > 7
            && b.as_bytes()[6] == b'+'
            && b.as_bytes()[..6].iter().all(u8::is_ascii_uppercase)
    });
    let yes = |b: bool| if b { "yes" } else { "no" }.to_string();
    [
        name,
        kind,
        encoding,
        yes(embedded),
        yes(subset),
        yes(font.has(b"ToUnicode")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn reports_permissions_like_qpdf() {
        // PDF 32000-1:2008 as Adobe published it: RC4 128-bit, owner-only.
        let rc4 = dictionary! { "V" => 2, "R" => 3, "P" => -28 };
        let lines = encryption_lines(&rc4);
        assert_eq!(lines[1], "P = -28");
        assert!(lines.contains(&"extract for any purpose: not allowed".to_string()));
        assert!(lines.contains(&"print high resolution: allowed".to_string()));
        assert!(lines.contains(&"modify anything: not allowed".to_string()));
        assert_eq!(lines.len(), 13);
        assert_eq!(
            pdfinfo_encryption(&rc4),
            "yes (print:yes copy:no change:no addNotes:yes algorithm:RC4)"
        );

        let aes = dictionary! {
            "V" => 4, "R" => 4, "P" => -2056,
            "StmF" => Object::Name(b"StdCF".to_vec()),
            "StrF" => Object::Name(b"StdCF".to_vec()),
            "CF" => dictionary! { "StdCF" => dictionary! { "CFM" => Object::Name(b"AESV2".to_vec()) } },
        };
        let lines = encryption_lines(&aes);
        assert!(lines.contains(&"print low resolution: not allowed".to_string()));
        assert_eq!(
            lines[13..],
            [
                "stream encryption method: AESv2",
                "string encryption method: AESv2",
                "file encryption method: AESv2"
            ]
        );
    }

    #[test]
    fn dates_and_sizes_read_like_pdfinfo() {
        assert_eq!(
            iso_date("D:20260120134746-05'00'").unwrap(),
            "2026-01-20T13:47:46-05"
        );
        assert_eq!(
            iso_date("D:20260120151603Z").unwrap(),
            "2026-01-20T15:16:03Z"
        );
        assert_eq!(
            iso_date("D:20260120151603+05'30'").unwrap(),
            "2026-01-20T15:16:03+05:30"
        );
        assert_eq!(page_size_label(612.0, 792.0), "612 x 792 pts (letter)");
        assert_eq!(page_size_label(595.276, 841.89), "595.28 x 841.89 pts (A4)");
        assert_eq!(page_size_label(500.0, 500.0), "500 x 500 pts");
    }
}

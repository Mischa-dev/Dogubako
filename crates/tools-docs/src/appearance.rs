//! Form appearances and annotation flattening on our own code, following
//! qpdf's `--generate-appearances` and `--flatten-annotations`.
//!
//! Text and choice fields get their value drawn into the widget's normal
//! appearance (inside its `/Tx BMC … EMC` section, keeping any border drawn
//! around it); check boxes and radio buttons get the appearance state that
//! matches their value. Flattening draws each annotation's appearance into
//! the page as a form XObject, mapped onto the annotation's rectangle the way
//! viewers place it, then removes the annotation.

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

/// Annotation flags (PDF 32000 12.5.3).
pub const AN_INVISIBLE: i64 = 1;
pub const AN_HIDDEN: i64 = 2;
pub const AN_PRINT: i64 = 4;
pub const AN_NO_ROTATE: i64 = 16;
pub const AN_NO_VIEW: i64 = 32;

fn resolve<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(id) => doc.objects.get(id).unwrap_or(o),
        _ => o,
    }
}

fn dict_of<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    match resolve(doc, o) {
        Object::Dictionary(d) => Some(d),
        Object::Stream(s) => Some(&s.dict),
        _ => None,
    }
}

fn acroform_id(doc: &Document) -> Option<ObjectId> {
    doc.catalog()
        .ok()?
        .get(b"AcroForm")
        .ok()?
        .as_reference()
        .ok()
}

fn acroform(doc: &Document) -> Option<&Dictionary> {
    dict_of(doc, doc.catalog().ok()?.get(b"AcroForm").ok()?)
}

fn acroform_mut(doc: &mut Document) -> Option<&mut Dictionary> {
    if let Some(id) = acroform_id(doc) {
        return doc.get_dictionary_mut(id).ok();
    }
    match doc.catalog_mut().ok()?.get_mut(b"AcroForm").ok()? {
        Object::Dictionary(d) => Some(d),
        _ => None,
    }
}

pub fn need_appearances(doc: &Document) -> bool {
    acroform(doc)
        .and_then(|f| f.get(b"NeedAppearances").ok())
        .and_then(|v| v.as_bool().ok())
        == Some(true)
}

/// Annotations of a page: (annotation id or None if direct, its dictionary).
fn page_annots(doc: &Document, page: ObjectId) -> Vec<Object> {
    doc.get_dictionary(page)
        .ok()
        .and_then(|p| p.get(b"Annots").ok())
        .map(|a| resolve(doc, a))
        .and_then(|a| a.as_array().ok())
        .cloned()
        .unwrap_or_default()
}

/// The field a widget belongs to: the widget itself when it carries a name
/// (or has no parent), else its parent.
fn field_of(doc: &Document, widget: ObjectId) -> ObjectId {
    let Ok(w) = doc.get_dictionary(widget) else {
        return widget;
    };
    if w.has(b"T") {
        return widget;
    }
    w.get(b"Parent")
        .and_then(Object::as_reference)
        .unwrap_or(widget)
}

/// A field attribute, inherited through /Parent.
fn inherited<'a>(doc: &'a Document, field: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut id = field;
    for _ in 0..64 {
        let d = doc.get_dictionary(id).ok()?;
        if let Ok(v) = d.get(key) {
            return Some(resolve(doc, v));
        }
        id = d.get(b"Parent").and_then(Object::as_reference).ok()?;
    }
    None
}

fn text_of(o: &Object) -> Option<String> {
    match o {
        Object::String(..) => lopdf::decode_text_string(o).ok(),
        Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
        _ => None,
    }
}

/// The selected normal appearance stream of an annotation.
fn appearance_stream(doc: &Document, annot: &Dictionary) -> Option<ObjectId> {
    let ap = dict_of(doc, annot.get(b"AP").ok()?)?;
    let n = ap.get(b"N").ok()?;
    if let Object::Reference(id) = n {
        if matches!(doc.objects.get(id), Some(Object::Stream(_))) {
            return Some(*id);
        }
    }
    let state = annot.get(b"AS").and_then(Object::as_name).ok()?;
    let states = dict_of(doc, n)?;
    match states.get(state).ok()? {
        Object::Reference(id) if matches!(doc.objects.get(id), Some(Object::Stream(_))) => {
            Some(*id)
        }
        _ => None,
    }
}

/// Generate appearances when the form asks viewers to (NeedAppearances),
/// then clear that flag. Returns warnings.
pub fn generate_appearances_if_needed(doc: &mut Document) -> Vec<String> {
    let mut warnings = vec![];
    if !need_appearances(doc) {
        return warnings;
    }
    let dr = acroform(doc)
        .and_then(|f| f.get(b"DR").ok())
        .and_then(|r| dict_of(doc, r))
        .cloned();
    let form_da = acroform(doc)
        .and_then(|f| f.get(b"DA").ok())
        .and_then(text_of);
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    for page in pages {
        for a in page_annots(doc, page) {
            let Object::Reference(wid) = a else { continue };
            let is_widget = doc
                .get_dictionary(wid)
                .ok()
                .and_then(|d| d.get(b"Subtype").and_then(Object::as_name).ok())
                == Some(b"Widget");
            if !is_widget {
                continue;
            }
            let field = field_of(doc, wid);
            let ft = inherited(doc, field, b"FT").and_then(|o| o.as_name().ok());
            match ft {
                Some(b"Btn") => sync_button_state(doc, field, wid),
                Some(b"Tx") | Some(b"Ch") => {
                    if let Err(w) =
                        text_appearance(doc, field, wid, dr.as_ref(), form_da.as_deref())
                    {
                        warnings.push(w);
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(f) = acroform_mut(doc) {
        f.remove(b"NeedAppearances");
    }
    warnings
}

/// Check boxes and radio buttons: show the state that matches the value.
fn sync_button_state(doc: &mut Document, field: ObjectId, widget: ObjectId) {
    let flags = inherited(doc, field, b"Ff")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0);
    if flags & (1 << 16) != 0 {
        return; // push button
    }
    let Some(value) = inherited(doc, field, b"V").and_then(|v| v.as_name().ok()) else {
        return;
    };
    let value = value.to_vec();
    let has_state = doc
        .get_dictionary(widget)
        .ok()
        .and_then(|w| w.get(b"AP").ok())
        .and_then(|ap| dict_of(doc, ap))
        .and_then(|ap| ap.get(b"N").ok())
        .and_then(|n| dict_of(doc, n))
        .map(|n| n.has(&value))
        .unwrap_or(false);
    let state = if has_state { value } else { b"Off".to_vec() };
    if let Ok(w) = doc.get_dictionary_mut(widget) {
        w.set("AS", Object::Name(state));
    }
}

fn text_appearance(
    doc: &mut Document,
    field: ObjectId,
    widget: ObjectId,
    dr: Option<&Dictionary>,
    form_da: Option<&str>,
) -> Result<(), String> {
    let wd = doc
        .get_dictionary(widget)
        .map_err(|e| e.to_string())?
        .clone();
    let as_id = match appearance_stream(doc, &wd) {
        Some(id) => id,
        None => {
            if wd
                .get(b"AP")
                .is_ok_and(|ap| dict_of(doc, ap).is_some_and(|d| d.has(b"N")))
            {
                return Err("unable to get normal appearance stream for update".into());
            }
            let rect = rect_of(wd.get(b"Rect").ok().map(|r| resolve(doc, r)))
                .ok_or("unable to get annotation rectangle")?;
            let mut d = Dictionary::new();
            d.set(
                "Resources",
                Object::Dictionary(Dictionary::from_iter(vec![(
                    "ProcSet",
                    Object::Array(vec![
                        Object::Name(b"PDF".to_vec()),
                        Object::Name(b"Text".to_vec()),
                    ]),
                )])),
            );
            d.set("Type", Object::Name(b"XObject".to_vec()));
            d.set("Subtype", Object::Name(b"Form".to_vec()));
            d.set(
                "BBox",
                Object::Array(
                    [0.0, 0.0, rect[2] - rect[0], rect[3] - rect[1]]
                        .iter()
                        .map(|v| Object::Real(*v as f32))
                        .collect(),
                ),
            );
            let id = doc.add_object(Stream::new(d, b"/Tx BMC\nEMC\n".to_vec()));
            let w = doc.get_dictionary_mut(widget).map_err(|e| e.to_string())?;
            match w.get_mut(b"AP") {
                Ok(Object::Dictionary(ap)) => ap.set("N", Object::Reference(id)),
                _ => {
                    let mut ap = Dictionary::new();
                    ap.set("N", Object::Reference(id));
                    w.set("AP", Object::Dictionary(ap));
                }
            }
            id
        }
    };
    let (bbox, content, as_res) = match doc.objects.get(&as_id) {
        Some(Object::Stream(s)) => (
            rect_of(s.dict.get(b"BBox").ok().map(|b| resolve(doc, b)))
                .ok_or("unable to get appearance stream bounding box")?,
            s.decompressed_content()
                .unwrap_or_else(|_| s.content.clone()),
            s.dict.get(b"Resources").ok().cloned(),
        ),
        _ => return Err("unable to get normal appearance stream for update".into()),
    };
    let da = inherited(doc, field, b"DA")
        .and_then(text_of)
        .or_else(|| form_da.map(str::to_string))
        .unwrap_or_default();
    let value = inherited(doc, field, b"V")
        .and_then(text_of)
        .unwrap_or_default();
    let flags = inherited(doc, field, b"Ff")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0);
    let is_choice = inherited(doc, field, b"FT").and_then(|o| o.as_name().ok()) == Some(b"Ch");
    let mut opt: Vec<String> = vec![];
    if is_choice && flags & (1 << 17) == 0 {
        if let Some(Object::Array(items)) = inherited(doc, field, b"Opt") {
            for item in items {
                match resolve(doc, item) {
                    s @ Object::String(..) => opt.extend(text_of(s)),
                    Object::Array(pair) if pair.len() == 2 => {
                        opt.extend(text_of(resolve(doc, &pair[1])));
                    }
                    _ => {}
                }
            }
        }
    }
    // No font in the default appearance: draw with Helvetica rather than
    // leave text without a font (qpdf would), which viewers skip.
    let da = if TfFinder::run(&da).font_name.is_none() {
        ensure_helvetica(doc, as_id);
        format!(
            "/Helv 11 Tf {}",
            if da.trim().is_empty() {
                "0 g"
            } else {
                da.trim()
            }
        )
    } else {
        da
    };
    let as_res = match doc.objects.get(&as_id) {
        Some(Object::Stream(s)) => s.dict.get(b"Resources").ok().cloned(),
        _ => as_res,
    };
    let tf_found = TfFinder::run(&da);
    let tf = tf_found.tf;
    let da = tf_found.da();

    // The font: from the appearance's own resources, else the form's /DR
    // (copied into the appearance's resources).
    let mut encoder: fn(&str) -> Vec<u8> = to_ascii;
    if let Some(font_name) = tf_found.font_name.as_deref() {
        let font_in = |res: Option<&Dictionary>| -> Option<Object> {
            let fonts = dict_of(doc, res?.get(b"Font").ok()?)?;
            fonts.get(font_name.as_bytes()).ok().cloned()
        };
        let as_res_dict = as_res.as_ref().and_then(|r| dict_of(doc, r)).cloned();
        let mut font = font_in(as_res_dict.as_ref());
        let mut from_dr = false;
        if font.is_none() {
            font = font_in(dr);
            from_dr = font.as_ref().is_some_and(|f| dict_of(doc, f).is_some());
        }
        if let (true, Some(mut res), Some(f)) = (from_dr, as_res_dict, font.clone()) {
            let mut fonts = res
                .get(b"Font")
                .ok()
                .and_then(|f| dict_of(doc, f))
                .cloned()
                .unwrap_or_default();
            fonts.set(font_name.as_bytes().to_vec(), f);
            res.set("Font", Object::Dictionary(fonts));
            if let Some(Object::Stream(s)) = doc.objects.get_mut(&as_id) {
                s.dict.set("Resources", Object::Dictionary(res));
            }
        }
        let encoding = font
            .as_ref()
            .and_then(|f| dict_of(doc, f))
            .and_then(|f| f.get(b"Encoding").ok())
            .and_then(|e| e.as_name().ok());
        encoder = match encoding {
            Some(b"WinAnsiEncoding") => to_win_ansi,
            Some(b"MacRomanEncoding") => to_mac_roman,
            _ => to_ascii,
        };
    }
    let v = encoder(&value);
    let opt: Vec<Vec<u8>> = opt.iter().map(|o| encoder(o)).collect();
    let new_content = set_value(&content, &da, &v, &opt, tf, bbox);
    if let Some(Object::Stream(s)) = doc.objects.get_mut(&as_id) {
        s.dict.remove(b"Filter");
        s.dict.remove(b"DecodeParms");
        s.set_plain_content(new_content);
    }
    Ok(())
}

/// Give an appearance stream a Helvetica font named /Helv.
fn ensure_helvetica(doc: &mut Document, as_id: ObjectId) {
    let res = match doc.objects.get(&as_id) {
        Some(Object::Stream(s)) => s.dict.get(b"Resources").ok().cloned(),
        _ => return,
    };
    let mut res = res
        .as_ref()
        .and_then(|r| dict_of(doc, r))
        .cloned()
        .unwrap_or_default();
    let mut fonts = res
        .get(b"Font")
        .ok()
        .and_then(|f| dict_of(doc, f))
        .cloned()
        .unwrap_or_default();
    if !fonts.has(b"Helv") {
        let mut f = Dictionary::new();
        f.set("Type", Object::Name(b"Font".to_vec()));
        f.set("Subtype", Object::Name(b"Type1".to_vec()));
        f.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        f.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
        let id = doc.add_object(f);
        fonts.set("Helv", Object::Reference(id));
    }
    res.set("Font", Object::Dictionary(fonts));
    if let Some(Object::Stream(s)) = doc.objects.get_mut(&as_id) {
        s.dict.set("Resources", Object::Dictionary(res));
    }
}

fn rect_of(o: Option<&Object>) -> Option<[f64; 4]> {
    let a = o?.as_array().ok()?;
    if a.len() != 4 {
        return None;
    }
    let mut r = [0.0; 4];
    for (i, v) in a.iter().enumerate() {
        r[i] = num(v)?;
    }
    // Normalize like qpdf's Rectangle accessors expect.
    Some([
        r[0].min(r[2]),
        r[1].min(r[3]),
        r[0].max(r[2]),
        r[1].max(r[3]),
    ])
}

fn num(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        // lopdf keeps reals as f32: recover the decimal written in the file
        // (10.999, not 10.998962) before doing arithmetic in f64.
        Object::Real(r) => format!("{r}").parse().ok(),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Content tokens

#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum Tok {
    Space,
    Comment,
    Number,
    Name,
    Word,
    Other,
}

/// Split content into raw tokens, keeping every byte.
pub(crate) fn tokenize(data: &[u8]) -> Vec<(Tok, &[u8])> {
    let mut out = vec![];
    let mut i = 0;
    let is_ws = |c: u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\0');
    let is_delim = |c: u8| b"()<>[]{}/%".contains(&c);
    while i < data.len() {
        let start = i;
        let c = data[i];
        let kind = if is_ws(c) {
            while i < data.len() && is_ws(data[i]) {
                i += 1;
            }
            Tok::Space
        } else if c == b'%' {
            while i < data.len() && !matches!(data[i], b'\r' | b'\n') {
                i += 1;
            }
            Tok::Comment
        } else if c == b'(' {
            let mut depth = 0;
            while i < data.len() {
                match data[i] {
                    b'\\' => i += 1,
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            Tok::Other
        } else if c == b'<' && data.get(i + 1) == Some(&b'<')
            || c == b'>' && data.get(i + 1) == Some(&b'>')
        {
            i += 2;
            Tok::Other
        } else if c == b'<' {
            while i < data.len() && data[i] != b'>' {
                i += 1;
            }
            i += 1;
            Tok::Other
        } else if c == b'/' {
            i += 1;
            while i < data.len() && !is_ws(data[i]) && !is_delim(data[i]) {
                i += 1;
            }
            Tok::Name
        } else if is_delim(c) {
            i += 1;
            Tok::Other
        } else {
            while i < data.len() && !is_ws(data[i]) && !is_delim(data[i]) {
                i += 1;
            }
            let w = &data[start..i];
            if w.iter().all(|b| b.is_ascii_digit() || b"+-.".contains(b))
                && w.iter().any(u8::is_ascii_digit)
            {
                Tok::Number
            } else {
                if w == b"ID" {
                    // Inline image data: everything up to "EI" after whitespace.
                    let mut j = i + 1;
                    while j + 2 < data.len() && !(is_ws(data[j]) && &data[j + 1..j + 3] == b"EI") {
                        j += 1;
                    }
                    out.push((Tok::Word, w));
                    out.push((Tok::Other, &data[i..j.min(data.len())]));
                    i = j.min(data.len());
                    continue;
                }
                Tok::Word
            }
        };
        let end = i.min(data.len()).max(start + 1);
        out.push((kind, &data[start..end]));
        i = end;
    }
    out
}

/// The font size and name set by a default appearance string (qpdf's
/// TfFinder): sizes outside 1..1000 (such as 0, "auto") become 11.
struct TfFinder {
    tf: f64,
    tf_idx: Option<usize>,
    font_name: Option<String>,
    tokens: Vec<Vec<u8>>,
}

impl TfFinder {
    fn run(da: &str) -> TfFinder {
        let mut f = TfFinder {
            tf: 11.0,
            tf_idx: None,
            font_name: None,
            tokens: vec![],
        };
        let (mut last_num, mut last_num_idx, mut last_name) = (0.0, None, None);
        for (kind, raw) in tokenize(da.as_bytes()) {
            f.tokens.push(raw.to_vec());
            let text = String::from_utf8_lossy(raw);
            match kind {
                Tok::Number => {
                    last_num = text.parse().unwrap_or(0.0);
                    last_num_idx = Some(f.tokens.len() - 1);
                }
                Tok::Name => last_name = Some(text[1..].to_string()),
                Tok::Word if raw == b"Tf" => {
                    if last_num > 1.0 && last_num < 1000.0 {
                        f.tf = last_num;
                    }
                    f.tf_idx = last_num_idx;
                    f.font_name = last_name.clone();
                }
                _ => {}
            }
        }
        f
    }

    /// The default appearance with an unusable size replaced.
    fn da(&self) -> Vec<u8> {
        let mut out = vec![];
        for (i, t) in self.tokens.iter().enumerate() {
            if Some(i) == self.tf_idx {
                let v: f64 = String::from_utf8_lossy(t).parse().unwrap_or(0.0);
                if (v - self.tf).abs() > 0.001 {
                    out.extend_from_slice(fmt_num(self.tf).as_bytes());
                    continue;
                }
            }
            out.extend_from_slice(t);
        }
        out
    }
}

/// Replace the marked text section of an appearance stream with the value
/// (qpdf's ValueSetter).
fn set_value(
    content: &[u8],
    da: &[u8],
    v: &[u8],
    opt: &[Vec<u8>],
    tf: f64,
    bbox: [f64; 4],
) -> Vec<u8> {
    let mut out = vec![];
    #[derive(PartialEq)]
    enum St {
        Top,
        Bmc,
        Emc,
        End,
    }
    let mut st = St::Top;
    let mut replaced = false;
    for (kind, raw) in tokenize(content) {
        let mut do_replace = false;
        match st {
            St::Top => {
                out.extend_from_slice(raw);
                if kind == Tok::Word && raw == b"BMC" {
                    st = St::Bmc;
                }
            }
            St::Bmc | St::Emc => {
                if st == St::Bmc && matches!(kind, Tok::Space | Tok::Comment) {
                    out.extend_from_slice(raw);
                } else {
                    st = St::Emc;
                    if kind == Tok::Word && raw == b"EMC" {
                        do_replace = true;
                        st = St::End;
                    }
                }
            }
            St::End => out.extend_from_slice(raw),
        }
        if do_replace {
            write_appearance(&mut out, da, v, opt, tf, bbox);
            replaced = true;
        }
    }
    if !replaced {
        out.extend_from_slice(b"/Tx BMC\n");
        write_appearance(&mut out, da, v, opt, tf, bbox);
    }
    out
}

fn write_appearance(
    out: &mut Vec<u8>,
    da: &[u8],
    v: &[u8],
    opt: &[Vec<u8>],
    tf: f64,
    bbox: [f64; 4],
) {
    let [llx, lly, urx, ury] = bbox;
    let tfh = 1.2 * tf;
    let dx = 1.0;
    let max_rows = ((ury - lly) / tfh).max(0.0) as usize;
    let mut highlight = None;
    let mut lines: Vec<&[u8]> = vec![];
    if opt.is_empty() || max_rows < 2 {
        lines.push(v);
    } else if let Some(found) = opt.iter().position(|o| o == v) {
        // Show the chosen item second, adjusting at either end.
        let n = opt.len() as i64;
        let mut first = found as i64 - 1;
        let mut last = found as i64 + max_rows as i64 - 2;
        if first < 0 {
            last -= first;
            first = 0;
        }
        if last >= n {
            let diff = last - n + 1;
            first = (first - diff).max(0);
            last -= diff;
        }
        highlight = Some((found as i64 - first) as usize);
        for o in &opt[first as usize..=(last as usize).min(opt.len() - 1)] {
            lines.push(o);
        }
    } else {
        highlight = Some(0);
        lines.push(v);
        for o in opt.iter().take(max_rows - 1) {
            lines.push(o);
        }
    }
    let nlines = lines.len() as f64;
    let mut dy = ury - ((ury - lly - nlines * tfh) / 2.0);
    let w = |out: &mut Vec<u8>, s: &str| out.extend_from_slice(s.as_bytes());
    if let Some(h) = highlight {
        w(
            out,
            &format!(
                "q\n0.85 0.85 0.85 rg\n{} {} {} {} re f\nQ\n",
                fmt_num(llx),
                fmt_num(lly + dy - tfh * (h as f64 + 1.0)),
                fmt_num(urx - llx),
                fmt_num(tfh)
            ),
        );
    }
    dy -= tf;
    w(out, "q\nBT\n");
    out.extend_from_slice(da);
    w(out, "\n");
    for (i, line) in lines.iter().enumerate() {
        if i == 0 {
            w(
                out,
                &format!("{} {} Td\n", fmt_num(llx + dx), fmt_num(lly + dy)),
            );
        } else {
            w(out, &format!("0 {} Td\n", fmt_num(-tfh)));
        }
        write_string(out, line);
        w(out, " Tj\n");
    }
    w(out, "ET\nQ\nEMC");
}

fn write_string(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'(');
    for &b in s {
        match b {
            b'(' | b')' | b'\\' => {
                out.push(b'\\');
                out.push(b);
            }
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0..=31 => out.extend_from_slice(format!("\\{b:03o}").as_bytes()),
            _ => out.push(b),
        }
    }
    out.push(b')');
}

/// A number with at most six decimals and no trailing zeros.
fn fmt_num(v: f64) -> String {
    fmt_places(v, 6)
}

fn fmt_places(v: f64, places: usize) -> String {
    let v = if v.abs() < 0.5 * 10f64.powi(-(places as i32)) {
        0.0
    } else {
        v
    };
    let s = format!("{v:.places$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    };
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

fn to_ascii(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| if (c as u32) < 128 { c as u8 } else { b'?' })
        .collect()
}

const WIN_ANSI_80: [u16; 32] = [
    0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC,
    0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
];

fn to_win_ansi(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if u < 128 || (0xA0..=0xFF).contains(&u) {
                u as u8
            } else {
                WIN_ANSI_80
                    .iter()
                    .position(|x| *x as u32 == u && u != 0)
                    .map(|i| 0x80 + i as u8)
                    .unwrap_or(b'?')
            }
        })
        .collect()
}

const MAC_ROMAN_80: [u16; 128] = [
    0x00C4, 0x00C5, 0x00C7, 0x00C9, 0x00D1, 0x00D6, 0x00DC, 0x00E1, 0x00E0, 0x00E2, 0x00E4, 0x00E3,
    0x00E5, 0x00E7, 0x00E9, 0x00E8, 0x00EA, 0x00EB, 0x00ED, 0x00EC, 0x00EE, 0x00EF, 0x00F1, 0x00F3,
    0x00F2, 0x00F4, 0x00F6, 0x00F5, 0x00FA, 0x00F9, 0x00FB, 0x00FC, 0x2020, 0x00B0, 0x00A2, 0x00A3,
    0x00A7, 0x2022, 0x00B6, 0x00DF, 0x00AE, 0x00A9, 0x2122, 0x00B4, 0x00A8, 0x2260, 0x00C6, 0x00D8,
    0x221E, 0x00B1, 0x2264, 0x2265, 0x00A5, 0x00B5, 0x2202, 0x2211, 0x220F, 0x03C0, 0x222B, 0x00AA,
    0x00BA, 0x03A9, 0x00E6, 0x00F8, 0x00BF, 0x00A1, 0x00AC, 0x221A, 0x0192, 0x2248, 0x2206, 0x00AB,
    0x00BB, 0x2026, 0x00A0, 0x00C0, 0x00C3, 0x00D5, 0x0152, 0x0153, 0x2013, 0x2014, 0x201C, 0x201D,
    0x2018, 0x2019, 0x00F7, 0x25CA, 0x00FF, 0x0178, 0x2044, 0x20AC, 0x2039, 0x203A, 0xFB01, 0xFB02,
    0x2021, 0x00B7, 0x201A, 0x201E, 0x2030, 0x00C2, 0x00CA, 0x00C1, 0x00CB, 0x00C8, 0x00CD, 0x00CE,
    0x00CF, 0x00CC, 0x00D3, 0x00D4, 0xF8FF, 0x00D2, 0x00DA, 0x00DB, 0x00D9, 0x0131, 0x02C6, 0x02DC,
    0x00AF, 0x02D8, 0x02D9, 0x02DA, 0x00B8, 0x02DD, 0x02DB, 0x02C7,
];

fn to_mac_roman(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if u < 128 {
                u as u8
            } else {
                MAC_ROMAN_80
                    .iter()
                    .position(|x| *x as u32 == u)
                    .map(|i| 0x80 + i as u8)
                    .unwrap_or(b'?')
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Flattening

/// A PDF transformation matrix [a b c d e f], composed like qpdf's
/// QPDFMatrix: `concat(m)` applies `m` first.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Matrix([f64; 6]);

impl Matrix {
    const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    fn concat(&mut self, o: Matrix) {
        let [a, b, c, d, e, f] = self.0;
        let [oa, ob, oc, od, oe, of] = o.0;
        self.0 = [
            a * oa + c * ob,
            b * oa + d * ob,
            a * oc + c * od,
            b * oc + d * od,
            a * oe + c * of + e,
            b * oe + d * of + f,
        ];
    }
    fn translate(&mut self, x: f64, y: f64) {
        self.concat(Matrix([1.0, 0.0, 0.0, 1.0, x, y]));
    }
    fn scale(&mut self, x: f64, y: f64) {
        self.concat(Matrix([x, 0.0, 0.0, y, 0.0, 0.0]));
    }
    fn rotate_x90(&mut self, angle: i64) {
        match angle {
            90 => self.concat(Matrix([0.0, 1.0, -1.0, 0.0, 0.0, 0.0])),
            180 => self.concat(Matrix([-1.0, 0.0, 0.0, -1.0, 0.0, 0.0])),
            270 => self.concat(Matrix([0.0, -1.0, 1.0, 0.0, 0.0, 0.0])),
            _ => {}
        }
    }
    fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }
    fn transform_rect(&self, r: [f64; 4]) -> [f64; 4] {
        let pts = [
            self.apply(r[0], r[1]),
            self.apply(r[0], r[3]),
            self.apply(r[2], r[1]),
            self.apply(r[2], r[3]),
        ];
        let xs = pts.iter().map(|p| p.0);
        let ys = pts.iter().map(|p| p.1);
        [
            xs.clone().fold(f64::INFINITY, f64::min),
            ys.clone().fold(f64::INFINITY, f64::min),
            xs.fold(f64::NEG_INFINITY, f64::max),
            ys.fold(f64::NEG_INFINITY, f64::max),
        ]
    }
    fn unparse(&self) -> String {
        self.0
            .iter()
            .map(|v| fmt_places(*v, 5))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The page content that draws an annotation's appearance `name` in place
/// (qpdf's getPageContentForAppearance), or None when it is not drawn.
fn content_for_appearance(
    annot: &Dictionary,
    ap: &Dictionary,
    name: &str,
    rotate: i64,
    required: i64,
    forbidden: i64,
    doc: &Document,
) -> Option<String> {
    let flags = annot.get(b"F").and_then(Object::as_i64).unwrap_or(0);
    if flags & forbidden != 0 || flags & required != required {
        return None;
    }
    let mut rect = rect_of(annot.get(b"Rect").ok().map(|r| resolve(doc, r)))?;
    let bbox = rect_of(ap.get(b"BBox").ok().map(|r| resolve(doc, r)))?;
    let mut matrix = match ap.get(b"Matrix").ok().map(|m| resolve(doc, m)) {
        Some(Object::Array(m)) if m.len() == 6 => {
            let mut v = [0.0; 6];
            for (i, x) in m.iter().enumerate() {
                v[i] = num(x)?;
            }
            Matrix(v)
        }
        _ => Matrix::IDENTITY,
    };
    let do_rotate = rotate != 0 && flags & AN_NO_ROTATE != 0;
    if do_rotate {
        let mut mr = Matrix::IDENTITY;
        mr.rotate_x90(rotate);
        mr.concat(matrix);
        matrix = mr;
        let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
        rect = match rotate {
            90 => [rect[0], rect[3], rect[0] + h, rect[3] + w],
            180 => [rect[0] - w, rect[3], rect[0], rect[3] + h],
            270 => [rect[0] - h, rect[3] - w, rect[0], rect[3]],
            _ => rect,
        };
    }
    let t = matrix.transform_rect(bbox);
    if t[2] == t[0] || t[3] == t[1] {
        return None;
    }
    let mut aa = Matrix::IDENTITY;
    aa.translate(rect[0], rect[1]);
    aa.scale(
        (rect[2] - rect[0]) / (t[2] - t[0]),
        (rect[3] - rect[1]) / (t[3] - t[1]),
    );
    aa.translate(-t[0], -t[1]);
    if do_rotate {
        aa.rotate_x90(rotate);
    }
    Some(format!("q\n{} cm\n/{name} Do\nQ\n", aa.unparse()))
}

/// Merge resource dictionaries: keep what `into` has, add the rest.
fn merge_resources(doc: &Document, into: &mut Dictionary, from: &Dictionary) {
    for (cat, v) in from.iter() {
        let Some(src) = dict_of(doc, v) else {
            if !into.has(cat) {
                into.set(cat.clone(), v.clone());
            }
            continue;
        };
        let mut dst = into
            .get(cat)
            .ok()
            .and_then(|d| dict_of(doc, d))
            .cloned()
            .unwrap_or_default();
        for (k, x) in src.iter() {
            if !dst.has(k) {
                dst.set(k.clone(), x.clone());
            }
        }
        into.set(cat.clone(), Object::Dictionary(dst));
    }
}

/// Draw annotation appearances into the pages and drop those annotations.
/// `required`/`forbidden` filter by annotation flags. Without pending
/// appearances the form itself goes too.
pub fn flatten_annotations(doc: &mut Document, required: i64, forbidden: i64) -> Vec<String> {
    let mut warnings = vec![];
    let need = need_appearances(doc);
    if need {
        warnings.push(
            "document does not have updated appearance streams, so form fields will not be flattened"
                .to_string(),
        );
    }
    let dr = acroform(doc)
        .and_then(|f| f.get(b"DR").ok())
        .and_then(|r| dict_of(doc, r))
        .cloned();
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    for page in pages {
        flatten_page(doc, page, need, dr.as_ref(), required, forbidden);
    }
    if !need {
        if let Ok(cat) = doc.catalog_mut() {
            cat.remove(b"AcroForm");
        }
    }
    warnings
}

fn inherited_page_attr(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut id = page;
    for _ in 0..64 {
        let d = doc.get_dictionary(id).ok()?;
        if let Ok(v) = d.get(key) {
            return Some(v.clone());
        }
        id = d.get(b"Parent").and_then(Object::as_reference).ok()?;
    }
    None
}

fn flatten_page(
    doc: &mut Document,
    page: ObjectId,
    need: bool,
    dr: Option<&Dictionary>,
    required: i64,
    forbidden: i64,
) {
    let annots = page_annots(doc, page);
    if annots.is_empty() {
        return;
    }
    let rotate = inherited_page_attr(doc, page, b"Rotate")
        .and_then(|r| r.as_i64().ok())
        .map(|r| r.rem_euclid(360))
        .unwrap_or(0);
    let mut resources = inherited_page_attr(doc, page, b"Resources")
        .and_then(|r| dict_of(doc, &r).cloned())
        .unwrap_or_default();
    let mut used: std::collections::HashSet<Vec<u8>> = resources
        .iter()
        .filter_map(|(_, v)| dict_of(doc, v))
        .flat_map(|d| d.iter().map(|(k, _)| k.clone()))
        .collect();
    let mut xobjects = resources
        .get(b"XObject")
        .ok()
        .and_then(|x| dict_of(doc, x))
        .cloned()
        .unwrap_or_default();
    let mut next_fx = 1;
    let mut new_annots = vec![];
    let mut new_content = String::new();
    let mut changed = false;
    for a in &annots {
        let Some(ad) = dict_of(doc, a).cloned() else {
            new_annots.push(a.clone());
            continue;
        };
        let is_widget = ad.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget");
        let process = !(need && is_widget);
        let as_id = appearance_stream(doc, &ad);
        if let (true, Some(as_id)) = (process, as_id) {
            if is_widget {
                if let Some(dr) = dr {
                    let res = match doc.objects.get(&as_id) {
                        Some(Object::Stream(s)) => s.dict.get(b"Resources").ok().cloned(),
                        _ => None,
                    };
                    if let Some(mut res) = res.as_ref().and_then(|r| dict_of(doc, r)).cloned() {
                        merge_resources(doc, &mut res, dr);
                        if let Some(Object::Stream(s)) = doc.objects.get_mut(&as_id) {
                            s.dict.set("Resources", Object::Dictionary(res));
                        }
                    }
                }
            }
            let name = loop {
                let n = format!("Fxo{next_fx}");
                if !used.contains(n.as_bytes()) {
                    break n;
                }
                next_fx += 1;
            };
            let content = match doc.objects.get(&as_id) {
                Some(Object::Stream(s)) => {
                    content_for_appearance(&ad, &s.dict, &name, rotate, required, forbidden, doc)
                }
                _ => None,
            };
            if let Some(c) = content {
                xobjects.set(name.as_bytes().to_vec(), Object::Reference(as_id));
                used.insert(name.into_bytes());
                next_fx += 1;
                if let Some(Object::Stream(s)) = doc.objects.get_mut(&as_id) {
                    s.dict.set("Subtype", Object::Name(b"Form".to_vec()));
                }
                new_content.push_str(&c);
            }
            changed = true;
        } else if process && ad.has(b"AP") {
            // Selected appearance missing (unchecked boxes, hidden popups): drop it.
            changed = true;
        } else {
            new_annots.push(a.clone());
        }
    }
    if !changed {
        return;
    }
    if !xobjects.is_empty() {
        resources.set("XObject", Object::Dictionary(xobjects));
    }
    let contents = doc
        .get_dictionary(page)
        .ok()
        .and_then(|p| p.get(b"Contents").ok())
        .cloned();
    let mut parts = vec![Object::Reference(
        doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec())),
    )];
    match contents.as_ref().map(|c| (c, resolve(doc, c))) {
        Some((_, Object::Array(items))) => parts.extend(items.iter().cloned()),
        Some((c @ Object::Reference(_), Object::Stream(_))) => parts.push(c.clone()),
        _ => {}
    }
    parts.push(Object::Reference(doc.add_object(Stream::new(
        Dictionary::new(),
        format!("\nQ\n{new_content}").into_bytes(),
    ))));
    let annots_ref = doc
        .get_dictionary(page)
        .ok()
        .and_then(|p| p.get(b"Annots").ok())
        .and_then(|a| a.as_reference().ok());
    if let (Some(id), false) = (annots_ref, new_annots.is_empty()) {
        doc.objects.insert(id, Object::Array(new_annots.clone()));
    }
    if let Ok(p) = doc.get_dictionary_mut(page) {
        if new_annots.is_empty() {
            p.remove(b"Annots");
        } else if annots_ref.is_none() {
            p.set("Annots", Object::Array(new_annots));
        }
        p.set("Contents", Object::Array(parts));
        p.set("Resources", Object::Dictionary(resources));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_appearance_sizes() {
        let f = TfFinder::run("/Helv 0 Tf 0 g");
        assert_eq!(f.tf, 11.0);
        assert_eq!(f.font_name.as_deref(), Some("Helv"));
        assert_eq!(f.da(), b"/Helv 11 Tf 0 g");
        let f = TfFinder::run("0 0 1 rg /TiRo 9.5 Tf");
        assert_eq!(f.tf, 9.5);
        assert_eq!(f.da(), b"0 0 1 rg /TiRo 9.5 Tf");
    }

    #[test]
    fn value_replaces_marked_section_and_keeps_border() {
        let out = set_value(
            b"0 0 1 RG 0 0 100 20 re S /Tx BMC BT (old) Tj ET EMC",
            b"/Helv 10 Tf 0 g",
            b"Ada (x)",
            &[],
            10.0,
            [0.0, 0.0, 100.0, 20.0],
        );
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("0 0 1 RG 0 0 100 20 re S /Tx BMC "), "{s}");
        assert!(s.contains("(Ada \\(x\\)) Tj"), "{s}");
        assert!(!s.contains("old"), "{s}");
        assert!(s.ends_with("ET\nQ\nEMC"), "{s}");
        let fresh = String::from_utf8(set_value(
            b"",
            b"/Helv 10 Tf",
            b"x",
            &[],
            10.0,
            [0.0, 0.0, 50.0, 12.0],
        ))
        .unwrap();
        assert!(
            fresh.starts_with("/Tx BMC\nq\nBT\n/Helv 10 Tf\n1 "),
            "{fresh}"
        );
    }

    #[test]
    fn appearance_matrix_maps_bbox_onto_rect() {
        let annot = Dictionary::from_iter(vec![(
            "Rect",
            Object::Array(vec![100.into(), 200.into(), 300.into(), 240.into()]),
        )]);
        let ap = Dictionary::from_iter(vec![(
            "BBox",
            Object::Array(vec![0.into(), 0.into(), 100.into(), 20.into()]),
        )]);
        let doc = Document::with_version("1.7");
        let c = content_for_appearance(&annot, &ap, "Fxo1", 0, 0, AN_HIDDEN, &doc).unwrap();
        assert_eq!(c, "q\n2 0 0 2 100 200 cm\n/Fxo1 Do\nQ\n");
    }

    #[test]
    fn encoders() {
        assert_eq!(to_ascii("Zoë"), b"Zo?");
        assert_eq!(to_win_ansi("Zoë €"), vec![b'Z', b'o', 0xEB, b' ', 0x80]);
        assert_eq!(to_mac_roman("é"), vec![0x8E]);
        assert_eq!(fmt_num(1.5), "1.5");
        assert_eq!(fmt_num(2.0), "2");
        assert_eq!(fmt_places(-0.000001, 5), "0");
    }
}

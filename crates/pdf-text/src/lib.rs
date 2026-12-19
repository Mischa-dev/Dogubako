//! Text extraction from PDF pages, on the hayro interpreter.
//!
//! Every glyph a page draws (visible or not, so OCR text layers count) is
//! collected with its Unicode text, position, size and direction. Glyphs are
//! joined into lines, lines into blocks, and blocks are put in reading order
//! with Breuel's precedence rules (columns, headers and figure captions come
//! out in the order a person reads them). The layout mode instead places the
//! text on a character grid, keeping the page's columns and indentation.

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_syntax::Pdf;
use hayro::hayro_interpret::kurbo::{Affine, BezPath, Point, Rect};
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
};

/// How the text of a page is arranged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Blocks in reading order, one line of the page per line of text,
    /// a blank line between blocks.
    Reading,
    /// The page's physical layout on a grid of characters.
    Layout,
}

/// Why a document could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    /// It needs a password to open.
    Password,
    /// It is not a readable PDF.
    Invalid,
}

/// The text of every page of a PDF file's bytes.
pub fn extract_all(data: Vec<u8>, mode: Mode) -> Result<String, OpenError> {
    use hayro::hayro_interpret::hayro_syntax::LoadPdfError;
    let pdf = Pdf::new(std::sync::Arc::new(data)).map_err(|e| match e {
        LoadPdfError::Decryption(_) => OpenError::Password,
        LoadPdfError::Invalid => OpenError::Invalid,
    })?;
    Ok(extract(&pdf, 1, u32::MAX, mode, |_, _| true))
}

/// The text of pages `first..=last` (1-based), each followed by a form feed
/// like `pdftotext` writes. `each` is called after every page; returning
/// `false` stops early.
pub fn extract(
    pdf: &Pdf,
    first: u32,
    last: u32,
    mode: Mode,
    mut each: impl FnMut(u32, &str) -> bool,
) -> String {
    let cache = InterpreterCache::new();
    let mut out = String::new();
    for (i, page) in pdf.pages().iter().enumerate() {
        let n = i as u32 + 1;
        if n < first || n > last {
            continue;
        }
        let (w, h) = page.render_dimensions();
        let mut device = Collector::new(Rect::new(0.0, 0.0, w as f64, h as f64));
        let mut ctx = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, w as f64, h as f64),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        interpret_page(page, &mut ctx, &mut device);
        let text = layout_page(device.chars, &device.rules, mode);
        out.push_str(&text);
        out.push('\u{c}');
        if !each(n, &text) {
            break;
        }
    }
    out
}

/// One glyph, in the coordinates of its own text direction: `x` grows
/// along the text, `y` (the baseline) grows down the page.
#[derive(Clone, Debug)]
struct Char {
    text: String,
    x0: f64,
    x1: f64,
    y: f64,
    size: f64,
    rot: u8,
}

impl Char {
    fn top(&self) -> f64 {
        self.y - 0.8 * self.size
    }
    fn bottom(&self) -> f64 {
        self.y + 0.25 * self.size
    }
    fn is_space(&self) -> bool {
        self.text.chars().all(char::is_whitespace)
    }
}

struct Collector {
    chars: Vec<Char>,
    /// Long horizontal rules (in device space): section separators.
    rules: Vec<Rect>,
    width: f64,
    /// Bounding boxes of the clip paths in force, innermost last (the page
    /// itself first). Text clipped away entirely is not on the page.
    clips: Vec<Rect>,
}

impl Collector {
    fn new(page: Rect) -> Collector {
        Collector {
            chars: vec![],
            rules: vec![],
            width: page.width(),
            clips: vec![page],
        }
    }
}

/// Rotate device coordinates into the frame of text direction `rot`
/// (quarter turns clockwise from left-to-right).
fn frame(p: Point, rot: u8) -> (f64, f64) {
    match rot {
        0 => (p.x, p.y),
        1 => (p.y, -p.x),
        2 => (-p.x, -p.y),
        _ => (-p.y, p.x),
    }
}

/// Unicode for a glyph, with ligatures spelled out.
fn glyph_text(glyph: &Glyph<'_>) -> Option<String> {
    use hayro::hayro_interpret::hayro_cmap::BfString;
    let s = match glyph.as_unicode() {
        Some(BfString::Char(c)) => c.to_string(),
        Some(BfString::String(s)) => s,
        // No ToUnicode and no known glyph name: like pdftotext, read
        // printable ASCII codes as themselves.
        None => match glyph.char_code() {
            c @ 0x20..=0x7E => char::from(c as u8).to_string(),
            _ => return None,
        },
    };
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            '\u{A0}' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    (!out.is_empty()).then_some(out)
}

impl Collector {
    fn add(&mut self, transform: Affine, glyph: &Glyph<'_>) {
        let Some(text) = glyph_text(glyph) else {
            return;
        };
        let advance = match glyph {
            Glyph::Outline(g) => g.advance_width(),
            Glyph::Type3(g) => g.advance_width(),
        }
        .filter(|a| a.is_finite() && *a > 0.0)
        .unwrap_or(500.0) as f64;
        let origin = transform * Point::ZERO;
        let along = transform * Point::new(1000.0, 0.0) - origin;
        let up = transform * Point::new(0.0, 1000.0) - origin;
        let size = up.hypot();
        if !(size.is_finite() && size > 0.01) || !along.hypot().is_finite() {
            return;
        }
        let angle = along.y.atan2(along.x);
        let rot = ((angle / std::f64::consts::FRAC_PI_2).round() as i64).rem_euclid(4) as u8;
        let end = transform * Point::new(advance, 0.0);
        let middle = transform * Point::new(advance / 2.0, 300.0);
        let clip = self
            .clips
            .last()
            .copied()
            .unwrap_or(Rect::ZERO)
            .inflate(1.0, 1.0);
        if !clip.contains(middle) {
            return;
        }
        let (ox, oy) = frame(origin, rot);
        let (ex, _) = frame(end, rot);
        self.chars.push(Char {
            text,
            x0: ox.min(ex),
            x1: ox.max(ex),
            y: oy,
            size,
            rot,
        });
    }
}

impl<'a> Device<'a> for Collector {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        use hayro::hayro_interpret::kurbo::Shape;
        let b = (props.transform * path.clone()).bounding_box();
        if b.height() < 4.0 && b.width() > 0.3 * self.width {
            self.rules.push(b);
        }
    }
    fn push_clip_path(&mut self, clip: &ClipPath) {
        use hayro::hayro_interpret::kurbo::Shape;
        let inner = clip.path.bounding_box();
        let outer = self.clips.last().copied().unwrap_or(inner);
        self.clips.push(outer.intersect(inner));
    }
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        // Text both filled and stroked arrives twice; `Line::words` drops
        // the copy.
        for g in run.glyphs() {
            self.add(props.transform * g.transform(), g);
        }
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {
        if self.clips.len() > 1 {
            self.clips.pop();
        }
    }
    fn pop_transparency_group(&mut self) {}
}

/// A run of characters on one baseline.
#[derive(Clone, Debug)]
struct Line {
    chars: Vec<Char>,
    x0: f64,
    x1: f64,
    y: f64,
    size: f64,
}

impl Line {
    fn new(c: Char) -> Line {
        Line {
            x0: c.x0,
            x1: c.x1,
            y: c.y,
            size: c.size,
            chars: vec![c],
        }
    }
    fn top(&self) -> f64 {
        self.y - 0.8 * self.size
    }
    fn bottom(&self) -> f64 {
        self.y + 0.25 * self.size
    }
    fn push(&mut self, c: Char) {
        self.x0 = self.x0.min(c.x0);
        self.x1 = self.x1.max(c.x1);
        // The line's baseline and size are those of its largest text.
        if c.size > self.size * 1.05 {
            self.size = c.size;
            self.y = c.y;
        }
        self.chars.push(c);
    }
    fn absorb(&mut self, other: Line) {
        for c in other.chars {
            self.push(c);
        }
    }

    /// The words of the line: `(x0, x1, text)`.
    fn words(&self) -> Vec<(f64, f64, String)> {
        let mut sorted: Vec<Char> = self.chars.clone();
        sorted.sort_by(|a, b| (a.x0 + a.x1).total_cmp(&(b.x0 + b.x1)));
        let sorted = compose_accents(sorted);
        let chars: Vec<&Char> = sorted.iter().collect();
        let mut words: Vec<(f64, f64, String)> = vec![];
        let mut prev: Option<&Char> = None;
        for c in chars {
            if let Some(p) = prev {
                // Fake bold and shadows: the same glyph drawn again on top.
                if p.text == c.text
                    && (c.x0 - p.x0).abs() < 0.15 * c.size
                    && (c.y - p.y).abs() < 0.15 * c.size
                {
                    continue;
                }
            }
            if c.is_space() {
                prev = Some(c);
                if words.last().is_some_and(|w| !w.2.is_empty()) {
                    words.push((c.x1, c.x1, String::new()));
                }
                continue;
            }
            let gap = prev.map_or(f64::INFINITY, |p| c.x0 - p.x1);
            let size = prev.map_or(c.size, |p| p.size.min(c.size));
            let joins = prev.is_some_and(|p| !p.is_space()) && gap < 0.15 * size;
            match words.last_mut() {
                Some(w) if joins || w.2.is_empty() => {
                    if w.2.is_empty() {
                        w.0 = c.x0;
                    }
                    w.1 = w.1.max(c.x1);
                    w.2.push_str(&c.text);
                }
                _ => words.push((c.x0, c.x1, c.text.clone())),
            }
            prev = Some(c);
        }
        words.retain(|w| !w.2.is_empty());
        words
    }

    fn text(&self) -> String {
        self.words()
            .into_iter()
            .map(|w| w.2)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The combining mark for a spacing accent drawn as its own glyph (TeX
/// puts accents over letters this way).
fn combining(accent: &str) -> Option<char> {
    let mut it = accent.chars();
    let c = it.next()?;
    if it.next().is_some() {
        return None;
    }
    Some(match c {
        '\u{B4}' | '\u{2CA}' => '\u{301}',
        '`' | '\u{2CB}' => '\u{300}',
        '\u{A8}' => '\u{308}',
        '^' | '\u{2C6}' => '\u{302}',
        '~' | '\u{2DC}' => '\u{303}',
        '\u{B8}' => '\u{327}',
        '\u{2D8}' => '\u{306}',
        '\u{2C7}' => '\u{30C}',
        '\u{2D9}' => '\u{307}',
        '\u{2DA}' => '\u{30A}',
        '\u{AF}' | '\u{2C9}' => '\u{304}',
        '\u{2DD}' => '\u{30B}',
        '\u{2DB}' => '\u{328}',
        _ => return None,
    })
}

/// Fold accents that sit over (or under) a letter into that letter.
fn compose_accents(chars: Vec<Char>) -> Vec<Char> {
    use unicode_normalization::UnicodeNormalization;
    let n = chars.len();
    let mut folded = vec![false; n];
    let mut marks: Vec<Vec<char>> = vec![vec![]; n];
    for i in 0..n {
        let Some(mark) = combining(&chars[i].text) else {
            continue;
        };
        let c = &chars[i];
        let mid = (c.x0 + c.x1) / 2.0;
        let over = |o: &Char| {
            combining(&o.text).is_none()
                && o.x0 - 0.05 * o.size <= mid
                && mid <= o.x1 + 0.05 * o.size
                && o.text.chars().next().is_some_and(char::is_alphabetic)
        };
        let target = [i + 1, i.wrapping_sub(1)]
            .into_iter()
            .find(|&t| t < n && over(&chars[t]));
        if let Some(t) = target {
            folded[i] = true;
            marks[t].push(mark);
        }
    }
    chars
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !folded[*i])
        .map(|(i, mut c)| {
            if !marks[i].is_empty() {
                let text: String = c.text.chars().chain(marks[i].iter().copied()).collect();
                c.text = text.nfc().collect();
            }
            c
        })
        .collect()
}

fn vertical_overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    (a1.min(b1) - a0.max(b0)).max(0.0)
}

/// Group characters (in drawing order) into lines.
fn build_lines(chars: Vec<Char>) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![];
    for c in chars {
        if let Some(line) = lines.last_mut() {
            let last = line.chars.last().unwrap();
            let h = last.size.max(c.size);
            let overlap = vertical_overlap(last.top(), last.bottom(), c.top(), c.bottom());
            let min_h = (last.bottom() - last.top()).min(c.bottom() - c.top());
            let same_row = overlap >= 0.5 * min_h || (c.y - last.y).abs() < 0.2 * h;
            let gap = c.x0 - last.x1;
            if same_row && gap > -0.5 * h && gap < 1.0 * h {
                line.push(c);
                continue;
            }
        }
        lines.push(Line::new(c));
    }
    // Join pieces of one line drawn at different times (marks, formulas).
    lines.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x0.total_cmp(&b.x0)));
    let mut merged: Vec<Line> = vec![];
    for line in lines {
        let target = merged.iter_mut().rev().take(8).find(|m| {
            let h = m.size.max(line.size);
            (m.y - line.y).abs() < 0.25 * h.min(m.size.min(line.size) * 1.5)
                && line.x0 - m.x1 < 1.0 * h
                && m.x0 - line.x1 < 1.0 * h
        });
        match target {
            Some(m) => m.absorb(line),
            None => merged.push(line),
        }
    }
    merged
}

/// A paragraph-like group of lines.
#[derive(Debug)]
struct Block {
    lines: Vec<Line>,
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
}

/// Group lines into blocks: each line joins the closest line under it that
/// shares some of its width, when the gap and font size fit a paragraph.
fn build_blocks(mut lines: Vec<Line>) -> Vec<Block> {
    lines.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x0.total_cmp(&b.x0)));
    let n = lines.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for i in 0..n {
        let a = &lines[i];
        let mut best: Option<(usize, f64)> = None;
        for (j, b) in lines.iter().enumerate().skip(i + 1) {
            if b.y - a.y > 3.0 * a.size.max(b.size) {
                break;
            }
            if b.y - a.y < 0.3 * a.size.min(b.size) {
                continue;
            }
            if a.x1.min(b.x1) - a.x0.max(b.x0) <= 0.0 {
                continue;
            }
            let d = b.y - a.y;
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((j, d));
            }
        }
        let Some((j, d)) = best else { continue };
        let b = &lines[j];
        let ratio = a.size.max(b.size) / a.size.min(b.size);
        let gap = b.top() - a.bottom();
        if ratio < 1.3 && d < 1.75 * a.size.max(b.size) && gap < 0.8 * a.size.max(b.size) {
            let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
            parent[rj] = ri;
        }
    }
    let mut groups: Vec<Vec<Line>> = (0..n).map(|_| vec![]).collect();
    for (i, line) in lines.into_iter().enumerate() {
        let r = find(&mut parent, i);
        groups[r].push(line);
    }
    groups
        .into_iter()
        .filter(|g| !g.is_empty())
        .map(|lines| Block {
            x0: lines.iter().map(|l| l.x0).fold(f64::INFINITY, f64::min),
            x1: lines.iter().map(|l| l.x1).fold(f64::NEG_INFINITY, f64::max),
            y0: lines.iter().map(Line::top).fold(f64::INFINITY, f64::min),
            y1: lines
                .iter()
                .map(Line::bottom)
                .fold(f64::NEG_INFINITY, f64::max),
            lines,
        })
        .collect()
}

/// Put blocks in reading order (T. Breuel, "High performance document
/// layout analysis", 2003): `a` comes before `b` when they share some width
/// and `a` is above, or when `a` is left of `b` and nothing between them
/// vertically spans both.
fn reading_order(blocks: &[&Block]) -> Vec<usize> {
    let n = blocks.len();
    let mut by_position: Vec<usize> = (0..n).collect();
    by_position.sort_by(|&a, &b| {
        blocks[a]
            .y0
            .total_cmp(&blocks[b].y0)
            .then(blocks[a].x0.total_cmp(&blocks[b].x0))
    });
    if n > 400 {
        return by_position;
    }
    let overlaps_x = |a: &Block, b: &Block| a.x1.min(b.x1) - a.x0.max(b.x0) > 0.0;
    let mut before = vec![vec![false; n]; n];
    let mut indegree = vec![0usize; n];
    for i in 0..n {
        for j in 0..n {
            if i == j {
                continue;
            }
            let (a, b) = (&blocks[i], &blocks[j]);
            let edge = if overlaps_x(a, b) {
                (a.y0 + a.y1) < (b.y0 + b.y1)
            } else if a.x1 <= b.x0 {
                // Nothing vertically between a and b spans across both.
                let (am, bm) = ((a.y0 + a.y1) / 2.0, (b.y0 + b.y1) / 2.0);
                let (lo, hi) = (am.min(bm), am.max(bm));
                !blocks.iter().enumerate().any(|(k, c)| {
                    let cm = (c.y0 + c.y1) / 2.0;
                    k != i && k != j && cm > lo && cm < hi && c.x0 < a.x1 && c.x1 > b.x0
                })
            } else {
                false
            };
            if edge {
                before[i][j] = true;
                indegree[j] += 1;
            }
        }
    }
    let mut done = vec![false; n];
    let mut order = Vec::with_capacity(n);
    for _ in 0..n {
        // The first ready block in top-to-bottom order; on a cycle, the
        // first remaining one.
        let next = by_position
            .iter()
            .copied()
            .find(|&i| !done[i] && indegree[i] == 0)
            .or_else(|| by_position.iter().copied().find(|&i| !done[i]))
            .unwrap();
        done[next] = true;
        order.push(next);
        for j in 0..n {
            if before[next][j] && indegree[j] > 0 {
                indegree[j] -= 1;
            }
        }
    }
    order
}

fn layout_page(chars: Vec<Char>, rules: &[Rect], mode: Mode) -> String {
    let mut out = String::new();
    // Upright text first, then each other direction.
    for rot in 0..4u8 {
        let group: Vec<Char> = chars.iter().filter(|c| c.rot == rot).cloned().collect();
        if group.is_empty() {
            continue;
        }
        let lines = build_lines(group);
        let text = match mode {
            Mode::Reading => reading_text(lines, if rot == 0 { rules } else { &[] }),
            Mode::Layout => layout_text(lines),
        };
        if !out.is_empty() && !text.is_empty() {
            out.push('\n');
        }
        out.push_str(&text);
    }
    out
}

fn reading_text(lines: Vec<Line>, rules: &[Rect]) -> String {
    let pitch = median(lines.iter().map(|l| l.size * 1.2).collect()).unwrap_or(12.0);
    let blocks = build_blocks(lines);
    let mut out = String::new();
    for band in bands(&blocks, rules, pitch) {
        let part: Vec<&Block> = band.iter().map(|&i| &blocks[i]).collect();
        let text = blocks_text(&part);
        if !text.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&text);
        }
    }
    out
}

/// Split the page into horizontal bands at whitespace across the whole
/// text width (at least 1.5 lines high) and at rules drawn across most of
/// it. Columns are read band by band.
fn bands(blocks: &[Block], rules: &[Rect], pitch: f64) -> Vec<Vec<usize>> {
    let left = blocks.iter().map(|b| b.x0).fold(f64::INFINITY, f64::min);
    let right = blocks
        .iter()
        .map(|b| b.x1)
        .fold(f64::NEG_INFINITY, f64::max);
    let cuts: Vec<f64> = rules
        .iter()
        .filter(|r| r.width() >= 0.5 * (right - left))
        .map(|r| (r.y0 + r.y1) / 2.0)
        .filter(|&y| !blocks.iter().any(|b| b.y0 < y && y < b.y1))
        .collect();
    // A one-line heading sitting on a rule starts the section below it.
    let top = |i: usize| -> f64 {
        let b = &blocks[i];
        let on_rule = b.lines.len() == 1
            && cuts
                .iter()
                .any(|&y| y >= b.y1 - 0.2 * pitch && y - b.y1 <= 0.75 * pitch);
        if on_rule {
            cuts.iter()
                .copied()
                .filter(|&y| y >= b.y1 - 0.2 * pitch)
                .fold(f64::INFINITY, f64::min)
                + 0.01
        } else {
            b.y0
        }
    };
    let mut order: Vec<usize> = (0..blocks.len()).collect();
    order.sort_by(|&a, &b| top(a).total_cmp(&top(b)));
    let mut bands: Vec<Vec<usize>> = vec![];
    let mut bottom = f64::NEG_INFINITY;
    for i in order {
        let (y0, y1) = (top(i), blocks[i].y1.max(top(i)));
        let new_band = bands.is_empty()
            || y0 - bottom >= 1.5 * pitch
            || cuts.iter().any(|&y| bottom <= y && y <= y0);
        if new_band {
            bands.push(vec![]);
        }
        bands.last_mut().unwrap().push(i);
        bottom = bottom.max(y1);
    }
    bands
}

fn blocks_text(blocks: &[&Block]) -> String {
    let mut out = String::new();
    for i in reading_order(blocks) {
        let mut lines: Vec<&Line> = blocks[i].lines.iter().collect();
        lines.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x0.total_cmp(&b.x0)));
        let mut prev_y: Option<f64> = None;
        for l in lines {
            let text = l.text();
            if text.is_empty() {
                continue;
            }
            match prev_y {
                // Pieces on the same baseline continue the line.
                Some(y) if (l.y - y).abs() < 0.3 * l.size => out.push(' '),
                // A word broken over two lines is joined again.
                Some(_) if hyphenated(&out, &text) => {
                    out.pop();
                }
                Some(_) => out.push('\n'),
                None => {}
            }
            out.push_str(&text);
            prev_y = Some(l.y);
        }
        out.push_str("\n\n");
    }
    out.truncate(out.trim_end_matches('\n').len());
    out
}

/// Whether `before` ends in a letter and a hyphen and `next` goes on with
/// a lowercase letter.
fn hyphenated(before: &str, next: &str) -> bool {
    let mut end = before.chars().rev();
    end.next() == Some('-')
        && end.next().is_some_and(char::is_alphabetic)
        && next.chars().next().is_some_and(char::is_lowercase)
}

fn layout_text(lines: Vec<Line>) -> String {
    let widths: Vec<f64> = lines
        .iter()
        .flat_map(|l| l.chars.iter())
        .filter(|c| !c.is_space() && c.x1 > c.x0)
        .map(|c| (c.x1 - c.x0) / c.text.chars().count().max(1) as f64)
        .collect();
    let unit = median(widths).unwrap_or(5.0).max(1.0);
    let blocks = build_blocks(lines);
    let left = blocks.iter().map(|b| b.x0).fold(f64::INFINITY, f64::min);
    // Each block starts at the column of its left edge, but never inside
    // the text of a block to its left.
    let mut by_x: Vec<usize> = (0..blocks.len()).collect();
    by_x.sort_by(|&a, &b| blocks[a].x0.total_cmp(&blocks[b].x0));
    let mut start = vec![0usize; blocks.len()];
    let mut rendered: Vec<Vec<(f64, usize, String)>> = vec![vec![]; blocks.len()];
    let mut width = vec![0usize; blocks.len()];
    for (k, &i) in by_x.iter().enumerate() {
        let b = &blocks[i];
        let mut col = ((b.x0 - left) / unit).round().max(0.0) as usize;
        for &j in &by_x[..k] {
            let a = &blocks[j];
            if a.x1 <= b.x0 + unit && a.y1.min(b.y1) > a.y0.max(b.y0) {
                col = col.max(start[j] + width[j] + 3);
            }
        }
        start[i] = col;
        for l in &b.lines {
            let indent = ((l.x0 - b.x0) / unit).round().max(0.0) as usize;
            let text = line_with_gaps(l, unit);
            width[i] = width[i].max(indent + text.chars().count());
            rendered[i].push((l.y, col + indent, text));
        }
    }
    // Rows: lines that share a baseline across the page.
    let mut placed: Vec<(f64, f64, usize, String)> = rendered
        .into_iter()
        .enumerate()
        .flat_map(|(i, v)| {
            let size = blocks[i].lines.first().map_or(10.0, |l| l.size);
            v.into_iter().map(move |(y, c, t)| (y, size, c, t))
        })
        .collect();
    placed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    let mut rows: Vec<Vec<(f64, f64, usize, String)>> = vec![];
    for p in placed {
        match rows.last_mut() {
            Some(r) if (p.0 - r[0].0).abs() < 0.4 * p.1.min(r[0].1) => r.push(p),
            _ => rows.push(vec![p]),
        }
    }
    // The line pitch inside paragraphs (rows of side-by-side columns can be
    // closer than that when their baselines don't line up).
    let pitches: Vec<f64> = blocks
        .iter()
        .flat_map(|b| {
            let mut ys: Vec<f64> = b.lines.iter().map(|l| l.y).collect();
            ys.sort_by(f64::total_cmp);
            ys.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>()
        })
        .filter(|g| *g > 0.5)
        .collect();
    let line_h = median(pitches).unwrap_or(12.0).max(1.0);
    let mut out = String::new();
    let mut prev_y: Option<f64> = None;
    for mut row in rows {
        let y = row[0].0;
        if let Some(py) = prev_y {
            let blank = ((y - py) / line_h).round() as i64 - 1;
            for _ in 0..blank.clamp(0, 3) {
                out.push('\n');
            }
        }
        prev_y = Some(y);
        row.sort_by_key(|p| p.2);
        let mut line = String::new();
        let mut len = 0usize;
        for (_, _, col, text) in row {
            let at = col.max(if len > 0 { len + 1 } else { 0 });
            line.extend(std::iter::repeat_n(' ', at - len));
            line.push_str(&text);
            len = at + text.chars().count();
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// A line's words with one space between them, or more where the page
/// has a wide gap (tables, leaders, tab stops).
fn line_with_gaps(line: &Line, unit: f64) -> String {
    let mut out = String::new();
    let mut prev_end: Option<f64> = None;
    for (x0, x1, w) in line.words() {
        if let Some(end) = prev_end {
            let gap = ((x0 - end) / unit).round() as i64;
            let spaces = if gap >= 3 { gap as usize } else { 1 };
            out.extend(std::iter::repeat_n(' ', spaces));
        }
        out.push_str(&w);
        prev_end = Some(x1);
    }
    out
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[v.len() / 2])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page PDF drawing `lines` of Helvetica: `(x, y, text)` in PDF
    /// user space (origin at the bottom left).
    fn pdf(lines: &[(f64, f64, &str)]) -> Vec<u8> {
        let mut content = String::new();
        for (x, y, t) in lines {
            content.push_str(&format!("BT /F1 10 Tf {x} {y} Td ({t}) Tj ET\n"));
        }
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
            format!("<< /Length {} >>\nstream\n{content}endstream", content.len()),
        ];
        let mut out = String::from("%PDF-1.4\n");
        let mut offsets = vec![];
        for (i, o) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
        }
        let xref = out.len();
        out.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for o in offsets {
            out.push_str(&format!("{o:010} 00000 n \n"));
        }
        out.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        out.into_bytes()
    }

    fn two_columns() -> Vec<u8> {
        pdf(&[
            (50.0, 750.0, "A title across the page"),
            (50.0, 700.0, "Left column one, a hyphen-"),
            (50.0, 688.0, "ated word and more."),
            (50.0, 676.0, "Left column ends."),
            (320.0, 700.0, "Right column one."),
            (320.0, 688.0, "Right column two."),
        ])
    }

    #[test]
    fn reads_columns_in_order() {
        let text = extract_all(two_columns(), Mode::Reading).unwrap();
        let words: Vec<&str> = text.split_whitespace().collect();
        let pos = |w: &str| words.iter().position(|x| *x == w).unwrap();
        assert!(pos("title") < pos("Left"), "{text}");
        assert!(pos("ends.") < pos("Right"), "{text}");
        assert!(text.contains("hyphenated word"), "{text}");
        assert!(text.ends_with('\u{c}'));
    }

    #[test]
    fn layout_keeps_columns_side_by_side() {
        let text = extract_all(two_columns(), Mode::Layout).unwrap();
        let row = text
            .lines()
            .find(|l| l.contains("Left column one"))
            .unwrap();
        assert!(row.contains("Right column one."), "{text}");
        assert!(row.find("Right").unwrap() > row.find("hyphen-").unwrap());
    }

    #[test]
    fn rejects_what_is_not_a_pdf() {
        assert_eq!(
            extract_all(b"hello".to_vec(), Mode::Reading).unwrap_err(),
            OpenError::Invalid
        );
    }
}

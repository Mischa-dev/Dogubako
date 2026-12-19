//! Word (DOCX): paragraphs and their styles, lists from the numbering part,
//! tables, footnotes and endnotes, links, bookmarks, embedded images (as
//! `data:` URLs) and Office Math (as TeX).

use super::omml;
use crate::util::{assign_ids, normalize, trim};
use crate::{Block, Doc, Error, Inline, ListItem, ListKind, Meta, Table};
use base64::Engine;
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::io::Read;

pub(crate) const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const DC: &str = "http://purl.org/dc/elements/1.1/";

/// The start number that marks a numbering level with no visible marker.
const BLANK: u64 = u64::MAX;

const MAX_TABLE_DEPTH: usize = 16;

/// Deepest element nesting we accept in a content part; Word's own files stay
/// far below it, and the reader recurses over the tree.
const MAX_XML_DEPTH: usize = 128;

/// Parse a content part, refusing nesting deep enough to exhaust the stack.
fn parse(s: &str) -> Result<Document<'_>, Error> {
    let d = Document::parse(s).map_err(|e| Error::Input(format!("broken DOCX: {e}")))?;
    // Nodes come in document order, so a parent's depth is known first.
    let mut depth: Vec<u16> = vec![0; d.descendants().count() + 1];
    for n in d.descendants() {
        let k = match n.parent() {
            Some(p) => depth.get(p.id().get_usize()).copied().unwrap_or(0) + 1,
            None => 0,
        };
        if usize::from(k) > MAX_XML_DEPTH {
            return Err(Error::Input(
                "broken DOCX: elements nested too deeply".into(),
            ));
        }
        if let Some(slot) = depth.get_mut(n.id().get_usize()) {
            *slot = k;
        }
    }
    Ok(d)
}

/// Largest part we read from the package, so a zip bomb cannot exhaust memory.
const MAX_PART: u64 = 64 * 1024 * 1024;

pub(crate) fn is(n: &Node, ns: &str, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(ns)
}

pub(crate) fn child<'a, 'i>(n: &Node<'a, 'i>, ns: &str, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(c, ns, name))
}

pub(crate) fn val<'a>(n: &Node<'a, '_>, ns: &str) -> Option<&'a str> {
    n.attribute((ns, "val"))
}

/// A boolean property such as `<w:b/>` or `<w:b w:val="0"/>`.
fn on(props: Option<Node>, name: &str) -> bool {
    props
        .and_then(|p| child(&p, W, name))
        .is_some_and(|b| !matches!(val(&b, W), Some("0" | "false" | "off" | "none")))
}

struct Package {
    zip: zip::ZipArchive<std::io::Cursor<Vec<u8>>>,
}

impl Package {
    fn part(&mut self, name: &str) -> Option<Vec<u8>> {
        let f = self.zip.by_name(name).ok()?;
        if f.size() > MAX_PART {
            return None;
        }
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.take(MAX_PART).read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    fn text(&mut self, name: &str) -> Option<String> {
        self.part(name).map(|b| {
            String::from_utf8_lossy(&b)
                .trim_start_matches('\u{feff}')
                .to_string()
        })
    }
}

/// A relationship target as a path in the package, relative to `dir`.
fn resolve(dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// The folder of a part and the path of its relationships part.
fn rels_of(part: &str) -> (String, String) {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let rels = if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    };
    (dir.to_string(), rels)
}

/// Parts named by a relationships part, by the last word of their type
/// ("styles", "numbering", "footnotes", "officeDocument", ...).
fn typed_parts(pkg: &mut Package, rels: &str, dir: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(s) = pkg.text(rels) else { return out };
    let Ok(d) = Document::parse(&s) else {
        return out;
    };
    for r in d
        .descendants()
        .filter(|n| n.tag_name().name() == "Relationship")
    {
        let (Some(ty), Some(target)) = (r.attribute("Type"), r.attribute("Target")) else {
            continue;
        };
        if r.attribute("TargetMode") == Some("External") {
            continue;
        }
        let kind = ty.rsplit('/').next().unwrap_or(ty);
        out.entry(kind.to_string())
            .or_insert_with(|| resolve(dir, target));
    }
    out
}

#[derive(Default)]
struct Styles {
    /// Style id to lower-case name ("heading 1", "title", "quote", ...).
    names: HashMap<String, String>,
    /// Style id to its outline level, for localized heading styles.
    outline: HashMap<String, u8>,
    based_on: HashMap<String, String>,
}

impl Styles {
    fn name(&self, id: &str) -> String {
        self.names
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_lowercase())
    }

    /// The heading level of a paragraph style, following `basedOn`.
    fn heading(&self, id: &str) -> Option<u8> {
        let mut cur = id.to_string();
        for _ in 0..8 {
            let name = self.name(&cur);
            // Without a styles part the id stands in for the name: "Heading1".
            if let Some(n) = name
                .strip_prefix("heading")
                .and_then(|n| n.trim().parse::<u8>().ok())
            {
                return Some(n.clamp(1, 6));
            }
            if let Some(l) = self.outline.get(&cur) {
                return Some((l + 1).clamp(1, 6));
            }
            cur = self.based_on.get(&cur)?.clone();
        }
        None
    }

    fn kind(&self, id: &str) -> Para {
        let name = self.name(id);
        if name == "title" {
            return Para::Title;
        }
        if matches!(name.as_str(), "subtitle") {
            return Para::Subtitle;
        }
        if matches!(name.as_str(), "author") {
            return Para::Author;
        }
        if matches!(name.as_str(), "date") {
            return Para::Date;
        }
        if let Some(l) = self.heading(id) {
            return Para::Heading(l);
        }
        if name.contains("source code") || name.contains("preformatted") || name == "code" {
            return Para::Code;
        }
        if name.contains("quote") || name == "block text" || name == "quotations" {
            return Para::Quote;
        }
        if name == "definition term" {
            return Para::Term;
        }
        if name == "definition" {
            return Para::Definition;
        }
        Para::Body
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Para {
    Body,
    Title,
    Subtitle,
    Author,
    Date,
    Heading(u8),
    Code,
    Quote,
    Term,
    Definition,
}

#[derive(Default)]
struct Ctx {
    styles: Styles,
    /// numId to (abstract formats per level, start per level).
    numbering: HashMap<String, Vec<(bool, u64)>>,
    /// numId to its abstract numbering: items of one abstract numbering form
    /// one list even under different numIds (LibreOffice writes a new numId
    /// for nearly every item).
    groups: HashMap<String, String>,
    /// (numId, level) pairs that restart their numbering.
    restarts: std::collections::HashSet<(String, usize)>,
    /// Running count per (abstract numbering, level), so a list interrupted
    /// by a paragraph goes on counting where it stopped.
    counters: std::cell::RefCell<HashMap<(String, usize), u64>>,
    table_depth: std::cell::Cell<usize>,
    /// Restarting numIds already used.
    started: std::cell::RefCell<std::collections::HashSet<(String, usize)>>,
    rels: HashMap<String, String>,
    media: HashMap<String, String>,
    notes: HashMap<String, Vec<Block>>,
    endnotes: HashMap<String, Vec<Block>>,
}

pub fn read(input: &[u8]) -> Result<Doc, Error> {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(input.to_vec()))
        .map_err(|e| Error::Input(format!("not a DOCX file: {e}")))?;
    let mut pkg = Package { zip };
    let main_path = typed_parts(&mut pkg, "_rels/.rels", "")
        .remove("officeDocument")
        .unwrap_or_else(|| "word/document.xml".into());
    let main = pkg
        .text(&main_path)
        .ok_or_else(|| Error::Input(format!("not a DOCX file: {main_path} is missing")))?;
    let (dir, main_rels) = rels_of(&main_path);
    let parts = typed_parts(&mut pkg, &main_rels, &dir);
    let part = |kind: &str| {
        parts
            .get(kind)
            .cloned()
            .unwrap_or_else(|| resolve(&dir, &format!("{kind}.xml")))
    };
    let mut ctx = Ctx::default();
    if let Some(s) = pkg.text(&part("styles")) {
        if let Ok(d) = Document::parse(&s) {
            for st in d.descendants().filter(|n| is(n, W, "style")) {
                let Some(id) = st.attribute((W, "styleId")) else {
                    continue;
                };
                if let Some(n) = child(&st, W, "name").and_then(|n| val(&n, W)) {
                    ctx.styles.names.insert(id.into(), n.to_lowercase());
                }
                if let Some(b) = child(&st, W, "basedOn").and_then(|n| val(&n, W)) {
                    ctx.styles.based_on.insert(id.into(), b.into());
                }
                if let Some(l) = child(&st, W, "pPr")
                    .and_then(|p| child(&p, W, "outlineLvl"))
                    .and_then(|o| val(&o, W))
                    .and_then(|v| v.parse::<u8>().ok())
                {
                    if l < 9 {
                        ctx.styles.outline.insert(id.into(), l);
                    }
                }
            }
        }
    }
    if let Some(s) = pkg.text(&part("numbering")) {
        if let Ok(d) = Document::parse(&s) {
            let mut abs: HashMap<String, Vec<(bool, u64)>> = HashMap::new();
            for a in d.descendants().filter(|n| is(n, W, "abstractNum")) {
                let Some(id) = a.attribute((W, "abstractNumId")) else {
                    continue;
                };
                let mut levels = vec![(true, 1); 9];
                for l in a.children().filter(|n| is(n, W, "lvl")) {
                    let k: usize = l
                        .attribute((W, "ilvl"))
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    if k >= 9 {
                        continue;
                    }
                    let fmt = child(&l, W, "numFmt")
                        .and_then(|n| val(&n, W))
                        .unwrap_or("bullet");
                    let start = child(&l, W, "start")
                        .and_then(|n| val(&n, W))
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1);
                    // Symbol-font markers sit in the private use area (U+F020 is a space).
                    let text: String = child(&l, W, "lvlText")
                        .and_then(|n| val(&n, W))
                        .unwrap_or("•")
                        .chars()
                        .map(|c| match c as u32 {
                            0xF020..=0xF07E => char::from_u32(c as u32 - 0xF000).unwrap_or(c),
                            _ => c,
                        })
                        .collect();
                    // A level with no visible marker (Pandoc uses one for a
                    // list item's later paragraphs) continues the item:
                    // marked as a bullet starting at BLANK.
                    levels[k] = if fmt == "none" || text.trim().is_empty() {
                        (true, BLANK)
                    } else {
                        (fmt == "bullet", start)
                    };
                }
                abs.insert(id.into(), levels);
            }
            for n in d.descendants().filter(|n| is(n, W, "num")) {
                let (Some(id), Some(a)) = (
                    n.attribute((W, "numId")),
                    child(&n, W, "abstractNumId").and_then(|a| val(&a, W)),
                ) else {
                    continue;
                };
                let mut levels = abs.get(a).cloned().unwrap_or_else(|| vec![(true, 1); 9]);
                for o in n.children().filter(|c| is(c, W, "lvlOverride")) {
                    let k: usize = o
                        .attribute((W, "ilvl"))
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    if let Some(s) = child(&o, W, "startOverride")
                        .and_then(|s| val(&s, W))
                        .and_then(|v| v.parse().ok())
                    {
                        if k < 9 {
                            levels[k].1 = s;
                            ctx.restarts.insert((id.to_string(), k));
                        }
                    }
                }
                ctx.numbering.insert(id.into(), levels);
                ctx.groups.insert(id.into(), a.into());
            }
        }
    }
    ctx.rels = rels(&mut pkg, &main_rels, &dir, &mut ctx.media);
    for (kind, endnote) in [("footnotes", false), ("endnotes", true)] {
        let notes_path = part(kind);
        let (notes_dir, rel) = rels_of(&notes_path);
        let Some(s) = pkg.text(&notes_path) else {
            continue;
        };
        let Ok(d) = parse(&s) else { continue };
        // Notes have their own relationships: read them with those in place.
        let mut nctx = Ctx {
            styles: std::mem::take(&mut ctx.styles),
            numbering: std::mem::take(&mut ctx.numbering),
            groups: std::mem::take(&mut ctx.groups),
            restarts: std::mem::take(&mut ctx.restarts),
            ..Default::default()
        };
        nctx.rels = rels(&mut pkg, &rel, &notes_dir, &mut nctx.media);
        let mut out = HashMap::new();
        let tag = if endnote { "endnote" } else { "footnote" };
        for n in d.descendants().filter(|n| is(n, W, tag)) {
            let Some(id) = n.attribute((W, "id")) else {
                continue;
            };
            if matches!(
                n.attribute((W, "type")),
                Some("separator" | "continuationSeparator")
            ) {
                continue;
            }
            let blocks = body(&n, &nctx, &mut pkg);
            out.insert(id.to_string(), blocks);
        }
        ctx.styles = nctx.styles;
        ctx.numbering = nctx.numbering;
        ctx.groups = nctx.groups;
        ctx.restarts = nctx.restarts;
        if endnote {
            ctx.endnotes = out;
        } else {
            ctx.notes = out;
        }
    }
    let d = parse(&main)?;
    let root = d.root_element();
    let mut meta = Meta::default();
    let mut blocks = match child(&root, W, "body") {
        Some(b) => body(&b, &ctx, &mut pkg),
        None => vec![],
    };
    // Title, subtitle, author and date paragraphs at the top become metadata.
    let mut k = 0;
    while k < blocks.len() {
        match &blocks[k] {
            Block::Div {
                class,
                blocks: inner,
            } if class.starts_with("meta-") => {
                let content = match inner.first() {
                    Some(Block::Para(v) | Block::Plain(v)) => v.clone(),
                    _ => vec![],
                };
                match class.as_str() {
                    "meta-title" if meta.title.is_none() => meta.title = Some(content),
                    "meta-author" => meta.authors.push(content),
                    "meta-date" if meta.date.is_none() => meta.date = Some(content),
                    _ => {
                        k += 1;
                        continue;
                    }
                }
                blocks.remove(k);
            }
            _ => k += 1,
        }
    }
    // Any meta paragraph left (a second title, a subtitle) is a plain paragraph.
    for b in blocks.iter_mut() {
        if let Block::Div {
            class,
            blocks: inner,
        } = b
        {
            if class.starts_with("meta-") {
                *b = inner.pop().unwrap_or(Block::Para(vec![]));
            }
        }
    }
    if meta.title.is_none() {
        if let Some(t) = pkg.text("docProps/core.xml").and_then(|s| {
            let d = Document::parse(&s).ok()?;
            let t = d
                .descendants()
                .find(|n| is(n, DC, "title"))?
                .text()?
                .trim()
                .to_string();
            (!t.is_empty()).then_some(t)
        }) {
            meta.title = Some(normalize(vec![Inline::Text(t)]));
        }
    }
    resolve_anchors(&mut blocks);
    Ok(Doc { meta, blocks })
}

fn rels(
    pkg: &mut Package,
    part: &str,
    dir: &str,
    media: &mut HashMap<String, String>,
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(s) = pkg.text(part) else { return out };
    let Ok(d) = Document::parse(&s) else {
        return out;
    };
    for r in d
        .descendants()
        .filter(|n| n.tag_name().name() == "Relationship")
    {
        let (Some(id), Some(target)) = (r.attribute("Id"), r.attribute("Target")) else {
            continue;
        };
        let ty = r.attribute("Type").unwrap_or("");
        if ty.ends_with("/image") && r.attribute("TargetMode") != Some("External") {
            let path = resolve(dir, target);
            if let Some(bytes) = pkg.part(&path) {
                let mime = match path
                    .rsplit('.')
                    .next()
                    .map(|e| e.to_ascii_lowercase())
                    .as_deref()
                {
                    Some("png") => "image/png",
                    Some("jpg" | "jpeg") => "image/jpeg",
                    Some("gif") => "image/gif",
                    Some("svg") => "image/svg+xml",
                    Some("bmp") => "image/bmp",
                    Some("webp") => "image/webp",
                    _ => continue,
                };
                let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                media.insert(id.into(), format!("data:{mime};base64,{b64}"));
            }
        } else {
            out.insert(id.into(), target.into());
        }
    }
    out
}

/// One list paragraph: its level and list, and its blocks.
struct Pending {
    items: Vec<(usize, String, Block)>,
}

fn body(n: &Node, ctx: &Ctx, pkg: &mut Package) -> Vec<Block> {
    let mut out = vec![];
    let mut list = Pending { items: vec![] };
    let mut code: Vec<String> = vec![];
    let mut quote: Vec<Block> = vec![];
    let mut defs: Vec<(Vec<Inline>, Vec<Vec<Block>>)> = vec![];
    let mut drop_cap: Vec<Inline> = vec![];
    let flush_all = |out: &mut Vec<Block>,
                     list: &mut Pending,
                     code: &mut Vec<String>,
                     quote: &mut Vec<Block>,
                     defs: &mut Vec<(Vec<Inline>, Vec<Vec<Block>>)>| {
        if !list.items.is_empty() {
            out.extend(build_lists(std::mem::take(&mut list.items), ctx));
        }
        if !code.is_empty() {
            out.push(Block::Code {
                lang: String::new(),
                text: std::mem::take(code).join("\n"),
            });
        }
        if !quote.is_empty() {
            out.push(Block::Quote(std::mem::take(quote)));
        }
        if !defs.is_empty() {
            out.push(Block::Definitions(std::mem::take(defs)));
        }
    };
    for c in n.children().filter(|c| c.is_element()) {
        if is(&c, W, "sdt") {
            if let Some(content) = child(&c, W, "sdtContent") {
                flush_all(&mut out, &mut list, &mut code, &mut quote, &mut defs);
                out.extend(body(&content, ctx, pkg));
            }
            continue;
        }
        if is(&c, W, "tbl") {
            flush_all(&mut out, &mut list, &mut code, &mut quote, &mut defs);
            // Tables nested past MAX_TABLE_DEPTH give up their grid and keep
            // their content, so a hostile file cannot make writers crawl.
            if ctx.table_depth.get() >= MAX_TABLE_DEPTH {
                for cell in unwrapped(&c)
                    .iter()
                    .flat_map(|r| unwrapped(r))
                    .filter(|c| is(c, W, "tc"))
                {
                    out.extend(body(&cell, ctx, pkg));
                }
                continue;
            }
            ctx.table_depth.set(ctx.table_depth.get() + 1);
            out.push(table(&c, ctx, pkg));
            ctx.table_depth.set(ctx.table_depth.get() - 1);
            continue;
        }
        if !is(&c, W, "p") {
            continue;
        }
        let ppr = child(&c, W, "pPr");
        let style = ppr
            .and_then(|p| child(&p, W, "pStyle"))
            .and_then(|s| val(&s, W))
            .unwrap_or("Normal");
        let kind = ctx.styles.kind(style);
        let num = ppr.and_then(|p| child(&p, W, "numPr")).and_then(|np| {
            let id = child(&np, W, "numId").and_then(|n| val(&n, W))?;
            let lvl = child(&np, W, "ilvl")
                .and_then(|n| val(&n, W))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            let levels = ctx.numbering.get(id).filter(|_| id != "0")?;
            let blank = levels.get(lvl.min(8)) == Some(&(true, BLANK));
            Some((
                lvl.min(8),
                if blank { String::new() } else { id.to_string() },
            ))
        });
        if kind == Para::Code {
            if !code.is_empty() || (list.items.is_empty() && quote.is_empty() && defs.is_empty()) {
                code.push(plain_text(&c));
                continue;
            }
            flush_all(&mut out, &mut list, &mut code, &mut quote, &mut defs);
            code.push(plain_text(&c));
            continue;
        }
        if !code.is_empty() {
            flush_all(&mut out, &mut list, &mut code, &mut quote, &mut defs);
        }
        let mut content = trim(normalize(inlines(&c, ctx)));
        // A drop cap is a paragraph of its own holding the first letter.
        let frame = ppr.and_then(|p| child(&p, W, "framePr"));
        if frame
            .and_then(|f| f.attribute((W, "dropCap")))
            .is_some_and(|d| d != "none")
        {
            drop_cap.extend(content);
            continue;
        }
        if !drop_cap.is_empty() {
            let mut joined = std::mem::take(&mut drop_cap);
            joined.extend(content);
            content = normalize(joined);
        }
        // A numbered heading stays a heading.
        if let (Some((lvl, id)), false) = (&num, matches!(kind, Para::Heading(_))) {
            if !quote.is_empty() || !defs.is_empty() {
                let mut tmp = Pending { items: vec![] };
                flush_all(&mut out, &mut tmp, &mut code, &mut quote, &mut defs);
            }
            let block = if id.is_empty() {
                Block::Para(content)
            } else {
                Block::Plain(content)
            };
            list.items.push((*lvl, id.clone(), block));
            continue;
        }
        // A list continues across paragraphs indented under it with no number.
        if !list.items.is_empty() && num.is_none() && indented(ppr) && kind == Para::Body {
            let last = list.items.last().unwrap().0;
            list.items.push((last, String::new(), Block::Para(content)));
            continue;
        }
        if !list.items.is_empty() {
            out.extend(build_lists(std::mem::take(&mut list.items), ctx));
        }
        let only_image = matches!(content.as_slice(), [Inline::Image { .. }]);
        if content.is_empty() && !only_image {
            continue;
        }
        let block = match kind {
            Para::Heading(level) => Block::Heading {
                level,
                id: bookmarks(&c),
                content,
            },
            Para::Title => Block::Div {
                class: "meta-title".into(),
                blocks: vec![Block::Para(content)],
            },
            Para::Author => Block::Div {
                class: "meta-author".into(),
                blocks: vec![Block::Para(content)],
            },
            Para::Date => Block::Div {
                class: "meta-date".into(),
                blocks: vec![Block::Para(content)],
            },
            Para::Subtitle => Block::Para(vec![Inline::Emph(content)]),
            Para::Quote => {
                if !defs.is_empty() {
                    out.push(Block::Definitions(std::mem::take(&mut defs)));
                }
                quote.push(Block::Para(content));
                continue;
            }
            Para::Term => {
                if !quote.is_empty() {
                    out.push(Block::Quote(std::mem::take(&mut quote)));
                }
                defs.push((content, vec![]));
                continue;
            }
            Para::Definition if !defs.is_empty() => {
                if let Some(last) = defs.last_mut() {
                    last.1.push(vec![Block::Para(content)]);
                }
                continue;
            }
            _ => Block::Para(content),
        };
        flush_all(&mut out, &mut list, &mut code, &mut quote, &mut defs);
        out.push(block);
    }
    flush_all(&mut out, &mut list, &mut code, &mut quote, &mut defs);
    out
}

fn indented(ppr: Option<Node>) -> bool {
    ppr.and_then(|p| child(&p, W, "ind"))
        .and_then(|i| {
            i.attribute((W, "left"))
                .or_else(|| i.attribute((W, "start")))
        })
        .and_then(|v| v.parse::<i64>().ok())
        .is_some_and(|l| l > 0)
}

/// The bookmark names in a heading, behind a marker, until [`resolve_anchors`]
/// turns them into the heading's final id.
fn bookmarks(p: &Node) -> String {
    p.descendants()
        .filter(|n| is(n, W, "bookmarkStart"))
        .filter_map(|n| n.attribute((W, "name")))
        .fold(String::new(), |acc, n| acc + ANCHOR + n)
}

const ANCHOR: &str = "\u{1}";

fn headings(blocks: &mut [Block], f: &mut dyn FnMut(&mut String)) {
    for b in blocks {
        match b {
            Block::Heading { id, .. } => f(id),
            Block::Quote(b) | Block::Div { blocks: b, .. } => headings(b, f),
            Block::List { items, .. } => {
                for it in items {
                    headings(&mut it.blocks, f);
                }
            }
            _ => {}
        }
    }
}

/// Headings get ids from their text, as Pandoc gives them; links to a
/// bookmark inside a heading then point at that id.
fn resolve_anchors(blocks: &mut [Block]) {
    let mut names: Vec<Vec<String>> = vec![];
    headings(blocks, &mut |id| {
        names.push(
            id.split(ANCHOR)
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .collect(),
        );
        id.clear();
    });
    assign_ids(blocks);
    let mut map: HashMap<String, String> = HashMap::new();
    let mut k = 0;
    headings(blocks, &mut |id| {
        for n in names.get(k).into_iter().flatten() {
            map.entry(n.clone()).or_insert_with(|| id.clone());
        }
        k += 1;
    });
    if map.is_empty() {
        return;
    }
    crate::util::walk_inlines(blocks, &mut |v| {
        for i in v.iter_mut() {
            if let Inline::Link { url, .. } = i {
                if let Some(id) = url.strip_prefix('#').and_then(|a| map.get(a)) {
                    *url = format!("#{id}");
                }
            }
        }
    });
}

/// Nest list paragraphs by level; a new list starts when the list id or kind
/// changes at the same level.
fn build_lists(items: Vec<(usize, String, Block)>, ctx: &Ctx) -> Vec<Block> {
    fn build(
        items: &[(usize, String, Block)],
        i: &mut usize,
        level: usize,
        ctx: &Ctx,
    ) -> Vec<Block> {
        let mut out: Vec<Block> = vec![];
        let mut cur: Option<(String, ListKind, Vec<ListItem>)> = None;
        while *i < items.len() {
            let (lvl, id, block) = &items[*i];
            if *lvl < level {
                break;
            }
            if *lvl > level {
                // Deeper: nest under the current item (or an empty one).
                let nested = build(items, i, *lvl, ctx);
                match cur.as_mut().and_then(|c| c.2.last_mut()) {
                    Some(it) => it.blocks.extend(nested),
                    None => out.extend(nested),
                }
                continue;
            }
            if id.is_empty() {
                // A continuation paragraph of the current item.
                match cur.as_mut().and_then(|c| c.2.last_mut()) {
                    Some(it) => it.blocks.push(block.clone()),
                    None => out.push(block.clone()),
                }
                *i += 1;
                continue;
            }
            let (bullet, first) = ctx
                .numbering
                .get(id)
                .and_then(|l| l.get(*lvl).copied())
                .unwrap_or((true, 1));
            let group = |id: &String| ctx.groups.get(id).unwrap_or(id).clone();
            let key = (group(id), *lvl);
            let same = cur.as_ref().is_some_and(|(cid, ck, _)| {
                group(cid) == key.0
                    && same_kind(
                        *ck,
                        if bullet {
                            ListKind::Bullet
                        } else {
                            ListKind::Ordered(1)
                        },
                    )
            });
            let kind = if bullet {
                ListKind::Bullet
            } else {
                let mut counters = ctx.counters.borrow_mut();
                let restart = ctx.restarts.contains(&(id.clone(), *lvl))
                    && ctx.started.borrow_mut().insert((id.clone(), *lvl));
                let n = match counters.get(&key) {
                    Some(n) if !restart => n + 1,
                    _ => first,
                };
                counters.insert(key.clone(), n);
                // Deeper levels of this numbering start over.
                counters.retain(|(g, l), _| g != &key.0 || *l <= *lvl);
                ListKind::Ordered(n)
            };
            if !same {
                if let Some((_, k, its)) = cur.take() {
                    out.push(list_block(k, its));
                }
                cur = Some((id.clone(), kind, vec![]));
            }
            cur.as_mut().unwrap().2.push(ListItem {
                task: None,
                blocks: vec![block.clone()],
            });
            *i += 1;
        }
        if let Some((_, k, its)) = cur {
            out.push(list_block(k, its));
        }
        out
    }
    let mut i = 0;
    let min = items.iter().map(|x| x.0).min().unwrap_or(0);
    build(&items, &mut i, min, ctx)
}

fn same_kind(a: ListKind, b: ListKind) -> bool {
    matches!(
        (a, b),
        (ListKind::Bullet, ListKind::Bullet) | (ListKind::Ordered(_), ListKind::Ordered(_))
    )
}

fn list_block(kind: ListKind, mut items: Vec<ListItem>) -> Block {
    // Loose once an item holds more than one paragraph; nested lists don't count.
    let tight = items.iter().all(|it| {
        it.blocks
            .iter()
            .filter(|b| !matches!(b, Block::List { .. }))
            .count()
            <= 1
    });
    if !tight {
        for it in items.iter_mut() {
            for b in it.blocks.iter_mut() {
                if let Block::Plain(v) = b {
                    *b = Block::Para(std::mem::take(v));
                }
            }
        }
    }
    // Task markers written as ☐/☒ come back as task items.
    for it in items.iter_mut() {
        if let Some(Block::Plain(v) | Block::Para(v)) = it.blocks.first_mut() {
            if let Some(Inline::Text(t)) = v.first() {
                let done = t.starts_with('☒');
                if t.starts_with('☐') || done {
                    let rest = t.trim_start_matches(['☐', '☒']).to_string();
                    if rest.is_empty() {
                        v.remove(0);
                        if v.first() == Some(&Inline::Space) {
                            v.remove(0);
                        }
                    } else {
                        v[0] = Inline::Text(rest);
                    }
                    it.task = Some(done);
                }
            }
        }
    }
    Block::List { kind, tight, items }
}

/// Element children, with content controls and custom XML opened up.
fn unwrapped<'a, 'i>(n: &Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    let mut out = vec![];
    for c in n.children().filter(|c| c.is_element()) {
        if is(&c, W, "sdt") {
            if let Some(sc) = child(&c, W, "sdtContent") {
                out.extend(unwrapped(&sc));
            }
        } else if is(&c, W, "customXml") {
            out.extend(unwrapped(&c));
        } else {
            out.push(c);
        }
    }
    out
}

fn table(t: &Node, ctx: &Ctx, pkg: &mut Package) -> Block {
    let rows: Vec<Node> = unwrapped(t)
        .into_iter()
        .filter(|r| is(r, W, "tr"))
        .collect();
    let mut cells: Vec<Vec<Vec<Block>>> = vec![];
    let mut header_rows = 0;
    for (k, r) in rows.iter().enumerate() {
        let header = child(r, W, "trPr").is_some_and(|p| child(&p, W, "tblHeader").is_some());
        if header && k == header_rows {
            header_rows += 1;
        }
        let mut row = vec![];
        for c in unwrapped(r).into_iter().filter(|c| is(c, W, "tc")) {
            let span = child(&c, W, "tcPr")
                .and_then(|p| child(&p, W, "gridSpan"))
                .and_then(|g| val(&g, W))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, 64);
            let mut blocks = body(&c, ctx, pkg);
            for b in blocks.iter_mut() {
                if let Block::Para(v) = b {
                    *b = Block::Plain(std::mem::take(v));
                }
            }
            row.push(blocks);
            for _ in 1..span {
                row.push(vec![]);
            }
        }
        cells.push(row);
    }
    // Word's "header row" look also marks the first row.
    if header_rows == 0 && cells.len() > 1 {
        let look = child(t, W, "tblPr").and_then(|p| child(&p, W, "tblLook"));
        let first = look.is_some_and(|l| {
            l.attribute((W, "firstRow")) == Some("1")
                || val(&l, W)
                    .and_then(|v| u32::from_str_radix(v, 16).ok())
                    .is_some_and(|v| v & 0x20 != 0)
        });
        if first {
            header_rows = 1;
        }
    }
    let cols = cells.iter().map(Vec::len).max().unwrap_or(0).max(1);
    for r in cells.iter_mut() {
        r.resize(cols, vec![]);
    }
    let rows = cells.split_off(header_rows.min(cells.len()));
    Block::Table(Table {
        caption: vec![],
        aligns: vec![Default::default(); cols],
        head: cells,
        rows,
    })
}

fn plain_text(p: &Node) -> String {
    let mut s = String::new();
    for n in p.descendants() {
        if is(&n, W, "t") {
            s.push_str(n.text().unwrap_or(""));
        } else if is(&n, W, "tab") && n.parent().is_some_and(|p| is(&p, W, "r")) {
            s.push('\t');
        } else if is(&n, W, "br") {
            s.push('\n');
        }
    }
    s
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) struct Fmt {
    pub(crate) b: bool,
    pub(crate) i: bool,
    pub(crate) strike: bool,
    pub(crate) u: bool,
    pub(crate) sup: bool,
    pub(crate) sub: bool,
    pub(crate) caps: bool,
    pub(crate) code: bool,
    /// Code only by its monospace font: kept as code unless it splits a word.
    pub(crate) mono: bool,
}

fn fmt_of(rpr: Option<Node>, ctx: &Ctx) -> Fmt {
    let style = rpr
        .and_then(|p| child(&p, W, "rStyle"))
        .and_then(|s| val(&s, W))
        .map(|s| ctx.styles.name(s))
        .unwrap_or_default();
    let va = rpr
        .and_then(|p| child(&p, W, "vertAlign"))
        .and_then(|v| val(&v, W));
    let u = rpr
        .and_then(|p| child(&p, W, "u"))
        .is_some_and(|u| !matches!(val(&u, W), Some("none") | None));
    let mono = rpr
        .and_then(|p| child(&p, W, "rFonts"))
        .and_then(|f| f.attribute((W, "ascii")))
        .is_some_and(|f| {
            let f = f.to_lowercase();
            ["courier", "consolas", "mono", "menlo"]
                .iter()
                .any(|m| f.contains(m))
        });
    Fmt {
        b: on(rpr, "b"),
        i: on(rpr, "i"),
        strike: on(rpr, "strike") || on(rpr, "dstrike"),
        u,
        sup: va == Some("superscript"),
        sub: va == Some("subscript"),
        caps: on(rpr, "smallCaps"),
        code: style.contains("verbatim") || style.contains("code"),
        mono,
    }
}

/// Formatted segments as nested inlines. Neighbouring segments that share a
/// format share one wrapper, so `**a** **b**` comes out as `**a b**`, and a
/// space between two segments takes only the formatting both sides have.
pub(crate) fn render(segs: Vec<(Fmt, Vec<Inline>)>) -> Vec<Inline> {
    let blank = |v: &[Inline]| {
        v.iter().all(|x| match x {
            Inline::Space | Inline::SoftBreak => true,
            Inline::Text(t) => t.trim().is_empty(),
            _ => false,
        })
    };
    let mut segs: Vec<(Fmt, Vec<Inline>)> =
        segs.into_iter().filter(|(_, v)| !v.is_empty()).collect();
    let text = |v: &[Inline]| crate::util::stringify(v);
    for k in 0..segs.len() {
        if !segs[k].0.mono {
            continue;
        }
        let t = text(&segs[k].1);
        let joins_prev = k > 0
            && text(&segs[k - 1].1).ends_with(char::is_alphanumeric)
            && t.starts_with(char::is_alphanumeric);
        let joins_next = segs.get(k + 1).is_some_and(|n| {
            t.ends_with(char::is_alphanumeric) && text(&n.1).starts_with(char::is_alphanumeric)
        });
        if !joins_prev && !joins_next && !blank(&segs[k].1) {
            segs[k].0.code = true;
        }
    }
    for k in 0..segs.len() {
        if !blank(&segs[k].1) || segs[k].0.code {
            continue;
        }
        let none = Fmt::default();
        let prev = if k > 0 { segs[k - 1].0 } else { none };
        let next = segs.get(k + 1).map(|x| x.0).unwrap_or(none);
        let f = &mut segs[k].0;
        f.b &= prev.b && next.b;
        f.i &= prev.i && next.i;
        f.strike &= prev.strike && next.strike;
        f.u &= prev.u && next.u;
        f.caps &= prev.caps && next.caps;
        f.sup &= prev.sup && next.sup;
        f.sub &= prev.sub && next.sub;
    }
    nest(&segs, 0xFF)
}

fn flag(f: &Fmt, k: usize) -> bool {
    [f.code, f.b, f.i, f.strike, f.u, f.caps, f.sup, f.sub][k]
}

/// Nest the formats still in `left` (a bit per flag), widest run outermost,
/// so `*a **b***` stays one emphasis around a strong part.
fn nest(segs: &[(Fmt, Vec<Inline>)], left: u8) -> Vec<Inline> {
    let len = |v: &[Inline]| crate::util::stringify(v).chars().count();
    // Code swallows everything inside it, so it always goes first.
    let pick = (0..8usize)
        .filter(|k| left & (1 << k) != 0)
        .max_by_key(|&k| {
            if k == 0 {
                return usize::MAX;
            }
            let mut best = 0;
            let mut run = 0;
            for (f, v) in segs {
                run = if flag(f, k) { run + len(v) } else { 0 };
                best = best.max(run);
            }
            // Ties keep the fixed order: strong outside emphasis and so on.
            best * 8 + (8 - k)
        });
    let Some(k) = pick else {
        return normalize(segs.iter().flat_map(|(_, v)| v.clone()).collect());
    };
    let rest = left & !(1 << k);
    let mut out = vec![];
    let mut i = 0;
    while i < segs.len() {
        let on = flag(&segs[i].0, k);
        let mut j = i;
        while j < segs.len() && flag(&segs[j].0, k) == on {
            j += 1;
        }
        let mut inner = nest(&segs[i..j], rest);
        if !on {
            out.extend(inner);
        } else {
            // Spaces at the edges go outside the wrapper.
            let lead = matches!(inner.first(), Some(Inline::Space)) && k != 0;
            let trail = inner.len() > 1 && matches!(inner.last(), Some(Inline::Space)) && k != 0;
            if lead {
                inner.remove(0);
                out.push(Inline::Space);
            }
            if trail {
                inner.pop();
            }
            out.push(match k {
                0 => Inline::Code(crate::util::stringify(&inner)),
                1 => Inline::Strong(inner),
                2 => Inline::Emph(inner),
                3 => Inline::Strike(inner),
                4 => Inline::Underline(inner),
                5 => Inline::SmallCaps(inner),
                6 => Inline::Super(inner),
                _ => Inline::Sub(inner),
            });
            if trail {
                out.push(Inline::Space);
            }
        }
        i = j;
    }
    out
}

/// The inline content of a paragraph (or hyperlink, field, smart tag, ...).
struct Field {
    instr: String,
    in_instr: bool,
    /// Where the link's content starts in the segments, and its target.
    link: Option<(usize, String)>,
}

/// The target of a `HYPERLINK "url" \l "anchor"` field instruction.
fn hyperlink(instr: &str) -> Option<String> {
    let mut words = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    for ch in instr.trim().chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    if !words.first()?.eq_ignore_ascii_case("HYPERLINK") {
        return None;
    }
    let mut url = String::new();
    let mut anchor = None;
    let mut k = 1;
    while k < words.len() {
        match words[k].as_str() {
            "\\l" => {
                anchor = words.get(k + 1).cloned();
                k += 2;
            }
            "\\m" | "\\n" => k += 1,
            w if w.starts_with('\\') => k += 2,
            w => {
                if url.is_empty() {
                    url = w.to_string();
                }
                k += 1;
            }
        }
    }
    match anchor {
        Some(a) => Some(format!("{url}#{a}")),
        None => (!url.is_empty()).then_some(url),
    }
}

fn inlines(p: &Node, ctx: &Ctx) -> Vec<Inline> {
    // Runs with the same formatting are merged before wrapping, so a word
    // split over several runs stays one emphasis.
    let mut segs: Vec<(Fmt, Vec<Inline>)> = vec![];
    let push = |segs: &mut Vec<(Fmt, Vec<Inline>)>, f: Fmt, v: Vec<Inline>| match segs.last_mut() {
        Some((lf, lv)) if *lf == f => lv.extend(v),
        _ => segs.push((f, v)),
    };
    // Field codes: text between fldChar begin and separate is the
    // instruction; a HYPERLINK field's result becomes a link.
    let mut fields: Vec<Field> = vec![];
    for c in p.children().filter(|c| c.is_element()) {
        if is(&c, W, "r") {
            let f = fmt_of(child(&c, W, "rPr"), ctx);
            let mut v = vec![];
            for e in c.children().filter(|e| e.is_element()) {
                if is(&e, W, "fldChar") {
                    match e.attribute((W, "fldCharType")) {
                        Some("begin") => fields.push(Field {
                            instr: String::new(),
                            in_instr: true,
                            link: None,
                        }),
                        Some("separate") => {
                            if let Some(top) = fields.last_mut() {
                                top.in_instr = false;
                                if let Some(url) = hyperlink(&top.instr) {
                                    push(&mut segs, f, std::mem::take(&mut v));
                                    segs.push((Fmt::default(), vec![]));
                                    top.link = Some((segs.len() - 1, url));
                                }
                            }
                        }
                        Some("end") => {
                            if let Some(Field {
                                link: Some((start, url)),
                                ..
                            }) = fields.pop()
                            {
                                push(&mut segs, f, std::mem::take(&mut v));
                                let start = start.min(segs.len());
                                let content = trim(render(segs.drain(start..).collect()));
                                push(
                                    &mut segs,
                                    Fmt::default(),
                                    vec![Inline::Link {
                                        url,
                                        title: String::new(),
                                        content,
                                    }],
                                );
                            }
                        }
                        _ => {}
                    }
                } else if fields.last().is_some_and(|t| t.in_instr) {
                    if is(&e, W, "instrText") {
                        if let Some(top) = fields.last_mut() {
                            top.instr.push_str(e.text().unwrap_or(""));
                        }
                    }
                    continue;
                } else if is(&e, W, "t") {
                    v.push(Inline::Text(e.text().unwrap_or("").to_string()));
                } else if is(&e, W, "tab") {
                    v.push(Inline::Text("\t".into()));
                } else if is(&e, W, "br") || is(&e, W, "cr") {
                    if e.attribute((W, "type")) != Some("page") {
                        v.push(Inline::LineBreak);
                    }
                } else if is(&e, W, "noBreakHyphen") {
                    v.push(Inline::Text("\u{2011}".into()));
                } else if is(&e, W, "sym") {
                    if let Some(ch) = e
                        .attribute((W, "char"))
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .and_then(|c| char::from_u32(if c >= 0xF000 { c - 0xF000 } else { c }))
                    {
                        v.push(Inline::Text(ch.to_string()));
                    }
                } else if is(&e, W, "footnoteReference") || is(&e, W, "endnoteReference") {
                    let notes = if is(&e, W, "footnoteReference") {
                        &ctx.notes
                    } else {
                        &ctx.endnotes
                    };
                    if let Some(n) = e.attribute((W, "id")).and_then(|id| notes.get(id)) {
                        push(&mut segs, f, std::mem::take(&mut v));
                        push(&mut segs, Fmt::default(), vec![Inline::Note(n.clone())]);
                    }
                } else if is(&e, W, "drawing") || e.tag_name().name() == "pict" {
                    if let Some(img) = image(&e, ctx) {
                        push(&mut segs, f, std::mem::take(&mut v));
                        push(&mut segs, Fmt::default(), vec![img]);
                    }
                } else if e.tag_name().name() == "AlternateContent" {
                    // Prefer the fallback picture of a shape.
                    if let Some(img) = e
                        .descendants()
                        .find(|d| is(d, W, "drawing"))
                        .and_then(|d| image(&d, ctx))
                    {
                        push(&mut segs, f, std::mem::take(&mut v));
                        push(&mut segs, Fmt::default(), vec![img]);
                    }
                }
            }
            if f.code {
                // Keep spacing inside code exactly.
                let text = crate::util::stringify(&v);
                if !text.is_empty() {
                    match segs.last_mut() {
                        Some((lf, lv)) if *lf == f => {
                            if let Some(Inline::Text(t)) = lv.last_mut() {
                                t.push_str(&text);
                            } else {
                                lv.push(Inline::Text(text));
                            }
                        }
                        _ => segs.push((f, vec![Inline::Text(text)])),
                    }
                }
            } else {
                push(&mut segs, f, v);
            }
        } else if is(&c, W, "hyperlink") {
            let url = match (
                c.attribute((R, "id")).and_then(|id| ctx.rels.get(id)),
                c.attribute((W, "anchor")),
            ) {
                (Some(u), Some(a)) => format!("{u}#{a}"),
                (Some(u), None) => u.clone(),
                (None, Some(a)) => format!("#{a}"),
                (None, None) => String::new(),
            };
            let content = normalize(inlines(&c, ctx));
            let link = if url.is_empty() {
                content
            } else {
                vec![Inline::Link {
                    url,
                    title: String::new(),
                    content,
                }]
            };
            push(&mut segs, Fmt::default(), link);
        } else if let Some(url) = is(&c, W, "fldSimple")
            .then(|| c.attribute((W, "instr")))
            .flatten()
            .and_then(hyperlink)
        {
            let content = trim(normalize(inlines(&c, ctx)));
            push(
                &mut segs,
                Fmt::default(),
                vec![Inline::Link {
                    url,
                    title: String::new(),
                    content,
                }],
            );
        } else if is(&c, W, "fldSimple")
            || is(&c, W, "smartTag")
            || is(&c, W, "ins")
            || is(&c, W, "customXml")
            || is(&c, W, "sdt")
        {
            let inner = match child(&c, W, "sdtContent") {
                Some(sc) => inlines(&sc, ctx),
                None => inlines(&c, ctx),
            };
            push(&mut segs, Fmt::default(), inner);
        } else if is(&c, M, "oMathPara") {
            for m in c.children().filter(|m| is(m, M, "oMath")) {
                push(
                    &mut segs,
                    Fmt::default(),
                    vec![Inline::Math {
                        display: true,
                        tex: omml::to_tex(&m),
                    }],
                );
            }
        } else if is(&c, M, "oMath") {
            push(
                &mut segs,
                Fmt::default(),
                vec![Inline::Math {
                    display: false,
                    tex: omml::to_tex(&c),
                }],
            );
        }
    }
    render(segs)
}

fn image(d: &Node, ctx: &Ctx) -> Option<Inline> {
    let blip = d
        .descendants()
        .find(|n| is(n, A, "blip"))
        .and_then(|b| b.attribute((R, "embed")))
        .or_else(|| {
            d.descendants()
                .find(|n| n.tag_name().name() == "imagedata")
                .and_then(|i| i.attribute((R, "id")))
        })?;
    let url = ctx.media.get(blip)?.clone();
    let pr = d.descendants().find(|n| is(n, WP, "docPr"));
    let descr = pr
        .and_then(|p| p.attribute("descr"))
        .filter(|s| !s.is_empty());
    let title = pr
        .and_then(|p| p.attribute("title"))
        .filter(|s| !s.is_empty());
    let (alt, title) = match (descr, title) {
        (Some(d), t) => (d, t.unwrap_or("")),
        (None, Some(t)) => (t, ""),
        (None, None) => ("", ""),
    };
    Some(Inline::Image {
        url,
        title: title.to_string(),
        alt: normalize(vec![Inline::Text(alt.to_string())]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, Writer};
    use std::io::Write;

    fn package(document: &str, numbering: Option<&str>) -> Vec<u8> {
        let mut out = std::io::Cursor::new(vec![]);
        let mut z = zip::ZipWriter::new(&mut out);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("word/document.xml", o).unwrap();
        write!(z, r#"<w:document xmlns:w="{W}" xmlns:m="{M}" xmlns:r="{R}"><w:body>{document}</w:body></w:document>"#).unwrap();
        if let Some(n) = numbering {
            z.start_file("word/numbering.xml", o).unwrap();
            write!(z, r#"<w:numbering xmlns:w="{W}">{n}</w:numbering>"#).unwrap();
        }
        z.finish().unwrap();
        out.into_inner()
    }

    fn md(doc: &Doc) -> String {
        crate::write_text(doc, Writer::Markdown, &Options::default())
    }

    #[test]
    fn round_trips_our_own_writer() {
        let src = "# Title here\n\nSome *emphasis*, **strong** and `code`, a [link](https://example.com).\n\n\
                   - one\n- two\n  - nested\n\n3. three\n4. four\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n\
                   Math $x^{2}$ and a note.[^1]\n\n[^1]: The note.\n";
        let doc = crate::read(src.as_bytes(), crate::Reader::Markdown).unwrap();
        let bytes = crate::write(&doc, Writer::Docx, &Options::default());
        let back = md(&read(&bytes).unwrap());
        for want in [
            "# Title here",
            "Some *emphasis*, **strong** and `code`, a [link](https://example.com).",
            "- one\n- two\n  - nested",
            "3. three\n4. four",
            "| a | b |",
            "$x^{2}$",
            "[^1]: The note.",
        ] {
            assert!(back.contains(want), "missing {want:?} in\n{back}");
        }
    }

    #[test]
    fn field_hyperlinks_and_heading_anchors() {
        let doc = package(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:bookmarkStart w:id="0" w:name="_Toc1"/><w:r><w:t>Intro</w:t></w:r></w:p>
            <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> HYPERLINK "https://example.com/a" </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>site</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:t xml:space="preserve"> and </w:t></w:r><w:hyperlink w:anchor="_Toc1"><w:r><w:t>back</w:t></w:r></w:hyperlink></w:p>"#,
            None,
        );
        let out = md(&read(&doc).unwrap());
        assert!(
            out.contains("[site](https://example.com/a) and [back](#intro)"),
            "{out}"
        );
    }

    #[test]
    fn hyperlink_instructions() {
        assert_eq!(
            hyperlink(r#"HYPERLINK "https://a.b/c""#).as_deref(),
            Some("https://a.b/c")
        );
        assert_eq!(
            hyperlink(r#" HYPERLINK \l "_Toc42" \h "#).as_deref(),
            Some("#_Toc42")
        );
        assert_eq!(
            hyperlink(r#"HYPERLINK "x.html" \o "tip" \l "s""#).as_deref(),
            Some("x.html#s")
        );
        assert_eq!(hyperlink("PAGEREF _Toc1 \\h"), None);
    }

    #[test]
    fn lists_by_abstract_numbering_and_continuing_counts() {
        // LibreOffice style: a new numId for items of one list; a blank
        // Symbol-font marker for a continuation paragraph.
        let numbering = r#"
            <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>
            <w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="&#xF020;"/></w:lvl></w:abstractNum>
            <w:num w:numId="5"><w:abstractNumId w:val="1"/></w:num>
            <w:num w:numId="6"><w:abstractNumId w:val="1"/></w:num>
            <w:num w:numId="7"><w:abstractNumId w:val="2"/></w:num>"#;
        let item = |id: &str, t: &str| {
            format!(
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{id}"/></w:numPr></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#
            )
        };
        let body = [
            item("5", "one"),
            item("6", "two"),
            item("7", "more of two"),
            "<w:p><w:r><w:t>Between.</w:t></w:r></w:p>".to_string(),
            item("5", "three"),
        ]
        .concat();
        let out = md(&read(&package(&body, Some(numbering))).unwrap());
        assert!(out.contains("1. one\n\n2. two\n\n   more of two"), "{out}");
        assert!(out.contains("Between.\n\n3. three"), "{out}");
    }

    #[test]
    fn drop_caps_join_their_paragraph() {
        let doc = package(
            r#"<w:p><w:pPr><w:framePr w:dropCap="drop"/></w:pPr><w:r><w:t>D</w:t></w:r></w:p><w:p><w:r><w:t>rop cap.</w:t></w:r></w:p>"#,
            None,
        );
        assert_eq!(md(&read(&doc).unwrap()).trim(), "Drop cap.");
    }

    #[test]
    fn rejects_non_docx_and_deep_nesting() {
        assert!(read(b"not a zip").is_err());
        let deep = format!(
            "{}<w:p/>{}",
            "<w:sdt><w:sdtContent>".repeat(5000),
            "</w:sdtContent></w:sdt>".repeat(5000)
        );
        assert!(read(&package(&deep, None)).is_err());
    }
}

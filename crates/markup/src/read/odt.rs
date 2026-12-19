//! OpenDocument Text (ODT): headings, paragraph and text styles (also
//! LibreOffice's automatic ones), lists, tables, notes, links, images (as
//! `data:` URLs) and formula objects (MathML, read as TeX).

use super::mathml;
use crate::util::{normalize, trim};
use crate::{Block, Doc, Error, Inline, ListItem, ListKind, Meta, Table};
use base64::Engine;
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::io::Read;

const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
const FO: &str = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0";
const TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const SVG: &str = "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0";
const DC: &str = "http://purl.org/dc/elements/1.1/";

/// Largest part we read from the package, so a zip bomb cannot exhaust memory.
const MAX_PART: u64 = 64 * 1024 * 1024;
/// Deepest element nesting we accept in a part; the reader recurses.
const MAX_XML_DEPTH: usize = 128;

fn is(n: &Node, ns: &str, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(ns)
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

fn parse(s: &str) -> Result<Document<'_>, Error> {
    let d = Document::parse(s).map_err(|e| Error::Input(format!("broken ODT: {e}")))?;
    let mut depth: Vec<u16> = vec![0; d.descendants().count() + 1];
    for n in d.descendants() {
        let k = match n.parent() {
            Some(p) => depth.get(p.id().get_usize()).copied().unwrap_or(0) + 1,
            None => 0,
        };
        if usize::from(k) > MAX_XML_DEPTH {
            return Err(Error::Input(
                "broken ODT: elements nested too deeply".into(),
            ));
        }
        if let Some(slot) = depth.get_mut(n.id().get_usize()) {
            *slot = k;
        }
    }
    Ok(d)
}

use super::docx::{render, Fmt};

#[derive(Default, Clone)]
struct Style {
    parent: Option<String>,
    /// Display name, lower case ("heading 1", "quotations", ...).
    name: String,
    fmt: Fmt,
    /// Which of `fmt`'s flags this style sets (on or off).
    set: Fmt,
    outline: Option<u8>,
    /// Defined among a part's automatic styles (direct formatting).
    automatic: bool,
}

#[derive(Default)]
struct Ctx {
    styles: HashMap<String, Style>,
    /// List style name to per-level (numbered, start, no visible marker).
    lists: HashMap<String, Vec<(bool, u64, bool)>>,
    /// Items counted so far per list id, for lists that continue another.
    counts: std::cell::RefCell<HashMap<String, u64>>,
    media: HashMap<String, String>,
    formulas: HashMap<String, String>,
}

impl Ctx {
    /// The style's display name, following parents to a named style.
    fn chain<'a>(&'a self, name: &str) -> Vec<&'a Style> {
        let mut out = vec![];
        let mut cur = Some(name.to_string());
        while let Some(c) = cur {
            if out.len() > 16 {
                break;
            }
            let Some(s) = self.styles.get(&c) else { break };
            out.push(s);
            cur = s.parent.clone();
        }
        out
    }

    fn fmt(&self, name: &str) -> Fmt {
        self.fmt_set(name).0
    }

    /// A style's formatting and which flags it sets at all.
    fn fmt_set(&self, name: &str) -> (Fmt, Fmt) {
        let mut f = Fmt::default();
        let mut set = Fmt::default();
        for s in self.chain(name) {
            macro_rules! take {
                ($($k:ident),*) => {$(
                    if !set.$k && s.set.$k {
                        set.$k = true;
                        f.$k = s.fmt.$k;
                    }
                )*};
            }
            take!(b, i, u, strike, sup, sub, caps, code);
        }
        (f, set)
    }

    fn kind(&self, name: &str) -> Kind {
        let mut names: Vec<String> = self.chain(name).iter().map(|s| s.name.clone()).collect();
        if names.is_empty() {
            // Pandoc refers to styles it never defines.
            names.push(name.replace("_20_", " ").to_lowercase());
        }
        for n in names {
            let k = match n.as_str() {
                "title" => Kind::Title,
                "subtitle" => Kind::Subtitle,
                "author" => Kind::Author,
                "date" => Kind::Date,
                "quotations" | "quote" | "block text" => Kind::Quote,
                n if n.starts_with("definition term") => Kind::Term,
                n if n.starts_with("definition definition") || n == "definition" => {
                    Kind::Definition
                }
                "preformatted text" | "source code" | "source text" | "code" => Kind::Code,
                "horizontal line" => Kind::Rule,
                _ => continue,
            };
            return k;
        }
        Kind::Body
    }

    fn outline(&self, name: &str) -> Option<u8> {
        self.chain(name).iter().find_map(|s| {
            s.outline.or_else(|| {
                s.name
                    .strip_prefix("heading ")
                    .and_then(|n| n.trim().parse().ok())
            })
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Body,
    Title,
    Subtitle,
    Author,
    Date,
    Quote,
    Term,
    Definition,
    Code,
    Rule,
}

pub fn read(input: &[u8]) -> Result<Doc, Error> {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(input.to_vec()))
        .map_err(|e| Error::Input(format!("not an ODT file: {e}")))?;
    let mut pkg = Package { zip };
    let content = pkg
        .text("content.xml")
        .ok_or_else(|| Error::Input("not an ODT file: content.xml is missing".into()))?;
    let mut ctx = Ctx::default();
    if let Some(s) = pkg.text("styles.xml") {
        if let Ok(d) = parse(&s) {
            styles(&d, &mut ctx);
        }
    }
    let d = parse(&content)?;
    styles(&d, &mut ctx);
    // Pictures and formula objects the document refers to.
    for n in d.descendants() {
        if is(&n, DRAW, "image") {
            if let Some(href) = n.attribute((XLINK, "href")) {
                if ctx.media.contains_key(href) || href.contains(':') {
                    continue;
                }
                let path = href.trim_start_matches("./");
                if let Some(bytes) = pkg.part(path) {
                    if let Some(mime) = mime_of(path, &bytes) {
                        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                        ctx.media
                            .insert(href.into(), format!("data:{mime};base64,{b64}"));
                    }
                }
            }
        } else if is(&n, DRAW, "object") {
            if let Some(href) = n.attribute((XLINK, "href")) {
                let dir = href.trim_start_matches("./").trim_end_matches('/');
                if let Some(s) = pkg.text(&format!("{dir}/content.xml")) {
                    if let Ok(m) = parse(&s) {
                        if m.root_element().tag_name().name() == "math" {
                            ctx.formulas
                                .insert(href.into(), mathml::to_tex(&m.root_element()));
                        }
                    }
                }
            }
        }
    }
    let mut meta = Meta::default();
    let root = d.root_element();
    let text = root
        .descendants()
        .find(|n| is(n, OFFICE, "text"))
        .ok_or_else(|| Error::Input("not a text document (ODT)".into()))?;
    let mut blocks = body(&text, &ctx, 0);
    // Title, author and date paragraphs become metadata.
    blocks.retain_mut(|b| match b {
        Block::Div {
            class,
            blocks: inner,
        } if class.starts_with("meta-") => {
            let content = match inner.first() {
                Some(Block::Para(v) | Block::Plain(v)) => v.clone(),
                _ => return true,
            };
            match class.as_str() {
                "meta-title" if meta.title.is_none() => meta.title = Some(content),
                "meta-author" => meta.authors.push(content),
                "meta-date" if meta.date.is_none() => meta.date = Some(content),
                _ => {
                    *b = Block::Para(content);
                    return true;
                }
            }
            false
        }
        _ => true,
    });
    if meta.title.is_none() {
        if let Some(t) = pkg.text("meta.xml").and_then(|s| {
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
    crate::util::assign_ids(&mut blocks);
    Ok(Doc { meta, blocks })
}

fn mime_of(path: &str, bytes: &[u8]) -> Option<&'static str> {
    let ext = path.rsplit('.').next().map(|e| e.to_ascii_lowercase());
    Some(match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        _ if bytes.starts_with(b"\x89PNG") => "image/png",
        _ if bytes.starts_with(b"\xFF\xD8") => "image/jpeg",
        _ => return None,
    })
}

fn styles(d: &Document, ctx: &mut Ctx) {
    for st in d.descendants().filter(|n| is(n, STYLE, "style")) {
        let Some(name) = st.attribute((STYLE, "name")) else {
            continue;
        };
        let display = st
            .attribute((STYLE, "display-name"))
            .map(str::to_string)
            .unwrap_or_else(|| name.replace("_20_", " "))
            .to_lowercase();
        let mut s = Style {
            parent: st
                .attribute((STYLE, "parent-style-name"))
                .map(str::to_string),
            name: display,
            outline: st
                .attribute((STYLE, "default-outline-level"))
                .and_then(|v| v.parse().ok()),
            automatic: st
                .parent()
                .is_some_and(|p| is(&p, OFFICE, "automatic-styles")),
            ..Default::default()
        };
        if let Some(tp) = st.children().find(|c| is(c, STYLE, "text-properties")) {
            if let Some(w) = tp.attribute((FO, "font-weight")) {
                s.set.b = true;
                s.fmt.b = w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600);
            }
            if let Some(v) = tp.attribute((FO, "font-style")) {
                s.set.i = true;
                s.fmt.i = v == "italic" || v == "oblique";
            }
            if let Some(v) = tp.attribute((STYLE, "text-underline-style")) {
                s.set.u = true;
                s.fmt.u = v != "none";
            }
            if let Some(v) = tp.attribute((STYLE, "text-line-through-style")) {
                s.set.strike = true;
                s.fmt.strike = v != "none";
            }
            if let Some(v) = tp.attribute((STYLE, "text-position")) {
                s.set.sup = true;
                s.set.sub = true;
                let first = v.split_whitespace().next().unwrap_or("");
                let pct = first.trim_end_matches('%').parse::<f32>().unwrap_or(0.0);
                s.fmt.sup = first == "super" || pct > 0.0;
                s.fmt.sub = first == "sub" || pct < 0.0;
            }
            if let Some(v) = tp.attribute((FO, "font-variant")) {
                s.set.caps = true;
                s.fmt.caps = v == "small-caps";
            }
            if let Some(f) = tp.attribute((STYLE, "font-name")) {
                let f = f.to_lowercase();
                if ["mono", "courier", "consolas", "menlo"]
                    .iter()
                    .any(|m| f.contains(m))
                {
                    s.set.code = true;
                    s.fmt.code = true;
                }
            }
        }
        if s.name == "source text" {
            s.set.code = true;
            s.fmt.code = true;
        }
        ctx.styles.insert(name.into(), s);
    }
    for ls in d.descendants().filter(|n| is(n, TEXT, "list-style")) {
        let Some(name) = ls.attribute((STYLE, "name")) else {
            continue;
        };
        let mut levels = vec![(false, 1, false); 10];
        for l in ls.children().filter(|c| c.is_element()) {
            let k: usize = l
                .attribute((TEXT, "level"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(1);
            if !(1..=10).contains(&k) {
                continue;
            }
            let numbered = l.tag_name().name() == "list-level-style-number"
                && l.attribute((STYLE, "num-format"))
                    .is_some_and(|f| !f.is_empty());
            let start = l
                .attribute((TEXT, "start-value"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(1);
            let blank = l.tag_name().name() == "list-level-style-bullet"
                && l.attribute((TEXT, "bullet-char"))
                    .is_none_or(|b| b.chars().all(|c| c.is_whitespace() || c == '\u{F020}'));
            levels[k - 1] = (numbered, start, blank);
        }
        ctx.lists.insert(name.into(), levels);
    }
}

fn style_of<'a>(n: &Node<'a, '_>) -> &'a str {
    n.attribute((TEXT, "style-name")).unwrap_or("")
}

fn body(n: &Node, ctx: &Ctx, depth: usize) -> Vec<Block> {
    let mut out = vec![];
    let mut code: Vec<String> = vec![];
    let mut quote: Vec<Block> = vec![];
    let mut defs: Vec<(Vec<Inline>, Vec<Vec<Block>>)> = vec![];
    let flush = |out: &mut Vec<Block>,
                 code: &mut Vec<String>,
                 quote: &mut Vec<Block>,
                 defs: &mut Vec<(Vec<Inline>, Vec<Vec<Block>>)>| {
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
        if is(&c, TEXT, "h") {
            flush(&mut out, &mut code, &mut quote, &mut defs);
            let level = c
                .attribute((TEXT, "outline-level"))
                .and_then(|v| v.parse::<u8>().ok())
                .or_else(|| ctx.outline(style_of(&c)))
                .unwrap_or(1)
                .clamp(1, 6);
            let content = trim(inlines(&c, ctx, 0));
            if !content.is_empty() {
                out.push(Block::Heading {
                    level,
                    id: String::new(),
                    content,
                });
            }
        } else if is(&c, TEXT, "p") {
            let kind = ctx.kind(style_of(&c));
            if kind == Kind::Code {
                if !quote.is_empty() || !defs.is_empty() {
                    flush(&mut out, &mut vec![], &mut quote, &mut defs);
                }
                code.push(plain(&c));
                continue;
            }
            if !code.is_empty() {
                flush(&mut out, &mut code, &mut vec![], &mut vec![]);
            }
            let mut content = trim(inlines(&c, ctx, 0));
            // Direct formatting of a whole paragraph (an automatic style).
            if kind == Kind::Body && ctx.styles.get(style_of(&c)).is_some_and(|s| s.automatic) {
                content = wrap(content, ctx.fmt(style_of(&c)));
            }
            // A formula alone in its paragraph is display math.
            if let [Inline::Math { display, .. }] = content.as_mut_slice() {
                *display = true;
            }
            if kind == Kind::Rule && content.is_empty() {
                flush(&mut out, &mut code, &mut quote, &mut defs);
                out.push(Block::Rule);
                continue;
            }
            let only_image = matches!(content.as_slice(), [Inline::Image { .. }]);
            if content.is_empty() && !only_image {
                continue;
            }
            match kind {
                Kind::Quote => {
                    if !defs.is_empty() {
                        out.push(Block::Definitions(std::mem::take(&mut defs)));
                    }
                    quote.push(Block::Para(content));
                    continue;
                }
                Kind::Term => {
                    if !quote.is_empty() {
                        out.push(Block::Quote(std::mem::take(&mut quote)));
                    }
                    defs.push((content, vec![]));
                    continue;
                }
                Kind::Definition if !defs.is_empty() => {
                    if let Some(last) = defs.last_mut() {
                        last.1.push(vec![Block::Para(content)]);
                    }
                    continue;
                }
                _ => {}
            }
            flush(&mut out, &mut code, &mut quote, &mut defs);
            let meta = |class: &str, content| Block::Div {
                class: class.into(),
                blocks: vec![Block::Para(content)],
            };
            out.push(match kind {
                Kind::Title => meta("meta-title", content),
                Kind::Author => meta("meta-author", content),
                Kind::Date => meta("meta-date", content),
                Kind::Subtitle => Block::Para(vec![Inline::Emph(content)]),
                _ => Block::Para(content),
            });
        } else if is(&c, TEXT, "list") {
            flush(&mut out, &mut code, &mut quote, &mut defs);
            if depth >= crate::MAX_NESTING {
                out.extend(
                    c.descendants()
                        .filter(|p| is(p, TEXT, "p"))
                        .map(|p| Block::Para(trim(inlines(&p, ctx, 0)))),
                );
                continue;
            }
            let style = c.attribute((TEXT, "style-name"));
            let blank = style
                .and_then(|n| ctx.lists.get(n))
                .is_some_and(|lv| lv[0].2);
            let block = list(&c, ctx, None, 1, depth + 1);
            match (out.last_mut(), block) {
                // Items with no marker are later paragraphs of the item before.
                (
                    Some(Block::List {
                        items: prev, tight, ..
                    }),
                    Block::List { items, .. },
                ) if blank => {
                    if let Some(last) = prev.last_mut() {
                        for it in items {
                            for b in it.blocks {
                                last.blocks.push(match b {
                                    Block::Plain(v) => Block::Para(v),
                                    b => b,
                                });
                            }
                        }
                        *tight = false;
                        loosen(prev);
                    }
                }
                // A list continuing the one just before joins it.
                (
                    Some(Block::List {
                        kind: ListKind::Ordered(_),
                        items: prev,
                        tight,
                        ..
                    }),
                    Block::List {
                        kind: ListKind::Ordered(_),
                        items,
                        tight: t2,
                    },
                ) if c.attribute((TEXT, "continue-list")).is_some()
                    || c.attribute((TEXT, "continue-numbering")) == Some("true") =>
                {
                    prev.extend(items);
                    if !(*tight && t2) {
                        *tight = false;
                        loosen(prev);
                    }
                }
                (_, block) => out.push(block),
            }
        } else if is(&c, TABLE, "table") {
            flush(&mut out, &mut code, &mut quote, &mut defs);
            if depth >= crate::MAX_NESTING {
                continue;
            }
            out.push(table(&c, ctx, depth + 1));
        } else if is(&c, TEXT, "section")
            || is(&c, TEXT, "index-body")
            || is(&c, TEXT, "table-of-content")
        {
            flush(&mut out, &mut code, &mut quote, &mut defs);
            if depth < crate::MAX_NESTING {
                out.extend(body(&c, ctx, depth + 1));
            }
        }
    }
    flush(&mut out, &mut code, &mut quote, &mut defs);
    out
}

fn list(l: &Node, ctx: &Ctx, inherited: Option<&str>, level: usize, depth: usize) -> Block {
    let name = l.attribute((TEXT, "style-name")).or(inherited);
    let (numbered, start, _) = name
        .and_then(|n| ctx.lists.get(n))
        .and_then(|lv| lv.get(level.saturating_sub(1).min(9)).copied())
        .unwrap_or((false, 1, false));
    let mut items = vec![];
    let mut first_start = None;
    for it in l
        .children()
        .filter(|c| is(c, TEXT, "list-item") || is(c, TEXT, "list-header"))
    {
        if first_start.is_none() {
            first_start = it
                .attribute((TEXT, "start-value"))
                .and_then(|v| v.parse().ok());
        }
        let mut blocks = vec![];
        for c in it.children().filter(|c| c.is_element()) {
            if is(&c, TEXT, "list") {
                if depth < crate::MAX_NESTING {
                    blocks.push(list(&c, ctx, name, level + 1, depth + 1));
                }
            } else {
                // Paragraphs, headings and tables inside an item.
                blocks.extend(body_one(&c, ctx, depth));
            }
        }
        // A task marker written as ☐/☒.
        let mut task = None;
        if let Some(Block::Para(v)) = blocks.first_mut() {
            if let Some(Inline::Text(t)) = v.first_mut() {
                if t.starts_with('☐') || t.starts_with('☒') {
                    task = Some(t.starts_with('☒'));
                    *t = t.trim_start_matches(['☐', '☒']).to_string();
                    if t.is_empty() {
                        v.remove(0);
                    }
                    *v = trim(normalize(std::mem::take(v)));
                }
            }
        }
        items.push(ListItem { task, blocks });
    }
    let tight = items.iter().all(|it| {
        it.blocks
            .iter()
            .filter(|b| !matches!(b, Block::List { .. }))
            .count()
            <= 1
    });
    if tight {
        for it in items.iter_mut() {
            for b in it.blocks.iter_mut() {
                if let Block::Para(v) = b {
                    *b = Block::Plain(std::mem::take(v));
                }
            }
        }
    }
    let kind = if numbered {
        // A list that continues another goes on counting from it.
        let mut counts = ctx.counts.borrow_mut();
        let from = l
            .attribute((TEXT, "continue-list"))
            .and_then(|id| counts.get(id).copied());
        let n = first_start.or(from.map(|c| c + 1)).unwrap_or(start);
        if let Some(id) = l.attribute(("http://www.w3.org/XML/1998/namespace", "id")) {
            counts.insert(id.to_string(), n + items.len() as u64 - 1);
        }
        if let Some(id) = l.attribute((TEXT, "continue-list")) {
            counts.insert(id.to_string(), n + items.len() as u64 - 1);
        }
        ListKind::Ordered(n)
    } else {
        ListKind::Bullet
    };
    Block::List { kind, tight, items }
}

fn loosen(items: &mut [ListItem]) {
    for it in items {
        for b in it.blocks.iter_mut() {
            if let Block::Plain(v) = b {
                *b = Block::Para(std::mem::take(v));
            }
        }
    }
}

/// The blocks of one element as it appears inside a list item or cell.
fn body_one(c: &Node, ctx: &Ctx, depth: usize) -> Vec<Block> {
    // Reuse `body` on a parent that holds only this element: walk it through
    // a filtered view instead of copying the tree.
    let mut out = vec![];
    if is(c, TEXT, "p") || is(c, TEXT, "h") {
        let kind = ctx.kind(style_of(c));
        if kind == Kind::Code {
            out.push(Block::Code {
                lang: String::new(),
                text: plain(c),
            });
            return out;
        }
        let content = trim(inlines(c, ctx, 0));
        if content.is_empty() {
            return out;
        }
        out.push(if is(c, TEXT, "h") {
            Block::Heading {
                level: 1,
                id: String::new(),
                content,
            }
        } else {
            Block::Para(content)
        });
    } else if is(c, TABLE, "table") && depth < crate::MAX_NESTING {
        out.push(table(c, ctx, depth + 1));
    } else if is(c, TEXT, "section") && depth < crate::MAX_NESTING {
        out.extend(body(c, ctx, depth + 1));
    }
    out
}

fn table(t: &Node, ctx: &Ctx, depth: usize) -> Block {
    let mut head: Vec<Vec<Vec<Block>>> = vec![];
    let mut rows: Vec<Vec<Vec<Block>>> = vec![];
    fn collect<'a, 'i>(n: &Node<'a, 'i>, in_head: bool, out: &mut Vec<(bool, Node<'a, 'i>)>) {
        for c in n.children().filter(|c| c.is_element()) {
            if is(&c, TABLE, "table-row") {
                out.push((in_head, c));
            } else if is(&c, TABLE, "table-header-rows") {
                collect(&c, true, out);
            } else if is(&c, TABLE, "table-rows") || is(&c, TABLE, "table-row-group") {
                collect(&c, in_head, out);
            }
        }
    }
    let mut all = vec![];
    collect(t, false, &mut all);
    for (in_head, r) in all {
        let mut row = vec![];
        for c in r
            .children()
            .filter(|c| is(c, TABLE, "table-cell") || is(c, TABLE, "covered-table-cell"))
        {
            let repeat: usize = c
                .attribute((TABLE, "number-columns-repeated"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(1)
                .clamp(1, 64);
            let mut blocks: Vec<Block> = vec![];
            if is(&c, TABLE, "table-cell") {
                for e in c.children().filter(|e| e.is_element()) {
                    if is(&e, TEXT, "list") && depth < crate::MAX_NESTING {
                        blocks.push(list(&e, ctx, None, 1, depth + 1));
                    } else {
                        blocks.extend(body_one(&e, ctx, depth));
                    }
                }
            }
            for b in blocks.iter_mut() {
                if let Block::Para(v) = b {
                    *b = Block::Plain(std::mem::take(v));
                }
            }
            for _ in 0..repeat {
                row.push(blocks.clone());
            }
        }
        // LibreOffice pads rows with thousands of repeated empty cells.
        while row.last().is_some_and(|c: &Vec<Block>| c.is_empty()) && row.len() > 1 {
            row.pop();
        }
        if in_head {
            head.push(row)
        } else {
            rows.push(row)
        }
    }
    let width = head
        .iter()
        .chain(rows.iter())
        .map(|r| r.len())
        .max()
        .unwrap_or(0);
    for r in head.iter_mut().chain(rows.iter_mut()) {
        r.resize(width, vec![]);
    }
    Block::Table(Table {
        caption: vec![],
        aligns: vec![Default::default(); width],
        head,
        rows,
    })
}

fn plain(p: &Node) -> String {
    let mut s = String::new();
    fn walk(n: &Node, s: &mut String) {
        for c in n.children() {
            if c.is_text() {
                s.push_str(c.text().unwrap_or(""));
            } else if is(&c, TEXT, "s") {
                let k: usize = c
                    .attribute((TEXT, "c"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1)
                    .min(1000);
                s.push_str(&" ".repeat(k));
            } else if is(&c, TEXT, "tab") {
                s.push('\t');
            } else if is(&c, TEXT, "line-break") {
                s.push('\n');
            } else if is(&c, TEXT, "note") {
            } else if c.is_element() {
                walk(&c, s);
            }
        }
    }
    walk(p, &mut s);
    s
}

fn wrap(mut v: Vec<Inline>, f: Fmt) -> Vec<Inline> {
    if f.code {
        return vec![Inline::Code(crate::util::stringify(&v))];
    }
    if v.iter()
        .all(|x| matches!(x, Inline::Space | Inline::SoftBreak))
    {
        return v;
    }
    for (on, make) in [
        (f.sub, Inline::Sub as fn(Vec<Inline>) -> Inline),
        (f.sup, Inline::Super),
        (f.caps, Inline::SmallCaps),
        (f.u, Inline::Underline),
        (f.strike, Inline::Strike),
        (f.i, Inline::Emph),
        (f.b, Inline::Strong),
    ] {
        if on {
            v = vec![make(v)];
        }
    }
    v
}

fn inlines(p: &Node, ctx: &Ctx, depth: usize) -> Vec<Inline> {
    let mut segs = vec![];
    collect(p, ctx, depth, Fmt::default(), &mut segs);
    normalize(render(segs))
}

fn push(segs: &mut Vec<(Fmt, Vec<Inline>)>, f: Fmt, i: Inline) {
    match segs.last_mut() {
        Some((lf, v)) if *lf == f => v.push(i),
        _ => segs.push((f, vec![i])),
    }
}

/// Text runs with their formatting; spans overlay their style on the
/// formatting around them.
fn collect(p: &Node, ctx: &Ctx, depth: usize, base: Fmt, segs: &mut Vec<(Fmt, Vec<Inline>)>) {
    if depth > crate::MAX_NESTING {
        push(segs, base, Inline::Text(plain(p)));
        return;
    }
    for c in p.children() {
        if c.is_text() {
            push(
                segs,
                base,
                Inline::Text(c.text().unwrap_or("").replace(['\n', '\r'], " ")),
            );
            continue;
        }
        if !c.is_element() {
            continue;
        }
        let name = c.tag_name().name();
        if c.tag_name().namespace() == Some(TEXT) {
            match name {
                "s" => {
                    let k: usize = c
                        .attribute((TEXT, "c"))
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1)
                        .min(1000);
                    push(segs, base, Inline::Text(" ".repeat(k)));
                }
                "tab" => push(segs, base, Inline::Text("\t".into())),
                "line-break" => push(segs, base, Inline::LineBreak),
                "span" => {
                    let (f, set) = ctx.fmt_set(style_of(&c));
                    let mut g = base;
                    macro_rules! over {
                        ($($k:ident),*) => {$( if set.$k { g.$k = f.$k; } )*};
                    }
                    over!(b, i, u, strike, sup, sub, caps, code);
                    collect(&c, ctx, depth + 1, g, segs);
                }
                "a" => {
                    let url = c.attribute((XLINK, "href")).unwrap_or("").to_string();
                    let content = inlines(&c, ctx, depth + 1);
                    push(
                        segs,
                        base,
                        Inline::Link {
                            url,
                            title: String::new(),
                            content,
                        },
                    );
                }
                "note" => {
                    if let Some(b) = c.children().find(|b| is(b, TEXT, "note-body")) {
                        push(
                            segs,
                            Fmt::default(),
                            Inline::Note(body(&b, ctx, crate::MAX_NESTING - 4)),
                        );
                    }
                }
                "bookmark"
                | "bookmark-start"
                | "bookmark-end"
                | "soft-page-break"
                | "reference-mark"
                | "alphabetical-index-mark"
                | "toc-mark"
                | "tracked-changes"
                | "note-citation" => {}
                _ => {
                    collect(&c, ctx, depth + 1, base, segs);
                }
            }
        } else if is(&c, DRAW, "frame") || is(&c, DRAW, "a") {
            for i in frame(&c, ctx) {
                push(segs, Fmt::default(), i);
            }
        }
    }
}

fn frame(f: &Node, ctx: &Ctx) -> Vec<Inline> {
    if let Some(obj) = f.descendants().find(|n| is(n, DRAW, "object")) {
        let href = obj.attribute((XLINK, "href")).unwrap_or("");
        let tex = ctx.formulas.get(href).cloned().or_else(|| {
            // Our writer also keeps the TeX as the frame's description.
            f.children()
                .find(|c| is(c, SVG, "desc"))
                .and_then(|d| d.text())
                .map(str::to_string)
        });
        if let Some(tex) = tex.filter(|t| !t.trim().is_empty()) {
            return vec![Inline::Math {
                display: false,
                tex,
            }];
        }
        return vec![];
    }
    if let Some(img) = f.descendants().find(|n| is(n, DRAW, "image")) {
        let href = img.attribute((XLINK, "href")).unwrap_or("");
        let url = match ctx.media.get(href) {
            Some(u) => u.clone(),
            None if href.starts_with("http://") || href.starts_with("https://") => href.to_string(),
            None => return vec![],
        };
        let title = f
            .children()
            .find(|c| is(c, SVG, "title"))
            .and_then(|t| t.text())
            .unwrap_or("");
        let alt = f
            .children()
            .find(|c| is(c, SVG, "desc"))
            .and_then(|t| t.text())
            .unwrap_or(title);
        return vec![Inline::Image {
            url,
            title: String::new(),
            alt: normalize(vec![Inline::Text(alt.to_string())]),
        }];
    }
    // A text box: its paragraphs' text.
    let mut v = vec![];
    for p in f.descendants().filter(|n| is(n, TEXT, "p")) {
        v.extend(inlines(&p, ctx, crate::MAX_NESTING));
        v.push(Inline::Space);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, Writer};
    use std::io::Write;

    fn package(styles: &str, text: &str) -> Vec<u8> {
        let mut out = std::io::Cursor::new(vec![]);
        let mut z = zip::ZipWriter::new(&mut out);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("content.xml", o).unwrap();
        write!(
            z,
            r#"<office:document-content xmlns:office="{OFFICE}" xmlns:text="{TEXT}" xmlns:style="{STYLE}" xmlns:fo="{FO}" xmlns:xlink="{XLINK}" xmlns:xml="http://www.w3.org/XML/1998/namespace"><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text>{text}</office:text></office:body></office:document-content>"#
        )
        .unwrap();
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
                   Math $x^2$ and a note.[^1]\n\n[^1]: The note.\n";
        let doc = crate::read(src.as_bytes(), crate::Reader::Markdown).unwrap();
        let bytes = crate::write(&doc, Writer::Odt, &Options::default());
        let back = md(&read(&bytes).unwrap());
        for want in [
            "# Title here",
            "Some *emphasis*, **strong** and `code`, a [link](https://example.com).",
            "- one\n- two\n  - nested",
            "3. three\n4. four",
            "| a | b |",
            "$x^2$",
            "[^1]: The note.",
        ] {
            assert!(back.contains(want), "missing {want:?} in\n{back}");
        }
    }

    #[test]
    fn libreoffice_lists_continue_and_blank_markers_are_paragraphs() {
        let styles = r#"<text:list-style style:name="N"><text:list-level-style-number text:level="1" style:num-format="1"/></text:list-style>
            <text:list-style style:name="B"><text:list-level-style-bullet text:level="1" text:bullet-char=" "/></text:list-style>
            <style:style style:name="T1" style:family="text"><style:text-properties fo:font-style="italic"/></style:style>
            <style:style style:name="T2" style:family="text"><style:text-properties fo:font-style="italic" fo:font-weight="bold"/></style:style>"#;
        let text = r#"<text:list xml:id="l1" text:style-name="N"><text:list-item><text:p>one</text:p></text:list-item><text:list-item><text:p>two</text:p></text:list-item></text:list>
            <text:list text:style-name="B"><text:list-item><text:p>more of two</text:p></text:list-item></text:list>
            <text:list text:continue-list="l1" text:style-name="N"><text:list-item><text:p>three</text:p></text:list-item></text:list>
            <text:p>Both <text:span text:style-name="T1">italic </text:span><text:span text:style-name="T2">and bold</text:span>.</text:p>"#;
        let out = md(&read(&package(styles, text)).unwrap());
        assert!(
            out.contains("1. one\n\n2. two\n\n   more of two\n\n3. three"),
            "{out}"
        );
        assert!(out.contains("Both *italic **and bold***."), "{out}");
    }

    #[test]
    fn rejects_non_odt_and_deep_nesting() {
        assert!(read(b"not a zip").is_err());
        let deep = format!(
            "{}x{}",
            "<text:span>".repeat(5000),
            "</text:span>".repeat(5000)
        );
        assert!(read(&package("", &format!("<text:p>{deep}</text:p>"))).is_err());
    }
}

//! Markdown on pulldown-cmark, in three flavors.

use crate::util::{assign_ids, normalize, trim};
use crate::{Align, Block, Doc, Inline, ListItem, ListKind, Meta, Table};
use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, HeadingLevel, MetadataBlockKind, Options, Parser, Tag, TagEnd,
};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// Pandoc's Markdown.
    Pandoc,
    Gfm,
    CommonMark,
}

fn options(flavor: Flavor) -> Options {
    let gfm = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM;
    match flavor {
        Flavor::CommonMark => Options::empty(),
        Flavor::Gfm => gfm,
        Flavor::Pandoc => {
            gfm | Options::ENABLE_SMART_PUNCTUATION
                | Options::ENABLE_HEADING_ATTRIBUTES
                | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
                | Options::ENABLE_MATH
                | Options::ENABLE_DEFINITION_LIST
                | Options::ENABLE_SUPERSCRIPT
                | Options::ENABLE_SUBSCRIPT
        }
    }
}

/// An open container while the event stream is folded into a tree.
enum Frame {
    Root(Vec<Block>),
    Para(Vec<Inline>),
    Heading(u8, String, Vec<Inline>),
    Code(String, String),
    Html(String),
    Quote(Vec<Block>),
    List(Option<u64>, Vec<ListItem>, bool),
    Item(Option<bool>, Vec<Block>, Vec<Inline>),
    Note(String, Vec<Block>),
    Definitions(Vec<(Vec<Inline>, Vec<Vec<Block>>)>),
    Term(Vec<Inline>),
    Definition(Vec<Block>, Vec<Inline>),
    Table(Table),
    Head(Vec<Vec<Vec<Block>>>),
    Row(Vec<Vec<Block>>),
    Cell(Vec<Inline>),
    Span(SpanKind, Vec<Inline>),
    Meta(String),
}

enum SpanKind {
    Emph,
    Strong,
    Strike,
    Super,
    Sub,
    Link(String, String),
    Image(String, String),
}

const NOTE_MARK: &str = "\u{0}note";

pub fn read(text: &str, flavor: Flavor) -> Doc {
    let mut stack = vec![Frame::Root(vec![])];
    let mut notes: HashMap<String, Vec<Block>> = HashMap::new();
    let mut yaml = None;
    // Starts past MAX_NESTING are dropped with their ends (their content
    // joins the innermost kept frame), so the document stays shallow enough
    // for every recursive pass and writer.
    let mut skipped = 0usize;
    for ev in Parser::new_ext(text, options(flavor)) {
        match ev {
            Event::Start(_) if stack.len() >= crate::MAX_NESTING => skipped += 1,
            Event::End(_) if skipped > 0 => skipped -= 1,
            Event::Start(tag) => stack.push(match tag {
                Tag::Paragraph => Frame::Para(vec![]),
                Tag::Heading { level, id, .. } => Frame::Heading(
                    heading_level(level),
                    id.map(|s| s.to_string()).unwrap_or_default(),
                    vec![],
                ),
                Tag::CodeBlock(kind) => Frame::Code(
                    match kind {
                        CodeBlockKind::Fenced(info) => info
                            .split(|c: char| c.is_whitespace() || c == ',')
                            .next()
                            .unwrap_or("")
                            .trim_start_matches('{')
                            .trim_start_matches('.')
                            .trim_end_matches('}')
                            .to_string(),
                        CodeBlockKind::Indented => String::new(),
                    },
                    String::new(),
                ),
                Tag::HtmlBlock => Frame::Html(String::new()),
                Tag::BlockQuote(_) => Frame::Quote(vec![]),
                Tag::List(start) => Frame::List(start, vec![], true),
                Tag::Item => Frame::Item(None, vec![], vec![]),
                Tag::FootnoteDefinition(label) => Frame::Note(label.to_string(), vec![]),
                Tag::DefinitionList => Frame::Definitions(vec![]),
                Tag::DefinitionListTitle => Frame::Term(vec![]),
                Tag::DefinitionListDefinition => Frame::Definition(vec![], vec![]),
                Tag::Table(aligns) => Frame::Table(Table {
                    aligns: aligns.iter().map(|a| align(*a)).collect(),
                    ..Default::default()
                }),
                Tag::TableHead => Frame::Head(vec![]),
                Tag::TableRow => Frame::Row(vec![]),
                Tag::TableCell => Frame::Cell(vec![]),
                Tag::Emphasis => Frame::Span(SpanKind::Emph, vec![]),
                Tag::Strong => Frame::Span(SpanKind::Strong, vec![]),
                Tag::Strikethrough => Frame::Span(SpanKind::Strike, vec![]),
                Tag::Superscript => Frame::Span(SpanKind::Super, vec![]),
                Tag::Subscript => Frame::Span(SpanKind::Sub, vec![]),
                Tag::Link {
                    dest_url, title, ..
                } => Frame::Span(
                    SpanKind::Link(dest_url.to_string(), title.to_string()),
                    vec![],
                ),
                Tag::Image {
                    dest_url, title, ..
                } => Frame::Span(
                    SpanKind::Image(dest_url.to_string(), title.to_string()),
                    vec![],
                ),
                Tag::MetadataBlock(_) => Frame::Meta(String::new()),
            }),
            Event::End(end) => {
                let frame = stack.pop().expect("balanced events");
                close(frame, end, &mut stack, &mut notes, &mut yaml);
            }
            Event::Text(t) => match stack.last_mut() {
                Some(Frame::Code(_, s) | Frame::Html(s) | Frame::Meta(s)) => s.push_str(&t),
                _ => push_inline(&mut stack, Inline::Text(t.to_string())),
            },
            Event::Code(t) => push_inline(&mut stack, Inline::Code(t.to_string())),
            Event::InlineMath(t) => push_inline(
                &mut stack,
                Inline::Math {
                    display: false,
                    tex: t.to_string(),
                },
            ),
            Event::DisplayMath(t) => push_inline(
                &mut stack,
                Inline::Math {
                    display: true,
                    tex: t.to_string(),
                },
            ),
            Event::Html(t) => match stack.last_mut() {
                Some(Frame::Html(s)) => s.push_str(&t),
                _ => push_block(
                    &mut stack,
                    Block::Raw {
                        format: "html".into(),
                        text: t.to_string(),
                    },
                ),
            },
            Event::InlineHtml(t) => push_inline(
                &mut stack,
                Inline::Raw {
                    format: "html".into(),
                    text: t.to_string(),
                },
            ),
            Event::FootnoteReference(label) => push_inline(
                &mut stack,
                Inline::Note(vec![Block::Raw {
                    format: NOTE_MARK.into(),
                    text: label.to_string(),
                }]),
            ),
            Event::SoftBreak => push_inline(&mut stack, Inline::SoftBreak),
            Event::HardBreak => push_inline(&mut stack, Inline::LineBreak),
            Event::Rule => push_block(&mut stack, Block::Rule),
            Event::TaskListMarker(done) => {
                if let Some(Frame::Item(task, ..)) = stack.last_mut() {
                    *task = Some(done);
                }
            }
        }
    }
    let mut blocks = match stack.pop() {
        Some(Frame::Root(b)) => b,
        _ => vec![],
    };
    resolve_notes(&mut blocks, &notes);
    if flavor != Flavor::CommonMark {
        assign_ids(&mut blocks);
    }
    if flavor == Flavor::Pandoc {
        // Pandoc allows `2^10^` and `H~2~O` inside words, which pulldown-cmark leaves as text.
        crate::util::walk_inlines(&mut blocks, &mut |v| {
            let old = std::mem::take(v);
            for i in old {
                match i {
                    Inline::Text(t) if t.contains('^') || t.contains('~') => v.extend(scripts(&t)),
                    other => v.push(other),
                }
            }
        });
    }
    let meta = yaml
        .map(|y: String| parse_yaml(&y, flavor))
        .unwrap_or_default();
    Doc { meta, blocks }
}

/// Split `a^b^c` and `a~b~c` (no spaces inside) into super/subscripts.
fn scripts(t: &str) -> Vec<Inline> {
    let mut out = vec![];
    let mut rest = t;
    while let Some(pos) = rest.find(['^', '~']) {
        let mark = rest.as_bytes()[pos] as char;
        let after = &rest[pos + 1..];
        match after.find(mark) {
            Some(end)
                if end > 0
                    && !after[..end].contains(char::is_whitespace)
                    && !after[..end].contains(['^', '~']) =>
            {
                if pos > 0 {
                    out.push(Inline::Text(rest[..pos].to_string()));
                }
                let inner = vec![Inline::Text(after[..end].to_string())];
                out.push(if mark == '^' {
                    Inline::Super(inner)
                } else {
                    Inline::Sub(inner)
                });
                rest = &after[end + 1..];
            }
            _ => {
                out.push(Inline::Text(rest[..pos + 1].to_string()));
                rest = after;
            }
        }
    }
    if !rest.is_empty() {
        out.push(Inline::Text(rest.to_string()));
    }
    // Neighbouring text pieces merge back into one.
    let mut merged: Vec<Inline> = vec![];
    for i in out {
        match (merged.last_mut(), i) {
            (Some(Inline::Text(a)), Inline::Text(b)) => a.push_str(&b),
            (_, i) => merged.push(i),
        }
    }
    merged
}

fn heading_level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn align(a: Alignment) -> Align {
    match a {
        Alignment::None => Align::Default,
        Alignment::Left => Align::Left,
        Alignment::Center => Align::Center,
        Alignment::Right => Align::Right,
    }
}

fn push_inline(stack: &mut [Frame], i: Inline) {
    match stack.last_mut() {
        Some(
            Frame::Para(v)
            | Frame::Heading(_, _, v)
            | Frame::Item(_, _, v)
            | Frame::Term(v)
            | Frame::Definition(_, v)
            | Frame::Cell(v)
            | Frame::Span(_, v),
        ) => v.push(i),
        Some(Frame::Code(_, s) | Frame::Html(s)) => {
            if let Inline::Text(t) = i {
                s.push_str(&t)
            }
        }
        _ => {
            // Inline content directly in a block container: wrap it.
            push_block_raw(stack, Block::Plain(vec![i]));
        }
    }
}

/// Inlines collected loosely in an item become a `Plain` block before the next block.
fn flush_loose(blocks: &mut Vec<Block>, loose: &mut Vec<Inline>) {
    if !loose.is_empty() {
        let v = trim(normalize(std::mem::take(loose)));
        if !v.is_empty() {
            blocks.push(Block::Plain(v));
        }
    }
}

fn push_block(stack: &mut [Frame], b: Block) {
    push_block_raw(stack, b)
}

fn push_block_raw(stack: &mut [Frame], b: Block) {
    match stack.last_mut() {
        Some(Frame::Root(v) | Frame::Quote(v) | Frame::Note(_, v)) => v.push(b),
        Some(Frame::Item(_, v, loose) | Frame::Definition(v, loose)) => {
            flush_loose(v, loose);
            v.push(b);
        }
        Some(Frame::Cell(v)) => {
            if let Block::Plain(i) | Block::Para(i) = b {
                v.extend(i)
            }
        }
        _ => {}
    }
}

fn close(
    frame: Frame,
    end: TagEnd,
    stack: &mut [Frame],
    notes: &mut HashMap<String, Vec<Block>>,
    yaml: &mut Option<String>,
) {
    match frame {
        Frame::Para(v) => {
            let v = trim(normalize(v));
            // A paragraph that is only display math stays a paragraph.
            push_block(stack, Block::Para(v));
        }
        Frame::Heading(level, id, v) => push_block(
            stack,
            Block::Heading {
                level,
                id,
                content: trim(normalize(v)),
            },
        ),
        Frame::Code(lang, mut text) => {
            if text.ends_with('\n') {
                text.pop();
            }
            push_block(stack, Block::Code { lang, text })
        }
        Frame::Html(text) => push_block(
            stack,
            Block::Raw {
                format: "html".into(),
                text,
            },
        ),
        Frame::Quote(b) => push_block(stack, Block::Quote(b)),
        Frame::List(start, items, tight) => {
            let kind = match start {
                Some(n) => ListKind::Ordered(n),
                None => ListKind::Bullet,
            };
            push_block(stack, Block::List { kind, tight, items });
        }
        Frame::Item(task, mut blocks, mut loose) => {
            flush_loose(&mut blocks, &mut loose);
            if let Some(Frame::List(_, items, tight)) = stack.last_mut() {
                if blocks.iter().any(|b| matches!(b, Block::Para(_))) {
                    *tight = false;
                }
                items.push(ListItem { task, blocks });
            }
        }
        Frame::Note(label, blocks) => {
            notes.insert(label, blocks);
        }
        Frame::Definitions(d) => push_block(stack, Block::Definitions(d)),
        Frame::Term(v) => {
            if let Some(Frame::Definitions(d)) = stack.last_mut() {
                d.push((trim(normalize(v)), vec![]));
            }
        }
        Frame::Definition(mut blocks, mut loose) => {
            flush_loose(&mut blocks, &mut loose);
            if let Some(Frame::Definitions(d)) = stack.last_mut() {
                match d.last_mut() {
                    Some((_, defs)) => defs.push(blocks),
                    None => d.push((vec![], vec![blocks])),
                }
            }
        }
        Frame::Table(t) => push_block(stack, Block::Table(t)),
        Frame::Head(rows) => {
            if let Some(Frame::Table(t)) = stack.last_mut() {
                t.head.extend(rows);
            }
        }
        Frame::Row(cells) => match stack.last_mut() {
            Some(Frame::Table(t)) => t.rows.push(cells),
            Some(Frame::Head(rows)) => rows.push(cells),
            _ => {}
        },
        Frame::Cell(v) => {
            let v = trim(normalize(v));
            let cell = if v.is_empty() {
                vec![]
            } else {
                vec![Block::Plain(v)]
            };
            match stack.last_mut() {
                Some(Frame::Row(cells)) => cells.push(cell),
                // pulldown-cmark puts header cells straight into the head.
                Some(Frame::Head(rows)) => {
                    if rows.is_empty() {
                        rows.push(vec![]);
                    }
                    rows.last_mut().unwrap().push(cell);
                }
                _ => {}
            }
        }
        Frame::Span(kind, v) => {
            let v = normalize(v);
            let i = match kind {
                SpanKind::Emph => Inline::Emph(v),
                SpanKind::Strong => Inline::Strong(v),
                SpanKind::Strike => Inline::Strike(v),
                SpanKind::Super => Inline::Super(v),
                SpanKind::Sub => Inline::Sub(v),
                SpanKind::Link(url, title) => Inline::Link {
                    url,
                    title,
                    content: v,
                },
                SpanKind::Image(url, title) => Inline::Image { url, title, alt: v },
            };
            push_inline(stack, i);
        }
        Frame::Meta(text) => {
            if matches!(end, TagEnd::MetadataBlock(MetadataBlockKind::YamlStyle)) {
                *yaml = Some(text);
            }
        }
        Frame::Root(_) => {}
    }
}

fn resolve_notes(blocks: &mut [Block], notes: &HashMap<String, Vec<Block>>) {
    fn inl(v: &mut [Inline], notes: &HashMap<String, Vec<Block>>) {
        for i in v {
            match i {
                Inline::Note(b) => {
                    if let [Block::Raw { format, text }] = b.as_slice() {
                        if format == NOTE_MARK {
                            let mut body = notes.get(text).cloned().unwrap_or_default();
                            resolve_notes(&mut body, notes);
                            *b = body;
                        }
                    }
                }
                Inline::Emph(c)
                | Inline::Strong(c)
                | Inline::Strike(c)
                | Inline::Super(c)
                | Inline::Sub(c)
                | Inline::Underline(c)
                | Inline::SmallCaps(c)
                | Inline::Span(c)
                | Inline::Link { content: c, .. }
                | Inline::Quoted { content: c, .. } => inl(c, notes),
                _ => {}
            }
        }
    }
    for b in blocks {
        match b {
            Block::Para(v) | Block::Plain(v) | Block::Heading { content: v, .. } => inl(v, notes),
            Block::Quote(b) | Block::Div { blocks: b, .. } => resolve_notes(b, notes),
            Block::List { items, .. } => {
                for it in items {
                    resolve_notes(&mut it.blocks, notes);
                }
            }
            Block::Definitions(d) => {
                for (t, defs) in d {
                    inl(t, notes);
                    for def in defs {
                        resolve_notes(def, notes);
                    }
                }
            }
            Block::Table(t) => {
                for row in t.head.iter_mut().chain(t.rows.iter_mut()) {
                    for cell in row {
                        resolve_notes(cell, notes);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The few YAML keys documents use for metadata: `title`, `author` (one or
/// a list), `date`, `lang`. Values are read as Markdown inlines.
fn parse_yaml(y: &str, flavor: Flavor) -> Meta {
    let mut meta = Meta::default();
    let inl = |s: &str| -> Vec<Inline> {
        let s = unquote(s.trim());
        match read(&s, flavor).blocks.into_iter().next() {
            Some(Block::Para(v) | Block::Plain(v)) => v,
            _ => vec![],
        }
    };
    let mut key = String::new();
    for line in y.lines() {
        let t = line.trim_end();
        if t.trim().is_empty() || t.trim_start().starts_with('#') {
            continue;
        }
        if let Some(item) = t.trim_start().strip_prefix("- ") {
            if key == "author" {
                meta.authors.push(inl(item));
            }
            continue;
        }
        if line.starts_with(' ') {
            continue;
        }
        if let Some((k, v)) = t.split_once(':') {
            key = k.trim().to_string();
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            match key.as_str() {
                "title" => meta.title = Some(inl(v)),
                "author" => {
                    if let Some(list) = v.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
                        meta.authors.extend(list.split(',').map(inl));
                    } else {
                        meta.authors.push(inl(v));
                    }
                }
                "date" => meta.date = Some(inl(v)),
                "lang" => meta.lang = Some(unquote(v)),
                _ => {}
            }
        }
    }
    meta
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return s[1..s.len() - 1].to_string();
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_structure() {
        let doc = read(
            "---\ntitle: My *Doc*\nauthor:\n  - A\n  - B\n---\n\n# Hello\n\nText[^1] with $x^2$.\n\n- [x] done\n- open\n\n| a | b |\n|:-|-:|\n| 1 | 2 |\n\n[^1]: A note.\n",
            Flavor::Pandoc,
        );
        assert_eq!(doc.meta.authors.len(), 2);
        assert!(matches!(&doc.meta.title, Some(t) if t.len() == 3));
        assert!(matches!(&doc.blocks[0], Block::Heading { id, .. } if id == "hello"));
        let Block::Para(p) = &doc.blocks[1] else {
            panic!()
        };
        assert!(p
            .iter()
            .any(|i| matches!(i, Inline::Note(b) if matches!(&b[0], Block::Para(_)))));
        assert!(p
            .iter()
            .any(|i| matches!(i, Inline::Math { display: false, .. })));
        let Block::List { tight, items, .. } = &doc.blocks[2] else {
            panic!()
        };
        assert!(*tight);
        assert_eq!(items[0].task, Some(true));
        let Block::Table(t) = &doc.blocks[3] else {
            panic!()
        };
        assert_eq!(t.head.len(), 1);
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.aligns, vec![Align::Left, Align::Right]);
    }
}

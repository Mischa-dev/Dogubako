//! HTML on html5ever (through scraper). Scripts, styles and forms are dropped.

use crate::util::{assign_ids, normalize, trim};
use crate::{Align, Block, Doc, Inline, ListItem, ListKind, Meta, Table};
use scraper::{ElementRef, Html, Node, Selector};

pub fn read(text: &str) -> Doc {
    let html = Html::parse_document(text);
    let mut meta = Meta::default();
    if let Some(t) = Selector::parse("head > title")
        .ok()
        .and_then(|s| html.select(&s).next())
    {
        let t = trim(normalize(vec![Inline::Text(t.text().collect())]));
        if !t.is_empty() {
            meta.title = Some(t);
        }
    }
    let root = html.root_element();
    meta.lang = root.attr("lang").map(str::to_string);
    if let Ok(sel) = Selector::parse(r#"head > meta[name="author"]"#) {
        for m in html.select(&sel) {
            if let Some(c) = m.attr("content") {
                meta.authors.push(normalize(vec![Inline::Text(c.into())]));
            }
        }
    }
    let body = Selector::parse("body")
        .ok()
        .and_then(|s| html.select(&s).next())
        .unwrap_or(root);
    // Footnotes (Pandoc's and EPUB's markup) are read first, so references
    // can carry them and the notes section leaves the body.
    let mut notes = std::collections::HashMap::new();
    for el in body.descendants().filter_map(ElementRef::wrap) {
        if let (true, Some(id)) = (is_note(el), el.attr("id")) {
            let mut b = blocks_of(el);
            strip_note_number(&mut b);
            notes.insert(format!("#{id}"), b);
        }
    }
    NOTES.with(|n| *n.borrow_mut() = notes);
    let mut blocks = blocks_of(body);
    NOTES.with(|n| n.borrow_mut().clear());
    assign_ids(&mut blocks);
    Doc { meta, blocks }
}

thread_local! {
    static NOTES: std::cell::RefCell<std::collections::HashMap<String, Vec<Block>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn has(el: ElementRef, attr: &str, word: &str) -> bool {
    el.attr(attr)
        .is_some_and(|v| v.split_whitespace().any(|w| w == word))
}

/// A footnotes section (dropped from the body: its notes travel with their references).
fn is_notes_section(el: ElementRef) -> bool {
    has(el, "role", "doc-endnotes")
        || has(el, "role", "doc-footnotes")
        || has(el, "epub:type", "footnotes")
        || has(el, "epub:type", "endnotes")
        || has(el, "epub:type", "rearnotes")
        || (has(el, "class", "footnotes") && el.value().name() != "a")
}

/// One note: an item of a notes section, or an EPUB aside.
fn is_note(el: ElementRef) -> bool {
    if has(el, "epub:type", "footnote")
        || has(el, "epub:type", "endnote")
        || has(el, "epub:type", "rearnote")
        || has(el, "role", "doc-footnote")
        || has(el, "role", "doc-endnote")
    {
        return true;
    }
    el.value().name() == "li"
        && el
            .parent()
            .and_then(|p| p.parent())
            .and_then(ElementRef::wrap)
            .is_some_and(is_notes_section)
}

fn is_noteref(el: ElementRef) -> bool {
    has(el, "role", "doc-noteref")
        || has(el, "epub:type", "noteref")
        || has(el, "class", "footnote-ref")
}

fn is_backlink(el: ElementRef) -> bool {
    has(el, "role", "doc-backlink") || has(el, "class", "footnote-back")
}

/// Pandoc's EPUB notes start "1. " after their backlink.
fn strip_note_number(b: &mut [Block]) {
    if let Some(Block::Para(v) | Block::Plain(v)) = b.first_mut() {
        if let Some(Inline::Text(t)) = v.first_mut() {
            if t == "." {
                v.remove(0);
                if v.first() == Some(&Inline::Space) {
                    v.remove(0);
                }
            } else if let Some(rest) = t.strip_prefix('.') {
                *t = rest.to_string();
            }
        }
    }
}

const SKIP: &[&str] = &[
    "script", "style", "head", "template", "noscript", "iframe", "object", "embed", "form",
    "button", "input", "select", "textarea", "svg", "canvas", "video", "audio", "nav",
];

const CONTAINERS: &[&str] = &[
    "div", "section", "article", "main", "header", "footer", "aside", "figure", "body", "html",
    "center", "details", "summary", "address", "hgroup",
];

fn is_block(name: &str) -> bool {
    CONTAINERS.contains(&name)
        || matches!(
            name,
            "p" | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "pre"
                | "blockquote"
                | "ul"
                | "ol"
                | "dl"
                | "table"
                | "hr"
                | "figcaption"
                | "li"
                | "dd"
                | "dt"
        )
}

thread_local! {
    static DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How deep the reader has recursed; past MAX_NESTING levels, elements are
/// read as plain text, so the document stays shallow for every later pass.
struct Depth;

impl Depth {
    fn enter() -> Option<Depth> {
        DEPTH.with(|d| {
            // Each element level passes through about two of these calls.
            if d.get() >= 2 * crate::MAX_NESTING {
                return None;
            }
            d.set(d.get() + 1);
            Some(Depth)
        })
    }
}

impl Drop for Depth {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get() - 1));
    }
}

fn text_block(el: ElementRef) -> Vec<Block> {
    let v = trim(normalize(vec![Inline::Text(el.text().collect())]));
    if v.is_empty() {
        vec![]
    } else {
        vec![Block::Plain(v)]
    }
}

/// The blocks inside `el`. Loose inline content becomes `Plain` blocks.
fn blocks_of(el: ElementRef) -> Vec<Block> {
    let Some(_depth) = Depth::enter() else {
        return text_block(el);
    };
    let mut out = vec![];
    let mut loose: Vec<Inline> = vec![];
    let flush = |out: &mut Vec<Block>, loose: &mut Vec<Inline>| {
        let v = trim(normalize(std::mem::take(loose)));
        if !v.is_empty() {
            out.push(Block::Plain(v));
        }
    };
    for child in el.children() {
        match child.value() {
            Node::Text(t) => loose.push(Inline::Text(t.to_string())),
            Node::Element(e) => {
                let Some(c) = ElementRef::wrap(child) else {
                    continue;
                };
                let name = e.name();
                let taken = |c: ElementRef| {
                    NOTES.with(|n| {
                        let n = n.borrow();
                        !n.is_empty()
                            && (is_notes_section(c)
                                || (is_note(c)
                                    && c.attr("id")
                                        .is_some_and(|id| n.contains_key(&format!("#{id}")))))
                    })
                };
                if SKIP.contains(&name) || taken(c) {
                    continue;
                }
                if is_block(name) {
                    flush(&mut out, &mut loose);
                    block(c, &mut out);
                } else {
                    loose.extend(inline(c));
                }
            }
            _ => {}
        }
    }
    flush(&mut out, &mut loose);
    out
}

fn block(el: ElementRef, out: &mut Vec<Block>) {
    let Some(_depth) = Depth::enter() else {
        out.extend(text_block(el));
        return;
    };
    let name = el.value().name();
    match name {
        "p" => {
            let v = trim(normalize(inlines_of(el)));
            if !v.is_empty() {
                out.push(Block::Para(v));
            }
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let content = trim(normalize(inlines_of(el)));
            if !content.is_empty() {
                out.push(Block::Heading {
                    level: name.as_bytes()[1] - b'0',
                    id: el.attr("id").unwrap_or("").to_string(),
                    content,
                });
            }
        }
        "pre" => {
            let code = el
                .children()
                .filter_map(ElementRef::wrap)
                .find(|c| c.value().name() == "code");
            let lang = code
                .or(Some(el))
                .and_then(|c| {
                    c.value().classes().find_map(|k| {
                        k.strip_prefix("language-")
                            .or_else(|| k.strip_prefix("lang-"))
                            .map(str::to_string)
                    })
                })
                .unwrap_or_default();
            let mut text: String = el.text().collect();
            if text.ends_with('\n') {
                text.pop();
            }
            out.push(Block::Code { lang, text });
        }
        "blockquote" => out.push(Block::Quote(blocks_of(el))),
        "ul" | "ol" => {
            let kind = if name == "ol" {
                ListKind::Ordered(
                    el.attr("start")
                        .and_then(|s| s.trim().parse().ok())
                        .unwrap_or(1),
                )
            } else {
                ListKind::Bullet
            };
            let mut items = vec![];
            let mut tight = true;
            for li in el.children().filter_map(ElementRef::wrap) {
                if li.value().name() != "li" {
                    continue;
                }
                let mut task = None;
                // The checkbox may sit in a label or paragraph at the start.
                let first = li.children().filter_map(ElementRef::wrap).next();
                let input = li
                    .children()
                    .filter_map(ElementRef::wrap)
                    .chain(
                        first
                            .into_iter()
                            .flat_map(|f| f.children().filter_map(ElementRef::wrap)),
                    )
                    .find(|c| c.value().name() == "input");
                if let Some(input) = input {
                    if input.attr("type") == Some("checkbox") {
                        task = Some(input.attr("checked").is_some());
                    }
                }
                let blocks = blocks_of(li);
                if blocks.iter().any(|b| matches!(b, Block::Para(_))) {
                    tight = false;
                }
                items.push(ListItem { task, blocks });
            }
            out.push(Block::List { kind, tight, items });
        }
        "dl" => {
            let mut defs: Vec<(Vec<Inline>, Vec<Vec<Block>>)> = vec![];
            for c in el.children().filter_map(ElementRef::wrap) {
                match c.value().name() {
                    "dt" => defs.push((trim(normalize(inlines_of(c))), vec![])),
                    "dd" => {
                        let b = blocks_of(c);
                        match defs.last_mut() {
                            Some((_, d)) => d.push(b),
                            None => defs.push((vec![], vec![b])),
                        }
                    }
                    _ => {}
                }
            }
            out.push(Block::Definitions(defs));
        }
        "table" => out.push(Block::Table(table(el))),
        "hr" => out.push(Block::Rule),
        "figcaption" => {
            let v = trim(normalize(inlines_of(el)));
            if !v.is_empty() {
                out.push(Block::Plain(v));
            }
        }
        "li" | "dd" | "dt" => out.extend(blocks_of(el)),
        _ => {
            // Containers: flatten, so a page full of divs reads as plain blocks.
            out.extend(blocks_of(el));
        }
    }
}

/// A row as read: whether it sits in `thead`, and its cells (header cell?, blocks, alignment).
type RawRow = (bool, Vec<(bool, Vec<Block>, Align)>);

fn table(el: ElementRef) -> Table {
    let mut t = Table::default();
    let mut rows: Vec<RawRow> = vec![];
    fn collect(el: ElementRef, in_head: bool, rows: &mut Vec<RawRow>) {
        for c in el.children().filter_map(ElementRef::wrap) {
            match c.value().name() {
                "thead" => collect(c, true, rows),
                "tbody" | "tfoot" => collect(c, false, rows),
                "tr" => {
                    let cells = c
                        .children()
                        .filter_map(ElementRef::wrap)
                        .filter(|x| matches!(x.value().name(), "td" | "th"))
                        .map(|x| {
                            let align = match x
                                .attr("align")
                                .or_else(|| {
                                    x.attr("style").and_then(|s| {
                                        s.split(';').find_map(|d| {
                                            d.split_once(':')
                                                .filter(|(k, _)| k.trim() == "text-align")
                                                .map(|(_, v)| v.trim())
                                        })
                                    })
                                })
                                .unwrap_or("")
                            {
                                "left" => Align::Left,
                                "center" => Align::Center,
                                "right" => Align::Right,
                                _ => Align::Default,
                            };
                            let mut blocks = blocks_of(x);
                            if let [Block::Para(v)] = blocks.as_mut_slice() {
                                blocks = vec![Block::Plain(std::mem::take(v))];
                            }
                            (x.value().name() == "th", blocks, align)
                        })
                        .collect();
                    rows.push((in_head, cells));
                }
                _ => {}
            }
        }
    }
    collect(el, false, &mut rows);
    if let Some(cap) = el
        .children()
        .filter_map(ElementRef::wrap)
        .find(|c| c.value().name() == "caption")
    {
        t.caption = trim(normalize(inlines_of(cap)));
    }
    let cols = rows.iter().map(|(_, c)| c.len()).max().unwrap_or(0);
    // A first row of only header cells is the head, as Pandoc reads it.
    let head_rows = rows
        .iter()
        .take_while(|(h, cells)| *h || (!cells.is_empty() && cells.iter().all(|c| c.0)))
        .count()
        .min(rows.len());
    t.aligns = vec![Align::Default; cols];
    for (i, (_, cells)) in rows.into_iter().enumerate() {
        let mut row: Vec<Vec<Block>> = vec![];
        for (j, (_, b, a)) in cells.into_iter().enumerate() {
            if a != Align::Default && t.aligns[j] == Align::Default {
                t.aligns[j] = a;
            }
            row.push(b);
        }
        row.resize(cols, vec![]);
        if i < head_rows {
            t.head.push(row);
        } else {
            t.rows.push(row);
        }
    }
    t
}

fn inlines_of(el: ElementRef) -> Vec<Inline> {
    let Some(_depth) = Depth::enter() else {
        return vec![Inline::Text(el.text().collect())];
    };
    let mut v = vec![];
    for child in el.children() {
        match child.value() {
            Node::Text(t) => v.push(Inline::Text(t.to_string())),
            Node::Element(_) => {
                if let Some(c) = ElementRef::wrap(child) {
                    v.extend(inline(c));
                }
            }
            _ => {}
        }
    }
    v
}

fn inline(el: ElementRef) -> Vec<Inline> {
    let Some(_depth) = Depth::enter() else {
        return vec![Inline::Text(el.text().collect())];
    };
    let name = el.value().name();
    if SKIP.contains(&name) {
        return vec![];
    }
    let inner = || normalize(inlines_of(el));
    vec![match name {
        "em" | "i" | "cite" | "var" | "dfn" => Inline::Emph(inner()),
        "strong" | "b" => Inline::Strong(inner()),
        "s" | "del" | "strike" => Inline::Strike(inner()),
        "sup" => Inline::Super(inner()),
        "sub" => Inline::Sub(inner()),
        "u" | "ins" => Inline::Underline(inner()),
        "code" | "kbd" | "samp" | "tt" => Inline::Code(el.text().collect()),
        "br" => Inline::LineBreak,
        "q" => Inline::Quoted {
            double: true,
            content: inner(),
        },
        "a" if is_backlink(el) => return vec![],
        // Pandoc's HTML math: TeX between \( \) or \[ \].
        "span" if has(el, "class", "math") => {
            let t: String = el.text().collect();
            let display = has(el, "class", "display");
            let tex = t
                .trim()
                .trim_start_matches("\\(")
                .trim_end_matches("\\)")
                .trim_start_matches("\\[")
                .trim_end_matches("\\]")
                .trim_start_matches("$$")
                .trim_end_matches("$$")
                .trim()
                .to_string();
            if el.children().any(|c| c.value().is_element()) {
                // Rendered already (italics, superscripts): keep it as it is.
                Inline::Span(inner())
            } else {
                Inline::Math { display, tex }
            }
        }
        "a" if is_noteref(el)
            && el
                .attr("href")
                .is_some_and(|h| NOTES.with(|n| n.borrow().contains_key(h))) =>
        {
            let note = NOTES.with(|n| n.borrow().get(el.attr("href").unwrap_or("")).cloned());
            Inline::Note(note.unwrap_or_default())
        }
        "a" => match el.attr("href") {
            Some(href) => Inline::Link {
                url: href.to_string(),
                title: el.attr("title").unwrap_or("").to_string(),
                content: inner(),
            },
            None => Inline::Span(inner()),
        },
        "img" => Inline::Image {
            url: el.attr("src").unwrap_or("").to_string(),
            title: el.attr("title").unwrap_or("").to_string(),
            alt: normalize(vec![Inline::Text(el.attr("alt").unwrap_or("").to_string())]),
        },
        "math" => Inline::Math {
            display: el.attr("display") == Some("block"),
            tex: el
                .descendants()
                .filter_map(ElementRef::wrap)
                .find(|e| e.value().name() == "annotation")
                .map(|a| a.text().collect())
                .or_else(|| {
                    // Presentation MathML, re-read as XML.
                    let xml = el.html().replace("&nbsp;", "\u{a0}");
                    let d = roxmltree::Document::parse(&xml).ok()?;
                    Some(super::mathml::to_tex(&d.root_element()))
                })
                .unwrap_or_else(|| el.text().collect()),
        },
        _ if is_block(name) => Inline::Span(normalize(
            blocks_of(el)
                .into_iter()
                .flat_map(|b| match b {
                    Block::Para(v) | Block::Plain(v) => {
                        let mut v = v;
                        v.push(Inline::Space);
                        v
                    }
                    _ => vec![],
                })
                .collect(),
        )),
        _ => Inline::Span(inner()),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_html() {
        let doc = read(
            r#"<html lang="en"><head><title>T</title><script>x()</script></head><body>
            <h1 id="top">Hi <em>there</em></h1>
            <div><p>One <a href="https://e.x">link</a><br>two</p></div>
            <ul><li>a</li><li><p>b</p></li></ul>
            <table><tr><th>h</th></tr><tr><td align="right">1</td></tr></table>
            <pre><code class="language-rust">fn x() {}
</code></pre></body></html>"#,
        );
        assert_eq!(doc.meta.lang.as_deref(), Some("en"));
        assert!(matches!(&doc.blocks[0], Block::Heading { id, .. } if id == "top"));
        assert!(
            matches!(&doc.blocks[1], Block::Para(v) if v.iter().any(|i| matches!(i, Inline::Link { .. })))
        );
        assert!(matches!(&doc.blocks[2], Block::List { tight: false, .. }));
        let Block::Table(t) = &doc.blocks[3] else {
            panic!()
        };
        assert_eq!((t.head.len(), t.rows.len()), (1, 1));
        assert_eq!(t.aligns, vec![Align::Right]);
        assert!(
            matches!(&doc.blocks[4], Block::Code { lang, text } if lang == "rust" && text == "fn x() {}")
        );
    }
}

#[cfg(test)]
mod note_tests {
    use crate::{Options, Writer};

    fn md(html: &str) -> String {
        crate::write_text(&super::read(html), Writer::Markdown, &Options::default())
    }

    #[test]
    fn footnotes_math_and_tasks_come_back() {
        let src = "Text with a note.[^1] Math $\\frac{a}{b}$.\n\n- [x] done\n- [ ] open\n\n[^1]: The *note*.\n";
        let doc = crate::read(src.as_bytes(), crate::Reader::Markdown).unwrap();
        let html = crate::write_text(&doc, Writer::Html, &Options::default());
        assert_eq!(md(&html), src);
        // Pandoc's EPUB notes and presentation MathML.
        let epub = r##"<p>A<a href="#fn1" class="footnote-ref" id="fnref1" epub:type="noteref">1</a> <math><msup><mi>x</mi><mn>2</mn></msup></math></p>
            <section class="footnotes" epub:type="footnotes"><aside epub:type="footnote" id="fn1"><p><a href="#fnref1" class="footnote-back">1</a>. The note.</p></aside></section>"##;
        assert_eq!(md(epub), "A[^1] $x^{2}$\n\n[^1]: The note.\n");
    }
}

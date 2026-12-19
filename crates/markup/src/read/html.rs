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
    let mut blocks = blocks_of(body);
    assign_ids(&mut blocks);
    Doc { meta, blocks }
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
                if SKIP.contains(&name) {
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
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => out.push(Block::Heading {
            level: name.as_bytes()[1] - b'0',
            id: el.attr("id").unwrap_or("").to_string(),
            content: trim(normalize(inlines_of(el))),
        }),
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
                if let Some(input) = li
                    .children()
                    .filter_map(ElementRef::wrap)
                    .find(|c| c.value().name() == "input")
                {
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

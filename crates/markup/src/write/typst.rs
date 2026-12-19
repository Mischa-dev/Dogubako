//! Typst markup.

use crate::math::tex_to_typst;
use crate::util::{hang, stringify};
use crate::{Align, Block, Doc, Inline, ListKind, Options};

pub fn write(doc: &Doc, opts: &Options) -> String {
    let body = blocks(&doc.blocks);
    if !opts.standalone {
        return body;
    }
    let mut head = String::new();
    let title = doc.meta.title.as_ref().map(|t| inlines(t));
    let authors: Vec<String> = doc
        .meta
        .authors
        .iter()
        .map(|a| string_lit(&stringify(a)))
        .collect();
    head.push_str("#set document(");
    let mut args = vec![];
    if let Some(t) = &doc.meta.title {
        args.push(format!("title: {}", string_lit(&stringify(t))));
    }
    if !authors.is_empty() {
        args.push(format!("author: ({},)", authors.join(", ")));
    }
    head.push_str(&args.join(", "));
    head.push_str(")\n");
    if let Some(lang) = &doc.meta.lang {
        let l: String = lang
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect::<String>()
            .to_lowercase();
        if l.len() == 2 || l.len() == 3 {
            head.push_str(&format!("#set text(lang: \"{l}\")\n"));
        }
    }
    head.push_str("#set page(paper: \"a4\", margin: 2.5cm, numbering: \"1\")\n#set par(justify: true)\n#show table.cell: set par(justify: false)\n#set heading(numbering: none)\n#show link: underline\n\n");
    if let Some(t) = title {
        head.push_str(&format!(
            "#align(center, text(size: 17pt, weight: \"bold\")[{t}])\n\n"
        ));
        for a in &doc.meta.authors {
            head.push_str(&format!("#align(center)[{}]\n\n", inlines(a)));
        }
        if let Some(d) = &doc.meta.date {
            head.push_str(&format!("#align(center)[{}]\n\n", inlines(d)));
        }
    }
    format!("{head}{body}")
}

fn string_lit(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', " ")
    )
}

/// Escape text so Typst reads it literally.
pub fn escape(t: &str) -> String {
    let cs: Vec<char> = t.chars().collect();
    let mut o = String::with_capacity(t.len());
    for (i, &c) in cs.iter().enumerate() {
        let next = cs.get(i + 1).copied();
        match c {
            '\\' | '*' | '_' | '`' | '#' | '$' | '@' | '<' | '>' | '[' | ']' | '~' => {
                o.push('\\');
                o.push(c);
            }
            // "--" and "---" are dashes, "//" and "/*" start comments.
            '-' if next == Some('-') => o.push_str("\\u{2d}"),
            '/' if matches!(next, Some('/' | '*')) => o.push_str("\\u{2f}"),
            _ => o.push(c),
        }
    }
    o
}

fn blocks(bs: &[Block]) -> String {
    bs.iter()
        .map(block)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// A block's content as a Typst content block body.
fn content(bs: &[Block]) -> String {
    blocks(bs)
}

fn block(b: &Block) -> String {
    match b {
        Block::Para(i) | Block::Plain(i) => {
            if let ([Inline::Image { url, alt, .. }], Block::Para(_)) = (i.as_slice(), b) {
                let cap = inlines(alt);
                return format!(
                    "#figure(image({}, width: 100%){})",
                    string_lit(url),
                    if cap.is_empty() {
                        String::new()
                    } else {
                        format!(", caption: [{cap}]")
                    }
                );
            }
            let t = inlines(i);
            // A line starting with markup that opens a block is escaped.
            if t.starts_with("- ")
                || t.starts_with("+ ")
                || t.starts_with("= ")
                || t.starts_with("/ ")
            {
                format!("\\{t}")
            } else {
                t
            }
        }
        Block::Heading { level, id, content } => {
            let label = if id.is_empty()
                || !id
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
            {
                String::new()
            } else {
                format!(" <{id}>")
            };
            format!(
                "{} {}{label}",
                "=".repeat(*level as usize),
                inlines(content).replace('\n', " ")
            )
        }
        Block::Code { lang, text } => {
            let mut fence = "```".to_string();
            while text.contains(&fence) {
                fence.push('`');
            }
            let l = if lang
                .chars()
                .all(|c| c.is_alphanumeric() || c == '+' || c == '-')
            {
                lang.as_str()
            } else {
                ""
            };
            format!("{fence}{l}\n{text}\n{fence}")
        }
        Block::Quote(b) => format!("#quote(block: true)[\n{}\n]", content(b)),
        Block::List { kind, tight, items } => {
            let mut out = vec![];
            if let ListKind::Ordered(n) = kind {
                if *n != 1 {
                    // Typst numbers items itself; set the start explicitly.
                    let body: Vec<String> = items
                        .iter()
                        .map(|it| format!("[{}]", content(&it.blocks)))
                        .collect();
                    return format!("#enum(start: {n}, {})", body.join(", "));
                }
            }
            for it in items {
                let marker = match kind {
                    ListKind::Bullet => "-",
                    ListKind::Ordered(_) => "+",
                };
                let task = match it.task {
                    Some(true) => "☒ ",
                    Some(false) => "☐ ",
                    None => "",
                };
                let body = if *tight {
                    it.blocks
                        .iter()
                        .map(block)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    content(&it.blocks)
                };
                out.push(format!("{marker} {task}{}", hang(&body, 2)));
            }
            out.join(if *tight { "\n" } else { "\n\n" })
        }
        Block::Definitions(d) => d
            .iter()
            .map(|(t, defs)| {
                let body: Vec<String> = defs.iter().map(|def| content(def)).collect();
                format!(
                    "/ {}: {}",
                    inlines(t).replace(':', "\\:"),
                    hang(&body.join("\n\n"), 2)
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Block::Table(t) => {
            let cols = t.aligns.len().max(1);
            let aligns: Vec<&str> = t
                .aligns
                .iter()
                .map(|a| match a {
                    Align::Center => "center",
                    Align::Right => "right",
                    _ => "left",
                })
                .collect();
            let mut s = format!(
                "#table(\n  columns: {cols},\n  align: ({},),\n  stroke: none,\n",
                aligns.join(", ")
            );
            if !t.head.is_empty() {
                s.push_str("  table.hline(),\n  table.header(");
                for r in &t.head {
                    for c in r {
                        s.push_str(&format!("[*{}*], ", content(c).replace('\n', " ")));
                    }
                }
                s.push_str("),\n  table.hline(stroke: 0.5pt),\n");
            }
            for r in &t.rows {
                s.push_str("  ");
                for c in r {
                    s.push_str(&format!("[{}], ", content(c)));
                }
                s.push('\n');
            }
            s.push_str("  table.hline(),\n)");
            if !t.caption.is_empty() {
                s = format!(
                    "#figure(\n{}, caption: [{}], kind: table)",
                    s.trim_start_matches('#'),
                    inlines(&t.caption)
                );
            }
            s
        }
        Block::Rule => "#line(length: 100%)".into(),
        Block::Raw { format, text } => {
            if format == "typst" {
                text.clone()
            } else {
                String::new()
            }
        }
        Block::Div { blocks: b, .. } => blocks(b),
    }
}

fn inlines(v: &[Inline]) -> String {
    let mut s = String::new();
    for i in v {
        match i {
            Inline::Text(t) => s.push_str(&escape(t)),
            Inline::Space => s.push(' '),
            Inline::SoftBreak => s.push('\n'),
            Inline::LineBreak => s.push_str("\\\n"),
            Inline::Emph(c) => s.push_str(&format!("#emph[{}]", inlines(c))),
            Inline::Strong(c) => s.push_str(&format!("#strong[{}]", inlines(c))),
            Inline::Strike(c) => s.push_str(&format!("#strike[{}]", inlines(c))),
            Inline::Super(c) => s.push_str(&format!("#super[{}]", inlines(c))),
            Inline::Sub(c) => s.push_str(&format!("#sub[{}]", inlines(c))),
            Inline::Underline(c) => s.push_str(&format!("#underline[{}]", inlines(c))),
            Inline::SmallCaps(c) => s.push_str(&format!("#smallcaps[{}]", inlines(c))),
            Inline::Span(c) => s.push_str(&inlines(c)),
            Inline::Quoted { double, content } => {
                let (o, c) = if *double {
                    ('“', '”')
                } else {
                    ('‘', '’')
                };
                s.push(o);
                s.push_str(&inlines(content));
                s.push(c);
            }
            Inline::Code(t) => s.push_str(&format!("#raw({})", string_lit(t))),
            Inline::Link { url, content, .. } => {
                if let Some(anchor) = url.strip_prefix('#') {
                    if !anchor.is_empty()
                        && anchor
                            .chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
                    {
                        s.push_str(&format!("#link(<{anchor}>)[{}]", inlines(content)));
                        continue;
                    }
                }
                if stringify(content) == *url {
                    s.push_str(&format!("#link({})", string_lit(url)));
                } else {
                    s.push_str(&format!("#link({})[{}]", string_lit(url), inlines(content)));
                }
            }
            Inline::Image { url, .. } => s.push_str(&format!("#box(image({}))", string_lit(url))),
            Inline::Math { display, tex } => {
                let m = tex_to_typst(tex);
                if *display {
                    s.push_str(&format!("$ {m} $"));
                } else {
                    s.push_str(&format!("${m}$"));
                }
            }
            Inline::Note(b) => s.push_str(&format!("#footnote[{}]", content(b))),
            Inline::Raw { format, text } => {
                if format == "typst" {
                    s.push_str(text);
                }
            }
        }
    }
    s
}

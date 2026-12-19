//! AsciiDoc (Asciidoctor dialect).

use crate::util::stringify;
use crate::{Align, Block, Doc, Inline, ListKind, Options};

pub fn write(doc: &Doc, opts: &Options) -> String {
    let mut out = String::new();
    if opts.standalone {
        if let Some(t) = &doc.meta.title {
            out.push_str(&format!("= {}\n", inlines(t)));
            if !doc.meta.authors.is_empty() {
                let a: Vec<String> = doc.meta.authors.iter().map(|a| inlines(a)).collect();
                out.push_str(&a.join("; "));
                out.push('\n');
            }
            if let Some(d) = &doc.meta.date {
                if doc.meta.authors.is_empty() {
                    out.push_str("{empty}\n");
                }
                out.push_str(&format!("{}\n", inlines(d)));
            }
            out.push('\n');
        }
    }
    out.push_str(&blocks(&doc.blocks, 0));
    out
}

fn blocks(bs: &[Block], depth: usize) -> String {
    bs.iter()
        .map(|b| block(b, depth))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn block(b: &Block, depth: usize) -> String {
    match b {
        Block::Para(i) | Block::Plain(i) => {
            if let ([Inline::Image { url, alt, .. }], Block::Para(_)) = (i.as_slice(), b) {
                return format!("image::{url}[{}]", attr_text(&stringify(alt)));
            }
            inlines(i).trim_matches('\n').to_string()
        }
        Block::Heading { level, id, content } => {
            let anchor = if id.is_empty() {
                String::new()
            } else {
                format!("[[{id}]]\n")
            };
            format!(
                "{anchor}{} {}",
                "=".repeat(*level as usize + 1),
                inlines(content).replace('\n', " ")
            )
        }
        Block::Code { lang, text } => {
            let head = if lang.is_empty() {
                "[listing]".to_string()
            } else {
                format!("[source,{lang}]")
            };
            format!("{head}\n----\n{text}\n----")
        }
        Block::Quote(b) => format!("____\n{}\n____", blocks(b, 0)),
        Block::List { kind, items, .. } => {
            let mark = match kind {
                ListKind::Bullet => "*".repeat(depth + 1),
                ListKind::Ordered(_) => ".".repeat(depth + 1),
            };
            let mut out = vec![];
            if let ListKind::Ordered(n) = kind {
                if *n != 1 {
                    out.push(format!("[start={n}]"));
                }
            }
            for it in items {
                let task = match it.task {
                    Some(true) => "[x] ",
                    Some(false) => "[ ] ",
                    None => "",
                };
                let mut parts = vec![];
                for (k, bl) in it.blocks.iter().enumerate() {
                    let s = match bl {
                        Block::List { .. } => block(bl, depth + 1),
                        _ => block(bl, 0),
                    };
                    if k == 0 {
                        parts.push(format!("{mark} {task}{s}"));
                    } else if matches!(bl, Block::List { .. }) {
                        parts.push(s);
                    } else {
                        parts.push(format!("+\n{s}"));
                    }
                }
                if parts.is_empty() {
                    parts.push(format!("{mark} {task}"));
                }
                out.push(parts.join("\n"));
            }
            out.join("\n")
        }
        Block::Definitions(d) => d
            .iter()
            .map(|(t, defs)| {
                let body: Vec<String> = defs.iter().map(|def| blocks(def, 0)).collect();
                format!("{}::\n{}", inlines(t), body.join("\n+\n"))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Block::Table(t) => {
            let cols: Vec<&str> = t
                .aligns
                .iter()
                .map(|a| match a {
                    Align::Center => "^",
                    Align::Right => ">",
                    _ => "<",
                })
                .collect();
            let mut s = String::new();
            if !t.caption.is_empty() {
                s.push_str(&format!(".{}\n", inlines(&t.caption)));
            }
            let header = if t.head.is_empty() {
                ""
            } else {
                ",options=\"header\""
            };
            s.push_str(&format!("[cols=\"{}\"{header}]\n|===\n", cols.join(",")));
            for r in t.head.iter().chain(t.rows.iter()) {
                let cells: Vec<String> = r
                    .iter()
                    .map(|c| {
                        format!(
                            "|{}",
                            blocks(c, 0).replace('|', "\\|").replace("\n\n", " +\n")
                        )
                    })
                    .collect();
                s.push_str(&cells.join(" "));
                s.push_str("\n\n");
            }
            s.truncate(s.trim_end().len());
            s.push_str("\n|===");
            s
        }
        Block::Rule => "'''".into(),
        Block::Raw { format, text } => match format.as_str() {
            "asciidoc" => text.clone(),
            "html" => format!("++++\n{}\n++++", text.trim_end()),
            _ => String::new(),
        },
        Block::Div { blocks: b, .. } => blocks(b, depth),
    }
}

fn attr_text(s: &str) -> String {
    s.replace(']', "\\]").replace(',', "\\,")
}

fn escape(t: &str) -> String {
    // Constrained markup characters only matter at word boundaries; escaping
    // them with a passthrough keeps the text literal.
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '*' | '_' | '`' | '#' | '^' | '~' => o.push_str(&format!("pass:[{c}]")),
            '+' => o.push_str("{plus}"),
            '{' => o.push_str("\\{"),
            _ => o.push(c),
        }
    }
    o
}

fn inlines(v: &[Inline]) -> String {
    let mut s = String::new();
    for i in v {
        match i {
            Inline::Text(t) => s.push_str(&escape(t)),
            Inline::Space => s.push(' '),
            Inline::SoftBreak => s.push('\n'),
            Inline::LineBreak => s.push_str(" +\n"),
            Inline::Emph(c) => s.push_str(&format!("__{}__", inlines(c))),
            Inline::Strong(c) => s.push_str(&format!("**{}**", inlines(c))),
            Inline::Strike(c) => s.push_str(&format!("[line-through]##{}##", inlines(c))),
            Inline::Underline(c) => s.push_str(&format!("[underline]##{}##", inlines(c))),
            Inline::Super(c) => s.push_str(&format!("^{}^", inlines(c))),
            Inline::Sub(c) => s.push_str(&format!("~{}~", inlines(c))),
            Inline::SmallCaps(c) | Inline::Span(c) => s.push_str(&inlines(c)),
            Inline::Quoted { double, content } => {
                if *double {
                    s.push_str(&format!("\"`{}`\"", inlines(content)));
                } else {
                    s.push_str(&format!("'`{}`'", inlines(content)));
                }
            }
            Inline::Code(t) => s.push_str(&format!("``+{}+``", t.replace('+', "{plus}"))),
            Inline::Link { url, content, .. } => {
                let text = inlines(content);
                if let Some(anchor) = url.strip_prefix('#') {
                    s.push_str(&format!("<<{anchor},{text}>>"));
                } else if url.contains("://") || url.starts_with("mailto:") {
                    if stringify(content) == *url {
                        s.push_str(url);
                    } else {
                        s.push_str(&format!("{url}[{}]", text.replace(']', "\\]")));
                    }
                } else {
                    s.push_str(&format!("link:{url}[{}]", text.replace(']', "\\]")));
                }
            }
            Inline::Image { url, alt, .. } => {
                s.push_str(&format!("image:{url}[{}]", attr_text(&stringify(alt))))
            }
            Inline::Math { display, tex } => {
                if *display {
                    s.push_str(&format!("\n[latexmath]\n++++\n{tex}\n++++\n"));
                } else {
                    s.push_str(&format!("latexmath:[{}]", tex.replace(']', "\\]")));
                }
            }
            Inline::Note(b) => {
                s.push_str(&format!("footnote:[{}]", blocks(b, 0).replace(']', "\\]")))
            }
            Inline::Raw { format, text } => {
                if format == "asciidoc" {
                    s.push_str(text);
                } else if format == "html" {
                    s.push_str(&format!("+++{text}+++"));
                }
            }
        }
    }
    s
}

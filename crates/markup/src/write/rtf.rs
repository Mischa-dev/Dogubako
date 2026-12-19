//! Rich Text Format.

use crate::util::stringify;
use crate::{Align, Block, Doc, Inline, ListKind, Options};

pub fn write(doc: &Doc, opts: &Options) -> String {
    let mut body = String::new();
    if let Some(t) = &doc.meta.title {
        body.push_str(&format!(
            "{{\\pard \\qc \\f0 \\sa180 \\li0 \\fi0 \\b \\fs36 {}\\par}}\n",
            inlines(t)
        ));
    }
    for a in &doc.meta.authors {
        body.push_str(&format!(
            "{{\\pard \\qc \\f0 \\sa180 \\li0 \\fi0  {}\\par}}\n",
            inlines(a)
        ));
    }
    if let Some(d) = &doc.meta.date {
        body.push_str(&format!(
            "{{\\pard \\qc \\f0 \\sa180 \\li0 \\fi0  {}\\par}}\n",
            inlines(d)
        ));
    }
    body.push_str(&blocks(&doc.blocks, 0));
    if !opts.standalone {
        return body;
    }
    format!(
        "{{\\rtf1\\ansi\\deff0{{\\fonttbl{{\\f0 \\fswiss Helvetica;}}{{\\f1 \\fmodern Courier;}}}}\n{{\\colortbl;\\red255\\green0\\blue0;\\red0\\green0\\blue255;}}\n\\widowctrl\\hyphauto\n\n{body}}}\n"
    )
}

pub fn escape(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '\\' | '{' | '}' => {
                o.push('\\');
                o.push(c);
            }
            '\t' => o.push_str("\\tab "),
            '\n' => o.push(' '),
            c if (c as u32) < 0x80 => o.push(c),
            c => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    o.push_str(&format!("\\u{}?", *u as i16));
                }
            }
        }
    }
    o
}

fn para(text: &str, indent: i32, extra: &str) -> String {
    format!("{{\\pard \\ql \\f0 \\sa180 \\li{indent} \\fi0 {extra}{text}\\par}}\n")
}

fn blocks(bs: &[Block], indent: i32) -> String {
    bs.iter().map(|b| block(b, indent)).collect()
}

fn block(b: &Block, indent: i32) -> String {
    match b {
        Block::Para(i) | Block::Plain(i) => para(&inlines(i), indent, ""),
        Block::Heading { level, content, .. } => {
            let size = match level {
                1 => 36,
                2 => 32,
                3 => 28,
                4 => 24,
                _ => 20,
            };
            format!("{{\\pard \\ql \\f0 \\sa180 \\li{indent} \\fi0 \\outlinelevel{} \\b \\fs{size} {}\\par}}\n", level - 1, inlines(content))
        }
        Block::Code { text, .. } => {
            let lines: Vec<String> = text.lines().map(escape).collect();
            para(&format!("\\f1 {}", lines.join("\\line ")), indent, "")
        }
        Block::Quote(b) => blocks(b, indent + 720),
        Block::List { kind, items, .. } => {
            let mut s = String::new();
            for (n, it) in items.iter().enumerate() {
                let mark = match kind {
                    ListKind::Bullet => "\\bullet".to_string(),
                    ListKind::Ordered(start) => format!("{}.", start + n as u64),
                };
                let task = match it.task {
                    Some(true) => "\\u9746? ",
                    Some(false) => "\\u9744? ",
                    None => "",
                };
                for (k, bl) in it.blocks.iter().enumerate() {
                    match (k, bl) {
                        (0, Block::Para(i) | Block::Plain(i)) => s.push_str(&format!(
                            "{{\\pard \\ql \\f0 \\sa0 \\li{} \\fi-360 {mark}\\tx360\\tab {task}{}\\par}}\n",
                            indent + 360,
                            inlines(i)
                        )),
                        _ => s.push_str(&block(bl, indent + 360)),
                    }
                }
            }
            s.push_str(&format!("{{\\pard \\ql \\f0 \\sa180 \\li{indent} \\fi0 \\par}}\n"));
            s
        }
        Block::Definitions(d) => {
            let mut s = String::new();
            for (t, defs) in d {
                s.push_str(&para(&format!("\\b {}", inlines(t)), indent, ""));
                for def in defs {
                    s.push_str(&blocks(def, indent + 720));
                }
            }
            s
        }
        Block::Table(t) => {
            let cols = t.aligns.len().max(1);
            let width = 9000 / cols as i32;
            let mut s = String::new();
            for (rows, bold) in [(&t.head, true), (&t.rows, false)] {
                for r in rows {
                    s.push_str("{\n\\trowd \\trgaph120\n");
                    for j in 0..cols {
                        s.push_str(&format!("\\clbrdrb\\brdrs\\cellx{}\n", indent + width * (j as i32 + 1)));
                    }
                    s.push_str("\\trkeep\\intbl\n{\n");
                    for (j, c) in r.iter().enumerate() {
                        let q = match t.aligns.get(j).copied().unwrap_or_default() {
                            Align::Center => "\\qc",
                            Align::Right => "\\qr",
                            _ => "\\ql",
                        };
                        let text = stringify_blocks(c);
                        let text = if bold { format!("\\b {text}") } else { text };
                        s.push_str(&format!("{{{{\\pard\\intbl {q} \\f0 \\sa0 {text}\\par}}\\cell}}\n"));
                    }
                    s.push_str("}\n\\intbl\\row}\n");
                }
            }
            if !t.caption.is_empty() {
                s.push_str(&para(&inlines(&t.caption), indent, ""));
            }
            s
        }
        Block::Rule => format!("{{\\pard \\qc \\f0 \\sa180 \\li{indent} \\fi0 \\emdash\\emdash\\emdash\\emdash\\emdash\\par}}\n"),
        Block::Raw { format, text } => {
            if format == "rtf" {
                text.clone()
            } else {
                String::new()
            }
        }
        Block::Div { blocks: b, .. } => blocks(b, indent),
    }
}

fn stringify_blocks(bs: &[Block]) -> String {
    bs.iter()
        .filter_map(|b| match b {
            Block::Para(i) | Block::Plain(i) => Some(inlines(i)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\\line ")
}

fn inlines(v: &[Inline]) -> String {
    let mut s = String::new();
    for i in v {
        match i {
            Inline::Text(t) => s.push_str(&escape(t)),
            Inline::Space | Inline::SoftBreak => s.push(' '),
            Inline::LineBreak => s.push_str("\\line "),
            Inline::Emph(c) => s.push_str(&format!("{{\\i {}}}", inlines(c))),
            Inline::Strong(c) => s.push_str(&format!("{{\\b {}}}", inlines(c))),
            Inline::Strike(c) => s.push_str(&format!("{{\\strike {}}}", inlines(c))),
            Inline::Underline(c) => s.push_str(&format!("{{\\ul {}}}", inlines(c))),
            Inline::Super(c) => s.push_str(&format!("{{\\super {}}}", inlines(c))),
            Inline::Sub(c) => s.push_str(&format!("{{\\sub {}}}", inlines(c))),
            Inline::SmallCaps(c) => s.push_str(&format!("{{\\scaps {}}}", inlines(c))),
            Inline::Span(c) => s.push_str(&inlines(c)),
            Inline::Quoted { double, content } => {
                let (o, c) = if *double {
                    ("\\ldblquote ", "\\rdblquote ")
                } else {
                    ("\\lquote ", "\\rquote ")
                };
                s.push_str(&format!("{o}{}{c}", inlines(content)));
            }
            Inline::Code(t) => s.push_str(&format!("{{\\f1 {}}}", escape(t))),
            Inline::Link { url, content, .. } => s.push_str(&format!(
                "{{\\field{{\\*\\fldinst{{HYPERLINK \"{}\"}}}}{{\\fldrslt{{\\ul {}}}}}}}",
                escape(url).replace('"', "\\'22"),
                inlines(content)
            )),
            Inline::Image { alt, .. } => s.push_str(&escape(&stringify(alt))),
            Inline::Math { tex, .. } => s.push_str(&escape(tex)),
            Inline::Note(b) => s.push_str(&format!(
                "{{\\super\\chftn}}{{\\*\\footnote\\chftn\\~\\plain\\pard {}}}",
                blocks(b, 0)
            )),
            Inline::Raw { format, text } => {
                if format == "rtf" {
                    s.push_str(text);
                }
            }
        }
    }
    s
}

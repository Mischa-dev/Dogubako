//! reStructuredText.

use crate::util::{hang, indent, stringify, Notes};
use crate::{Block, Doc, Inline, ListKind, Options};

pub fn write(doc: &Doc, opts: &Options) -> String {
    let mut w = W {
        notes: Notes::new(),
        subs: vec![],
        n_images: 0,
    };
    let mut out = String::new();
    if opts.standalone {
        if let Some(t) = &doc.meta.title {
            let t = w.inlines(t);
            let bar = "=".repeat(width(&t));
            out.push_str(&format!("{bar}\n{t}\n{bar}\n\n"));
        }
        for a in &doc.meta.authors {
            out.push_str(&format!(":Author: {}\n", w.inlines(a)));
        }
        if let Some(d) = &doc.meta.date {
            out.push_str(&format!(":Date: {}\n", w.inlines(d)));
        }
        if !doc.meta.authors.is_empty() || doc.meta.date.is_some() {
            out.push('\n');
        }
    }
    out.push_str(&w.blocks(&doc.blocks));
    let items = std::mem::take(&mut w.notes.items);
    if !items.is_empty() {
        out.push_str("\n\n");
        let notes: Vec<String> = items
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let body = w.blocks(n);
                format!(".. [{}]\n{}", i + 1, indent(&body, 3))
            })
            .collect();
        out.push_str(&notes.join("\n\n"));
        let subs = std::mem::take(&mut w.subs);
        if !subs.is_empty() {
            out.push_str("\n\n");
            out.push_str(&subs.join("\n"));
        }
    }
    out
}

fn width(s: &str) -> usize {
    s.chars().count().max(1)
}

struct W {
    notes: Notes,
    /// Substitution definitions for inline images, written after their block.
    subs: Vec<String>,
    n_images: usize,
}

impl W {
    fn blocks(&mut self, blocks: &[Block]) -> String {
        let mut parts: Vec<String> = vec![];
        let mut prev_indented = false;
        for b in blocks {
            let s = self.block(b);
            if !s.is_empty() {
                // A block quote right after an indented block would join it.
                if matches!(b, Block::Quote(_)) && prev_indented {
                    parts.push("..".into());
                }
                prev_indented = matches!(
                    b,
                    Block::Code { .. }
                        | Block::Quote(_)
                        | Block::List { .. }
                        | Block::Definitions(_)
                );
                parts.push(s);
            }
            if !self.subs.is_empty() {
                parts.push(std::mem::take(&mut self.subs).join("\n"));
            }
        }
        parts.join("\n\n")
    }

    fn block(&mut self, b: &Block) -> String {
        match b {
            Block::Para(i) | Block::Plain(i) => {
                if let [Inline::Image { url, alt, .. }] = i.as_slice() {
                    let alt = stringify(alt);
                    let mut s = format!(".. figure:: {url}");
                    if !alt.is_empty() {
                        s.push_str(&format!("\n   :alt: {alt}\n\n   {alt}"));
                    }
                    return s;
                }
                let t = self.inlines(i).trim_matches('\n').to_string();
                let only_math = i.iter().all(|x| {
                    matches!(
                        x,
                        Inline::Math { display: true, .. } | Inline::Space | Inline::SoftBreak
                    )
                });
                if !only_math && t.starts_with(['-', '*', '+', '#']) || t.starts_with("..") {
                    format!("\\{t}")
                } else {
                    t
                }
            }
            Block::Heading {
                level,
                id: _,
                content,
            } => {
                let t = self.inlines(content).replace('\n', " ");
                let ch = ['=', '-', '~', '^', '\'', '`'][(*level as usize).clamp(1, 6) - 1];
                format!("{t}\n{}", ch.to_string().repeat(width(&t)))
            }
            Block::Code { lang, text } => {
                let head = if lang.is_empty() {
                    "::".to_string()
                } else {
                    format!(".. code:: {lang}")
                };
                format!("{head}\n\n{}", indent(text, 3))
            }
            Block::Quote(b) => indent(&self.blocks(b), 3),
            Block::List { kind, tight, items } => {
                let mut out = vec![];
                for (n, it) in items.iter().enumerate() {
                    let marker = match kind {
                        ListKind::Bullet => "-".to_string(),
                        ListKind::Ordered(s) => format!("{}.", s + n as u64),
                    };
                    let task = match it.task {
                        Some(true) => "☒ ",
                        Some(false) => "☐ ",
                        None => "",
                    };
                    let body = self.blocks(&it.blocks);
                    out.push(format!(
                        "{marker} {task}{}",
                        hang(&body, marker.chars().count() + 1)
                    ));
                }
                // Docutils needs a blank line after a nested list.
                let nested = items.iter().any(|it| it.blocks.len() > 1);
                out.join(if *tight && !nested { "\n" } else { "\n\n" })
            }
            Block::Definitions(d) => d
                .iter()
                .map(|(t, defs)| {
                    let mut s = self.inlines(t);
                    for def in defs {
                        s.push('\n');
                        s.push_str(&indent(&self.blocks(def), 3));
                    }
                    s
                })
                .collect::<Vec<_>>()
                .join("\n\n"),
            Block::Table(t) => {
                let mut rows: Vec<Vec<String>> = vec![];
                for r in t.head.iter().chain(t.rows.iter()) {
                    let cells = r
                        .iter()
                        .map(|c| self.blocks(c).replace("\n\n", " ").replace('\n', " "))
                        .collect();
                    rows.push(cells);
                }
                let mut s = grid_table(&rows, t.head.len());
                if !t.caption.is_empty() {
                    s = format!(
                        ".. table:: {}\n\n{}",
                        self.inlines(&t.caption),
                        indent(&s, 3)
                    );
                }
                s
            }
            Block::Rule => "--------------".into(),
            Block::Raw { format, text } => match format.as_str() {
                "rst" => text.clone(),
                "html" | "latex" => format!(".. raw:: {format}\n\n{}", indent(text.trim_end(), 3)),
                _ => String::new(),
            },
            Block::Div { blocks, .. } => self.blocks(blocks),
        }
    }

    fn inlines(&mut self, v: &[Inline]) -> String {
        let mut s = String::new();
        for (k, i) in v.iter().enumerate() {
            // Inline markup must be followed by a space or punctuation.
            let next_word = matches!(v.get(k + 1), Some(Inline::Text(t)) if t.starts_with(|c: char| c.is_alphanumeric()));
            let before = s.len();
            match i {
                Inline::Text(t) => s.push_str(&escape(t)),
                Inline::Space => s.push(' '),
                Inline::SoftBreak => s.push('\n'),
                Inline::LineBreak => s.push('\n'),
                Inline::Emph(c) => s.push_str(&format!("*{}*", self.inlines(c))),
                Inline::Strong(c) => s.push_str(&format!("**{}**", self.inlines(c))),
                Inline::Strike(c) => s.push_str(&format!("[STRIKEOUT:{}]", self.inlines(c))),
                Inline::Super(c) => s.push_str(&format!(":sup:`{}`", stringify(c))),
                Inline::Sub(c) => s.push_str(&format!(":sub:`{}`", stringify(c))),
                Inline::Underline(c) | Inline::SmallCaps(c) | Inline::Span(c) => {
                    s.push_str(&self.inlines(c))
                }
                Inline::Quoted { double, content } => {
                    let (o, c) = if *double {
                        ('“', '”')
                    } else {
                        ('‘', '’')
                    };
                    s.push(o);
                    s.push_str(&self.inlines(content));
                    s.push(c);
                }
                Inline::Code(t) => s.push_str(&format!("``{t}``")),
                Inline::Link { url, content, .. } => {
                    let text = stringify(content);
                    if text == *url {
                        s.push_str(url);
                    } else {
                        s.push_str(&format!(
                            "`{} <{url}>`__",
                            text.replace('`', "\\`").replace('<', "\\<")
                        ));
                    }
                }
                Inline::Image { url, alt, .. } => {
                    self.n_images += 1;
                    let name = {
                        let a = stringify(alt);
                        if a.is_empty() {
                            format!("image{}", self.n_images)
                        } else {
                            a
                        }
                    };
                    s.push_str(&format!("|{name}|"));
                    self.subs.push(format!(".. |{name}| image:: {url}"));
                }
                Inline::Math { display, tex } => {
                    if *display {
                        s.push_str(&format!("\n\n.. math::\n\n{}\n\n", indent(tex, 3)));
                    } else {
                        s.push_str(&format!(":math:`{tex}`"));
                    }
                }
                Inline::Note(b) => {
                    let n = self.notes.add(b);
                    s.push_str(&format!(" [{n}]_"));
                }
                Inline::Raw { format, text } => {
                    if format == "rst" {
                        s.push_str(text);
                    }
                }
            }
            let markup = !matches!(
                i,
                Inline::Text(_) | Inline::Space | Inline::SoftBreak | Inline::LineBreak
            );
            if markup && next_word && s.len() > before {
                s.push_str("\\ ");
            }
        }
        s
    }
}

fn escape(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        if matches!(c, '\\' | '*' | '`' | '|' | '_') {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// A grid table; the first `head` rows are the header.
pub fn grid_table(rows: &[Vec<String>], head: usize) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let widths: Vec<usize> = (0..cols)
        .map(|j| {
            rows.iter()
                .map(|r| r.get(j).map_or(0, |c| c.chars().count()))
                .max()
                .unwrap_or(0)
                .max(1)
        })
        .collect();
    let border = |ch: char| {
        let mut s = String::from("+");
        for w in &widths {
            s.push_str(&ch.to_string().repeat(w + 2));
            s.push('+');
        }
        s
    };
    let mut out = vec![border('-')];
    for (i, r) in rows.iter().enumerate() {
        let mut line = String::from("|");
        for (j, w) in widths.iter().enumerate() {
            let c = r.get(j).map(String::as_str).unwrap_or("");
            line.push_str(&format!(" {c}{} |", " ".repeat(w - c.chars().count())));
        }
        out.push(line);
        out.push(border(if i + 1 == head { '=' } else { '-' }));
    }
    out.join("\n")
}

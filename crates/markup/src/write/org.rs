//! Emacs Org mode.

use crate::util::{hang, stringify, Notes};
use crate::{Block, Doc, Inline, ListKind, Options};

pub fn write(doc: &Doc, opts: &Options) -> String {
    let mut w = W {
        notes: Notes::new(),
    };
    let mut out = String::new();
    if opts.standalone {
        if let Some(t) = &doc.meta.title {
            out.push_str(&format!("#+title: {}\n", w.inlines(t)));
        }
        if !doc.meta.authors.is_empty() {
            let a: Vec<String> = doc.meta.authors.iter().map(|a| w.inlines(a)).collect();
            out.push_str(&format!("#+author: {}\n", a.join(", ")));
        }
        if let Some(d) = &doc.meta.date {
            out.push_str(&format!("#+date: {}\n", w.inlines(d)));
        }
        if !out.is_empty() {
            out.push('\n');
        }
    }
    out.push_str(&w.blocks(&doc.blocks));
    let items = std::mem::take(&mut w.notes.items);
    if !items.is_empty() {
        out.push_str("\n\n* Footnotes\n");
        for (i, n) in items.iter().enumerate() {
            let body = w.blocks(n);
            out.push_str(&format!("\n[fn:{}] {}\n", i + 1, body));
        }
    }
    out
}

struct W {
    notes: Notes,
}

impl W {
    fn blocks(&mut self, blocks: &[Block]) -> String {
        blocks
            .iter()
            .map(|b| self.block(b))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn block(&mut self, b: &Block) -> String {
        match b {
            Block::Para(i) | Block::Plain(i) => {
                let t = self.inlines(i);
                if t.starts_with('*') || t.starts_with("#+") {
                    format!("\u{200b}{t}")
                } else {
                    t
                }
            }
            Block::Heading { level, content, .. } => {
                format!(
                    "{} {}",
                    "*".repeat(*level as usize),
                    self.inlines(content).replace('\n', " ")
                )
            }
            Block::Code { lang, text } => {
                if lang.is_empty() {
                    format!("#+begin_example\n{text}\n#+end_example")
                } else {
                    format!("#+begin_src {lang}\n{text}\n#+end_src")
                }
            }
            Block::Quote(b) => format!("#+begin_quote\n{}\n#+end_quote", self.blocks(b)),
            Block::List { kind, tight, items } => {
                let mut out = vec![];
                for (n, it) in items.iter().enumerate() {
                    let marker = match kind {
                        ListKind::Bullet => "-".to_string(),
                        ListKind::Ordered(s) => format!("{}.", s + n as u64),
                    };
                    let task = match it.task {
                        Some(true) => "[X] ",
                        Some(false) => "[ ] ",
                        None => "",
                    };
                    let body = if *tight {
                        it.blocks
                            .iter()
                            .map(|b| self.block(b))
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join("\n")
                    } else {
                        self.blocks(&it.blocks)
                    };
                    out.push(format!(
                        "{marker} {task}{}",
                        hang(&body, marker.chars().count() + 1)
                    ));
                }
                out.join(if *tight { "\n" } else { "\n\n" })
            }
            Block::Definitions(d) => d
                .iter()
                .map(|(t, defs)| {
                    let body: Vec<String> = defs.iter().map(|def| self.blocks(def)).collect();
                    format!("- {} :: {}", self.inlines(t), hang(&body.join("\n\n"), 2))
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Table(t) => {
                let mut lines = vec![];
                if !t.caption.is_empty() {
                    lines.push(format!("#+caption: {}", self.inlines(&t.caption)));
                }
                let row = |w: &mut Self, r: &Vec<Vec<Block>>| {
                    let cells: Vec<String> = r
                        .iter()
                        .map(|c| w.blocks(c).replace('\n', " ").replace('|', "\\vert{}"))
                        .collect();
                    format!("| {} |", cells.join(" | "))
                };
                for r in &t.head {
                    lines.push(row(self, r));
                }
                if !t.head.is_empty() {
                    let cols = t.aligns.len().max(1);
                    lines.push(format!("|{}|", vec!["---"; cols].join("+")));
                }
                for r in &t.rows {
                    lines.push(row(self, r));
                }
                lines.join("\n")
            }
            Block::Rule => "-----".into(),
            Block::Raw { format, text } => match format.as_str() {
                "org" => text.clone(),
                "html" | "latex" => {
                    format!("#+begin_export {format}\n{}\n#+end_export", text.trim_end())
                }
                _ => String::new(),
            },
            Block::Div { blocks, .. } => self.blocks(blocks),
        }
    }

    fn inlines(&mut self, v: &[Inline]) -> String {
        let mut s = String::new();
        for i in v {
            match i {
                Inline::Text(t) => s.push_str(t),
                Inline::Space => s.push(' '),
                Inline::SoftBreak => s.push('\n'),
                Inline::LineBreak => s.push_str("\\\\\n"),
                Inline::Emph(c) => s.push_str(&format!("/{}/", self.inlines(c))),
                Inline::Strong(c) => s.push_str(&format!("*{}*", self.inlines(c))),
                Inline::Strike(c) => s.push_str(&format!("+{}+", self.inlines(c))),
                Inline::Underline(c) => s.push_str(&format!("_{}_", self.inlines(c))),
                Inline::Super(c) => s.push_str(&format!("^{{{}}}", self.inlines(c))),
                Inline::Sub(c) => s.push_str(&format!("_{{{}}}", self.inlines(c))),
                Inline::SmallCaps(c) | Inline::Span(c) => s.push_str(&self.inlines(c)),
                Inline::Quoted { double, content } => {
                    let q = if *double { '"' } else { '\'' };
                    s.push(q);
                    s.push_str(&self.inlines(content));
                    s.push(q);
                }
                Inline::Code(t) => s.push_str(&format!("={t}=")),
                Inline::Link { url, content, .. } => {
                    let text = self.inlines(content);
                    if stringify(content) == *url {
                        s.push_str(&format!("[[{url}]]"));
                    } else {
                        s.push_str(&format!("[[{url}][{text}]]"));
                    }
                }
                Inline::Image { url, .. } => s.push_str(&format!("[[{url}]]")),
                Inline::Math { display, tex } => {
                    if *display {
                        s.push_str(&format!("\\[{tex}\\]"));
                    } else {
                        s.push_str(&format!("\\({tex}\\)"));
                    }
                }
                Inline::Note(b) => {
                    let n = self.notes.add(b);
                    s.push_str(&format!("[fn:{n}]"));
                }
                Inline::Raw { format, text } => match format.as_str() {
                    "org" => s.push_str(text),
                    "html" | "latex" => s.push_str(&format!("@@{format}:{text}@@")),
                    _ => {}
                },
            }
        }
        s
    }
}

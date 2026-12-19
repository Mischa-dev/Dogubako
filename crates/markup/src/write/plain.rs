//! Plain text: structure kept through spacing and simple markers only.

use crate::util::{hang, indent, Notes};
use crate::{Block, Doc, Inline, ListKind};

pub fn write(doc: &Doc) -> String {
    let mut w = W {
        notes: Notes::new(),
    };
    let mut out = w.blocks(&doc.blocks);
    let items = std::mem::take(&mut w.notes.items);
    for (i, n) in items.iter().enumerate() {
        let body = w.blocks(n);
        out.push_str(&format!("\n\n[{}] {}", i + 1, hang(&body, 4)));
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
            Block::Para(i) | Block::Plain(i) => self.inlines(i),
            Block::Heading { content, .. } => self.inlines(content),
            Block::Code { text, .. } => indent(text, 4),
            Block::Quote(b) => indent(&self.blocks(b), 2),
            Block::List { kind, tight, items } => {
                let mut out = vec![];
                for (n, it) in items.iter().enumerate() {
                    let marker = match kind {
                        ListKind::Bullet => "-".to_string(),
                        ListKind::Ordered(s) => format!("{}.", s + n as u64),
                    };
                    let task = match it.task {
                        Some(true) => "[x] ",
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
                    let mut s = self.inlines(t);
                    for def in defs {
                        s.push('\n');
                        s.push_str(&indent(&self.blocks(def), 4));
                    }
                    s
                })
                .collect::<Vec<_>>()
                .join("\n\n"),
            Block::Table(t) => {
                let cell = |w: &mut Self, c: &[Block]| w.blocks(c).replace('\n', " ");
                let rows: Vec<Vec<String>> = t
                    .head
                    .iter()
                    .chain(t.rows.iter())
                    .map(|r| r.iter().map(|c| cell(self, c)).collect())
                    .collect();
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                let widths: Vec<usize> = (0..cols)
                    .map(|j| {
                        rows.iter()
                            .map(|r| r.get(j).map_or(0, |c| c.chars().count()))
                            .max()
                            .unwrap_or(0)
                    })
                    .collect();
                let line = |r: &Vec<String>| {
                    r.iter()
                        .enumerate()
                        .map(|(j, c)| format!("{c:<w$}", w = widths[j]))
                        .collect::<Vec<_>>()
                        .join("  ")
                        .trim_end()
                        .to_string()
                };
                let mut out = vec![];
                for (i, r) in rows.iter().enumerate() {
                    out.push(line(r));
                    if i + 1 == t.head.len() {
                        out.push(
                            widths
                                .iter()
                                .map(|w| "-".repeat(*w))
                                .collect::<Vec<_>>()
                                .join("  "),
                        );
                    }
                }
                if !t.caption.is_empty() {
                    out.push(String::new());
                    out.push(self.inlines(&t.caption));
                }
                out.join("\n")
            }
            Block::Rule => {
                "--------------------------------------------------------------------------------"
                    .into()
            }
            Block::Raw { .. } => String::new(),
            Block::Div { blocks, .. } => self.blocks(blocks),
        }
    }

    fn inlines(&mut self, v: &[Inline]) -> String {
        let mut s = String::new();
        for i in v {
            match i {
                Inline::Text(t) | Inline::Code(t) => s.push_str(t),
                Inline::Space => s.push(' '),
                Inline::SoftBreak => s.push('\n'),
                Inline::LineBreak => s.push('\n'),
                Inline::Emph(c)
                | Inline::Strong(c)
                | Inline::Strike(c)
                | Inline::Underline(c)
                | Inline::SmallCaps(c)
                | Inline::Span(c) => s.push_str(&self.inlines(c)),
                Inline::Super(c) => s.push_str(&format!("^{}", self.inlines(c))),
                Inline::Sub(c) => s.push_str(&format!("_{}", self.inlines(c))),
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
                Inline::Link { content, .. } => s.push_str(&self.inlines(content)),
                Inline::Image { alt, .. } => s.push_str(&self.inlines(alt)),
                Inline::Math { tex, .. } => s.push_str(tex),
                Inline::Note(b) => {
                    let n = self.notes.add(b);
                    s.push_str(&format!("[{n}]"));
                }
                Inline::Raw { .. } => {}
            }
        }
        s
    }
}

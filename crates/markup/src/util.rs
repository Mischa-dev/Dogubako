//! Helpers shared by readers and writers.

use crate::{Block, Inline};

/// The plain text of inlines (notes left out).
pub fn stringify(inlines: &[Inline]) -> String {
    let mut s = String::new();
    push_text(inlines, &mut s);
    s
}

fn push_text(inlines: &[Inline], s: &mut String) {
    for i in inlines {
        match i {
            Inline::Text(t) | Inline::Code(t) => s.push_str(t),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => s.push(' '),
            Inline::Math { tex, .. } => s.push_str(tex),
            Inline::Emph(c)
            | Inline::Strong(c)
            | Inline::Strike(c)
            | Inline::Super(c)
            | Inline::Sub(c)
            | Inline::Underline(c)
            | Inline::SmallCaps(c)
            | Inline::Span(c) => push_text(c, s),
            Inline::Quoted { double, content } => {
                let q = if *double {
                    ('“', '”')
                } else {
                    ('‘', '’')
                };
                s.push(q.0);
                push_text(content, s);
                s.push(q.1);
            }
            Inline::Link { content, .. } => push_text(content, s),
            Inline::Image { alt, .. } => push_text(alt, s),
            Inline::Note(_) | Inline::Raw { .. } => {}
        }
    }
}

/// Pandoc's `auto_identifiers`: lower case, letters, digits, `_-.` kept,
/// spaces to hyphens, everything before the first letter dropped.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() || matches!(c, '_' | '-' | '.') {
            out.extend(c.to_lowercase());
        } else if c.is_whitespace() {
            out.push('-');
        }
    }
    let start = out.find(|c: char| c.is_alphabetic()).unwrap_or(out.len());
    let s = out[start..].to_string();
    if s.is_empty() {
        "section".into()
    } else {
        s
    }
}

/// Give every heading without an id a unique one derived from its text.
pub fn assign_ids(blocks: &mut [Block]) {
    let mut seen = std::collections::HashMap::<String, usize>::new();
    fn walk(blocks: &mut [Block], seen: &mut std::collections::HashMap<String, usize>) {
        for b in blocks {
            match b {
                Block::Heading { id, content, .. } => {
                    let base = if id.is_empty() {
                        slug(&stringify(content))
                    } else {
                        id.clone()
                    };
                    let n = seen.entry(base.clone()).or_insert(0);
                    *id = if *n == 0 { base } else { format!("{base}-{n}") };
                    *n += 1;
                }
                Block::Quote(b) | Block::Div { blocks: b, .. } => walk(b, seen),
                Block::List { items, .. } => {
                    for it in items {
                        walk(&mut it.blocks, seen);
                    }
                }
                _ => {}
            }
        }
    }
    walk(blocks, &mut seen);
}

/// Merge neighbouring text runs and turn whitespace into [`Inline::Space`].
pub fn normalize(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    for i in inlines {
        match i {
            Inline::Text(t) if t.is_empty() => {}
            Inline::Text(t) => {
                for (k, part) in split_spaces(&t).into_iter().enumerate() {
                    let _ = k;
                    match part {
                        None => push_space(&mut out),
                        Some(w) => match out.last_mut() {
                            Some(Inline::Text(prev)) => prev.push_str(w),
                            _ => out.push(Inline::Text(w.to_string())),
                        },
                    }
                }
            }
            Inline::Space => push_space(&mut out),
            other => out.push(other),
        }
    }
    out
}

fn push_space(out: &mut Vec<Inline>) {
    if !matches!(
        out.last(),
        Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
    ) {
        out.push(Inline::Space);
    }
}

/// Words and the whitespace runs between them (`None`).
fn split_spaces(t: &str) -> Vec<Option<&str>> {
    let mut v = vec![];
    let mut start = 0;
    let mut in_space = false;
    for (i, c) in t.char_indices() {
        let sp = c == ' ' || c == '\t' || c == '\n' || c == '\r';
        if sp && !in_space {
            if i > start {
                v.push(Some(&t[start..i]));
            }
            v.push(None);
            in_space = true;
        } else if !sp && in_space {
            start = i;
            in_space = false;
        }
    }
    if !in_space && start < t.len() {
        v.push(Some(&t[start..]));
    }
    v
}

/// Drop leading and trailing spaces and breaks.
pub fn trim(mut v: Vec<Inline>) -> Vec<Inline> {
    while matches!(
        v.last(),
        Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
    ) {
        v.pop();
    }
    let lead = v
        .iter()
        .take_while(|i| matches!(i, Inline::Space | Inline::SoftBreak | Inline::LineBreak))
        .count();
    v.drain(..lead);
    v
}

/// Escape for XML/HTML text and attribute values.
pub fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            _ => o.push(c),
        }
    }
    o
}

/// Collect the notes of a document in order of reference, replacing each
/// with its number, for writers that put notes at the end.
pub struct Notes {
    pub items: Vec<Vec<Block>>,
}

impl Notes {
    pub fn new() -> Self {
        Notes { items: vec![] }
    }
    /// Store a note and return its 1-based number.
    pub fn add(&mut self, blocks: &[Block]) -> usize {
        self.items.push(blocks.to_vec());
        self.items.len()
    }
}

/// Indent every non-empty line by `n` spaces.
pub fn indent(text: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    text.lines()
        .map(|l| {
            if l.is_empty() {
                String::new()
            } else {
                format!("{pad}{l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Indent lines after the first by `n` spaces (for list item bodies).
pub fn hang(text: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    let mut out = String::new();
    for (i, l) in text.lines().enumerate() {
        if i > 0 {
            out.push('\n');
            if !l.is_empty() {
                out.push_str(&pad);
            }
        }
        out.push_str(l);
    }
    out
}

/// Call `f` on every inline sequence in `blocks`, innermost first.
pub fn walk_inlines(blocks: &mut [Block], f: &mut dyn FnMut(&mut Vec<Inline>)) {
    fn inl(v: &mut Vec<Inline>, f: &mut dyn FnMut(&mut Vec<Inline>)) {
        for i in v.iter_mut() {
            match i {
                Inline::Emph(c)
                | Inline::Strong(c)
                | Inline::Strike(c)
                | Inline::Super(c)
                | Inline::Sub(c)
                | Inline::Underline(c)
                | Inline::SmallCaps(c)
                | Inline::Span(c)
                | Inline::Link { content: c, .. }
                | Inline::Image { alt: c, .. }
                | Inline::Quoted { content: c, .. } => inl(c, f),
                Inline::Note(b) => walk_inlines(b, f),
                _ => {}
            }
        }
        f(v);
    }
    for b in blocks {
        match b {
            Block::Para(v) | Block::Plain(v) | Block::Heading { content: v, .. } => inl(v, f),
            Block::Quote(b) | Block::Div { blocks: b, .. } => walk_inlines(b, f),
            Block::List { items, .. } => {
                for it in items {
                    walk_inlines(&mut it.blocks, f);
                }
            }
            Block::Definitions(d) => {
                for (t, defs) in d {
                    inl(t, f);
                    for def in defs {
                        walk_inlines(def, f);
                    }
                }
            }
            Block::Table(t) => {
                inl(&mut t.caption, f);
                for row in t.head.iter_mut().chain(t.rows.iter_mut()) {
                    for cell in row {
                        walk_inlines(cell, f);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_like_pandoc() {
        assert_eq!(slug("Hello, World!"), "hello-world");
        assert_eq!(slug("1. Intro"), "intro");
        assert_eq!(slug("!!!"), "section");
    }

    #[test]
    fn normalize_splits_spaces() {
        let v = normalize(vec![Inline::Text("a  b ".into()), Inline::Text("c".into())]);
        assert_eq!(
            v,
            vec![
                Inline::Text("a".into()),
                Inline::Space,
                Inline::Text("b".into()),
                Inline::Space,
                Inline::Text("c".into())
            ]
        );
    }
}

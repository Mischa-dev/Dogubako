//! Markdown: Pandoc's, GitHub's and plain CommonMark.

use crate::util::{hang, slug, stringify, Notes};
use crate::{Block, Doc, Inline, ListKind, Options};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Pandoc,
    Gfm,
    CommonMark,
}

pub fn write(doc: &Doc, flavor: Flavor, opts: &Options) -> String {
    let mut w = W {
        flavor,
        notes: Notes::new(),
    };
    let mut out = String::new();
    if opts.standalone && flavor == Flavor::Pandoc {
        let mut y = String::new();
        if let Some(t) = &doc.meta.title {
            y.push_str(&format!("title: {}\n", yaml_str(&w.inlines(t))));
        }
        match doc.meta.authors.len() {
            0 => {}
            1 => y.push_str(&format!(
                "author: {}\n",
                yaml_str(&w.inlines(&doc.meta.authors[0]))
            )),
            _ => {
                y.push_str("author:\n");
                for a in &doc.meta.authors {
                    y.push_str(&format!("- {}\n", yaml_str(&w.inlines(a))));
                }
            }
        }
        if let Some(d) = &doc.meta.date {
            y.push_str(&format!("date: {}\n", yaml_str(&w.inlines(d))));
        }
        if !y.is_empty() {
            out.push_str(&format!("---\n{y}---\n\n"));
        }
    }
    out.push_str(&w.blocks(&doc.blocks));
    if !w.notes.items.is_empty() {
        let items = std::mem::take(&mut w.notes.items);
        for (i, n) in items.iter().enumerate() {
            let body = w.blocks(n);
            out.push_str(&format!("\n\n[^{}]: {}", i + 1, hang(&body, 4)));
        }
    }
    out
}

fn yaml_str(s: &str) -> String {
    if s.contains(':')
        || s.contains('#')
        || s.starts_with(['*', '&', '!', '[', '{', '"', '\'', '-', '>', '|', '@', '`'])
    {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

struct W {
    flavor: Flavor,
    notes: Notes,
}

impl W {
    fn blocks(&mut self, blocks: &[Block]) -> String {
        let mut parts: Vec<String> = vec![];
        let mut prev_list: Option<bool> = None;
        for b in blocks {
            let s = self.block(b);
            if s.is_empty() {
                continue;
            }
            // Two lists of the same kind in a row would merge; separate them.
            let kind = match b {
                Block::List {
                    kind: ListKind::Bullet,
                    ..
                } => Some(false),
                Block::List {
                    kind: ListKind::Ordered(_),
                    ..
                } => Some(true),
                _ => None,
            };
            if kind.is_some() && kind == prev_list {
                parts.push("<!-- -->".into());
            }
            prev_list = kind;
            parts.push(s);
        }
        parts.join("\n\n")
    }

    /// Blocks of a tight list item: a nested list follows its text directly.
    fn tight_blocks(&mut self, blocks: &[Block]) -> String {
        let parts: Vec<String> = blocks
            .iter()
            .map(|b| self.block(b))
            .filter(|s| !s.is_empty())
            .collect();
        parts.join("\n")
    }

    fn block(&mut self, b: &Block) -> String {
        let pandoc = self.flavor == Flavor::Pandoc;
        match b {
            Block::Para(i) | Block::Plain(i) => escape_line_start(&self.inlines(i)),
            Block::Heading { level, id, content } => {
                let text = self.inlines(content);
                let attr = if pandoc && !id.is_empty() && *id != slug(&stringify(content)) {
                    format!(" {{#{id}}}")
                } else {
                    String::new()
                };
                format!("{} {text}{attr}", "#".repeat(*level as usize))
            }
            Block::Code { lang, text } => {
                let mut fence = "```".to_string();
                while text.contains(&fence) {
                    fence.push('`');
                }
                format!("{fence}{lang}\n{text}\n{fence}")
            }
            Block::Quote(b) => self
                .blocks(b)
                .lines()
                .map(|l| {
                    if l.is_empty() {
                        ">".to_string()
                    } else {
                        format!("> {l}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Block::List { kind, tight, items } => {
                let mut out = vec![];
                for (n, it) in items.iter().enumerate() {
                    let marker = match kind {
                        ListKind::Bullet => "-".to_string(),
                        ListKind::Ordered(start) => format!("{}.", start + n as u64),
                    };
                    let task = match it.task {
                        Some(true) if self.flavor != Flavor::CommonMark => "[x] ",
                        Some(false) if self.flavor != Flavor::CommonMark => "[ ] ",
                        _ => "",
                    };
                    let width = marker.chars().count() + 1;
                    let body = if *tight {
                        self.tight_blocks(&it.blocks)
                    } else {
                        self.blocks(&it.blocks)
                    };
                    out.push(format!("{marker} {task}{}", hang(&body, width)));
                }
                out.join(if *tight { "\n" } else { "\n\n" })
            }
            Block::Definitions(d) => {
                let mut out = vec![];
                for (term, defs) in d {
                    if pandoc {
                        let mut s = self.inlines(term);
                        for def in defs {
                            s.push_str(&format!("\n\n:   {}", hang(&self.blocks(def), 4)));
                        }
                        out.push(s);
                    } else {
                        out.push(format!("**{}**", self.inlines(term)));
                        for def in defs {
                            out.push(self.blocks(def));
                        }
                    }
                }
                out.join("\n\n")
            }
            Block::Table(t) => {
                if self.flavor == Flavor::CommonMark {
                    return crate::write::html::write(
                        &Doc {
                            blocks: vec![b.clone()],
                            ..Default::default()
                        },
                        &Options::default(),
                    )
                    .trim_end()
                    .to_string();
                }
                let cell = |w: &mut Self, c: &[Block]| -> String {
                    w.blocks(c)
                        .replace("\n\n", " ")
                        .replace('\n', " ")
                        .replace('|', "\\|")
                };
                let cols = t.aligns.len().max(1);
                let head: Vec<String> = match t.head.first() {
                    Some(r) => r.iter().map(|c| cell(self, c)).collect(),
                    None => vec![String::new(); cols],
                };
                let mut lines = vec![format!("| {} |", head.join(" | "))];
                lines.push(format!(
                    "|{}|",
                    t.aligns
                        .iter()
                        .map(|a| match a {
                            crate::Align::Default => "---",
                            crate::Align::Left => ":---",
                            crate::Align::Center => ":---:",
                            crate::Align::Right => "---:",
                        })
                        .collect::<Vec<_>>()
                        .join("|")
                ));
                for r in t.head.iter().skip(1).chain(t.rows.iter()) {
                    let cells: Vec<String> = r.iter().map(|c| cell(self, c)).collect();
                    lines.push(format!("| {} |", cells.join(" | ")));
                }
                if !t.caption.is_empty() && pandoc {
                    lines.push(String::new());
                    lines.push(format!(": {}", self.inlines(&t.caption)));
                }
                lines.join("\n")
            }
            Block::Rule => {
                "------------------------------------------------------------------------".into()
            }
            Block::Raw { format, text } => {
                if format == "html" {
                    text.trim_end().to_string()
                } else {
                    String::new()
                }
            }
            Block::Div { class, blocks } => {
                let inner = self.blocks(blocks);
                if pandoc {
                    let cls: Vec<String> =
                        class.split_whitespace().map(|c| format!(".{c}")).collect();
                    if cls.is_empty() {
                        format!(":::\n{inner}\n:::")
                    } else {
                        format!("::: {{{}}}\n{inner}\n:::", cls.join(" "))
                    }
                } else {
                    inner
                }
            }
        }
    }

    fn inlines(&mut self, v: &[Inline]) -> String {
        let mut s = String::new();
        for i in v {
            self.inline(i, &mut s);
        }
        s
    }

    fn inline(&mut self, i: &Inline, s: &mut String) {
        let pandoc = self.flavor == Flavor::Pandoc;
        let ext = self.flavor != Flavor::CommonMark;
        match i {
            Inline::Text(t) => s.push_str(&self.escape(t)),
            Inline::Space => s.push(' '),
            Inline::SoftBreak => s.push('\n'),
            Inline::LineBreak => s.push_str("\\\n"),
            Inline::Emph(c) => s.push_str(&format!("*{}*", self.inlines(c))),
            Inline::Strong(c) => s.push_str(&format!("**{}**", self.inlines(c))),
            Inline::Strike(c) if ext => s.push_str(&format!("~~{}~~", self.inlines(c))),
            Inline::Strike(c) => s.push_str(&format!("<del>{}</del>", self.inlines(c))),
            Inline::Super(c) if pandoc => {
                s.push_str(&format!("^{}^", self.inlines(c).replace(' ', "\\ ")))
            }
            Inline::Super(c) => s.push_str(&format!("<sup>{}</sup>", self.inlines(c))),
            Inline::Sub(c) if pandoc => {
                s.push_str(&format!("~{}~", self.inlines(c).replace(' ', "\\ ")))
            }
            Inline::Sub(c) => s.push_str(&format!("<sub>{}</sub>", self.inlines(c))),
            Inline::Underline(c) if pandoc => {
                s.push_str(&format!("[{}]{{.underline}}", self.inlines(c)))
            }
            Inline::Underline(c) => s.push_str(&format!("<u>{}</u>", self.inlines(c))),
            Inline::SmallCaps(c) if pandoc => {
                s.push_str(&format!("[{}]{{.smallcaps}}", self.inlines(c)))
            }
            Inline::SmallCaps(c) | Inline::Span(c) => s.push_str(&self.inlines(c)),
            Inline::Quoted { double, content } => {
                let q = if *double { '"' } else { '\'' };
                s.push(q);
                s.push_str(&self.inlines(content));
                s.push(q);
            }
            Inline::Code(t) => s.push_str(&code_span(t)),
            Inline::Link {
                url,
                title,
                content,
            } => {
                let text = self.inlines(content);
                if title.is_empty()
                    && stringify(content) == *url
                    && url.contains(':')
                    && !url.contains(' ')
                {
                    s.push_str(&format!("<{url}>"));
                } else {
                    s.push_str(&format!("[{text}]({}{})", link_url(url), link_title(title)));
                }
            }
            Inline::Image { url, title, alt } => s.push_str(&format!(
                "![{}]({}{})",
                self.inlines(alt),
                link_url(url),
                link_title(title)
            )),
            Inline::Math { display, tex } => {
                if *display {
                    s.push_str(&format!("$${tex}$$"));
                } else {
                    s.push_str(&format!("${tex}$"));
                }
            }
            Inline::Note(b) => {
                let n = self.notes.add(b);
                s.push_str(&format!("[^{n}]"));
            }
            Inline::Raw { format, text } => {
                if format == "html" {
                    s.push_str(text);
                }
            }
        }
    }

    fn escape(&self, t: &str) -> String {
        let mut o = String::with_capacity(t.len());
        let pandoc = self.flavor == Flavor::Pandoc;
        for c in t.chars() {
            match c {
                '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' => {
                    o.push('\\');
                    o.push(c);
                }
                '$' | '^' if pandoc => {
                    o.push('\\');
                    o.push(c);
                }
                '~' if self.flavor != Flavor::CommonMark => {
                    o.push('\\');
                    o.push(c);
                }
                // Smart punctuation is written back as ASCII in Pandoc's
                // Markdown, which reads it as smart again.
                '“' | '”' if pandoc => o.push('"'),
                '‘' | '’' if pandoc => o.push('\''),
                '–' if pandoc => o.push_str("--"),
                '—' if pandoc => o.push_str("---"),
                '…' if pandoc => o.push_str("..."),
                _ => o.push(c),
            }
        }
        o
    }
}

/// A paragraph line that would read as a heading, list or quote gets escaped.
fn escape_line_start(s: &str) -> String {
    let t = s;
    if t.starts_with('#') || t.starts_with("- ") || t.starts_with("+ ") || t.starts_with("* ") {
        return format!("\\{t}");
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && (t[digits..].starts_with(". ") || t[digits..].starts_with(") ")) {
        return format!("{}\\{}", &t[..digits], &t[digits..]);
    }
    t.to_string()
}

fn code_span(t: &str) -> String {
    let mut ticks = "`".to_string();
    while t.contains(&ticks) {
        ticks.push('`');
    }
    let pad = if t.starts_with('`') || t.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{ticks}{pad}{t}{pad}{ticks}")
}

fn link_url(u: &str) -> String {
    if u.contains(' ') || u.contains('(') || u.contains(')') {
        format!("<{u}>")
    } else {
        u.to_string()
    }
}

fn link_title(t: &str) -> String {
    if t.is_empty() {
        String::new()
    } else {
        format!(" \"{}\"", t.replace('"', "\\\""))
    }
}

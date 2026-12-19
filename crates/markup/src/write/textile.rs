//! Textile.

use crate::util::{stringify, xml_escape as esc, Notes};
use crate::{Align, Block, Doc, Inline, ListKind};

pub fn write(doc: &Doc) -> String {
    let mut w = W {
        notes: Notes::new(),
    };
    let mut out = w.blocks(&doc.blocks, "");
    let items = std::mem::take(&mut w.notes.items);
    for (i, n) in items.iter().enumerate() {
        let body = w.blocks(n, "");
        out.push_str(&format!("\n\nfn{}. {}", i + 1, body.replace("\n\n", " ")));
    }
    out
}

struct W {
    notes: Notes,
}

impl W {
    fn blocks(&mut self, bs: &[Block], prefix: &str) -> String {
        bs.iter()
            .map(|b| self.block(b, prefix))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn block(&mut self, b: &Block, prefix: &str) -> String {
        match b {
            Block::Para(i) | Block::Plain(i) => {
                let t = self.inlines(i);
                // Text that looks like a block signature ("h1. ", "bq. ") is escaped.
                if t.len() > 2
                    && t.split_once(". ").is_some_and(|(sig, _)| {
                        sig.len() <= 4 && sig.chars().all(|c| c.is_ascii_alphanumeric())
                    })
                {
                    format!("p. {t}")
                } else {
                    t
                }
            }
            Block::Heading { level, id, content } => {
                let id = if id.is_empty() {
                    String::new()
                } else {
                    format!("(#{id})")
                };
                format!("h{level}{id}. {}", self.inlines(content).replace('\n', " "))
            }
            Block::Code { lang, text } => {
                let cls = if lang.is_empty() {
                    String::new()
                } else {
                    format!("({})", lang.replace([')', '('], ""))
                };
                if text.contains("\n\n") {
                    format!("bc..{cls} {text}\n\np. ")
                } else {
                    format!("bc{cls}. {text}")
                }
            }
            Block::Quote(b) => {
                if let [Block::Para(i)] = b.as_slice() {
                    format!("bq. {}", self.inlines(i))
                } else {
                    format!("<blockquote>\n\n{}\n\n</blockquote>", self.blocks(b, ""))
                }
            }
            Block::List { kind, items, .. } => {
                let p = format!(
                    "{prefix}{}",
                    match kind {
                        ListKind::Bullet => '*',
                        ListKind::Ordered(_) => '#',
                    }
                );
                let mut out = vec![];
                for it in items {
                    let task = match it.task {
                        Some(true) => "☒ ",
                        Some(false) => "☐ ",
                        None => "",
                    };
                    let mut line = String::new();
                    let mut emitted = false;
                    for bl in &it.blocks {
                        if let Block::List { .. } = bl {
                            out.push(format!("{p} {task}{line}"));
                            line.clear();
                            emitted = true;
                            out.push(self.block(bl, &p));
                        } else {
                            if !line.is_empty() {
                                line.push_str(" <br /><br />");
                            }
                            line.push_str(&self.block(bl, "").replace('\n', " "));
                        }
                    }
                    if !emitted || !line.is_empty() {
                        out.push(format!("{p} {task}{line}"));
                    }
                }
                out.join("\n")
            }
            Block::Definitions(d) => d
                .iter()
                .map(|(t, defs)| {
                    let body: Vec<String> = defs
                        .iter()
                        .map(|def| self.blocks(def, "").replace('\n', " "))
                        .collect();
                    format!("- {} := {}", self.inlines(t), body.join(" "))
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Table(t) => {
                let mut lines = vec![];
                let al = |j: usize| match t.aligns.get(j).copied().unwrap_or_default() {
                    Align::Left => "<",
                    Align::Center => "=",
                    Align::Right => ">",
                    Align::Default => "",
                };
                for (rows, head) in [(&t.head, true), (&t.rows, false)] {
                    for r in rows {
                        let mut line = String::from("|");
                        for (j, c) in r.iter().enumerate() {
                            let a = al(j);
                            let sig = match (head, a.is_empty()) {
                                (true, _) => format!("_{a}. "),
                                (false, false) => format!("{a}. "),
                                (false, true) => String::new(),
                            };
                            line.push_str(&format!(
                                "{sig}{}|",
                                self.blocks(c, "").replace('\n', " ").replace('|', "&#124;")
                            ));
                        }
                        lines.push(line);
                    }
                }
                lines.join("\n")
            }
            Block::Rule => "<hr />".into(),
            Block::Raw { format, text } => {
                if format == "textile" || format == "html" {
                    text.clone()
                } else {
                    String::new()
                }
            }
            Block::Div { blocks, .. } => self.blocks(blocks, prefix),
        }
    }

    fn inlines(&mut self, v: &[Inline]) -> String {
        let mut s = String::new();
        for i in v {
            match i {
                Inline::Text(t) => s.push_str(&escape(t)),
                Inline::Space | Inline::SoftBreak => s.push(' '),
                Inline::LineBreak => s.push('\n'),
                Inline::Emph(c) => s.push_str(&format!("_{}_", self.inlines(c))),
                Inline::Strong(c) => s.push_str(&format!("*{}*", self.inlines(c))),
                Inline::Strike(c) => s.push_str(&format!("-{}-", self.inlines(c))),
                Inline::Super(c) => s.push_str(&format!("^{}^", self.inlines(c))),
                Inline::Sub(c) => s.push_str(&format!("~{}~", self.inlines(c))),
                Inline::Underline(c) => s.push_str(&format!("+{}+", self.inlines(c))),
                Inline::SmallCaps(c) | Inline::Span(c) => s.push_str(&self.inlines(c)),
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
                Inline::Code(t) => s.push_str(&format!("<code>{}</code>", esc(t))),
                Inline::Link { url, content, .. } => {
                    let text = self.inlines(content);
                    if stringify(content) == *url {
                        s.push_str(&format!("\"$\":{url}"));
                    } else {
                        s.push_str(&format!("\"{text}\":{url}"));
                    }
                }
                Inline::Image { url, alt, .. } => {
                    let a = stringify(alt);
                    if a.is_empty() {
                        s.push_str(&format!("!{url}!"));
                    } else {
                        s.push_str(&format!("!{url}({})!", a.replace(')', "")));
                    }
                }
                Inline::Math { tex, .. } => {
                    s.push_str(&format!("<span class=\"math\">{}</span>", esc(tex)))
                }
                Inline::Note(b) => {
                    let n = self.notes.add(b);
                    s.push_str(&format!("[{n}]"));
                }
                Inline::Raw { format, text } => {
                    if format == "textile" || format == "html" {
                        s.push_str(text);
                    }
                }
            }
        }
        s
    }
}

fn escape(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '*' | '_' | '-' | '+' | '^' | '~' | '@' | '%' | '|' | '!' | '"' => {
                o.push_str(&format!("&#{};", c as u32))
            }
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '&' => o.push_str("&amp;"),
            _ => o.push(c),
        }
    }
    o
}

//! MediaWiki markup.

use crate::util::{stringify, xml_escape as esc};
use crate::{Align, Block, Doc, Inline, ListKind};

pub fn write(doc: &Doc) -> String {
    let mut w = W { notes: false };
    let mut out = w.blocks(&doc.blocks, "");
    if w.notes {
        out.push_str("\n\n<references />");
    }
    out
}

struct W {
    notes: bool,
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
                if let ([Inline::Image { url, alt, .. }], Block::Para(_)) = (i.as_slice(), b) {
                    return format!("[[File:{url}|thumb|none|{}]]", self.inlines(alt));
                }
                self.inlines(i).replace('\n', " ")
            }
            Block::Heading { level, content, .. } => {
                let eq = "=".repeat(*level as usize);
                format!("{eq} {} {eq}", self.inlines(content).replace('\n', " "))
            }
            Block::Code { lang, text } => {
                if lang.is_empty() {
                    format!("<pre>{}</pre>", esc(text))
                } else {
                    format!(
                        "<syntaxhighlight lang=\"{}\">{text}</syntaxhighlight>",
                        esc(lang)
                    )
                }
            }
            Block::Quote(b) => format!("<blockquote>{}</blockquote>", self.blocks(b, "")),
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
                    let mut first = true;
                    let mut line = String::new();
                    for bl in &it.blocks {
                        match bl {
                            Block::List { .. } => {
                                if !line.is_empty() || first {
                                    out.push(format!("{p} {task}{line}"));
                                    line.clear();
                                    first = false;
                                }
                                out.push(self.block(bl, &p));
                            }
                            _ => {
                                let t = self
                                    .block(bl, "")
                                    .replace("\n\n", "<br />")
                                    .replace('\n', " ");
                                if !line.is_empty() {
                                    line.push_str("<br />");
                                }
                                line.push_str(&t);
                            }
                        }
                    }
                    if !line.is_empty() || first {
                        out.push(format!("{p} {task}{line}"));
                    }
                }
                out.join("\n")
            }
            Block::Definitions(d) => d
                .iter()
                .map(|(t, defs)| {
                    let mut s = format!("; {}", self.inlines(t));
                    for def in defs {
                        s.push_str(&format!("\n: {}", self.blocks(def, "").replace('\n', " ")));
                    }
                    s
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Table(t) => {
                let mut s = String::from("{| class=\"wikitable\"\n");
                if !t.caption.is_empty() {
                    s.push_str(&format!("|+ {}\n", self.inlines(&t.caption)));
                }
                let style = |j: usize| match t.aligns.get(j).copied().unwrap_or_default() {
                    Align::Left => "style=\"text-align: left;\"| ",
                    Align::Center => "style=\"text-align: center;\"| ",
                    Align::Right => "style=\"text-align: right;\"| ",
                    Align::Default => "",
                };
                for (rows, mark) in [(&t.head, '!'), (&t.rows, '|')] {
                    for r in rows {
                        s.push_str("|-\n");
                        for (j, c) in r.iter().enumerate() {
                            s.push_str(&format!(
                                "{mark} {}{}\n",
                                style(j),
                                self.blocks(c, "").replace('\n', " ")
                            ));
                        }
                    }
                }
                s.push_str("|}");
                s
            }
            Block::Rule => "-----".into(),
            Block::Raw { format, text } => {
                if format == "mediawiki" || format == "html" {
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
                Inline::LineBreak => s.push_str("<br />"),
                Inline::Emph(c) => s.push_str(&format!("''{}''", self.inlines(c))),
                Inline::Strong(c) => s.push_str(&format!("'''{}'''", self.inlines(c))),
                Inline::Strike(c) => s.push_str(&format!("<s>{}</s>", self.inlines(c))),
                Inline::Super(c) => s.push_str(&format!("<sup>{}</sup>", self.inlines(c))),
                Inline::Sub(c) => s.push_str(&format!("<sub>{}</sub>", self.inlines(c))),
                Inline::Underline(c) => s.push_str(&format!("<u>{}</u>", self.inlines(c))),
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
                    if stringify(content) == *url {
                        s.push_str(url);
                    } else if let Some(anchor) = url.strip_prefix('#') {
                        s.push_str(&format!("[[#{anchor}|{}]]", self.inlines(content)));
                    } else {
                        s.push_str(&format!("[{url} {}]", self.inlines(content)));
                    }
                }
                Inline::Image { url, alt, .. } => {
                    s.push_str(&format!("[[File:{url}|{}]]", self.inlines(alt)))
                }
                Inline::Math { display, tex } => {
                    if *display {
                        s.push_str(&format!("<math display=\"block\">{tex}</math>"));
                    } else {
                        s.push_str(&format!("<math>{tex}</math>"));
                    }
                }
                Inline::Note(b) => {
                    self.notes = true;
                    s.push_str(&format!(
                        "<ref>{}</ref>",
                        self.blocks(b, "").replace('\n', " ")
                    ));
                }
                Inline::Raw { format, text } => {
                    if format == "mediawiki" || format == "html" {
                        s.push_str(text);
                    }
                }
            }
        }
        s
    }
}

fn escape(t: &str) -> String {
    let t = esc(t).replace("&quot;", "\"");
    // Markup that would otherwise start links, templates or formatting.
    if t.contains("''") || t.contains("[[") || t.contains("{{") || t.contains("__") {
        format!("<nowiki>{t}</nowiki>")
    } else {
        t
    }
}

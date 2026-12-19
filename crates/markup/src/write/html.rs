//! HTML5.

use crate::util::{stringify, xml_escape as esc, Notes};
use crate::{Align, Block, Doc, Inline, ListKind, Options};

const STYLE: &str = "html { color: #1a1a1a; background: #fdfdfd; }
body { margin: 0 auto; max-width: 40em; padding: 50px; hyphens: auto; overflow-wrap: break-word; font-family: Georgia, 'Times New Roman', serif; line-height: 1.5; font-size: 1.1em; }
@media (max-width: 600px) { body { font-size: 0.9em; padding: 12px; } }
h1, h2, h3, h4, h5, h6 { margin-top: 1.4em; line-height: 1.2; }
img { max-width: 100%; }
pre { overflow: auto; background: #f4f4f4; padding: 0.6em 0.8em; }
code { font-family: Menlo, Monaco, Consolas, monospace; font-size: 0.9em; }
blockquote { margin: 1em 0; padding-left: 1em; border-left: 2px solid #e6e6e6; color: #606060; }
table { border-collapse: collapse; margin: 1em 0; overflow-x: auto; display: block; }
th, td { border-bottom: 1px solid #ccc; padding: 0.25em 0.6em; }
th { border-top: 1px solid #1a1a1a; border-bottom: 1px solid #1a1a1a; }
hr { border: none; border-top: 1px solid #1a1a1a; margin: 1em 0; }
ul.task-list { list-style: none; padding-left: 1em; }
.footnotes { font-size: 0.9em; }
header { margin-bottom: 3em; text-align: center; }
";

/// Body HTML with footnotes at the end. `xhtml` writes math as MathML and
/// leaves raw HTML out, so the result is well-formed XML (for EPUB).
pub(crate) fn body(blocks: &[Block], xhtml: bool) -> String {
    let mut w = W {
        notes: Notes::new(),
        xhtml,
    };
    w.body(blocks)
}

pub fn write(doc: &Doc, opts: &Options) -> String {
    let mut w = W {
        notes: Notes::new(),
        xhtml: false,
    };
    let body = w.body(&doc.blocks);
    if !opts.standalone {
        return body;
    }

    let title = doc
        .meta
        .title
        .as_ref()
        .map(|t| stringify(t))
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| opts.fallback_title.clone());
    let mut header = String::new();
    if let Some(t) = &doc.meta.title {
        header.push_str(&format!("<h1 class=\"title\">{}</h1>\n", w.inlines(t)));
        for a in &doc.meta.authors {
            header.push_str(&format!("<p class=\"author\">{}</p>\n", w.inlines(a)));
        }
        if let Some(d) = &doc.meta.date {
            header.push_str(&format!("<p class=\"date\">{}</p>\n", w.inlines(d)));
        }
    }
    let header = if header.is_empty() {
        String::new()
    } else {
        format!("<header id=\"title-block-header\">\n{header}</header>\n")
    };
    let lang = doc.meta.lang.as_deref().unwrap_or("en");
    let authors: String = doc
        .meta
        .authors
        .iter()
        .map(|a| {
            format!(
                "  <meta name=\"author\" content=\"{}\" />\n",
                esc(&stringify(a))
            )
        })
        .collect();
    format!(
        "<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" lang=\"{lang}\" xml:lang=\"{lang}\">\n<head>\n  <meta charset=\"utf-8\" />\n  <meta name=\"generator\" content=\"Dogubako\" />\n  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0, user-scalable=yes\" />\n{authors}  <title>{}</title>\n  <style>\n{STYLE}  </style>\n</head>\n<body>\n{header}{body}</body>\n</html>\n",
        esc(&title),
        lang = esc(lang),
    )
}

struct W {
    notes: Notes,
    xhtml: bool,
}

fn align_attr(a: Align) -> &'static str {
    match a {
        Align::Default => "",
        Align::Left => " style=\"text-align: left;\"",
        Align::Center => " style=\"text-align: center;\"",
        Align::Right => " style=\"text-align: right;\"",
    }
}

impl W {
    fn body(&mut self, blocks: &[Block]) -> String {
        let mut body = self.blocks(blocks);
        if !self.notes.items.is_empty() {
            body.push_str("<section id=\"footnotes\" class=\"footnotes footnotes-end-of-document\" role=\"doc-endnotes\">\n<hr />\n<ol>\n");
            let items = std::mem::take(&mut self.notes.items);
            for (i, note) in items.iter().enumerate() {
                let n = i + 1;
                let mut inner = self.blocks(note);
                let back = format!(
                    "<a href=\"#fnref{n}\" class=\"footnote-back\" role=\"doc-backlink\">↩︎</a>"
                );
                if let Some(pos) = inner.rfind("</p>") {
                    inner.insert_str(pos, &back);
                } else {
                    inner.push_str(&back);
                }
                body.push_str(&format!("<li id=\"fn{n}\">{inner}</li>\n"));
            }
            body.push_str("</ol>\n</section>\n");
        }
        body
    }

    fn blocks(&mut self, blocks: &[Block]) -> String {
        let mut s = String::new();
        for b in blocks {
            self.block(b, &mut s);
        }
        s
    }

    fn block(&mut self, b: &Block, s: &mut String) {
        match b {
            Block::Para(i) => {
                if let [Inline::Image { url, title, alt }] = i.as_slice() {
                    // A lone image is a figure, with its alt text as caption.
                    let cap = self.inlines(alt);
                    s.push_str(&format!(
                        "<figure>\n<img src=\"{}\"{} alt=\"{}\" />\n<figcaption aria-hidden=\"true\">{cap}</figcaption>\n</figure>\n",
                        esc(url),
                        title_attr(title),
                        esc(&stringify(alt))
                    ));
                } else {
                    s.push_str(&format!("<p>{}</p>\n", self.inlines(i)));
                }
            }
            Block::Plain(i) => {
                s.push_str(&self.inlines(i));
                s.push('\n');
            }
            Block::Heading { level, id, content } => {
                let id = if id.is_empty() {
                    String::new()
                } else {
                    format!(" id=\"{}\"", esc(id))
                };
                s.push_str(&format!(
                    "<h{level}{id}>{}</h{level}>\n",
                    self.inlines(content)
                ));
            }
            Block::Code { lang, text } => {
                if lang.is_empty() {
                    s.push_str(&format!("<pre><code>{}</code></pre>\n", esc(text)));
                } else {
                    s.push_str(&format!(
                        "<pre class=\"{l}\"><code class=\"language-{l}\">{}</code></pre>\n",
                        esc(text),
                        l = esc(lang)
                    ));
                }
            }
            Block::Quote(b) => {
                s.push_str(&format!("<blockquote>\n{}</blockquote>\n", self.blocks(b)))
            }
            Block::List { kind, tight, items } => {
                let task = items.iter().any(|i| i.task.is_some());
                let (open, close) = match kind {
                    ListKind::Bullet => (
                        if task {
                            "<ul class=\"task-list\">".to_string()
                        } else {
                            "<ul>".to_string()
                        },
                        "</ul>",
                    ),
                    ListKind::Ordered(1) => ("<ol type=\"1\">".to_string(), "</ol>"),
                    ListKind::Ordered(n) => (format!("<ol start=\"{n}\" type=\"1\">"), "</ol>"),
                };
                s.push_str(&open);
                s.push('\n');
                for it in items {
                    s.push_str("<li>");
                    if let Some(done) = it.task {
                        s.push_str(&format!(
                            "<label><input type=\"checkbox\"{} />",
                            if done { " checked=\"\"" } else { "" }
                        ));
                    }
                    let mut inner = self.blocks(&it.blocks);
                    if *tight || inner.matches('\n').count() <= 1 {
                        while inner.ends_with('\n') {
                            inner.pop();
                        }
                    }
                    if it.task.is_some() {
                        // Close the label after the first line of text.
                        match inner.find('\n') {
                            Some(p) => inner.insert_str(p, "</label>"),
                            None => inner.push_str("</label>"),
                        }
                    }
                    s.push_str(&inner);
                    s.push_str("</li>\n");
                }
                s.push_str(close);
                s.push('\n');
            }
            Block::Definitions(d) => {
                s.push_str("<dl>\n");
                for (term, defs) in d {
                    s.push_str(&format!("<dt>{}</dt>\n", self.inlines(term)));
                    for def in defs {
                        let mut inner = self.blocks(def);
                        while inner.ends_with('\n') {
                            inner.pop();
                        }
                        s.push_str(&format!("<dd>{inner}</dd>\n"));
                    }
                }
                s.push_str("</dl>\n");
            }
            Block::Table(t) => {
                s.push_str("<table>\n");
                if !t.caption.is_empty() {
                    s.push_str(&format!(
                        "<caption>{}</caption>\n",
                        self.inlines(&t.caption)
                    ));
                }
                let row = |w: &mut Self, r: &[Vec<Block>], tag: &str, cls: &str, s: &mut String| {
                    s.push_str(&format!("<tr class=\"{cls}\">\n"));
                    for (j, c) in r.iter().enumerate() {
                        let mut inner = w.blocks(c);
                        while inner.ends_with('\n') {
                            inner.pop();
                        }
                        let a = align_attr(t.aligns.get(j).copied().unwrap_or_default());
                        s.push_str(&format!("<{tag}{a}>{inner}</{tag}>\n"));
                    }
                    s.push_str("</tr>\n");
                };
                if !t.head.is_empty() {
                    s.push_str("<thead>\n");
                    for r in &t.head {
                        row(self, r, "th", "header", s);
                    }
                    s.push_str("</thead>\n");
                }
                s.push_str("<tbody>\n");
                for (i, r) in t.rows.iter().enumerate() {
                    row(self, r, "td", if i % 2 == 0 { "odd" } else { "even" }, s);
                }
                s.push_str("</tbody>\n</table>\n");
            }
            Block::Rule => s.push_str("<hr />\n"),
            Block::Raw { format, text } => {
                if format == "html" && !self.xhtml {
                    s.push_str(text);
                    if !text.ends_with('\n') {
                        s.push('\n');
                    }
                }
            }
            Block::Div { class, blocks } => {
                if class.is_empty() {
                    s.push_str(&format!("<div>\n{}</div>\n", self.blocks(blocks)));
                } else {
                    s.push_str(&format!(
                        "<div class=\"{}\">\n{}</div>\n",
                        esc(class),
                        self.blocks(blocks)
                    ));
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
        match i {
            Inline::Text(t) => s.push_str(&esc(t)),
            Inline::Space => s.push(' '),
            Inline::SoftBreak => s.push('\n'),
            Inline::LineBreak => s.push_str("<br />\n"),
            Inline::Emph(c) => s.push_str(&format!("<em>{}</em>", self.inlines(c))),
            Inline::Strong(c) => s.push_str(&format!("<strong>{}</strong>", self.inlines(c))),
            Inline::Strike(c) => s.push_str(&format!("<del>{}</del>", self.inlines(c))),
            Inline::Super(c) => s.push_str(&format!("<sup>{}</sup>", self.inlines(c))),
            Inline::Sub(c) => s.push_str(&format!("<sub>{}</sub>", self.inlines(c))),
            Inline::Underline(c) => s.push_str(&format!("<u>{}</u>", self.inlines(c))),
            Inline::SmallCaps(c) => s.push_str(&format!(
                "<span class=\"smallcaps\" style=\"font-variant: small-caps;\">{}</span>",
                self.inlines(c)
            )),
            Inline::Span(c) => s.push_str(&self.inlines(c)),
            Inline::Quoted { double, content } => {
                let (o, c) = if *double {
                    ("“", "”")
                } else {
                    ("‘", "’")
                };
                s.push_str(o);
                s.push_str(&self.inlines(content));
                s.push_str(c);
            }
            Inline::Code(t) => s.push_str(&format!("<code>{}</code>", esc(t))),
            Inline::Link {
                url,
                title,
                content,
            } => s.push_str(&format!(
                "<a href=\"{}\"{}>{}</a>",
                esc(url),
                title_attr(title),
                self.inlines(content)
            )),
            Inline::Image { url, title, alt } => s.push_str(&format!(
                "<img src=\"{}\"{} alt=\"{}\" />",
                esc(url),
                title_attr(title),
                esc(&stringify(alt))
            )),
            Inline::Math { display, tex } if self.xhtml => {
                s.push_str(&crate::mathtree::tex_to_mathml(tex, *display));
            }
            Inline::Math { display, tex } => {
                if *display {
                    s.push_str(&format!(
                        "<span class=\"math display\">\\[{}\\]</span>",
                        esc(tex)
                    ));
                } else {
                    s.push_str(&format!(
                        "<span class=\"math inline\">\\({}\\)</span>",
                        esc(tex)
                    ));
                }
            }
            Inline::Note(b) => {
                let n = self.notes.add(b);
                s.push_str(&format!(
                    "<a href=\"#fn{n}\" class=\"footnote-ref\" id=\"fnref{n}\" role=\"doc-noteref\"><sup>{n}</sup></a>"
                ));
            }
            Inline::Raw { format, text } => {
                if format == "html" && !self.xhtml {
                    s.push_str(text);
                }
            }
        }
    }
}

fn title_attr(t: &str) -> String {
    if t.is_empty() {
        String::new()
    } else {
        format!(" title=\"{}\"", esc(t))
    }
}

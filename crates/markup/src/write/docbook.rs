//! DocBook 5. Headings become nested sections.

use crate::util::{stringify, xml_escape as esc};
use crate::{Align, Block, Doc, Inline, ListKind, Options};

pub fn write(doc: &Doc, opts: &Options) -> String {
    let body = sections(&doc.blocks);
    if !opts.standalone {
        return body;
    }
    let mut info = String::new();
    let title = doc
        .meta
        .title
        .as_ref()
        .map(|t| inlines(t))
        .unwrap_or_else(|| esc(&opts.fallback_title));
    info.push_str(&format!("    <title>{title}</title>\n"));
    if !doc.meta.authors.is_empty() {
        info.push_str("    <authorgroup>\n");
        for a in &doc.meta.authors {
            info.push_str(&format!(
                "      <author><personname>{}</personname></author>\n",
                inlines(a)
            ));
        }
        info.push_str("    </authorgroup>\n");
    }
    if let Some(d) = &doc.meta.date {
        info.push_str(&format!("    <date>{}</date>\n", inlines(d)));
    }
    let lang = doc
        .meta
        .lang
        .as_ref()
        .map(|l| format!(" xml:lang=\"{}\"", esc(l)))
        .unwrap_or_default();
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\n<article xmlns=\"http://docbook.org/ns/docbook\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" version=\"5.0\"{lang}>\n  <info>\n{info}  </info>\n{body}</article>\n"
    )
}

/// Nest blocks under their headings.
fn sections(bs: &[Block]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < bs.len() {
        if let Block::Heading { level, id, content } = &bs[i] {
            let end = bs[i + 1..]
                .iter()
                .position(|b| matches!(b, Block::Heading { level: l, .. } if l <= level))
                .map_or(bs.len(), |p| i + 1 + p);
            let id = if id.is_empty() {
                String::new()
            } else {
                format!(" xml:id=\"{}\"", esc(id))
            };
            out.push_str(&format!(
                "<section{id}>\n<title>{}</title>\n{}</section>\n",
                inlines(content),
                sections(&bs[i + 1..end])
            ));
            i = end;
        } else {
            out.push_str(&block(&bs[i]));
            i += 1;
        }
    }
    out
}

fn blocks(bs: &[Block]) -> String {
    bs.iter().map(block).collect()
}

fn block(b: &Block) -> String {
    match b {
        Block::Para(i) | Block::Plain(i) => {
            if let ([Inline::Image { url, alt, .. }], Block::Para(_)) = (i.as_slice(), b) {
                return format!(
                    "<figure>\n<title>{}</title>\n<mediaobject>\n<imageobject><imagedata fileref=\"{}\" /></imageobject>\n<textobject><phrase>{}</phrase></textobject>\n</mediaobject>\n</figure>\n",
                    inlines(alt),
                    esc(url),
                    esc(&stringify(alt))
                );
            }
            format!("<para>\n{}\n</para>\n", inlines(i))
        }
        Block::Heading { content, .. } => {
            format!("<bridgehead>{}</bridgehead>\n", inlines(content))
        }
        Block::Code { lang, text } => {
            let l = if lang.is_empty() {
                String::new()
            } else {
                format!(" language=\"{}\"", esc(lang))
            };
            format!("<programlisting{l}>{}</programlisting>\n", esc(text))
        }
        Block::Quote(b) => format!("<blockquote>\n{}</blockquote>\n", blocks(b)),
        Block::List { kind, items, tight } => {
            let (open, close) = match kind {
                ListKind::Bullet => ("<itemizedlist>".to_string(), "</itemizedlist>"),
                ListKind::Ordered(1) => (
                    "<orderedlist numeration=\"arabic\">".to_string(),
                    "</orderedlist>",
                ),
                ListKind::Ordered(n) => (
                    format!("<orderedlist numeration=\"arabic\" startingnumber=\"{n}\">"),
                    "</orderedlist>",
                ),
            };
            let open = if *tight {
                open.replacen('>', " spacing=\"compact\">", 1)
            } else {
                open
            };
            let mut s = format!("{open}\n");
            for it in items {
                let mut inner = blocks(&it.blocks);
                if let Some(done) = it.task {
                    let mark = if done { "☒ " } else { "☐ " };
                    inner = inner.replacen("<para>\n", &format!("<para>\n{mark}"), 1);
                }
                s.push_str(&format!("<listitem>\n{inner}</listitem>\n"));
            }
            s.push_str(close);
            s.push('\n');
            s
        }
        Block::Definitions(d) => {
            let mut s = String::from("<variablelist>\n");
            for (t, defs) in d {
                let body: String = defs.iter().map(|def| blocks(def)).collect();
                s.push_str(&format!(
                    "<varlistentry>\n<term>{}</term>\n<listitem>\n{body}</listitem>\n</varlistentry>\n",
                    inlines(t)
                ));
            }
            s.push_str("</variablelist>\n");
            s
        }
        Block::Table(t) => {
            let cols = t.aligns.len().max(1);
            let (open, close) = if t.caption.is_empty() {
                ("<informaltable>\n".to_string(), "</informaltable>\n")
            } else {
                (
                    format!("<table>\n<title>{}</title>\n", inlines(&t.caption)),
                    "</table>\n",
                )
            };
            let mut s = format!("{open}<tgroup cols=\"{cols}\">\n");
            for a in &t.aligns {
                let al = match a {
                    Align::Left => " align=\"left\"",
                    Align::Center => " align=\"center\"",
                    Align::Right => " align=\"right\"",
                    Align::Default => "",
                };
                s.push_str(&format!("<colspec{al} />\n"));
            }
            let row = |r: &Vec<Vec<Block>>| {
                let mut s = String::from("<row>\n");
                for c in r {
                    s.push_str(&format!("<entry>\n{}</entry>\n", blocks(c)));
                }
                s.push_str("</row>\n");
                s
            };
            if !t.head.is_empty() {
                s.push_str("<thead>\n");
                for r in &t.head {
                    s.push_str(&row(r));
                }
                s.push_str("</thead>\n");
            }
            s.push_str("<tbody>\n");
            for r in &t.rows {
                s.push_str(&row(r));
            }
            s.push_str(&format!("</tbody>\n</tgroup>\n{close}"));
            s
        }
        Block::Rule => "<bridgehead renderas=\"other\" otherrenderas=\"hr\"></bridgehead>\n".into(),
        Block::Raw { format, text } => {
            if format == "docbook" {
                format!("{text}\n")
            } else {
                String::new()
            }
        }
        Block::Div { blocks: b, .. } => blocks(b),
    }
}

fn inlines(v: &[Inline]) -> String {
    let mut s = String::new();
    for i in v {
        match i {
            Inline::Text(t) => s.push_str(&esc(t)),
            Inline::Space => s.push(' '),
            Inline::SoftBreak => s.push('\n'),
            Inline::LineBreak => s.push_str("<literallayout>&#10;</literallayout>"),
            Inline::Emph(c) => s.push_str(&format!("<emphasis>{}</emphasis>", inlines(c))),
            Inline::Strong(c) => s.push_str(&format!("<emphasis role=\"strong\">{}</emphasis>", inlines(c))),
            Inline::Strike(c) => s.push_str(&format!("<emphasis role=\"strikethrough\">{}</emphasis>", inlines(c))),
            Inline::Underline(c) => s.push_str(&format!("<emphasis role=\"underline\">{}</emphasis>", inlines(c))),
            Inline::Super(c) => s.push_str(&format!("<superscript>{}</superscript>", inlines(c))),
            Inline::Sub(c) => s.push_str(&format!("<subscript>{}</subscript>", inlines(c))),
            Inline::SmallCaps(c) => s.push_str(&format!("<emphasis role=\"smallcaps\">{}</emphasis>", inlines(c))),
            Inline::Span(c) => s.push_str(&inlines(c)),
            Inline::Quoted { content, .. } => s.push_str(&format!("<quote>{}</quote>", inlines(content))),
            Inline::Code(t) => s.push_str(&format!("<literal>{}</literal>", esc(t))),
            Inline::Link { url, content, .. } => {
                if let Some(anchor) = url.strip_prefix('#') {
                    s.push_str(&format!("<link linkend=\"{}\">{}</link>", esc(anchor), inlines(content)));
                } else {
                    s.push_str(&format!("<link xlink:href=\"{}\">{}</link>", esc(url), inlines(content)));
                }
            }
            Inline::Image { url, .. } => s.push_str(&format!(
                "<inlinemediaobject><imageobject><imagedata fileref=\"{}\" /></imageobject></inlinemediaobject>",
                esc(url)
            )),
            Inline::Math { display, tex } => {
                let tag = if *display { "informalequation" } else { "inlineequation" };
                s.push_str(&format!("<{tag}><mathphrase>{}</mathphrase></{tag}>", esc(tex)));
            }
            Inline::Note(b) => s.push_str(&format!("<footnote>\n{}</footnote>", blocks(b))),
            Inline::Raw { format, text } => {
                if format == "docbook" {
                    s.push_str(text);
                }
            }
        }
    }
    s
}

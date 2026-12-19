//! OpenDocument Text (ODT) with our own styles, lists, footnotes, embedded
//! images, and formulas as MathML objects that LibreOffice opens as equations.

use super::media::{decode_data_url, display_points, Package};
use crate::util::{stringify, xml_escape as esc};
use crate::{Align, Block, Doc, Inline, ListKind, Options};

const NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:math="http://www.w3.org/1998/Math/MathML""#;
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
const MIME: &str = "application/vnd.oasis.opendocument.text";

pub fn write(doc: &Doc, _opts: &Options) -> Vec<u8> {
    let mut w = W::default();
    let mut body = String::new();
    if let Some(t) = &doc.meta.title {
        body.push_str(&format!(
            "<text:p text:style-name=\"Title\">{}</text:p>",
            w.inlines(t, Fmt::default())
        ));
    }
    for a in &doc.meta.authors {
        body.push_str(&format!(
            "<text:p text:style-name=\"Author\">{}</text:p>",
            w.inlines(a, Fmt::default())
        ));
    }
    if let Some(d) = &doc.meta.date {
        body.push_str(&format!(
            "<text:p text:style-name=\"Date\">{}</text:p>",
            w.inlines(d, Fmt::default())
        ));
    }
    body.push_str(&w.blocks(&doc.blocks, &Ctx::default()));

    let content = format!(
        "{HEAD}<office:document-content {NS} office:version=\"1.3\"><office:automatic-styles>{}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>",
        w.automatic_styles()
    );

    let mut pkg = Package::new();
    pkg.stored("mimetype", MIME.as_bytes());
    let mut manifest = format!(
        "{HEAD}<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\"><manifest:file-entry manifest:full-path=\"/\" manifest:version=\"1.3\" manifest:media-type=\"{MIME}\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/><manifest:file-entry manifest:full-path=\"styles.xml\" manifest:media-type=\"text/xml\"/><manifest:file-entry manifest:full-path=\"meta.xml\" manifest:media-type=\"text/xml\"/>"
    );
    for (name, mime, _) in &w.media {
        manifest.push_str(&format!(
            "<manifest:file-entry manifest:full-path=\"Pictures/{name}\" manifest:media-type=\"{mime}\"/>"
        ));
    }
    for i in 1..=w.formulas.len() {
        manifest.push_str(&format!(
            "<manifest:file-entry manifest:full-path=\"Object {i}/\" manifest:version=\"1.3\" manifest:media-type=\"application/vnd.oasis.opendocument.formula\"/><manifest:file-entry manifest:full-path=\"Object {i}/content.xml\" manifest:media-type=\"text/xml\"/>"
        ));
    }
    manifest.push_str("</manifest:manifest>");
    pkg.file("META-INF/manifest.xml", manifest.as_bytes());
    pkg.file("content.xml", content.as_bytes());
    pkg.file("styles.xml", format!("{HEAD}{STYLES}").as_bytes());
    let title = doc
        .meta
        .title
        .as_ref()
        .map(|t| stringify(t))
        .unwrap_or_default();
    let mut meta = String::from("<meta:generator>Dogubako</meta:generator>");
    if !title.is_empty() {
        meta.push_str(&format!("<dc:title>{}</dc:title>", esc(&title)));
    }
    if let Some(a) = doc.meta.authors.first() {
        meta.push_str(&format!(
            "<meta:initial-creator>{}</meta:initial-creator>",
            esc(&stringify(a))
        ));
    }
    if let Some(l) = &doc.meta.lang {
        meta.push_str(&format!("<dc:language>{}</dc:language>", esc(l)));
    }
    pkg.file(
        "meta.xml",
        format!("{HEAD}<office:document-meta {NS} office:version=\"1.3\"><office:meta>{meta}</office:meta></office:document-meta>").as_bytes(),
    );
    for (name, _, bytes) in &w.media {
        pkg.file(&format!("Pictures/{name}"), bytes);
    }
    for (i, m) in w.formulas.iter().enumerate() {
        pkg.file(
            &format!("Object {}/content.xml", i + 1),
            format!("{HEAD}{m}").as_bytes(),
        );
    }
    pkg.finish()
}

#[derive(Default)]
struct W {
    media: Vec<(String, &'static str, Vec<u8>)>,
    formulas: Vec<String>,
    /// Automatic text styles, by their formatting.
    text_styles: Vec<Fmt>,
    /// Paragraph alignments used in table cells.
    aligned: Vec<Align>,
    notes: u32,
    in_note: bool,
}

#[derive(Default, Clone)]
struct Ctx {
    style: Option<&'static str>,
}

#[derive(Default, Clone, Copy, PartialEq)]
struct Fmt {
    b: bool,
    i: bool,
    strike: bool,
    sup: bool,
    sub: bool,
    u: bool,
    caps: bool,
    code: bool,
}

/// Text with runs of spaces, tabs and newlines kept as ODF elements.
fn odf_text(t: &str) -> String {
    let mut s = String::new();
    let mut spaces = 0usize;
    let flush = |s: &mut String, n: &mut usize| {
        let at_start = s.is_empty();
        if *n == 0 {
            return;
        }
        // The first space of a run is ordinary, unless it opens the text.
        let lead = if at_start { 0 } else { 1 };
        if lead == 1 {
            s.push(' ');
        }
        let rest = *n - lead;
        if rest == 1 {
            s.push_str("<text:s/>");
        } else if rest > 1 {
            s.push_str(&format!("<text:s text:c=\"{rest}\"/>"));
        }
        *n = 0;
    };
    for c in t.chars() {
        match c {
            ' ' => spaces += 1,
            '\t' => {
                flush(&mut s, &mut spaces);
                s.push_str("<text:tab/>");
            }
            '\n' => {
                flush(&mut s, &mut spaces);
                s.push_str("<text:line-break/>");
            }
            c => {
                flush(&mut s, &mut spaces);
                s.push_str(&esc(&c.to_string()));
            }
        }
    }
    flush(&mut s, &mut spaces);
    s
}

impl W {
    fn automatic_styles(&self) -> String {
        let mut s = String::new();
        for (n, f) in self.text_styles.iter().enumerate() {
            let parent = if f.code {
                " style:parent-style-name=\"Source_20_Text\""
            } else {
                ""
            };
            let mut p = String::new();
            if f.b {
                p.push_str(" fo:font-weight=\"bold\" style:font-weight-asian=\"bold\" style:font-weight-complex=\"bold\"");
            }
            if f.i {
                p.push_str(" fo:font-style=\"italic\" style:font-style-asian=\"italic\" style:font-style-complex=\"italic\"");
            }
            if f.strike {
                p.push_str(" style:text-line-through-style=\"solid\" style:text-line-through-type=\"single\"");
            }
            if f.u {
                p.push_str(" style:text-underline-style=\"solid\" style:text-underline-width=\"auto\" style:text-underline-color=\"font-color\"");
            }
            if f.caps {
                p.push_str(" fo:font-variant=\"small-caps\"");
            }
            if f.sup {
                p.push_str(" style:text-position=\"super 58%\"");
            } else if f.sub {
                p.push_str(" style:text-position=\"sub 58%\"");
            }
            s.push_str(&format!(
                "<style:style style:name=\"T{}\" style:family=\"text\"{parent}><style:text-properties{p}/></style:style>",
                n + 1
            ));
        }
        for (n, a) in self.aligned.iter().enumerate() {
            let al = match a {
                Align::Center => "center",
                Align::Right => "end",
                _ => "start",
            };
            s.push_str(&format!(
                "<style:style style:name=\"P{}\" style:family=\"paragraph\" style:parent-style-name=\"Table_20_Contents\"><style:paragraph-properties fo:text-align=\"{al}\"/></style:style>",
                n + 1
            ));
        }
        s.push_str("<style:style style:name=\"fr1\" style:family=\"graphic\" style:parent-style-name=\"Formula\"><style:graphic-properties style:vertical-pos=\"middle\" style:vertical-rel=\"text\"/></style:style>");
        s.push_str("<style:style style:name=\"fr2\" style:family=\"graphic\" style:parent-style-name=\"Graphics\"><style:graphic-properties style:vertical-pos=\"top\" style:vertical-rel=\"baseline\"/></style:style>");
        s
    }

    fn span(&mut self, inner: String, f: Fmt) -> String {
        if f == Fmt::default() || inner.is_empty() {
            return inner;
        }
        let n = match self.text_styles.iter().position(|x| *x == f) {
            Some(n) => n + 1,
            None => {
                self.text_styles.push(f);
                self.text_styles.len()
            }
        };
        format!("<text:span text:style-name=\"T{n}\">{inner}</text:span>")
    }

    fn para_style(&mut self, a: Align) -> String {
        if a == Align::Default {
            return "Table_20_Contents".into();
        }
        let n = match self.aligned.iter().position(|x| *x == a) {
            Some(n) => n + 1,
            None => {
                self.aligned.push(a);
                self.aligned.len()
            }
        };
        format!("P{n}")
    }

    fn blocks(&mut self, bs: &[Block], ctx: &Ctx) -> String {
        bs.iter().map(|b| self.block(b, ctx)).collect()
    }

    fn block(&mut self, b: &Block, ctx: &Ctx) -> String {
        match b {
            Block::Para(i) | Block::Plain(i) => {
                if let ([Inline::Image { url, alt, .. }], Block::Para(_)) = (i.as_slice(), b) {
                    let img = self.image(url, alt);
                    let mut s = format!("<text:p text:style-name=\"Figure\">{img}</text:p>");
                    if !alt.is_empty() && img.contains("<draw:frame") {
                        s.push_str(&format!(
                            "<text:p text:style-name=\"Caption\">{}</text:p>",
                            self.inlines(alt, Fmt::default())
                        ));
                    }
                    return s;
                }
                let default = if matches!(b, Block::Plain(_)) {
                    "Compact"
                } else {
                    "Text_20_body"
                };
                let style = ctx.style.unwrap_or(default);
                format!(
                    "<text:p text:style-name=\"{style}\">{}</text:p>",
                    self.inlines(i, Fmt::default())
                )
            }
            Block::Heading { level, id, content } => {
                let lvl = (*level).clamp(1, 6);
                let mark = if id.is_empty() {
                    String::new()
                } else {
                    format!("<text:bookmark text:name=\"{}\"/>", esc(id))
                };
                format!(
                    "<text:h text:style-name=\"Heading_20_{lvl}\" text:outline-level=\"{lvl}\">{mark}{}</text:h>",
                    self.inlines(content, Fmt::default())
                )
            }
            Block::Code { text, .. } => {
                let lines: Vec<String> = text.split('\n').map(odf_text).collect();
                format!(
                    "<text:p text:style-name=\"Preformatted_20_Text\">{}</text:p>",
                    lines.join("<text:line-break/>")
                )
            }
            Block::Quote(bs) => self.blocks(
                bs,
                &Ctx {
                    style: Some("Quotations"),
                },
            ),
            Block::List { kind, tight, items } => {
                let style = match kind {
                    ListKind::Bullet => "L1",
                    ListKind::Ordered(_) => "L2",
                };
                let mut s = format!("<text:list text:style-name=\"{style}\">");
                for (k, it) in items.iter().enumerate() {
                    let start = match kind {
                        ListKind::Ordered(n) if k == 0 && *n != 1 => {
                            format!(" text:start-value=\"{n}\"")
                        }
                        _ => String::new(),
                    };
                    let mut blocks = it.blocks.clone();
                    if let Some(done) = it.task {
                        let mark = Inline::Text(if done { "☒ " } else { "☐ " }.into());
                        match blocks.first_mut() {
                            Some(Block::Para(v) | Block::Plain(v)) => v.insert(0, mark),
                            _ => blocks.insert(0, Block::Plain(vec![mark])),
                        }
                    }
                    if blocks.is_empty() {
                        blocks.push(Block::Plain(vec![]));
                    }
                    let inner = Ctx {
                        style: if *tight {
                            Some("Compact")
                        } else {
                            ctx.style.or(Some("List_20_Contents"))
                        },
                    };
                    s.push_str(&format!(
                        "<text:list-item{start}>{}</text:list-item>",
                        self.blocks(&blocks, &inner)
                    ));
                }
                s.push_str("</text:list>");
                s
            }
            Block::Definitions(d) => {
                let mut s = String::new();
                for (term, defs) in d {
                    s.push_str(&format!(
                        "<text:p text:style-name=\"Definition_20_Term\">{}</text:p>",
                        self.inlines(term, Fmt::default())
                    ));
                    for def in defs {
                        s.push_str(&self.blocks(
                            def,
                            &Ctx {
                                style: Some("Definition_20_Definition"),
                            },
                        ));
                    }
                }
                s
            }
            Block::Table(t) => self.table(t),
            Block::Rule => "<text:p text:style-name=\"Horizontal_20_Line\"/>".into(),
            Block::Raw { format, text } => {
                if format == "opendocument" {
                    text.clone()
                } else {
                    String::new()
                }
            }
            Block::Div { blocks, .. } => self.blocks(blocks, ctx),
        }
    }

    fn table(&mut self, t: &crate::Table) -> String {
        let cols = t.aligns.len().max(1);
        let mut s = String::new();
        if !t.caption.is_empty() {
            s.push_str(&format!(
                "<text:p text:style-name=\"Table_20_Caption\">{}</text:p>",
                self.inlines(&t.caption, Fmt::default())
            ));
        }
        s.push_str(&format!(
            "<table:table table:style-name=\"Table\"><table:table-column table:number-columns-repeated=\"{cols}\"/>"
        ));
        for (rows, head) in [(&t.head, true), (&t.rows, false)] {
            if rows.is_empty() {
                continue;
            }
            if head {
                s.push_str("<table:table-header-rows>");
            }
            for r in rows {
                s.push_str("<table:table-row>");
                for j in 0..cols {
                    let cell = r.get(j).cloned().unwrap_or_default();
                    let align = t.aligns.get(j).copied().unwrap_or_default();
                    s.push_str("<table:table-cell office:value-type=\"string\">");
                    let mut inner = String::new();
                    for b in &cell {
                        match b {
                            Block::Para(i) | Block::Plain(i) => {
                                let style = if head {
                                    "Table_20_Heading".to_string()
                                } else {
                                    self.para_style(align)
                                };
                                inner.push_str(&format!(
                                    "<text:p text:style-name=\"{style}\">{}</text:p>",
                                    self.inlines(i, Fmt::default())
                                ));
                            }
                            other => inner.push_str(&self.block(other, &Ctx::default())),
                        }
                    }
                    if inner.is_empty() {
                        inner.push_str("<text:p text:style-name=\"Table_20_Contents\"/>");
                    }
                    s.push_str(&inner);
                    s.push_str("</table:table-cell>");
                }
                s.push_str("</table:table-row>");
            }
            if head {
                s.push_str("</table:table-header-rows>");
            }
        }
        s.push_str("</table:table>");
        s
    }

    fn image(&mut self, url: &str, alt: &[Inline]) -> String {
        let Some(img) = decode_data_url(url) else {
            return self.inlines(alt, Fmt::default());
        };
        let name = format!("image{}.{}", self.media.len() + 1, img.ext);
        let (w, h) = display_points(img.size, 451.0);
        let n = self.media.len() + 1;
        let descr = esc(&stringify(alt));
        self.media.push((name.clone(), img.mime, img.bytes));
        format!(
            "<draw:frame draw:style-name=\"fr2\" draw:name=\"Image{n}\" text:anchor-type=\"as-char\" svg:width=\"{w:.2}pt\" svg:height=\"{h:.2}pt\"><draw:image xlink:href=\"Pictures/{name}\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\"/><svg:desc>{descr}</svg:desc></draw:frame>"
        )
    }

    fn inlines(&mut self, v: &[Inline], f: Fmt) -> String {
        let mut s = String::new();
        for i in v {
            match i {
                Inline::Text(t) => {
                    let t = odf_text(t);
                    s.push_str(&self.span(t, f));
                }
                Inline::Space | Inline::SoftBreak => s.push(' '),
                Inline::LineBreak => s.push_str("<text:line-break/>"),
                Inline::Emph(c) => s.push_str(&self.inlines(c, Fmt { i: true, ..f })),
                Inline::Strong(c) => s.push_str(&self.inlines(c, Fmt { b: true, ..f })),
                Inline::Strike(c) => s.push_str(&self.inlines(c, Fmt { strike: true, ..f })),
                Inline::Super(c) => s.push_str(&self.inlines(c, Fmt { sup: true, ..f })),
                Inline::Sub(c) => s.push_str(&self.inlines(c, Fmt { sub: true, ..f })),
                Inline::Underline(c) => s.push_str(&self.inlines(c, Fmt { u: true, ..f })),
                Inline::SmallCaps(c) => s.push_str(&self.inlines(c, Fmt { caps: true, ..f })),
                Inline::Span(c) => s.push_str(&self.inlines(c, f)),
                Inline::Quoted { double, content } => {
                    let (o, c) = if *double {
                        ("“", "”")
                    } else {
                        ("‘", "’")
                    };
                    let o = self.span(o.into(), f);
                    let c = self.span(c.into(), f);
                    s.push_str(&o);
                    s.push_str(&self.inlines(content, f));
                    s.push_str(&c);
                }
                Inline::Code(t) => {
                    let t = odf_text(t);
                    if f == Fmt::default() {
                        s.push_str(&format!(
                            "<text:span text:style-name=\"Source_20_Text\">{t}</text:span>"
                        ));
                    } else {
                        s.push_str(&self.span(t, Fmt { code: true, ..f }));
                    }
                }
                Inline::Link { url, content, .. } => {
                    let inner = self.inlines(content, f);
                    s.push_str(&format!(
                        "<text:a xlink:type=\"simple\" xlink:href=\"{}\" text:style-name=\"Internet_20_link\" text:visited-style-name=\"Visited_20_Internet_20_Link\">{inner}</text:a>",
                        esc(url)
                    ));
                }
                Inline::Image { url, alt, .. } => s.push_str(&self.image(url, alt)),
                Inline::Math { display, tex } => {
                    self.formulas
                        .push(crate::mathtree::tex_to_mathml(tex, *display));
                    let n = self.formulas.len();
                    s.push_str(&format!(
                        "<draw:frame draw:style-name=\"fr1\" draw:name=\"Formula{n}\" text:anchor-type=\"as-char\"><draw:object xlink:href=\"./Object {n}\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\"/><svg:desc>{}</svg:desc></draw:frame>",
                        esc(tex)
                    ));
                }
                Inline::Note(b) => {
                    if self.in_note {
                        continue;
                    }
                    self.in_note = true;
                    let body = self.blocks(
                        b,
                        &Ctx {
                            style: Some("Footnote"),
                        },
                    );
                    self.in_note = false;
                    self.notes += 1;
                    let n = self.notes;
                    s.push_str(&format!(
                        "<text:note text:id=\"ftn{n}\" text:note-class=\"footnote\"><text:note-citation>{n}</text:note-citation><text:note-body>{body}</text:note-body></text:note>"
                    ));
                }
                Inline::Raw { format, text } => {
                    if format == "opendocument" {
                        s.push_str(text);
                    }
                }
            }
        }
        s
    }
}

const STYLES: &str = r##"<office:document-styles xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" office:version="1.3"><office:font-face-decls><style:font-face style:name="Liberation Serif" svg:font-family="'Liberation Serif'" style:font-family-generic="roman"/><style:font-face style:name="Liberation Sans" svg:font-family="'Liberation Sans'" style:font-family-generic="swiss"/><style:font-face style:name="Liberation Mono" svg:font-family="'Liberation Mono'" style:font-family-generic="modern" style:font-pitch="fixed"/></office:font-face-decls><office:styles><style:default-style style:family="paragraph"><style:paragraph-properties fo:hyphenation-ladder-count="no-limit" style:writing-mode="page"/><style:text-properties style:font-name="Liberation Serif" fo:font-size="12pt" fo:language="en" fo:country="US" fo:hyphenate="false"/></style:default-style><style:default-style style:family="table"/><style:style style:name="Standard" style:family="paragraph" style:class="text"/><style:style style:name="Text_20_body" style:display-name="Text body" style:family="paragraph" style:parent-style-name="Standard" style:class="text"><style:paragraph-properties fo:margin-top="0in" fo:margin-bottom="0.0835in" fo:line-height="115%"/></style:style><style:style style:name="Compact" style:family="paragraph" style:parent-style-name="Text_20_body"><style:paragraph-properties fo:margin-top="0in" fo:margin-bottom="0.02in"/></style:style><style:style style:name="List_20_Contents" style:display-name="List Contents" style:family="paragraph" style:parent-style-name="Text_20_body" style:class="list"/><style:style style:name="Heading" style:family="paragraph" style:parent-style-name="Standard" style:next-style-name="Text_20_body" style:class="text"><style:paragraph-properties fo:margin-top="0.1665in" fo:margin-bottom="0.0835in" fo:keep-with-next="always"/><style:text-properties style:font-name="Liberation Sans" fo:font-weight="bold"/></style:style><style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Heading" style:default-outline-level="1" style:class="text"><style:text-properties fo:font-size="130%"/></style:style><style:style style:name="Heading_20_2" style:display-name="Heading 2" style:family="paragraph" style:parent-style-name="Heading" style:default-outline-level="2" style:class="text"><style:text-properties fo:font-size="115%"/></style:style><style:style style:name="Heading_20_3" style:display-name="Heading 3" style:family="paragraph" style:parent-style-name="Heading" style:default-outline-level="3" style:class="text"><style:text-properties fo:font-size="101%"/></style:style><style:style style:name="Heading_20_4" style:display-name="Heading 4" style:family="paragraph" style:parent-style-name="Heading" style:default-outline-level="4" style:class="text"><style:text-properties fo:font-size="95%" fo:font-style="italic"/></style:style><style:style style:name="Heading_20_5" style:display-name="Heading 5" style:family="paragraph" style:parent-style-name="Heading" style:default-outline-level="5" style:class="text"><style:text-properties fo:font-size="85%"/></style:style><style:style style:name="Heading_20_6" style:display-name="Heading 6" style:family="paragraph" style:parent-style-name="Heading" style:default-outline-level="6" style:class="text"><style:text-properties fo:font-size="85%" fo:font-style="italic"/></style:style><style:style style:name="Title" style:family="paragraph" style:parent-style-name="Heading" style:class="chapter"><style:paragraph-properties fo:text-align="center"/><style:text-properties fo:font-size="200%"/></style:style><style:style style:name="Author" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center"/></style:style><style:style style:name="Date" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center" fo:margin-bottom="0.2in"/></style:style><style:style style:name="Quotations" style:family="paragraph" style:parent-style-name="Standard" style:class="html"><style:paragraph-properties fo:margin-left="0.3937in" fo:margin-right="0.3937in" fo:margin-top="0in" fo:margin-bottom="0.1965in"/></style:style><style:style style:name="Preformatted_20_Text" style:display-name="Preformatted Text" style:family="paragraph" style:parent-style-name="Standard" style:class="html"><style:paragraph-properties fo:margin-top="0in" fo:margin-bottom="0.0835in" fo:background-color="#f4f4f4"/><style:text-properties style:font-name="Liberation Mono" fo:font-size="10pt"/></style:style><style:style style:name="Definition_20_Term" style:display-name="Definition Term" style:family="paragraph" style:parent-style-name="Standard"><style:text-properties fo:font-weight="bold"/></style:style><style:style style:name="Definition_20_Definition" style:display-name="Definition Definition" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:margin-left="0.5in" fo:margin-bottom="0.0835in"/></style:style><style:style style:name="Table_20_Contents" style:display-name="Table Contents" style:family="paragraph" style:parent-style-name="Standard" style:class="extra"/><style:style style:name="Table_20_Heading" style:display-name="Table Heading" style:family="paragraph" style:parent-style-name="Table_20_Contents" style:class="extra"><style:text-properties fo:font-weight="bold"/></style:style><style:style style:name="Caption" style:family="paragraph" style:parent-style-name="Standard" style:class="extra"><style:paragraph-properties fo:text-align="center" fo:margin-bottom="0.0835in"/><style:text-properties fo:font-size="10pt" fo:font-style="italic"/></style:style><style:style style:name="Table_20_Caption" style:display-name="Table Caption" style:family="paragraph" style:parent-style-name="Caption"/><style:style style:name="Figure" style:family="paragraph" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center"/></style:style><style:style style:name="Footnote" style:family="paragraph" style:parent-style-name="Standard" style:class="extra"><style:text-properties fo:font-size="10pt"/></style:style><style:style style:name="Horizontal_20_Line" style:display-name="Horizontal Line" style:family="paragraph" style:parent-style-name="Standard" style:class="html"><style:paragraph-properties fo:margin-bottom="0.1in" fo:border-bottom="0.0102in solid #808080" fo:padding="0in"/></style:style><style:style style:name="Source_20_Text" style:display-name="Source Text" style:family="text"><style:text-properties style:font-name="Liberation Mono" fo:font-size="10pt"/></style:style><style:style style:name="Internet_20_link" style:display-name="Internet link" style:family="text"><style:text-properties fo:color="#000080" style:text-underline-style="solid" style:text-underline-width="auto" style:text-underline-color="font-color"/></style:style><style:style style:name="Visited_20_Internet_20_Link" style:display-name="Visited Internet Link" style:family="text"><style:text-properties fo:color="#800000"/></style:style><style:style style:name="Footnote_20_Symbol" style:display-name="Footnote Symbol" style:family="text"/><style:style style:name="Footnote_20_anchor" style:display-name="Footnote anchor" style:family="text"><style:text-properties style:text-position="super 58%"/></style:style><style:style style:name="Formula" style:family="graphic"><style:graphic-properties svg:y="0in" style:vertical-pos="middle" style:vertical-rel="text" style:horizontal-pos="center" style:horizontal-rel="paragraph-content"/></style:style><style:style style:name="Graphics" style:family="graphic"><style:graphic-properties svg:y="0in" style:vertical-pos="top" style:vertical-rel="baseline" style:horizontal-pos="center" style:horizontal-rel="paragraph"/></style:style><style:style style:name="Table" style:family="table"><style:table-properties style:width="6.5in" table:align="margins"/></style:style><text:list-style style:name="L1"><text:list-level-style-bullet text:level="1" text:bullet-char="•"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="0.5in"/></style:list-level-properties></text:list-level-style-bullet><text:list-level-style-bullet text:level="2" text:bullet-char="◦"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="0.75in"/></style:list-level-properties></text:list-level-style-bullet><text:list-level-style-bullet text:level="3" text:bullet-char="▪"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="1in"/></style:list-level-properties></text:list-level-style-bullet><text:list-level-style-bullet text:level="4" text:bullet-char="•"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="1.25in"/></style:list-level-properties></text:list-level-style-bullet><text:list-level-style-bullet text:level="5" text:bullet-char="◦"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="1.5in"/></style:list-level-properties></text:list-level-style-bullet><text:list-level-style-bullet text:level="6" text:bullet-char="▪"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="1.75in"/></style:list-level-properties></text:list-level-style-bullet></text:list-style><text:list-style style:name="L2"><text:list-level-style-number text:level="1" style:num-suffix="." style:num-format="1"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="0.5in"/></style:list-level-properties></text:list-level-style-number><text:list-level-style-number text:level="2" style:num-suffix="." style:num-format="a"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="0.75in"/></style:list-level-properties></text:list-level-style-number><text:list-level-style-number text:level="3" style:num-suffix="." style:num-format="i"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="1in"/></style:list-level-properties></text:list-level-style-number><text:list-level-style-number text:level="4" style:num-suffix="." style:num-format="1"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="1.25in"/></style:list-level-properties></text:list-level-style-number><text:list-level-style-number text:level="5" style:num-suffix="." style:num-format="a"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="1.5in"/></style:list-level-properties></text:list-level-style-number><text:list-level-style-number text:level="6" style:num-suffix="." style:num-format="i"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="1.75in"/></style:list-level-properties></text:list-level-style-number></text:list-style><text:notes-configuration text:note-class="footnote" text:citation-style-name="Footnote_20_Symbol" text:citation-body-style-name="Footnote_20_anchor" style:num-format="1" text:start-value="0" text:footnotes-position="page" text:start-numbering-at="document"/></office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="8.5in" fo:page-height="11in" style:print-orientation="portrait" fo:margin-top="1in" fo:margin-bottom="1in" fo:margin-left="1in" fo:margin-right="1in"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"##;

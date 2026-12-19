//! Word (DOCX, Office Open XML) with our own styles, numbering and footnotes.

use super::media::{decode_data_url, display_points, Package};
use crate::util::{stringify, xml_escape as esc};
use crate::{Align, Block, Doc, Inline, ListKind, Options};

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

pub fn write(doc: &Doc, _opts: &Options) -> Vec<u8> {
    let mut w = W::default();
    let mut body = String::new();
    if let Some(t) = &doc.meta.title {
        let r = w.runs_of(t);
        body.push_str(&para("Title", "", &r));
    }
    for a in &doc.meta.authors {
        let r = w.runs_of(a);
        body.push_str(&para("Author", "", &r));
    }
    if let Some(d) = &doc.meta.date {
        let r = w.runs_of(d);
        body.push_str(&para("Date", "", &r));
    }
    body.push_str(&w.blocks(&doc.blocks, &Ctx::default()));
    // Word needs at least one paragraph.
    if body.is_empty() {
        body.push_str("<w:p/>");
    }
    let document = format!(
        "{XML_HEAD}<w:document {W_NS}><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
    );

    let mut pkg = Package::new();
    let mut types = String::from(
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/><Default Extension=\"gif\" ContentType=\"image/gif\"/>",
    );
    for (part, ct) in [
        (
            "/word/document.xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        ),
        (
            "/word/styles.xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
        ),
        (
            "/word/numbering.xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml",
        ),
        (
            "/word/footnotes.xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml",
        ),
        (
            "/word/settings.xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
        ),
        (
            "/docProps/core.xml",
            "application/vnd.openxmlformats-package.core-properties+xml",
        ),
        (
            "/docProps/app.xml",
            "application/vnd.openxmlformats-officedocument.extended-properties+xml",
        ),
    ] {
        types.push_str(&format!(
            "<Override PartName=\"{part}\" ContentType=\"{ct}\"/>"
        ));
    }
    types.push_str("</Types>");
    pkg.file(
        "[Content_Types].xml",
        format!("{XML_HEAD}{types}").as_bytes(),
    );
    pkg.file(
        "_rels/.rels",
        format!(
            "{XML_HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL_NS}/officeDocument\" Target=\"word/document.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/><Relationship Id=\"rId3\" Type=\"{REL_NS}/extended-properties\" Target=\"docProps/app.xml\"/></Relationships>"
        )
        .as_bytes(),
    );
    pkg.file("word/document.xml", document.as_bytes());
    pkg.file("word/styles.xml", STYLES.as_bytes());
    pkg.file("word/numbering.xml", w.numbering().as_bytes());
    pkg.file("word/footnotes.xml", w.footnotes().as_bytes());
    pkg.file(
        "word/settings.xml",
        format!("{XML_HEAD}<w:settings {W_NS}><w:footnotePr><w:footnote w:id=\"-1\"/><w:footnote w:id=\"0\"/></w:footnotePr><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>").as_bytes(),
    );
    pkg.file(
        "word/_rels/document.xml.rels",
        rels_xml(&w.rels, true).as_bytes(),
    );
    pkg.file(
        "word/_rels/footnotes.xml.rels",
        rels_xml(&w.note_rels, false).as_bytes(),
    );
    for (name, bytes) in &w.media {
        pkg.file(&format!("word/media/{name}"), bytes);
    }
    let title = doc
        .meta
        .title
        .as_ref()
        .map(|t| stringify(t))
        .unwrap_or_default();
    let creator: Vec<String> = doc.meta.authors.iter().map(|a| stringify(a)).collect();
    let lang = doc
        .meta
        .lang
        .as_ref()
        .map(|l| format!("<dc:language>{}</dc:language>", esc(l)))
        .unwrap_or_default();
    pkg.file(
        "docProps/core.xml",
        format!(
            "{XML_HEAD}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator>{lang}</cp:coreProperties>",
            esc(&title),
            esc(&creator.join("; "))
        )
        .as_bytes(),
    );
    pkg.file(
        "docProps/app.xml",
        format!("{XML_HEAD}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>Dogubako</Application></Properties>").as_bytes(),
    );
    pkg.finish()
}

fn rels_xml(rels: &[Rel], document: bool) -> String {
    let mut s = format!("{XML_HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    if document {
        for (id, kind, target) in [
            ("rIdStyles", "styles", "styles.xml"),
            ("rIdNumbering", "numbering", "numbering.xml"),
            ("rIdFootnotes", "footnotes", "footnotes.xml"),
            ("rIdSettings", "settings", "settings.xml"),
        ] {
            s.push_str(&format!(
                "<Relationship Id=\"{id}\" Type=\"{REL_NS}/{kind}\" Target=\"{target}\"/>"
            ));
        }
    }
    for r in rels {
        let mode = if r.external {
            " TargetMode=\"External\""
        } else {
            ""
        };
        s.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"{REL_NS}/{}\" Target=\"{}\"{mode}/>",
            r.id,
            r.kind,
            esc(&r.target)
        ));
    }
    s.push_str("</Relationships>");
    s
}

struct Rel {
    id: String,
    kind: &'static str,
    target: String,
    external: bool,
}

#[derive(Default)]
struct W {
    rels: Vec<Rel>,
    note_rels: Vec<Rel>,
    media: Vec<(String, Vec<u8>)>,
    notes: Vec<String>,
    /// List instances: (abstract numbering, level, start).
    nums: Vec<(u32, usize, u64)>,
    bookmarks: u32,
    drawings: u32,
    in_note: bool,
}

/// Where a block sits: a paragraph style that replaces the default, the
/// left indent of list bodies, and list numbering for an item's first paragraph.
#[derive(Default, Clone)]
struct Ctx {
    style: Option<&'static str>,
    indent: u32,
    depth: usize,
    numbering: Option<(usize, usize)>,
}

#[derive(Default, Clone, Copy)]
struct Fmt {
    b: bool,
    i: bool,
    strike: bool,
    sup: bool,
    sub: bool,
    u: bool,
    caps: bool,
    code: bool,
    link: bool,
}

impl Fmt {
    fn rpr(&self) -> String {
        let mut s = String::new();
        if self.code {
            s.push_str("<w:rStyle w:val=\"VerbatimChar\"/>");
        } else if self.link {
            s.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
        }
        if self.b {
            s.push_str("<w:b/><w:bCs/>");
        }
        if self.i {
            s.push_str("<w:i/><w:iCs/>");
        }
        if self.caps {
            s.push_str("<w:smallCaps/>");
        }
        if self.strike {
            s.push_str("<w:strike/>");
        }
        if self.u {
            s.push_str("<w:u w:val=\"single\"/>");
        }
        if self.sup {
            s.push_str("<w:vertAlign w:val=\"superscript\"/>");
        } else if self.sub {
            s.push_str("<w:vertAlign w:val=\"subscript\"/>");
        }
        if s.is_empty() {
            s
        } else {
            format!("<w:rPr>{s}</w:rPr>")
        }
    }
}

fn para(style: &str, extra_ppr: &str, runs: &str) -> String {
    format!("<w:p><w:pPr><w:pStyle w:val=\"{style}\"/>{extra_ppr}</w:pPr>{runs}</w:p>")
}

fn text_run(t: &str, f: &Fmt) -> String {
    format!(
        "<w:r>{}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
        f.rpr(),
        esc(t)
    )
}

impl W {
    fn rel(&mut self, kind: &'static str, target: String, external: bool) -> String {
        let list = if self.in_note {
            &mut self.note_rels
        } else {
            &mut self.rels
        };
        let id = format!("rId{}", list.len() + 10);
        list.push(Rel {
            id: id.clone(),
            kind,
            target,
            external,
        });
        id
    }

    fn runs_of(&mut self, v: &[Inline]) -> String {
        self.inlines(v, &Fmt::default())
    }

    fn blocks(&mut self, bs: &[Block], ctx: &Ctx) -> String {
        let mut s = String::new();
        let mut ctx = ctx.clone();
        for b in bs {
            s.push_str(&self.block(b, &ctx));
            // Only an item's first paragraph carries the number.
            ctx.numbering = None;
        }
        s
    }

    fn ppr(&self, ctx: &Ctx, align: Option<Align>) -> String {
        let mut s = String::new();
        if let Some((num, lvl)) = ctx.numbering {
            s.push_str(&format!(
                "<w:numPr><w:ilvl w:val=\"{lvl}\"/><w:numId w:val=\"{num}\"/></w:numPr>"
            ));
        } else if ctx.indent > 0 {
            s.push_str(&format!("<w:ind w:left=\"{}\"/>", ctx.indent));
        }
        match align {
            Some(Align::Center) => s.push_str("<w:jc w:val=\"center\"/>"),
            Some(Align::Right) => s.push_str("<w:jc w:val=\"right\"/>"),
            Some(Align::Left) => s.push_str("<w:jc w:val=\"left\"/>"),
            _ => {}
        }
        s
    }

    fn block(&mut self, b: &Block, ctx: &Ctx) -> String {
        match b {
            Block::Para(i) | Block::Plain(i) => {
                let default = if matches!(b, Block::Plain(_)) || ctx.numbering.is_some() { "Compact" } else { "BodyText" };
                let style = ctx.style.unwrap_or(default);
                if let ([Inline::Image { url, alt, .. }], Block::Para(_)) = (i.as_slice(), b) {
                    let img = self.image(url, alt);
                    let mut s = para("CaptionedFigure", &self.ppr(ctx, None), &img);
                    if !alt.is_empty() && img.contains("<w:drawing>") {
                        let cap = self.runs_of(alt);
                        s.push_str(&para("ImageCaption", "", &cap));
                    }
                    return s;
                }
                let runs = self.runs_of(i);
                para(style, &self.ppr(ctx, None), &runs)
            }
            Block::Heading { level, id, content } => {
                let runs = self.runs_of(content);
                let lvl = (*level).clamp(1, 6);
                if id.is_empty() {
                    para(&format!("Heading{lvl}"), "", &runs)
                } else {
                    self.bookmarks += 1;
                    let n = self.bookmarks;
                    let name: String = id.chars().take(40).collect();
                    para(
                        &format!("Heading{lvl}"),
                        "",
                        &format!("<w:bookmarkStart w:id=\"{n}\" w:name=\"{}\"/>{runs}<w:bookmarkEnd w:id=\"{n}\"/>", esc(&name)),
                    )
                }
            }
            Block::Code { text, .. } => {
                let f = Fmt { code: true, ..Default::default() };
                let lines: Vec<String> = text.split('\n').map(|l| text_run(l, &f)).collect();
                para("SourceCode", &self.ppr(ctx, None), &lines.join("<w:r><w:br/></w:r>"))
            }
            Block::Quote(bs) => {
                let inner = Ctx {
                    style: Some("BlockText"),
                    ..ctx.clone()
                };
                self.blocks(bs, &inner)
            }
            Block::List { kind, tight, items } => {
                let (abs, start) = match kind {
                    ListKind::Bullet => (0, 1),
                    ListKind::Ordered(n) => (1, *n),
                };
                let level = ctx.depth.min(8);
                self.nums.push((abs, level, start));
                let num = self.nums.len();
                let mut s = String::new();
                for it in items {
                    let item_ctx = Ctx {
                        style: if *tight { Some("Compact") } else { ctx.style },
                        indent: 720 * (level as u32 + 1),
                        depth: ctx.depth + 1,
                        numbering: Some((num, level)),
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
                    s.push_str(&self.blocks(&blocks, &item_ctx));
                }
                s
            }
            Block::Definitions(d) => {
                let mut s = String::new();
                for (term, defs) in d {
                    let runs = self.runs_of(term);
                    s.push_str(&para("DefinitionTerm", &self.ppr(ctx, None), &runs));
                    for def in defs {
                        let inner = Ctx {
                            style: Some("Definition"),
                            ..ctx.clone()
                        };
                        s.push_str(&self.blocks(def, &inner));
                    }
                }
                s
            }
            Block::Table(t) => self.table(t),
            Block::Rule => "<w:p><w:pPr><w:pStyle w:val=\"BodyText\"/><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"auto\"/></w:pBdr></w:pPr></w:p>".into(),
            Block::Raw { format, text } => {
                if format == "openxml" {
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
            let runs = self.runs_of(&t.caption);
            s.push_str(&para("TableCaption", "", &runs));
        }
        let width = 9000 / cols as u32;
        s.push_str("<w:tbl><w:tblPr><w:tblStyle w:val=\"Table\"/><w:tblW w:w=\"5000\" w:type=\"pct\"/><w:tblLook w:val=\"0020\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"0\" w:noVBand=\"0\"/></w:tblPr><w:tblGrid>");
        for _ in 0..cols {
            s.push_str(&format!("<w:gridCol w:w=\"{width}\"/>"));
        }
        s.push_str("</w:tblGrid>");
        for (rows, head) in [(&t.head, true), (&t.rows, false)] {
            for r in rows {
                s.push_str("<w:tr>");
                if head {
                    s.push_str("<w:trPr><w:tblHeader/></w:trPr>");
                }
                for j in 0..cols {
                    let cell = r.get(j).cloned().unwrap_or_default();
                    let align = t.aligns.get(j).copied();
                    s.push_str(&format!(
                        "<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/></w:tcPr>"
                    ));
                    let mut inner = String::new();
                    for b in &cell {
                        match b {
                            Block::Para(i) | Block::Plain(i) => {
                                let runs = self.runs_of(i);
                                inner.push_str(&para(
                                    "Compact",
                                    &self.ppr(&Ctx::default(), align),
                                    &runs,
                                ));
                            }
                            other => inner.push_str(&self.block(other, &Ctx::default())),
                        }
                    }
                    if !inner.contains("<w:p>") && !inner.contains("<w:p ") {
                        inner.push_str("<w:p><w:pPr><w:pStyle w:val=\"Compact\"/></w:pPr></w:p>");
                    }
                    s.push_str(&inner);
                    s.push_str("</w:tc>");
                }
                s.push_str("</w:tr>");
            }
        }
        s.push_str("</w:tbl>");
        s
    }

    fn image(&mut self, url: &str, alt: &[Inline]) -> String {
        let Some(img) = decode_data_url(url).filter(|i| i.ext != "svg") else {
            // Not embedded: the alt text stands in for it.
            return self.runs_of(alt);
        };
        let n = self.media.len() + 1;
        let name = format!("image{n}.{}", img.ext);
        let rid = self.rel("image", format!("media/{name}"), false);
        let (w, h) = display_points(img.size, 451.0);
        let (cx, cy) = ((w * 12700.0) as u64, (h * 12700.0) as u64);
        self.media.push((name.clone(), img.bytes));
        self.drawings += 1;
        let id = self.drawings;
        let descr = esc(&stringify(alt));
        format!(
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{id}\" name=\"Picture {id}\" descr=\"{descr}\"/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"0\" name=\"{name}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"
        )
    }

    fn inlines(&mut self, v: &[Inline], f: &Fmt) -> String {
        let mut s = String::new();
        for i in v {
            match i {
                Inline::Text(t) => s.push_str(&text_run(t, f)),
                Inline::Space | Inline::SoftBreak => s.push_str(&text_run(" ", f)),
                Inline::LineBreak => s.push_str("<w:r><w:br/></w:r>"),
                Inline::Emph(c) => s.push_str(&self.inlines(c, &Fmt { i: true, ..*f })),
                Inline::Strong(c) => s.push_str(&self.inlines(c, &Fmt { b: true, ..*f })),
                Inline::Strike(c) => s.push_str(&self.inlines(c, &Fmt { strike: true, ..*f })),
                Inline::Super(c) => s.push_str(&self.inlines(c, &Fmt { sup: true, ..*f })),
                Inline::Sub(c) => s.push_str(&self.inlines(c, &Fmt { sub: true, ..*f })),
                Inline::Underline(c) => s.push_str(&self.inlines(c, &Fmt { u: true, ..*f })),
                Inline::SmallCaps(c) => s.push_str(&self.inlines(c, &Fmt { caps: true, ..*f })),
                Inline::Span(c) => s.push_str(&self.inlines(c, f)),
                Inline::Quoted { double, content } => {
                    let (o, c) = if *double {
                        ("“", "”")
                    } else {
                        ("‘", "’")
                    };
                    s.push_str(&text_run(o, f));
                    s.push_str(&self.inlines(content, f));
                    s.push_str(&text_run(c, f));
                }
                Inline::Code(t) => s.push_str(&text_run(t, &Fmt { code: true, ..*f })),
                Inline::Link { url, content, .. } => {
                    let inner = self.inlines(content, &Fmt { link: true, ..*f });
                    if let Some(anchor) = url.strip_prefix('#') {
                        let a: String = anchor.chars().take(40).collect();
                        s.push_str(&format!(
                            "<w:hyperlink w:anchor=\"{}\">{inner}</w:hyperlink>",
                            esc(&a)
                        ));
                    } else {
                        let rid = self.rel("hyperlink", url.clone(), true);
                        s.push_str(&format!(
                            "<w:hyperlink r:id=\"{rid}\">{inner}</w:hyperlink>"
                        ));
                    }
                }
                Inline::Image { url, alt, .. } => s.push_str(&self.image(url, alt)),
                Inline::Math { display, tex } => {
                    let m = crate::mathtree::tex_to_omml(tex);
                    if *display {
                        s.push_str(&format!("<m:oMathPara>{m}</m:oMathPara>"));
                    } else {
                        s.push_str(&m);
                    }
                }
                Inline::Note(b) => {
                    if self.in_note {
                        continue;
                    }
                    self.in_note = true;
                    let mut body = self.blocks(
                        b,
                        &Ctx {
                            style: Some("FootnoteText"),
                            ..Default::default()
                        },
                    );
                    self.in_note = false;
                    let mark = "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>";
                    match body.find("</w:pPr>") {
                        Some(p) => body.insert_str(p + "</w:pPr>".len(), mark),
                        None => body = format!("<w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/></w:pPr>{mark}</w:p>{body}"),
                    }
                    self.notes.push(body);
                    let id = self.notes.len();
                    s.push_str(&format!(
                        "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"{id}\"/></w:r>"
                    ));
                }
                Inline::Raw { format, text } => {
                    if format == "openxml" {
                        s.push_str(text);
                    }
                }
            }
        }
        s
    }

    fn footnotes(&self) -> String {
        let mut s = format!("{XML_HEAD}<w:footnotes {W_NS}><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>");
        for (i, n) in self.notes.iter().enumerate() {
            s.push_str(&format!("<w:footnote w:id=\"{}\">{n}</w:footnote>", i + 1));
        }
        s.push_str("</w:footnotes>");
        s
    }

    fn numbering(&self) -> String {
        let mut s = format!("{XML_HEAD}<w:numbering {W_NS}>");
        let bullets = ["•", "◦", "▪"];
        s.push_str(
            "<w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"hybridMultilevel\"/>",
        );
        for l in 0..9 {
            s.push_str(&format!(
                "<w:lvl w:ilvl=\"{l}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"{}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
                bullets[l % 3],
                720 * (l + 1)
            ));
        }
        s.push_str("</w:abstractNum><w:abstractNum w:abstractNumId=\"1\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
        let fmts = ["decimal", "lowerLetter", "lowerRoman"];
        for l in 0..9 {
            s.push_str(&format!(
                "<w:lvl w:ilvl=\"{l}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{}\"/><w:lvlText w:val=\"%{}.\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
                fmts[l % 3],
                l + 1,
                720 * (l + 1)
            ));
        }
        s.push_str("</w:abstractNum>");
        for (i, (abs, lvl, start)) in self.nums.iter().enumerate() {
            s.push_str(&format!(
                "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{abs}\"/><w:lvlOverride w:ilvl=\"{lvl}\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride></w:num>",
                i + 1
            ));
        }
        s.push_str("</w:numbering>");
        s
    }
}

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="264" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>
<w:style w:type="paragraph" w:styleId="BodyText"><w:name w:val="Body Text"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:before="120" w:after="120"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Compact"><w:name w:val="Compact"/><w:basedOn w:val="BodyText"/><w:qFormat/><w:pPr><w:spacing w:before="36" w:after="36"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/><w:next w:val="BodyText"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="480" w:after="240"/><w:jc w:val="center"/></w:pPr><w:rPr><w:b/><w:sz w:val="40"/><w:szCs w:val="40"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Author"><w:name w:val="Author"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:jc w:val="center"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Date"><w:name w:val="Date"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:jc w:val="center"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="BodyText"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="480" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:color w:val="1F3864"/><w:sz w:val="32"/><w:szCs w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="BodyText"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="360" w:after="80"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:color w:val="1F3864"/><w:sz w:val="28"/><w:szCs w:val="28"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="BodyText"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="60"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:color w:val="1F3864"/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/><w:next w:val="BodyText"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="200" w:after="40"/><w:outlineLvl w:val="3"/></w:pPr><w:rPr><w:b/><w:i/><w:color w:val="1F3864"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading5"><w:name w:val="heading 5"/><w:basedOn w:val="Normal"/><w:next w:val="BodyText"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="200" w:after="40"/><w:outlineLvl w:val="4"/></w:pPr><w:rPr><w:i/><w:color w:val="1F3864"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading6"><w:name w:val="heading 6"/><w:basedOn w:val="Normal"/><w:next w:val="BodyText"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="200" w:after="40"/><w:outlineLvl w:val="5"/></w:pPr><w:rPr><w:color w:val="1F3864"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="BlockText"><w:name w:val="Block Text"/><w:basedOn w:val="BodyText"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val="single" w:sz="12" w:space="8" w:color="BFBFBF"/></w:pBdr><w:ind w:left="567" w:right="567"/></w:pPr><w:rPr><w:color w:val="595959"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="SourceCode"><w:name w:val="Source Code"/><w:basedOn w:val="Normal"/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="F4F4F4"/><w:spacing w:before="60" w:after="60" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:sz w:val="20"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="VerbatimChar"><w:name w:val="Verbatim Char"/><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:sz w:val="20"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="FootnoteText"><w:name w:val="footnote text"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:after="0"/></w:pPr><w:rPr><w:sz w:val="18"/><w:szCs w:val="18"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="FootnoteReference"><w:name w:val="footnote reference"/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="DefinitionTerm"><w:name w:val="Definition Term"/><w:basedOn w:val="Normal"/><w:next w:val="Definition"/><w:pPr><w:keepNext/><w:spacing w:after="0"/></w:pPr><w:rPr><w:b/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Definition"><w:name w:val="Definition"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="567"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="TableCaption"><w:name w:val="Table Caption"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/></w:pPr><w:rPr><w:i/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ImageCaption"><w:name w:val="Image Caption"/><w:basedOn w:val="Normal"/><w:pPr><w:jc w:val="center"/></w:pPr><w:rPr><w:i/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="CaptionedFigure"><w:name w:val="Captioned Figure"/><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:jc w:val="center"/></w:pPr></w:style>
<w:style w:type="table" w:default="1" w:styleId="Table"><w:name w:val="Table"/><w:tblPr><w:tblCellMar><w:top w:w="40" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="40" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar><w:tblBorders><w:top w:val="single" w:sz="8" w:space="0" w:color="000000"/><w:bottom w:val="single" w:sz="8" w:space="0" w:color="000000"/></w:tblBorders></w:tblPr><w:tblStylePr w:type="firstRow"><w:rPr><w:b/></w:rPr><w:tcPr><w:tcBorders><w:bottom w:val="single" w:sz="4" w:space="0" w:color="000000"/></w:tcBorders></w:tcPr></w:tblStylePr></w:style>
</w:styles>
"#;

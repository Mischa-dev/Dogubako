//! Document conversion on our own document model, in place of Pandoc.
//!
//! A reader turns a source document into a [`Doc`] (blocks and inlines, the
//! common ground of Markdown, HTML, office and wiki formats); a writer turns
//! a [`Doc`] into the target format. Nothing here touches the file system or
//! the network: images that point at files or URLs stay references in text
//! formats and become their alt text in packaged ones, so a document can
//! never pull other files into its output.

pub mod read;
pub mod write;

pub mod math;
pub mod mathtree;
mod util;

/// A whole document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Doc {
    pub meta: Meta,
    pub blocks: Vec<Block>,
}

/// Document metadata (from YAML front matter, HTML `<title>`, …).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meta {
    pub title: Option<Vec<Inline>>,
    pub authors: Vec<Vec<Inline>>,
    pub date: Option<Vec<Inline>>,
    pub lang: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Default,
    Left,
    Center,
    Right,
}

/// A table. Every row has as many cells as there are columns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub caption: Vec<Inline>,
    pub aligns: Vec<Align>,
    /// Header rows (usually zero or one).
    pub head: Vec<Vec<Cell>>,
    pub rows: Vec<Vec<Cell>>,
}

/// A table cell: usually one `Plain` block.
pub type Cell = Vec<Block>;

#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// `Some(checked)` for a task-list item.
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Bullet,
    /// An ordered list starting at this number.
    Ordered(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// A paragraph.
    Para(Vec<Inline>),
    /// Text without paragraph spacing (tight list items, table cells).
    Plain(Vec<Inline>),
    Heading {
        level: u8,
        id: String,
        content: Vec<Inline>,
    },
    Code {
        lang: String,
        text: String,
    },
    Quote(Vec<Block>),
    List {
        kind: ListKind,
        tight: bool,
        items: Vec<ListItem>,
    },
    /// Terms with their definitions.
    Definitions(Vec<(Vec<Inline>, Vec<Vec<Block>>)>),
    Table(Table),
    Rule,
    /// Raw markup for one format ("html", "latex", …).
    Raw {
        format: String,
        text: String,
    },
    /// A generic container (HTML `div`, notebook cell).
    Div {
        class: String,
        blocks: Vec<Block>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(String),
    Space,
    SoftBreak,
    LineBreak,
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    Super(Vec<Inline>),
    Sub(Vec<Inline>),
    Underline(Vec<Inline>),
    SmallCaps(Vec<Inline>),
    Code(String),
    Link {
        url: String,
        title: String,
        content: Vec<Inline>,
    },
    Image {
        url: String,
        title: String,
        alt: Vec<Inline>,
    },
    Math {
        display: bool,
        tex: String,
    },
    /// A footnote, kept where it is referenced.
    Note(Vec<Block>),
    Raw {
        format: String,
        text: String,
    },
    Span(Vec<Inline>),
    Quoted {
        double: bool,
        content: Vec<Inline>,
    },
}

/// Formats a document can be read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// Pandoc's Markdown: GFM plus footnotes, math, definition lists,
    /// super/subscript, YAML metadata and smart punctuation.
    Markdown,
    Gfm,
    CommonMark,
    Html,
    Csv,
    Ipynb,
    /// Word documents.
    Docx,
    /// OpenDocument text.
    Odt,
    /// EPUB books.
    Epub,
}

impl Reader {
    /// The reader for a Pandoc-style format name, if we have one.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "markdown" => Reader::Markdown,
            "gfm" => Reader::Gfm,
            "commonmark" => Reader::CommonMark,
            "html" => Reader::Html,
            "csv" => Reader::Csv,
            "ipynb" => Reader::Ipynb,
            "docx" => Reader::Docx,
            "odt" => Reader::Odt,
            "epub" => Reader::Epub,
            _ => return None,
        })
    }
}

/// Formats a document can be written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    Html,
    Markdown,
    Gfm,
    CommonMark,
    Plain,
    Rst,
    Latex,
    Org,
    AsciiDoc,
    MediaWiki,
    Textile,
    DocBook,
    Rtf,
    Typst,
    Docx,
    Odt,
    Epub,
}

impl Writer {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "html" => Writer::Html,
            "markdown" => Writer::Markdown,
            "gfm" => Writer::Gfm,
            "commonmark" => Writer::CommonMark,
            "plain" => Writer::Plain,
            "rst" => Writer::Rst,
            "latex" => Writer::Latex,
            "org" => Writer::Org,
            "asciidoc" => Writer::AsciiDoc,
            "mediawiki" => Writer::MediaWiki,
            "textile" => Writer::Textile,
            "docbook" => Writer::DocBook,
            "rtf" => Writer::Rtf,
            "typst" => Writer::Typst,
            "docx" => Writer::Docx,
            "epub" | "epub3" => Writer::Epub,
            "odt" => Writer::Odt,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// A complete document (HTML page, LaTeX preamble, …) rather than a fragment.
    pub standalone: bool,
    /// Title to use when the document has none (standalone output only).
    pub fallback_title: String,
}

#[derive(Debug)]
pub enum Error {
    /// The input is not valid for its format.
    Input(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Input(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

/// How deeply readers nest blocks and inlines. Deeper input is flattened, so
/// hostile documents cannot exhaust the stack in the recursive passes and
/// writers (tool workers run on 2 MiB stacks).
pub(crate) const MAX_NESTING: usize = 64;

/// Parse `input` with `reader`.
pub fn read(input: &[u8], reader: Reader) -> Result<Doc, Error> {
    let text = || String::from_utf8_lossy(input).into_owned();
    Ok(match reader {
        Reader::Markdown => read::markdown::read(&text(), read::markdown::Flavor::Pandoc),
        Reader::Gfm => read::markdown::read(&text(), read::markdown::Flavor::Gfm),
        Reader::CommonMark => read::markdown::read(&text(), read::markdown::Flavor::CommonMark),
        Reader::Html => read::html::read(&text()),
        Reader::Csv => read::csv::read(input)?,
        Reader::Ipynb => read::ipynb::read(input)?,
        Reader::Docx => read::docx::read(input)?,
        Reader::Odt => read::odt::read(input)?,
        Reader::Epub => read::epub::read(input)?,
    })
}

/// Render `doc` with `writer`: text formats as UTF-8, packages as ZIP bytes.
pub fn write(doc: &Doc, writer: Writer, opts: &Options) -> Vec<u8> {
    match writer {
        Writer::Docx => write::docx::write(doc, opts),
        Writer::Epub => write::epub::write(doc, opts),
        Writer::Odt => write::odt::write(doc, opts),
        _ => write_text(doc, writer, opts).into_bytes(),
    }
}

/// Render `doc` with a text `writer`.
pub fn write_text(doc: &Doc, writer: Writer, opts: &Options) -> String {
    let mut out = match writer {
        Writer::Html => write::html::write(doc, opts),
        Writer::Markdown => write::markdown::write(doc, write::markdown::Flavor::Pandoc, opts),
        Writer::Gfm => write::markdown::write(doc, write::markdown::Flavor::Gfm, opts),
        Writer::CommonMark => {
            write::markdown::write(doc, write::markdown::Flavor::CommonMark, opts)
        }
        Writer::Plain => write::plain::write(doc),
        Writer::Rst => write::rst::write(doc, opts),
        Writer::Latex => write::latex::write(doc, opts),
        Writer::Org => write::org::write(doc, opts),
        Writer::AsciiDoc => write::asciidoc::write(doc, opts),
        Writer::MediaWiki => write::mediawiki::write(doc),
        Writer::Textile => write::textile::write(doc),
        Writer::DocBook => write::docbook::write(doc, opts),
        Writer::Rtf => write::rtf::write(doc, opts),
        Writer::Typst => write::typst::write(doc, opts),
        Writer::Docx | Writer::Odt | Writer::Epub => panic!("{writer:?} is a package, not text"),
    };
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Read and write in one step.
pub fn convert(
    input: &[u8],
    reader: Reader,
    writer: Writer,
    opts: &Options,
) -> Result<Vec<u8>, Error> {
    Ok(write(&read(input, reader)?, writer, opts))
}

/// Detach images for a renderer that reads files by name (Typst): images
/// inlined as `data:` URLs get the path `{prefix}{n}.{ext}` and are returned
/// with their bytes; any other image becomes its alt text, so nothing outside
/// the document is ever read.
pub fn detach_images(doc: &mut Doc, prefix: &str) -> Vec<(String, Vec<u8>)> {
    let mut files = vec![];
    util::walk_inlines(&mut doc.blocks, &mut |v| {
        for i in v.iter_mut() {
            if let Inline::Image { url, alt, .. } = i {
                match write::media::decode_data_url(url) {
                    Some(img) => {
                        let path = format!("{prefix}{}.{}", files.len() + 1, img.ext);
                        *url = path.clone();
                        files.push((path, img.bytes));
                    }
                    None => *i = Inline::Span(std::mem::take(alt)),
                }
            }
        }
    });
    files
}

/// Adjust a document for a printed page: raw HTML blocks (centered logos,
/// headings written as `<h1>`) are read as HTML instead of being dropped,
/// and code in table cells may break after `.`, `_`, `/` and `-`, so long
/// identifiers wrap inside their column.
pub fn prepare_for_print(doc: &mut Doc) {
    fn blocks(v: &mut Vec<Block>) {
        let mut out = Vec::with_capacity(v.len());
        for mut b in std::mem::take(v) {
            match &mut b {
                Block::Raw { format, text } if format == "html" => {
                    out.extend(read::html::read(text).blocks);
                    continue;
                }
                Block::Quote(bs) | Block::Div { blocks: bs, .. } => blocks(bs),
                Block::List { items, .. } => {
                    for it in items.iter_mut() {
                        blocks(&mut it.blocks);
                    }
                }
                Block::Definitions(d) => {
                    for (_, defs) in d.iter_mut() {
                        for def in defs.iter_mut() {
                            blocks(def);
                        }
                    }
                }
                Block::Table(t) => {
                    for row in t.head.iter_mut().chain(t.rows.iter_mut()) {
                        for cell in row.iter_mut() {
                            util::walk_inlines(cell, &mut |v| {
                                for i in v.iter_mut() {
                                    if let Inline::Code(c) = i {
                                        *c = c
                                            .chars()
                                            .flat_map(|ch| {
                                                let brk = matches!(ch, '.' | '_' | '/' | '-');
                                                std::iter::once(ch).chain(brk.then_some('\u{200b}'))
                                            })
                                            .collect();
                                    }
                                }
                            });
                        }
                    }
                }
                _ => {}
            }
            out.push(b);
        }
        *v = out;
    }
    blocks(&mut doc.blocks);
}

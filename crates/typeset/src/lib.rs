//! Typeset Typst markup into PDF in-process, with bundled fonts and no
//! access to files, packages or the network.

use std::collections::HashMap;
use std::sync::LazyLock;
use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};

/// The bundled fonts (Libertinus Serif, New Computer Modern with its math
/// font, DejaVu Sans Mono) come first, so documents look the same everywhere;
/// natively the system's fonts follow for scripts they do not cover (CJK,
/// Arabic, emoji, ...).
#[cfg(not(target_os = "wasi"))]
static FONTS: LazyLock<typst_kit::fonts::FontStore> = LazyLock::new(|| {
    let mut store = typst_kit::fonts::FontStore::new();
    store.extend(bundled().map(|f| {
        let info = f.info().clone();
        (f, info)
    }));
    store.extend(typst_kit::fonts::system());
    store
});

#[cfg(target_os = "wasi")]
struct Fonts {
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

#[cfg(target_os = "wasi")]
impl Fonts {
    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }
    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }
}

#[cfg(target_os = "wasi")]
static FONTS: LazyLock<Fonts> = LazyLock::new(|| {
    let fonts: Vec<Font> = bundled().collect();
    Fonts {
        book: LazyHash::new(FontBook::from_fonts(&fonts)),
        fonts,
    }
});

fn bundled() -> impl Iterator<Item = Font> {
    typst_assets::fonts().flat_map(|data| Font::iter(Bytes::new(data)))
}

static LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));

struct Doc {
    main: Source,
    files: HashMap<FileId, Bytes>,
}

impl World for Doc {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }
    fn book(&self) -> &LazyHash<FontBook> {
        FONTS.book()
    }
    fn main(&self) -> FileId {
        self.main.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            Ok(self.main.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.files.get(&id).cloned().ok_or(FileError::AccessDenied)
    }
    fn font(&self, index: usize) -> Option<Font> {
        FONTS.font(index)
    }
    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

/// A typesetting failure, with Typst's messages.
#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn messages(diags: &[SourceDiagnostic]) -> String {
    diags
        .iter()
        .map(|d| d.message.to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Typeset `source` into a PDF. `files` are the only files the document can
/// read (images), keyed by absolute path such as `/img/1.png`.
pub fn pdf(source: &str, files: Vec<(String, Vec<u8>)>) -> Result<Vec<u8>, Error> {
    let id = |p: &str| -> Result<FileId, Error> {
        let vpath = VirtualPath::new(p).map_err(|e| Error(format!("{p}: {e:?}")))?;
        Ok(RootedPath::new(VirtualRoot::Project, vpath).intern())
    };
    let main = Source::new(id("/main.typ")?, source.to_string());
    let files = files
        .into_iter()
        .map(|(p, b)| Ok((id(&p)?, Bytes::new(b))))
        .collect::<Result<_, Error>>()?;
    let world = Doc { main, files };
    let compiled = typst::compile::<typst_layout::PagedDocument>(&world);
    let doc = compiled.output.map_err(|e| Error(messages(&e)))?;
    typst_pdf::pdf(&doc, &typst_pdf::PdfOptions::default()).map_err(|e| Error(messages(&e)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn typesets_text_and_math() {
        let cjk = super::pdf("道具箱", vec![]).unwrap();
        assert!(cjk.starts_with(b"%PDF-"));
        let pdf = super::pdf("= Hello\n\nSome *text* and $x^2 + frac(1, 2)$.", vec![]).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
    }

    #[test]
    fn cannot_read_files() {
        let err = super::pdf("#read(\"/etc/passwd\")", vec![]).unwrap_err();
        assert!(!err.0.is_empty());
    }
}

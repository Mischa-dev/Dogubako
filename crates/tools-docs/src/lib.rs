//! PDF and document tools: structure (qpdf), rendering and text (Poppler),
//! compression (Ghostscript), OCR (Tesseract), native editing (lopdf) and
//! office / markup conversion (LibreOffice, Pandoc).

use dogubako_core::prelude::*;

mod appearance;
mod assemble;
mod common;
mod compress;
#[cfg(not(target_os = "wasi"))]
mod convert;
mod crypt;
mod embedded;
mod engine;
mod forms;
mod images;
mod inspect;
mod linearize;
mod markup;
mod meta;
#[cfg(not(target_os = "wasi"))]
mod ocr;
mod optimize;
mod pages;
mod poppler;
#[cfg(not(target_os = "wasi"))]
mod poppler_fallback;
mod ranges;
mod render;
mod rewrite;
mod stamp;
#[cfg(not(target_os = "wasi"))]
mod structure;
mod writer;

#[cfg(test)]
mod tests;

/// All tools provided by this crate.
pub fn tools() -> Vec<Arc<dyn Tool>> {
    let mut v = Vec::new();
    v.extend(pages::tools());
    v.extend(rewrite::tools());
    #[cfg(not(target_os = "wasi"))]
    v.extend(structure::tools());
    v.extend(crypt::tools());
    v.extend(compress::tools());
    v.extend(poppler::tools());
    v.extend(inspect::tools());
    v.extend(images::tools());
    #[cfg(not(target_os = "wasi"))]
    v.extend(ocr::tools());
    v.extend(stamp::tools());
    v.extend(meta::tools());
    v.extend(forms::tools());
    #[cfg(not(target_os = "wasi"))]
    v.extend(convert::tools());
    v.extend(markup::tools());
    #[cfg(not(target_os = "wasi"))]
    v.extend(convert::markup_pdf_tools());
    v
}

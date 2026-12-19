//! PDF and document tools: structure (qpdf), rendering and text (Poppler),
//! compression (Ghostscript), OCR (Tesseract), native editing (lopdf) and
//! office / markup conversion (LibreOffice, Pandoc).

use dogubako_core::prelude::*;

mod common;
#[cfg(not(target_os = "wasi"))]
mod compress;
#[cfg(not(target_os = "wasi"))]
mod convert;
mod forms;
mod images;
mod meta;
#[cfg(not(target_os = "wasi"))]
mod ocr;
mod poppler;
#[cfg(target_os = "wasi")]
mod poppler_bridge;
mod ranges;
mod render;
mod stamp;
#[cfg(not(target_os = "wasi"))]
mod structure;

#[cfg(test)]
mod tests;

/// All tools provided by this crate.
pub fn tools() -> Vec<Arc<dyn Tool>> {
    let mut v = Vec::new();
    #[cfg(not(target_os = "wasi"))]
    v.extend(structure::tools());
    #[cfg(not(target_os = "wasi"))]
    v.extend(compress::tools());
    v.extend(poppler::tools());
    v.extend(images::tools());
    #[cfg(not(target_os = "wasi"))]
    v.extend(ocr::tools());
    v.extend(stamp::tools());
    v.extend(meta::tools());
    v.extend(forms::tools());
    #[cfg(not(target_os = "wasi"))]
    v.extend(convert::tools());
    v
}

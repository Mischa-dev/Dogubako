//! Extra image codecs from the bundled ImageMagick WASM instance. The import
//! accepts no filenames or commands. Each worker mounts only its current job.
use dogubako_core::prelude::*;
use std::fs;

#[link(wasm_import_module = "dogubako")]
extern "C" {
    fn run_image() -> i32;
}

pub(super) fn transcode(bytes: &[u8], format: &str, quality: u8) -> ToolResult<Vec<u8>> {
    fs::write(
        "/job/image.json",
        serde_json::to_vec(&json!({ "format": format, "quality": quality }))?,
    )?;
    fs::write("/job/image.input", bytes)?;
    // SAFETY: no pointers cross the WASM boundary. The host writes image.output.
    let status = unsafe { run_image() };
    if status != 0 {
        return Err(ToolError::input(fs::read_to_string("/job/image.error")?));
    }
    Ok(fs::read("/job/image.output")?)
}

#[link(wasm_import_module = "dogubako")]
extern "C" {
    fn run_ocr() -> i32;
}

pub(super) fn recognize(
    png: &std::path::Path,
    langs: &str,
    psm: &str,
) -> ToolResult<(String, String)> {
    if langs != "eng" {
        return Err(ToolError::invalid(
            "languages",
            "The browser edition includes the English (eng) model.",
        ));
    }
    if psm == "12" {
        return Err(ToolError::invalid(
            "psm",
            "Orientation and script detection requires additional models.",
        ));
    }
    fs::copy(png, "/job/ocr.input")?;
    fs::write("/job/ocr.psm", psm)?;
    // SAFETY: no pointers cross the boundary; only the isolated job files are visible.
    let status = unsafe { run_ocr() };
    if status != 0 {
        return Err(ToolError::input(fs::read_to_string("/job/ocr.error")?));
    }
    Ok((
        fs::read_to_string("/job/ocr.tsv")?,
        fs::read_to_string("/job/ocr.hocr")?,
    ))
}

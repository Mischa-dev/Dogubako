//! Whole-document rewrites on our own code: repair, linearize, flatten.
//! `DOGUBAKO_PDF_ENGINE=qpdf` brings back qpdf for one release.

use crate::assemble::save;
use crate::common::*;
use crate::engine::dispatch;
use crate::pages::prefix_err;
use dogubako_core::prelude::*;
use lopdf::{Document, EncryptionState};

pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![linearize(), repair(), flatten()]
}

#[cfg(not(target_os = "wasi"))]
async fn repair_qpdf(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    crate::structure::batch_qpdf(
        ctx,
        p.files("input"),
        "repaired",
        &["--object-streams=preserve"],
    )
    .await
}

fn repair() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.repair", "Repair PDF", Category::Pdf)
        .describe("Rebuild damaged PDFs (broken cross-reference tables, bad offsets) into clean, valid files")
        .keywords(&["fix", "recover", "corrupt", "broken", "damaged", "pdf"])
        .param(ParamSpec::files("input").label("PDF files").required().primary())
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, repair_builtin, repair_qpdf)
    })
}

/// Read a possibly damaged PDF. Returns the document, its encryption (for
/// files that open without a password) and notes on what was repaired.
pub(crate) fn load_damaged(
    data: &[u8],
    param: &str,
) -> ToolResult<(Document, Option<EncryptionState>, Vec<String>)> {
    let opts = || lopdf::LoadOptions {
        max_decompressed_size: Some(512 * 1024 * 1024),
        ..Default::default()
    };
    let mut notes = vec![];
    let doc = match Document::load_mem_with_options(data, opts()) {
        Ok(doc) => doc,
        Err(first) => {
            // A file cut off before its cross-reference table and trailer:
            // give it a trailer naming the catalog, so the objects that are
            // left can be found by scanning.
            let unreadable = || ToolError::invalid(param, format!("not a readable PDF: {first}"));
            if !data.starts_with(b"%PDF-")
                && !data[..data.len().min(1024)]
                    .windows(5)
                    .any(|w| w == b"%PDF-")
            {
                return Err(unreadable());
            }
            let patched = with_trailer(data);
            let doc =
                Document::load_mem_with_options(&patched, opts()).map_err(|_| unreadable())?;
            notes.push("the file was cut off; recovered the objects that are left".into());
            doc
        }
    };
    if doc.is_encrypted() {
        return Err(ToolError::invalid(param, PASSWORD_PROTECTED));
    }
    match doc.xref_recovery {
        Some(lopdf::xref::XrefRecovery::OffsetCorrected) => {
            notes.push("the cross-reference offset was wrong and has been corrected".into())
        }
        Some(lopdf::xref::XrefRecovery::Reconstructed) if notes.is_empty() => {
            notes.push("the cross-reference table was damaged and has been rebuilt".into())
        }
        _ => {}
    }
    let mut doc = doc;
    if doc.get_pages().is_empty() && rebuild_catalog(&mut doc) {
        notes.push("the document catalog was lost; rebuilt it from the pages found".into());
    }
    if doc.get_pages().is_empty() {
        return Err(ToolError::invalid(param, "no pages could be recovered"));
    }
    let enc = doc.encryption_state.clone();
    Ok((doc, enc, notes))
}

/// `data` plus a minimal trailer pointing at the last catalog in the file
/// (if one survived). Its startxref points past the end, which makes the
/// reader rebuild the cross-reference table by scanning for objects.
fn with_trailer(data: &[u8]) -> Vec<u8> {
    let catalog =
        regex::bytes::Regex::new(r"(?s)(\d+)\s+(\d+)\s+obj\s*<<.{0,400}?/Type\s*/Catalog\b")
            .ok()
            .and_then(|re| re.captures_iter(data).last())
            .map(|cap| {
                format!(
                    "/Root {} {} R",
                    String::from_utf8_lossy(&cap[1]),
                    String::from_utf8_lossy(&cap[2])
                )
            })
            .unwrap_or_default();
    let mut out = data.to_vec();
    out.extend_from_slice(
        format!(
            "\ntrailer\n<<{catalog}>>\nstartxref\n{}\n%%EOF\n",
            data.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// Give a document whose catalog or page tree was lost a new one: the
/// outermost surviving page tree node, or else every page object found, in
/// object order. Returns whether anything was rebuilt.
fn rebuild_catalog(doc: &mut Document) -> bool {
    let is_type = |o: &lopdf::Object, t: &[u8]| {
        o.as_dict()
            .ok()
            .and_then(|d| d.get(b"Type").ok())
            .and_then(|v| v.as_name().ok())
            == Some(t)
    };
    let root = doc
        .objects
        .iter()
        .filter(|(_, o)| is_type(o, b"Pages") && o.as_dict().is_ok_and(|d| !d.has(b"Parent")))
        .max_by_key(|(_, o)| {
            o.as_dict()
                .ok()
                .and_then(|d| d.get(b"Count").ok())
                .and_then(|c| c.as_i64().ok())
                .unwrap_or(0)
        })
        .map(|(id, _)| *id);
    let root = match root {
        Some(r) => r,
        None => {
            let pages: Vec<lopdf::ObjectId> = doc
                .objects
                .iter()
                .filter(|(_, o)| is_type(o, b"Page"))
                .map(|(id, _)| *id)
                .collect();
            if pages.is_empty() {
                return false;
            }
            let root = doc.new_object_id();
            for &p in &pages {
                if let Ok(d) = doc.get_dictionary_mut(p) {
                    d.set("Parent", lopdf::Object::Reference(root));
                }
            }
            let mut tree = lopdf::Dictionary::new();
            tree.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
            tree.set("Count", pages.len() as i64);
            tree.set(
                "Kids",
                pages
                    .into_iter()
                    .map(lopdf::Object::Reference)
                    .collect::<Vec<_>>(),
            );
            doc.objects.insert(root, lopdf::Object::Dictionary(tree));
            root
        }
    };
    let mut cat = lopdf::Dictionary::new();
    cat.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
    cat.set("Pages", lopdf::Object::Reference(root));
    let id = doc.add_object(lopdf::Object::Dictionary(cat));
    doc.trailer.set("Root", lopdf::Object::Reference(id));
    true
}

fn repair_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let files = p.files("input");
    let mut arts = vec![];
    let mut warnings = vec![];
    let mut report = vec![];
    for (i, f) in files.iter().enumerate() {
        ctx.check_cancelled()?;
        progress_files(ctx, i, files.len(), &f.name);
        let data = std::fs::read(&f.path)?;
        let (mut doc, enc, notes) =
            load_damaged(&data, "input").map_err(|e| prefix_err(e, &f.name))?;
        let out = ctx.output_path(&suffixed(&f.name, "repaired", Some("pdf")));
        save(&mut doc, &out, enc.as_ref())?;
        report.push(json!({
            "file": f.name,
            "warnings": notes.len(),
            "input_size": f.size(),
            "output_size": std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0),
        }));
        warnings.extend(notes.into_iter().map(|n| format!("{}: {n}", f.name)));
        arts.push(ctx.artifact(&out)?);
    }
    let mut o = ToolOutput::files(arts).with_data(json!({"files": report}));
    o.warnings = warnings;
    Ok(o)
}

#[cfg(not(target_os = "wasi"))]
async fn linearize_qpdf(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    crate::structure::batch_qpdf(ctx, p.files("input"), "web", &["--linearize"]).await
}

fn linearize() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.linearize", "Optimize for Web", Category::Pdf)
        .describe("Linearize PDFs (fast web view) so the first page displays before the whole file has downloaded")
        .keywords(&["linearize", "fast web view", "optimize", "web", "pdf"])
        .param(pdf_inputs())
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, linearize_builtin, linearize_qpdf)
    })
}

fn linearize_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let files = p.files("input");
    let mut arts = vec![];
    let mut report = vec![];
    for (i, f) in files.iter().enumerate() {
        ctx.check_cancelled()?;
        progress_files(ctx, i, files.len(), &f.name);
        let (doc, enc) =
            load_pdf_keeping_encryption(&f.path, "input").map_err(|e| prefix_err(e, &f.name))?;
        let bytes =
            crate::linearize::linearize(doc, enc.as_ref()).map_err(|e| prefix_err(e, &f.name))?;
        let out = ctx.output_path(&suffixed(&f.name, "web", Some("pdf")));
        std::fs::write(&out, &bytes)?;
        report.push(json!({
            "file": f.name,
            "warnings": 0,
            "input_size": f.size(),
            "output_size": bytes.len(),
        }));
        arts.push(ctx.artifact(&out)?);
    }
    Ok(ToolOutput::files(arts).with_data(json!({"files": report})))
}

#[cfg(not(target_os = "wasi"))]
async fn flatten_qpdf(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let which = format!("--flatten-annotations={}", p.str_or("which", "all"));
    crate::structure::batch_qpdf(
        ctx,
        p.files("input"),
        "flattened",
        &["--generate-appearances", &which],
    )
    .await
}

fn flatten() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.flatten", "Flatten Forms & Annotations", Category::Pdf)
        .describe("Bake form field values and annotations into the page content so they can no longer be edited")
        .keywords(&["flatten", "forms", "annotations", "comments", "burn in", "pdf"])
        .param(pdf_inputs())
        .param(
            ParamSpec::choice("which", &[("all", "All annotations"), ("print", "Only those that print"), ("screen", "Only those shown on screen")])
                .default_str("all")
                .advanced(),
        )
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, flatten_builtin, flatten_qpdf)
    })
}

/// Annotation flags that `which` requires and forbids, as qpdf.
pub(crate) fn flatten_flags(which: &str) -> (i64, i64) {
    use crate::appearance::*;
    let forbidden = AN_INVISIBLE | AN_HIDDEN;
    match which {
        "print" => (AN_PRINT, forbidden),
        "screen" => (0, forbidden | AN_NO_VIEW),
        _ => (0, forbidden),
    }
}

fn flatten_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let (required, forbidden) = flatten_flags(p.str_or("which", "all"));
    let files = p.files("input");
    let mut arts = vec![];
    let mut warnings = vec![];
    let mut report = vec![];
    for (i, f) in files.iter().enumerate() {
        ctx.check_cancelled()?;
        progress_files(ctx, i, files.len(), &f.name);
        let (mut doc, enc) =
            load_pdf_keeping_encryption(&f.path, "input").map_err(|e| prefix_err(e, &f.name))?;
        let mut notes = crate::appearance::generate_appearances_if_needed(&mut doc);
        notes.extend(crate::appearance::flatten_annotations(
            &mut doc, required, forbidden,
        ));
        crate::assemble::prune(&mut doc);
        let out = ctx.output_path(&suffixed(&f.name, "flattened", Some("pdf")));
        save(&mut doc, &out, enc.as_ref())?;
        report.push(json!({
            "file": f.name,
            "warnings": notes.len(),
            "input_size": f.size(),
            "output_size": std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0),
        }));
        warnings.extend(notes.into_iter().map(|n| format!("{}: {n}", f.name)));
        arts.push(ctx.artifact(&out)?);
    }
    let mut o = ToolOutput::files(arts).with_data(json!({"files": report}));
    o.warnings = warnings;
    Ok(o)
}

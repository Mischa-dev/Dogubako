//! Poppler-based tools: text, images, rendering and document info.

use crate::common::*;
use dogubako_core::prelude::*;
use std::path::Path;

pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![
        extract_text(),
        extract_images(),
        to_images(),
        compare_text(),
    ]
}

/// Validate optional first/last page params against the page count.
pub(crate) fn first_last(p: &Params, n: u32) -> ToolResult<(u32, u32)> {
    let first = p.opt_int("first_page").unwrap_or(1).max(1) as u32;
    let last = p.opt_int("last_page").map(|v| v as u32).unwrap_or(n).min(n);
    if first > n {
        return Err(ToolError::invalid(
            "first_page",
            format!("the document has only {n} page(s)"),
        ));
    }
    if last < first {
        return Err(ToolError::invalid(
            "last_page",
            "must not be before the first page",
        ));
    }
    Ok((first, last))
}

fn page_params() -> Vec<ParamSpec> {
    vec![
        ParamSpec::integer("first_page")
            .label("First page")
            .min(1.0)
            .advanced(),
        ParamSpec::integer("last_page")
            .label("Last page")
            .min(1.0)
            .advanced(),
    ]
}

/// The text of a PDF's pages `range(page count)`, with the pages used.
/// Our own extractor unless `DOGUBAKO_PDF_RENDERER=poppler` asks for
/// `pdftotext`.
async fn text_of(
    ctx: &ToolContext,
    file: &Path,
    name: &str,
    range: impl Fn(u32) -> ToolResult<(u32, u32)>,
    layout: bool,
) -> ToolResult<(String, u32, u32)> {
    if crate::render::Renderer::current() == crate::render::Renderer::Builtin {
        let doc = crate::render::Document::open(file, name)?;
        let pdf = doc.load()?;
        let (first, last) = range(pdf.pages().len() as u32)?;
        let mode = if layout {
            dogubako_pdf_text::Mode::Layout
        } else {
            dogubako_pdf_text::Mode::Reading
        };
        let span = (last - first + 1) as f32;
        let mut stopped = None;
        let text = dogubako_pdf_text::extract(&pdf, first, last, mode, |page, _| {
            ctx.progress((page - first + 1) as f32 / span, format!("page {page}"));
            match ctx.check_cancelled() {
                Ok(()) => true,
                Err(e) => {
                    stopped = Some(e);
                    false
                }
            }
        });
        if let Some(e) = stopped {
            return Err(e);
        }
        return Ok((text, first, last));
    }
    #[cfg(not(target_os = "wasi"))]
    {
        crate::poppler_fallback::text(ctx, file, range, layout).await
    }
    #[cfg(target_os = "wasi")]
    unreachable!("Poppler is not part of the browser edition")
}

fn extract_text() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.extract_text", "Extract Text", Category::Pdf)
        .describe("Extract the text layer of PDFs as plain text, optionally preserving the physical layout")
        .keywords(&["text", "pdftotext", "copy", "content", "txt", "pdf"])
        .param(pdf_inputs())
        .param(ParamSpec::boolean("layout").label("Preserve layout").describe("Keep the original column layout using spacing"))
        .params(page_params())
        .optional_requires(&["poppler"])
        .text_output("text/plain")
        .progress()
        .timeout(900);
    async_tool(spec, |ctx, p| async move {
        let files = p.files("input");
        let mut all = String::new();
        let mut arts = vec![];
        let mut stats = vec![];
        for (i, f) in files.iter().enumerate() {
            ctx.check_cancelled()?;
            progress_files(&ctx, i, files.len(), &f.name);
            let (text, first, last) = text_of(
                &ctx,
                &f.path,
                &f.name,
                |n| first_last(&p, n),
                p.bool("layout"),
            )
            .await?;
            if files.len() > 1 {
                all.push_str(&format!("===== {} =====\n", f.name));
            }
            all.push_str(&text);
            stats.push(json!({"file": f.name, "pages": last - first + 1, "characters": text.chars().count(), "words": text.split_whitespace().count()}));
            arts.push(ctx.write_output(&with_extension(&f.name, "txt"), text.as_bytes())?);
        }
        let mut o = ToolOutput::text(all.clone())
            .with_artifacts(arts)
            .with_data(json!({"files": stats}));
        if all.trim().is_empty() {
            o = o.warn("No text layer found. If this is a scanned document, run pdf.ocr first.");
        }
        Ok(o)
    })
}

fn extract_images() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.extract_images", "Extract Images", Category::Pdf)
        .describe("Save the images embedded in a PDF in their original formats (JPEG, PNG, JPEG 2000, ...)")
        .keywords(&["images", "pictures", "photos", "pdfimages", "pdf"])
        .param(pdf_input())
        .params(page_params())
        .param(ParamSpec::integer("min_size").label("Minimum size (px)").describe("Skip images smaller than this in both dimensions").default_int(0).min(0.0).advanced())
        .optional_requires(&["poppler"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        if crate::render::Renderer::current() == crate::render::Renderer::Builtin {
            return extract_images_builtin(&ctx, &p);
        }
        #[cfg(not(target_os = "wasi"))]
        {
            crate::poppler_fallback::extract_images(&ctx, &p).await
        }
        #[cfg(target_os = "wasi")]
        unreachable!("Poppler is not part of the browser edition")
    })
}

fn to_images() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.to_images", "PDF to Images", Category::Pdf)
        .describe("Render PDF pages to PNG, JPEG or TIFF images at a chosen resolution")
        .keywords(&[
            "render",
            "convert",
            "png",
            "jpg",
            "jpeg",
            "tiff",
            "rasterize",
            "pdftoppm",
            "pdf",
        ])
        .param(pdf_inputs())
        .param(
            ParamSpec::choice(
                "format",
                &[("png", "PNG"), ("jpeg", "JPEG"), ("tiff", "TIFF")],
            )
            .default_str("png"),
        )
        .param(
            ParamSpec::integer("dpi")
                .label("Resolution (DPI)")
                .range(18.0, 1200.0)
                .default_int(150),
        )
        .param(
            ParamSpec::text("pages")
                .label("Pages")
                .describe("Optional page range (default: all)")
                .placeholder("1-3,5"),
        )
        .param(
            ParamSpec::integer("quality")
                .label("JPEG quality")
                .range(1.0, 100.0)
                .default_int(90)
                .show_if("format", &["jpeg"])
                .advanced(),
        )
        .param(
            ParamSpec::boolean("grayscale")
                .label("Grayscale")
                .advanced(),
        )
        .param(
            ParamSpec::boolean("transparent")
                .label("Transparent background (PNG)")
                .show_if("format", &["png"])
                .advanced(),
        )
        .optional_requires(&["poppler"])
        .output(OutputKind::Files)
        .progress()
        .timeout(3600);
    async_tool(spec, |ctx, p| async move {
        if crate::render::Renderer::current() == crate::render::Renderer::Builtin {
            let c = ctx.clone();
            return ctx.blocking(move || to_images_builtin(&c, &p)).await;
        }
        #[cfg(not(target_os = "wasi"))]
        {
            crate::poppler_fallback::to_images(&ctx, &p).await
        }
        #[cfg(target_os = "wasi")]
        unreachable!("Poppler is not part of the browser edition")
    })
}

/// `pdf.to_images` on the built-in renderer (see `render.rs`).
fn to_images_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    use crate::render::{self, Document, Encoding, Format};
    const MAX_PAGES: usize = 2000;
    let files = p.files("input");
    let fmt = p.str_or("format", "png").to_string();
    let dpi = p.int_or("dpi", 150).clamp(18, 1200) as u32;
    let ext = match fmt.as_str() {
        "jpeg" => "jpg",
        "tiff" => "tif",
        _ => "png",
    };
    let enc = Encoding {
        format: Format::parse(&fmt),
        dpi,
        quality: p.int_or("quality", 90).clamp(1, 100) as u8,
        grayscale: p.bool("grayscale"),
        transparent: fmt == "png" && p.bool("transparent"),
    };
    let max_px = ctx.limits().max_image_pixels;
    let mut docs = vec![];
    let mut jobs: Vec<(usize, u32)> = vec![];
    let mut counts = vec![];
    let mut largest: u64 = 1;
    for (fi, f) in files.iter().enumerate() {
        let doc = Document::open(&f.path, &f.name)?;
        let sizes = render::page_sizes(&doc.load()?);
        let n = sizes.len() as u32;
        if n == 0 {
            return Err(ToolError::input(format!(
                "{}: the PDF has no pages",
                f.name
            )));
        }
        let pages = page_filter(p.opt_str("pages"), n, "pages")?;
        let sel: Vec<u32> = (1..=n).filter(|i| pages[(*i - 1) as usize]).collect();
        for &pg in &sel {
            let (w, h) = render::pixel_size(sizes[(pg - 1) as usize], dpi as f32);
            let px = w as u64 * h as u64;
            if px > max_px || w > u16::MAX as u32 || h > u16::MAX as u32 {
                return Err(ToolError::limit(format!(
                    "{} page {pg} would be {:.0} megapixels at {dpi} DPI; lower the DPI",
                    f.name,
                    px as f64 / 1e6
                )));
            }
            largest = largest.max(px);
        }
        counts.push(sel.len());
        jobs.extend(sel.into_iter().map(|pg| (fi, pg)));
        docs.push(doc);
    }
    if jobs.len() > MAX_PAGES {
        return Err(ToolError::limit(format!(
            "{} pages selected; at most {MAX_PAGES} per run",
            jobs.len()
        )));
    }
    let total = jobs.len();
    let mut arts = vec![];
    let workers = render::workers(total, largest);
    render::render_jobs(ctx, &docs, &jobs, &enc, workers, |k, bytes| {
        let (fi, pg) = jobs[k];
        let f = &files[fi];
        let width = counts[fi].to_string().len().max(2);
        let out = ctx.output_path(&format!(
            "{}-p{:0width$}.{ext}",
            f.stem(),
            pg,
            width = width
        ));
        std::fs::write(&out, bytes)?;
        arts.push(ctx.artifact_labeled(&out, &format!("page {pg}"))?);
        Ok(())
    })?;
    Ok(ToolOutput::files(arts).with_data(json!({"images": total, "dpi": dpi, "format": fmt})))
}

/// `pdf.extract_images` on our own code (see `embedded.rs`).
fn extract_images_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    const MAX_IMAGES: usize = 2000;
    let f = p.file("input")?;
    let doc = crate::render::Document::open(&f.path, &f.name)?;
    let pdf = doc.load()?;
    let n = pdf.pages().len() as u32;
    let (first, last) = first_last(p, n)?;
    let min = p.int_or("min_size", 0).max(0) as u32;
    let stem = f.stem();
    let (mut arts, mut rows, mut skipped) = (vec![], vec![], 0usize);
    let span = (last - first + 1) as f32;
    crate::embedded::extract(
        &pdf,
        first,
        last,
        |w, h| {
            let small = min > 0 && w < min && h < min;
            skipped += small as usize;
            !small
        },
        |e| {
            if arts.len() >= MAX_IMAGES {
                return Err(ToolError::limit(format!(
                    "more than {MAX_IMAGES} images; narrow the page range"
                )));
            }
            ctx.progress((e.page - first) as f32 / span, format!("page {}", e.page));
            rows.push(json!([
                e.page.to_string(),
                e.num.to_string(),
                e.kind,
                e.width.to_string(),
                e.height.to_string(),
                e.color,
                e.encoding,
                if e.interpolate { "yes" } else { "no" },
                crate::embedded::short_size(e.stored),
            ]));
            let name = format!("{stem}-{:03}-{:03}.{}", e.page, e.num, e.extension);
            arts.push(ctx.write_output(&name, &e.bytes)?);
            Ok(())
        },
        &|| ctx.check_cancelled(),
    )?;
    let count = arts.len();
    let mut o = ToolOutput::files(arts).with_data(json!({
        "count": count,
        "skipped_small": skipped,
        "table": {"columns": ["Page", "Num", "Type", "Width", "Height", "Color", "Encoding", "Interp", "Size"], "rows": rows},
    }));
    if count == 0 {
        o = o.warn("No embedded images found in the selected pages");
    }
    Ok(o)
}

fn compare_text() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.compare_text", "Compare PDF Text", Category::Pdf)
        .describe("Show the textual differences between two PDFs (line by line)")
        .keywords(&["diff", "compare", "changes", "versions", "pdf"])
        .param(
            ParamSpec::file("original")
                .label("Original PDF")
                .accept(PDF_ACCEPT)
                .required()
                .primary(),
        )
        .param(
            ParamSpec::file("changed")
                .label("Changed PDF")
                .accept(PDF_ACCEPT)
                .required()
                .primary(),
        )
        .optional_requires(&["poppler"])
        .text_output("text/x-diff")
        .ui("diff")
        .timeout(600);
    async_tool(spec, |ctx, p| async move {
        let a = p.file("original")?;
        let b = p.file("changed")?;
        let (ta, _, _) = text_of(&ctx, &a.path, &a.name, |n| Ok((1, n)), false).await?;
        let (tb, _, _) = text_of(&ctx, &b.path, &b.name, |n| Ok((1, n)), false).await?;
        let norm = |t: &str| {
            t.replace('\u{c}', "\n")
                .lines()
                .map(|l| l.trim_end().to_string())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n"
        };
        let (ta, tb) = (norm(&ta), norm(&tb));
        let diff = similar::TextDiff::from_lines(&ta, &tb);
        let mut chunks: Vec<Value> = vec![];
        let (mut ins, mut del) = (0, 0);
        for change in diff.iter_all_changes() {
            let tag = match change.tag() {
                similar::ChangeTag::Equal => "equal",
                similar::ChangeTag::Insert => {
                    ins += 1;
                    "insert"
                }
                similar::ChangeTag::Delete => {
                    del += 1;
                    "delete"
                }
            };
            match chunks.last_mut() {
                Some(last) if last["tag"] == tag => {
                    let s = last["text"].as_str().unwrap_or("").to_string() + change.value();
                    last["text"] = Value::String(s);
                }
                _ => chunks.push(json!({"tag": tag, "text": change.value()})),
            }
        }
        let unified = diff
            .unified_diff()
            .context_radius(3)
            .header(&a.name, &b.name)
            .to_string();
        Ok(ToolOutput::text_as(if unified.is_empty() { "No text differences.".to_string() } else { unified }, "text/x-diff")
            .with_data(json!({"identical": ins == 0 && del == 0, "lines_added": ins, "lines_removed": del, "diff": chunks})))
    })
}

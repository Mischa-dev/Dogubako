//! Page tools: merge, split, extract, reorder, rotate and delete.
//!
//! They run on our own code ([`crate::assemble`]) everywhere, the browser
//! included. On the desktop and server, `DOGUBAKO_PDF_ENGINE=qpdf` brings back
//! qpdf for one release, and encrypted files still go to qpdf (when it is
//! installed) until our own encryption support lands.

use crate::assemble::{assemble, save, Keep, Pick, Source};
use crate::common::*;
use crate::ranges;
use dogubako_core::prelude::*;
#[cfg(not(target_os = "wasi"))]
use std::path::PathBuf;

pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![
        merge(),
        split(),
        extract_pages(),
        reorder(),
        rotate(),
        delete_pages(),
    ]
}

fn pdf_name(f: &InputFile, suffix: &str) -> String {
    suffixed(&f.name, suffix, Some("pdf"))
}

pub(crate) fn prefix_err(e: ToolError, name: &str) -> ToolError {
    match e {
        ToolError::InvalidInput { param, message } => ToolError::InvalidInput {
            param,
            message: format!("{name}: {message}"),
        },
        other => other,
    }
}

/// qpdf does the job when asked for (`DOGUBAKO_PDF_ENGINE=qpdf`), or when an
/// input is encrypted, which our code does not open yet. Never in the browser.
#[cfg(not(target_os = "wasi"))]
fn qpdf_asked(ctx: &ToolContext) -> bool {
    ctx.command("qpdf").is_ok()
        && std::env::var("DOGUBAKO_PDF_ENGINE").is_ok_and(|v| v.eq_ignore_ascii_case("qpdf"))
}

/// Run `builtin` off the async runtime, or the qpdf version when needed.
macro_rules! dispatch {
    ($ctx:ident, $p:ident, $builtin:ident, $qpdf:ident) => {{
        #[cfg(not(target_os = "wasi"))]
        if qpdf_asked(&$ctx) {
            return qpdf_impl::$qpdf(&$ctx, &$p).await;
        }
        let (c, params) = ($ctx.clone(), $p.clone());
        let res = $ctx.blocking(move || $builtin(&c, &params)).await;
        #[cfg(not(target_os = "wasi"))]
        if let Err(e) = &res {
            if is_encrypted_error(e) && $ctx.command("qpdf").is_ok() {
                return qpdf_impl::$qpdf(&$ctx, &$p).await;
            }
        }
        res
    }};
}

fn open(f: &InputFile) -> ToolResult<Source> {
    Source::open(&f.path, "input").map_err(|e| prefix_err(e, &f.name))
}

/// Write `picks` of `src` (1-based page numbers) to `out`.
fn write_pages(src: &Source, pages: &[u32], keep: Keep, out: &std::path::Path) -> ToolResult<()> {
    let picks: Vec<Pick> = pages.iter().map(|&p| (0, (p - 1) as usize)).collect();
    let mut doc = assemble(&[src], &picks, keep)?;
    save(&mut doc, out)
}

fn merge() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.merge", "Merge PDFs", Category::Pdf)
        .describe("Combine several PDFs into one document in the given order, optionally taking only some pages of each")
        .keywords(&["combine", "join", "concatenate", "append", "pdf"])
        .param(ParamSpec::files("input").label("PDF files (in order)").accept(PDF_ACCEPT).required().primary())
        .param(
            ParamSpec::textarea("ranges")
                .label("Page ranges")
                .describe("Optional: one page range per line, in file order (e.g. '1-3,5' or 'z-1'); blank line = all pages")
                .advanced(),
        )
        .param(ParamSpec::text("output_name").label("Output file name").default_str("merged.pdf").advanced())
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, merge_builtin, merge)
    })
}

fn merge_inputs(p: &Params) -> ToolResult<(&[InputFile], Vec<&str>)> {
    let files = p.files("input");
    if files.len() < 2 {
        return Err(ToolError::invalid(
            "input",
            "select at least two PDFs to merge",
        ));
    }
    let lines: Vec<&str> = p.text("ranges").lines().collect();
    if lines.len() > files.len() {
        return Err(ToolError::invalid(
            "ranges",
            format!(
                "{} range lines given for {} files",
                lines.len(),
                files.len()
            ),
        ));
    }
    Ok((files, lines))
}

fn merge_pages(lines: &[&str], i: usize, f: &InputFile, n: u32) -> ToolResult<Vec<u32>> {
    match lines.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(r) => ranges::parse(r, n)
            .map_err(|e| ToolError::invalid("ranges", format!("line {} ({}): {e}", i + 1, f.name))),
        None => Ok((1..=n).collect()),
    }
}

fn merge_output_name(p: &Params) -> String {
    let mut name = p.str_or("output_name", "merged.pdf").to_string();
    if !name.to_ascii_lowercase().ends_with(".pdf") {
        name.push_str(".pdf");
    }
    name
}

fn merge_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let (files, lines) = merge_inputs(p)?;
    let mut sources = Vec::with_capacity(files.len());
    let mut picks: Vec<Pick> = vec![];
    for (i, f) in files.iter().enumerate() {
        ctx.check_cancelled()?;
        progress_files(ctx, i, files.len() + 1, &f.name);
        let src = open(f)?;
        let pages = merge_pages(&lines, i, f, src.count())?;
        picks.extend(pages.iter().map(|&pg| (i, (pg - 1) as usize)));
        sources.push(src);
    }
    let out = ctx.output_path(&merge_output_name(p));
    ctx.progress(0.9, "Writing merged PDF");
    let refs: Vec<&Source> = sources.iter().collect();
    let mut doc = assemble(&refs, &picks, Keep::Pages)?;
    drop(sources);
    save(&mut doc, &out)?;
    Ok(ToolOutput::files(vec![ctx.artifact(&out)?])
        .with_data(json!({"files": files.len(), "pages": picks.len()})))
}

fn split() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.split", "Split PDF", Category::Pdf)
        .describe("Split a PDF into several files: every N pages, single pages, or custom page ranges")
        .keywords(&["separate", "burst", "pages", "divide", "pdf"])
        .param(pdf_input())
        .param(ParamSpec::choice("mode", &[("every", "Every N pages"), ("single", "Single pages"), ("ranges", "Custom ranges")]).default_str("every"))
        .param(ParamSpec::integer("every").label("Pages per file").range(1.0, 100000.0).default_int(1).show_if("mode", &["every"]))
        .param(
            ParamSpec::textarea("ranges")
                .label("Ranges")
                .describe("One output file per group; separate groups with ';' or new lines, e.g. '1-3; 4-6; 7-z'")
                .show_if("mode", &["ranges"]),
        )
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, split_builtin, split)
    })
}

/// Pages per file for the "every"/"single" modes, checked against `n`.
fn split_every(p: &Params, n: u32) -> ToolResult<u32> {
    let every = if p.str_or("mode", "every") == "single" {
        1
    } else {
        p.int_or("every", 1).max(1) as u32
    };
    if every >= n {
        return Err(ToolError::invalid(
            "every",
            format!("the document has only {n} page(s); nothing to split"),
        ));
    }
    Ok(every)
}

fn group_label(g: &[u32]) -> String {
    if g.len() == 1 {
        format!("p{}", g[0])
    } else {
        format!("p{}-{}", g[0], g[g.len() - 1])
    }
}

fn split_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let f = p.file("input")?;
    let src = open(f)?;
    let n = src.count();
    // Custom ranges keep the document's outline and other data, like
    // extracting pages; fixed-size parts are plain page sets (as qpdf does).
    let (groups, keep): (Vec<Vec<u32>>, Keep) = if p.str_or("mode", "every") == "ranges" {
        let groups = ranges::parse_groups(p.text("ranges"), n).bad_input("ranges")?;
        (groups, Keep::Document)
    } else {
        let every = split_every(p, n)?;
        let groups = (1..=n)
            .step_by(every as usize)
            .map(|s| (s..=(s + every - 1).min(n)).collect())
            .collect();
        (groups, Keep::Pages)
    };
    let mut arts = vec![];
    for (i, g) in groups.iter().enumerate() {
        ctx.check_cancelled()?;
        ctx.progress(
            i as f32 / groups.len() as f32,
            format!("Part {}/{}", i + 1, groups.len()),
        );
        // qpdf names fixed-size parts by first-last even for one page.
        let label = if keep == Keep::Pages && g.len() == 1 && groups.iter().any(|g| g.len() > 1) {
            format!("p{}-{}", g[0], g[0])
        } else {
            group_label(g)
        };
        let out = ctx.output_path(&pdf_name(f, &label));
        write_pages(&src, g, keep, &out)?;
        arts.push(ctx.artifact_labeled(&out, &format!("part {}", i + 1))?);
    }
    let count = arts.len();
    Ok(ToolOutput::files(arts).with_data(json!({"pages": n, "parts": count})))
}

fn extract_pages() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.extract_pages", "Extract Pages", Category::Pdf)
        .describe("Create a new PDF containing only the selected pages")
        .keywords(&["select", "pick", "subset", "pages", "pdf"])
        .param(pdf_input())
        .param(
            ParamSpec::text("pages")
                .label("Pages")
                .describe("Page range, e.g. '1-3,5,8-z'")
                .placeholder("1-3,5")
                .required(),
        )
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .timeout(900);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, extract_builtin, extract_pages)
    })
}

fn extract_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let f = p.file("input")?;
    let src = open(f)?;
    let n = src.count();
    let pages = ranges::parse(p.str("pages")?, n).bad_input("pages")?;
    let out = ctx.output_path(&pdf_name(f, "extract"));
    write_pages(&src, &pages, Keep::Document, &out)?;
    Ok(ToolOutput::files(vec![ctx.artifact(&out)?])
        .with_data(json!({"pages": pages.len(), "source_pages": n})))
}

fn reorder() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.reorder", "Reorder Pages", Category::Pdf)
        .describe("Rearrange the pages of a PDF in a new order, or reverse it (pages may be repeated or left out)")
        .keywords(&["order", "arrange", "reverse", "sort", "pages", "pdf"])
        .param(pdf_input())
        .param(ParamSpec::text("order").label("New order").describe("Page list in the desired order, e.g. '3,1,2,4-z'").placeholder("3,1,2,4-z"))
        .param(ParamSpec::boolean("reverse").label("Reverse all pages"))
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .timeout(900);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, reorder_builtin, reorder)
    })
}

fn reorder_pages(p: &Params, n: u32) -> ToolResult<Vec<u32>> {
    if p.bool("reverse") {
        Ok(match p.opt_str("order") {
            Some(o) => {
                let mut v = ranges::parse(o, n).bad_input("order")?;
                v.reverse();
                v
            }
            None => (1..=n).rev().collect(),
        })
    } else {
        let order = p.opt_str("order").ok_or_else(|| {
            ToolError::invalid("order", "give a new page order or enable 'reverse'")
        })?;
        ranges::parse(order, n).bad_input("order")
    }
}

fn reorder_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let f = p.file("input")?;
    let src = open(f)?;
    let pages = reorder_pages(p, src.count())?;
    let out = ctx.output_path(&pdf_name(f, "reordered"));
    write_pages(&src, &pages, Keep::Document, &out)?;
    Ok(ToolOutput::files(vec![ctx.artifact(&out)?])
        .with_data(json!({"order": ranges::to_qpdf(&pages), "pages": pages.len()})))
}

fn rotate() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.rotate", "Rotate Pages", Category::Pdf)
        .describe("Rotate all or selected pages of one or more PDFs by 90, 180 or 270 degrees")
        .keywords(&["turn", "orientation", "landscape", "portrait", "pdf"])
        .param(pdf_inputs())
        .param(
            ParamSpec::choice(
                "angle",
                &[
                    ("90", "90° clockwise"),
                    ("180", "180°"),
                    ("270", "90° counter-clockwise"),
                ],
            )
            .default_str("90"),
        )
        .param(
            ParamSpec::text("pages")
                .label("Pages")
                .describe("Optional page range (default: all pages)")
                .placeholder("1-z"),
        )
        .param(
            ParamSpec::boolean("absolute")
                .label("Set absolute rotation")
                .describe(
                    "Set the rotation to exactly this angle instead of adding to the current one",
                )
                .advanced(),
        )
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, rotate_builtin, rotate)
    })
}

fn rotate_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let files = p.files("input");
    let angle: i64 = match p.str_or("angle", "90") {
        "180" => 180,
        "270" => 270,
        "90" => 90,
        _ => return Err(ToolError::invalid("angle", "choose 90, 180 or 270 degrees")),
    };
    let mut arts = vec![];
    for (i, f) in files.iter().enumerate() {
        ctx.check_cancelled()?;
        progress_files(ctx, i, files.len(), &f.name);
        let mut doc = load_pdf(&f.path, "input").map_err(|e| prefix_err(e, &f.name))?;
        let pages: Vec<lopdf::ObjectId> = doc.get_pages().into_values().collect();
        let n = pages.len() as u32;
        let sel =
            page_filter(p.opt_str("pages"), n, "pages").map_err(|e| prefix_err(e, &f.name))?;
        for (k, id) in pages.into_iter().enumerate() {
            if !sel[k] {
                continue;
            }
            let current = inherited(&doc, id, b"Rotate")
                .and_then(|o| o.as_i64().ok())
                .unwrap_or(0)
                .rem_euclid(360)
                / 90
                * 90;
            let new = if p.bool("absolute") {
                angle
            } else {
                (current + angle) % 360
            };
            doc.get_dictionary_mut(id)
                .ctx("reading a page")?
                .set("Rotate", lopdf::Object::Integer(new));
        }
        let out = ctx.output_path(&pdf_name(f, "rotated"));
        save(&mut doc, &out)?;
        arts.push(ctx.artifact(&out)?);
    }
    Ok(ToolOutput::files(arts))
}

fn delete_pages() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.delete_pages", "Delete Pages", Category::Pdf)
        .describe("Remove selected pages from a PDF")
        .keywords(&["remove", "drop", "pages", "pdf"])
        .param(pdf_input())
        .param(
            ParamSpec::text("pages")
                .label("Pages to delete")
                .placeholder("2,4-6")
                .required(),
        )
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .timeout(900);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, delete_builtin, delete_pages)
    })
}

fn pages_to_keep(p: &Params, n: u32) -> ToolResult<Vec<u32>> {
    let del = page_filter(Some(p.str("pages")?), n, "pages")?;
    let keep: Vec<u32> = (1..=n).filter(|i| !del[(*i - 1) as usize]).collect();
    if keep.is_empty() {
        return Err(ToolError::invalid("pages", "this would delete every page"));
    }
    Ok(keep)
}

fn delete_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let f = p.file("input")?;
    let src = open(f)?;
    let n = src.count();
    let keep = pages_to_keep(p, n)?;
    let out = ctx.output_path(&pdf_name(f, "trimmed"));
    write_pages(&src, &keep, Keep::Document, &out)?;
    Ok(ToolOutput::files(vec![ctx.artifact(&out)?])
        .with_data(json!({"deleted": n as usize - keep.len(), "remaining": keep.len()})))
}

/// The qpdf versions, kept for one release (`DOGUBAKO_PDF_ENGINE=qpdf`) and
/// for encrypted files.
#[cfg(not(target_os = "wasi"))]
mod qpdf_impl {
    use super::*;
    use crate::structure::map_qpdf_err;
    use std::path::Path;

    /// Run qpdf selecting `pages` of `input` into `out`, keeping document-level data.
    async fn select_pages(
        ctx: &ToolContext,
        input: &Path,
        pages: &[u32],
        out: &Path,
    ) -> ToolResult<Vec<String>> {
        let res = qpdf(ctx)?
            .arg(arg_path(input))
            .arg("--pages")
            .arg(".")
            .arg(ranges::to_qpdf(pages))
            .arg("--")
            .arg(out)
            .run()
            .await
            .map_err(map_qpdf_err("input"))?;
        Ok(qpdf_warnings(&res))
    }

    pub async fn merge(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
        let (files, lines) = merge_inputs(p)?;
        let mut args: Vec<std::ffi::OsString> = vec!["--empty".into(), "--pages".into()];
        let mut total_pages = 0u32;
        for (i, f) in files.iter().enumerate() {
            ctx.check_cancelled()?;
            progress_files(ctx, i, files.len() + 1, &f.name);
            let n = page_count(ctx, &f.path)
                .await
                .map_err(|e| prefix_err(e, &f.name))?;
            let pages = merge_pages(&lines, i, f, n)?;
            total_pages += pages.len() as u32;
            args.push(arg_path(&f.path));
            args.push(ranges::to_qpdf(&pages).into());
        }
        let out = ctx.output_path(&merge_output_name(p));
        args.push("--".into());
        args.push(out.clone().into());
        ctx.progress(0.9, "Writing merged PDF");
        let res = qpdf(ctx)?
            .args(args)
            .run()
            .await
            .map_err(map_qpdf_err("input"))?;
        let mut o = ToolOutput::files(vec![ctx.artifact(&out)?])
            .with_data(json!({"files": files.len(), "pages": total_pages}));
        o.warnings = qpdf_warnings(&res);
        Ok(o)
    }

    pub async fn split(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
        let f = p.file("input")?;
        let n = page_count(ctx, &f.path).await?;
        let mut arts = vec![];
        let mut warnings = vec![];
        if p.str_or("mode", "every") == "ranges" {
            let groups = ranges::parse_groups(p.text("ranges"), n).bad_input("ranges")?;
            for (i, g) in groups.iter().enumerate() {
                ctx.check_cancelled()?;
                ctx.progress(
                    i as f32 / groups.len() as f32,
                    format!("Part {}/{}", i + 1, groups.len()),
                );
                let out = ctx.output_path(&pdf_name(f, &group_label(g)));
                warnings.extend(select_pages(ctx, &f.path, g, &out).await?);
                arts.push(ctx.artifact_labeled(&out, &format!("part {}", i + 1))?);
            }
        } else {
            let every = split_every(p, n)?;
            let dir = ctx.temp_dir("split")?;
            ctx.progress(0.1, "Splitting");
            let res = qpdf(ctx)?
                .arg(arg_path(&f.path))
                .arg(format!("--split-pages={every}"))
                .arg(dir.join("part.pdf"))
                .run()
                .await
                .map_err(map_qpdf_err("input"))?;
            warnings.extend(qpdf_warnings(&res));
            let mut parts: Vec<PathBuf> = std::fs::read_dir(&dir)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .collect();
            parts.sort();
            for (i, part) in parts.iter().enumerate() {
                let range = part
                    .file_stem()
                    .map(|s| s.to_string_lossy().trim_start_matches("part-").to_string())
                    .unwrap_or_default();
                let range = range
                    .split('-')
                    .map(|x| x.trim_start_matches('0'))
                    .collect::<Vec<_>>()
                    .join("-");
                let out = ctx.output_path(&pdf_name(f, &format!("p{range}")));
                std::fs::rename(part, &out).or_else(|_| std::fs::copy(part, &out).map(|_| ()))?;
                arts.push(ctx.artifact_labeled(&out, &format!("part {}", i + 1))?);
            }
        }
        let count = arts.len();
        let mut o = ToolOutput::files(arts).with_data(json!({"pages": n, "parts": count}));
        o.warnings = warnings;
        Ok(o)
    }

    pub async fn extract_pages(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
        let f = p.file("input")?;
        let n = page_count(ctx, &f.path).await?;
        let pages = ranges::parse(p.str("pages")?, n).bad_input("pages")?;
        let out = ctx.output_path(&pdf_name(f, "extract"));
        let w = select_pages(ctx, &f.path, &pages, &out).await?;
        let mut o = ToolOutput::files(vec![ctx.artifact(&out)?])
            .with_data(json!({"pages": pages.len(), "source_pages": n}));
        o.warnings = w;
        Ok(o)
    }

    pub async fn reorder(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
        let f = p.file("input")?;
        let n = page_count(ctx, &f.path).await?;
        let pages = reorder_pages(p, n)?;
        let out = ctx.output_path(&pdf_name(f, "reordered"));
        let w = select_pages(ctx, &f.path, &pages, &out).await?;
        let mut o = ToolOutput::files(vec![ctx.artifact(&out)?])
            .with_data(json!({"order": ranges::to_qpdf(&pages), "pages": pages.len()}));
        o.warnings = w;
        Ok(o)
    }

    pub async fn rotate(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
        let files = p.files("input");
        let angle = p.str_or("angle", "90");
        let mut arts = vec![];
        let mut warnings = vec![];
        for (i, f) in files.iter().enumerate() {
            ctx.check_cancelled()?;
            progress_files(ctx, i, files.len(), &f.name);
            let n = page_count(ctx, &f.path)
                .await
                .map_err(|e| prefix_err(e, &f.name))?;
            let range = match p.opt_str("pages") {
                Some(r) => ranges::to_qpdf(&ranges::parse(r, n).bad_input("pages")?),
                None => "1-z".to_string(),
            };
            let sign = if p.bool("absolute") { "" } else { "+" };
            let out = ctx.output_path(&pdf_name(f, "rotated"));
            let res = qpdf(ctx)?
                .arg(arg_path(&f.path))
                .arg(format!("--rotate={sign}{angle}:{range}"))
                .arg(&out)
                .run()
                .await
                .map_err(map_qpdf_err("input"))?;
            warnings.extend(qpdf_warnings(&res));
            arts.push(ctx.artifact(&out)?);
        }
        let mut o = ToolOutput::files(arts);
        o.warnings = warnings;
        Ok(o)
    }

    pub async fn delete_pages(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
        let f = p.file("input")?;
        let n = page_count(ctx, &f.path).await?;
        let keep = pages_to_keep(p, n)?;
        let out = ctx.output_path(&pdf_name(f, "trimmed"));
        let w = select_pages(ctx, &f.path, &keep, &out).await?;
        let mut o = ToolOutput::files(vec![ctx.artifact(&out)?])
            .with_data(json!({"deleted": n as usize - keep.len(), "remaining": keep.len()}));
        o.warnings = w;
        Ok(o)
    }
}

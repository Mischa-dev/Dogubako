//! The Poppler programs that `DOGUBAKO_PDF_RENDERER=poppler` brings back
//! for one release (desktop, server and CLI only).

use crate::common::*;
use crate::poppler::first_last;
use dogubako_core::prelude::*;
use std::path::{Path, PathBuf};

/// `pdf.to_images` with `pdftoppm` / `pdftocairo`.
pub async fn to_images(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let ctx = ctx.clone();
    const MAX_PAGES: usize = 2000;
    let files = p.files("input");
    let fmt = p.str_or("format", "png").to_string();
    let dpi = p.int_or("dpi", 150);
    let ext = match fmt.as_str() {
        "jpeg" => "jpg",
        "tiff" => "tif",
        _ => "png",
    };
    let mut arts = vec![];
    let max_px = ctx.limits().max_image_pixels as f64;
    let mut jobs: Vec<(usize, u32)> = vec![];
    let mut counts = vec![];
    for (fi, f) in files.iter().enumerate() {
        let n = page_count(&ctx, &f.path).await?;
        let pages = page_filter(p.opt_str("pages"), n, "pages")?;
        let sel: Vec<u32> = (1..=n).filter(|i| pages[(*i - 1) as usize]).collect();
        if let (Some(a), Some(b)) = (sel.first(), sel.last()) {
            for (pg, w, h, _) in page_sizes(&ctx, &f.path, *a, *b).await? {
                let px = (w / 72.0 * dpi as f64) * (h / 72.0 * dpi as f64);
                if sel.contains(&pg) && px > max_px {
                    return Err(ToolError::limit(format!(
                        "{} page {pg} would be {:.0} megapixels at {dpi} DPI; lower the DPI",
                        f.name,
                        px / 1e6
                    )));
                }
            }
        }
        counts.push(sel.len());
        jobs.extend(sel.into_iter().map(|pg| (fi, pg)));
    }
    if jobs.len() > MAX_PAGES {
        return Err(ToolError::limit(format!(
            "{} pages selected; at most {MAX_PAGES} per run",
            jobs.len()
        )));
    }
    let transparent = fmt == "png" && p.bool("transparent");
    if transparent && ctx.command_sibling("poppler", "pdftocairo").is_err() {
        return Err(ToolError::invalid(
                "transparent",
                "transparent backgrounds need Poppler's pdftocairo, which this Poppler install does not include; turn the option off or install the full Poppler utilities",
            ));
    }
    let total = jobs.len();
    for (k, (fi, pg)) in jobs.into_iter().enumerate() {
        ctx.check_cancelled()?;
        let f = &files[fi];
        ctx.progress(k as f32 / total as f32, format!("{} page {pg}", f.name));
        let dir = ctx.temp_dir(&format!("r{k}"))?;
        // pdftoppm has no transparency option; pdftocairo renders with an alpha channel.
        let mut cmd = if transparent {
            ctx.command_sibling("poppler", "pdftocairo")?.arg("-transp")
        } else {
            ctx.command("poppler")?
        }
        .arg(format!("-{fmt}"))
        .args([
            "-r",
            &dpi.to_string(),
            "-f",
            &pg.to_string(),
            "-l",
            &pg.to_string(),
            "-singlefile",
        ])
        .arg_if(p.bool("grayscale"), "-gray");
        if fmt == "jpeg" {
            cmd = cmd.args(["-jpegopt", &format!("quality={}", p.int_or("quality", 90))]);
        }
        if fmt == "tiff" {
            cmd = cmd.args(["-tiffcompression", "lzw"]);
        }
        cmd.arg(arg_path(&f.path))
            .arg(dir.join("page"))
            .run()
            .await?;
        let produced = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.is_file())
            .ok_or_else(|| ToolError::failed("Poppler produced no image"))?;
        if transparent && p.bool("grayscale") {
            // pdftocairo ignores -gray when -transp is set.
            image::open(&produced)
                .and_then(|img| img.to_luma_alpha8().save(&produced))
                .map_err(|e| ToolError::failed(format!("grayscale conversion failed: {e}")))?;
        }
        let width = counts[fi].to_string().len().max(2);
        let out = ctx.output_path(&format!(
            "{}-p{:0width$}.{ext}",
            f.stem(),
            pg,
            width = width
        ));
        std::fs::rename(&produced, &out).or_else(|_| std::fs::copy(&produced, &out).map(|_| ()))?;
        arts.push(ctx.artifact_labeled(&out, &format!("page {pg}"))?);
    }
    Ok(ToolOutput::files(arts).with_data(json!({"images": total, "dpi": dpi, "format": fmt})))
}

/// `pdf.extract_images` with `pdfimages`.
pub async fn extract_images(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let ctx = ctx.clone();
    const MAX_IMAGES: usize = 2000;
    let f = p.file("input")?;
    let n = page_count(&ctx, &f.path).await?;
    let (first, last) = first_last(p, n)?;
    let pages = [
        "-f".to_string(),
        first.to_string(),
        "-l".to_string(),
        last.to_string(),
    ];
    // Table of images first (also tells us the sizes).
    let list = ctx
        .command_sibling("poppler", "pdfimages")?
        .arg("-list")
        .args(&pages)
        .arg(arg_path(&f.path))
        .run()
        .await?;
    let mut rows = vec![];
    for line in list.stdout_text().lines().skip(2) {
        let c: Vec<&str> = line.split_whitespace().collect();
        if c.len() >= 16 {
            rows.push(json!([
                c[0], c[1], c[2], c[3], c[4], c[5], c[8], c[9], c[14]
            ]));
        }
    }
    let dir = ctx.temp_dir("images")?;
    ctx.progress(0.2, "Extracting images");
    ctx.command_sibling("poppler", "pdfimages")?
        .arg("-all")
        .arg("-p")
        .args(&pages)
        .arg(arg_path(&f.path))
        .arg(dir.join("img"))
        .run()
        .await?;
    let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    let min = p.int_or("min_size", 0).max(0) as u32;
    let mut arts = vec![];
    let mut skipped = 0;
    let stem = f.stem();
    for (i, img) in found.iter().enumerate() {
        ctx.check_cancelled()?;
        if min > 0 {
            if let Ok((w, h)) = image::image_dimensions(img) {
                if w < min && h < min {
                    skipped += 1;
                    continue;
                }
            }
        }
        if arts.len() >= MAX_IMAGES {
            return Err(ToolError::limit(format!(
                "more than {MAX_IMAGES} images; narrow the page range"
            )));
        }
        ctx.progress(0.3 + 0.7 * i as f32 / found.len().max(1) as f32, "");
        let name = img
            .file_name()
            .map(|n| n.to_string_lossy().replacen("img", &stem, 1))
            .unwrap_or_default();
        let out = ctx.output_path(&name);
        std::fs::rename(img, &out).or_else(|_| std::fs::copy(img, &out).map(|_| ()))?;
        arts.push(ctx.artifact(&out)?);
    }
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

/// Text of pages `range(page count)` with `pdftotext`.
pub async fn text(
    ctx: &ToolContext,
    file: &Path,
    range: impl Fn(u32) -> ToolResult<(u32, u32)>,
    layout: bool,
) -> ToolResult<(String, u32, u32)> {
    let n = page_count(ctx, file).await?;
    let (first, last) = range(n)?;
    Ok((
        pdftotext(ctx, file, first, last, layout).await?,
        first,
        last,
    ))
}

async fn pdftotext(
    ctx: &ToolContext,
    file: &Path,
    first: u32,
    last: u32,
    layout: bool,
) -> ToolResult<String> {
    let out = ctx
        .command_sibling("poppler", "pdftotext")?
        .args([
            "-enc",
            "UTF-8",
            "-f",
            &first.to_string(),
            "-l",
            &last.to_string(),
        ])
        .arg_if(layout, "-layout")
        .arg(arg_path(file))
        .arg("-")
        .run()
        .await?;
    Ok(out.stdout_text())
}

async fn page_sizes(
    ctx: &ToolContext,
    file: &Path,
    first: u32,
    last: u32,
) -> ToolResult<Vec<(u32, f64, f64, i64)>> {
    let out = ctx
        .command_sibling("poppler", "pdfinfo")?
        .args(["-f", &first.to_string(), "-l", &last.to_string()])
        .arg(arg_path(file))
        .run()
        .await?;
    let re = regex::Regex::new(r"^Page\s+(\d+)\s+size:\s+([\d.]+)\s+x\s+([\d.]+)").unwrap();
    let rot = regex::Regex::new(r"^Page\s+(\d+)\s+rot:\s+(-?\d+)").unwrap();
    let mut v: Vec<(u32, f64, f64, i64)> = vec![];
    for line in out.stdout_text().lines() {
        if let Some(c) = re.captures(line) {
            v.push((
                c[1].parse().unwrap_or(0),
                c[2].parse().unwrap_or(0.0),
                c[3].parse().unwrap_or(0.0),
                0,
            ));
        } else if let Some(c) = rot.captures(line) {
            let pg: u32 = c[1].parse().unwrap_or(0);
            if let Some(e) = v.iter_mut().find(|e| e.0 == pg) {
                e.3 = c[2].parse().unwrap_or(0);
            }
        }
    }
    Ok(v)
}

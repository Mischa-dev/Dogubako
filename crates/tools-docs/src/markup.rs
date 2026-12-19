//! Markup conversion (Markdown, HTML, reStructuredText, LaTeX, …) on our own
//! converter (`dogubako-markup`), and Markdown to PDF through it and Typst
//! (`dogubako-typeset`). Pandoc stays for the formats we do not read yet (the
//! office, wiki and LaTeX readers) and when `DOGUBAKO_MARKUP_ENGINE=pandoc`
//! asks for it, for one release.

use crate::common::*;
use dogubako_core::prelude::*;
use std::path::{Path, PathBuf};

pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![convert_markup()]
}

/// Copy an input into a private directory under its (sanitized) original
/// name: LibreOffice and Pandoc use the extension to pick an import filter.
pub(crate) fn stage_input(ctx: &ToolContext, f: &InputFile, dir: &str) -> ToolResult<PathBuf> {
    let d = ctx.temp_dir(dir)?;
    let name = dogubako_core::policy::sanitize_filename(&f.name);
    let dst = d.join(name);
    std::fs::copy(&f.path, &dst)?;
    Ok(dst)
}

const MARKUP_FROM: &[(&str, &str)] = &[
    ("auto", "Detect from extension"),
    ("markdown", "Markdown (Pandoc)"),
    ("gfm", "GitHub Markdown"),
    ("commonmark", "CommonMark"),
    ("html", "HTML"),
    ("docx", "Word (DOCX)"),
    ("odt", "OpenDocument (ODT)"),
    ("epub", "EPUB"),
    ("rst", "reStructuredText"),
    ("latex", "LaTeX"),
    ("org", "Org mode"),
    ("textile", "Textile"),
    ("mediawiki", "MediaWiki"),
    ("docbook", "DocBook"),
    ("rtf", "RTF"),
    ("ipynb", "Jupyter notebook"),
    ("csv", "CSV"),
];

const MARKUP_TO: &[(&str, &str)] = &[
    ("html", "HTML"),
    ("docx", "Word (DOCX)"),
    ("odt", "OpenDocument (ODT)"),
    ("epub", "EPUB"),
    ("markdown", "Markdown (Pandoc)"),
    ("gfm", "GitHub Markdown"),
    ("rst", "reStructuredText"),
    ("latex", "LaTeX"),
    ("org", "Org mode"),
    ("asciidoc", "AsciiDoc"),
    ("mediawiki", "MediaWiki"),
    ("textile", "Textile"),
    ("rtf", "RTF"),
    ("docbook", "DocBook"),
    ("plain", "Plain text"),
    ("typst", "Typst"),
];

pub(crate) fn ext_for_writer(w: &str) -> &'static str {
    match w {
        "html" => "html",
        "docx" => "docx",
        "odt" => "odt",
        "epub" => "epub",
        "markdown" | "gfm" => "md",
        "rst" => "rst",
        "latex" => "tex",
        "org" => "org",
        "asciidoc" => "adoc",
        "mediawiki" => "wiki",
        "textile" => "textile",
        "rtf" => "rtf",
        "docbook" => "xml",
        "typst" => "typ",
        _ => "txt",
    }
}

pub(crate) fn reader_for_ext(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "md" | "markdown" | "mkd" | "txt" => "markdown",
        "html" | "htm" | "xhtml" => "html",
        "docx" => "docx",
        "odt" => "odt",
        "epub" => "epub",
        "rst" => "rst",
        "tex" | "latex" => "latex",
        "org" => "org",
        "textile" => "textile",
        "wiki" | "mediawiki" => "mediawiki",
        "dbk" | "docbook" => "docbook",
        "rtf" => "rtf",
        "ipynb" => "ipynb",
        "csv" => "csv",
        _ => return None,
    })
}

pub(crate) fn title_of(name: &str) -> String {
    Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

pub(crate) fn markup_inputs(
    ctx: &ToolContext,
    p: &Params,
) -> ToolResult<Vec<(String, PathBuf, String)>> {
    let from = p.str_or("from", "auto");
    let mut v = vec![];
    let text = p.text("text");
    if !text.trim().is_empty() {
        let reader = if from == "auto" { "markdown" } else { from };
        let path = ctx.temp_path("input.txt");
        std::fs::write(&path, text)?;
        v.push(("document".to_string(), path, reader.to_string()));
    }
    for (i, f) in p.files("input").iter().enumerate() {
        let reader = if from == "auto" {
            reader_for_ext(&f.extension()).ok_or_else(|| {
                ToolError::invalid(
                    "from",
                    format!(
                        "cannot detect the format of '{}'; choose the input format",
                        f.name
                    ),
                )
            })?
        } else {
            from
        };
        v.push((
            f.name.clone(),
            stage_input(ctx, f, &format!("in{i}"))?,
            reader.to_string(),
        ));
    }
    if v.is_empty() {
        return Err(ToolError::invalid(
            "input",
            "provide input files or paste text",
        ));
    }
    Ok(v)
}

pub(crate) fn markup_spec(id: &str, name: &str, desc: &str) -> ToolSpec {
    ToolSpec::new(id, name, Category::Pdf)
        .describe(desc)
        .param(ParamSpec::files("input").label("Documents").primary())
        .param(
            ParamSpec::textarea("text")
                .label("Or paste text")
                .syntax("markdown"),
        )
        .param(
            ParamSpec::choice("from", MARKUP_FROM)
                .label("Input format")
                .default_str("auto"),
        )
}

/// Whether `DOGUBAKO_MARKUP_ENGINE=pandoc` asks for Pandoc and it is installed.
fn pandoc_asked(ctx: &ToolContext) -> bool {
    #[cfg(target_os = "wasi")]
    {
        let _ = ctx;
        false
    }
    #[cfg(not(target_os = "wasi"))]
    {
        ctx.command("pandoc").is_ok()
            && std::env::var("DOGUBAKO_MARKUP_ENGINE")
                .is_ok_and(|v| v.eq_ignore_ascii_case("pandoc"))
    }
}

fn convert_markup() -> Arc<dyn Tool> {
    let spec = markup_spec(
        "pdf.convert_markup",
        "Convert Markup Documents",
        "Convert between Markdown, HTML, DOCX, ODT, EPUB, reStructuredText, LaTeX, Org and more",
    )
    .keywords(&[
        "pandoc", "markdown", "html", "docx", "epub", "rst", "latex", "org", "typst", "convert",
    ])
    .param(
        ParamSpec::choice("to", MARKUP_TO)
            .label("Output format")
            .default_str("html"),
    )
    .param(
        ParamSpec::boolean("standalone")
            .label("Standalone document")
            .describe("Produce a complete document with header (HTML/LaTeX/...)")
            .default_bool(true)
            .advanced(),
    )
    .optional_requires(&["pandoc"])
    .output(OutputKind::Files)
    .progress()
    .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        let to = p.str_or("to", "html").to_string();
        let inputs = markup_inputs(&ctx, &p)?;
        let mut arts = vec![];
        #[cfg_attr(target_os = "wasi", allow(unused_mut))]
        let mut warnings = vec![];
        let mut preview = None;
        for (i, (name, path, reader)) in inputs.iter().enumerate() {
            ctx.check_cancelled()?;
            progress_files(&ctx, i, inputs.len(), name);
            let out = ctx.output_path(&with_extension(name, ext_for_writer(&to)));
            let ours = match (
                dogubako_markup::Reader::named(reader),
                dogubako_markup::Writer::named(&to),
            ) {
                (Some(r), Some(w)) if !pandoc_asked(&ctx) => Some((r, w)),
                _ => None,
            };
            if let Some((r, w)) = ours {
                let opts = dogubako_markup::Options {
                    standalone: p.bool("standalone"),
                    fallback_title: title_of(name),
                };
                let input = std::fs::read(path)?;
                let text = ctx
                    .blocking(move || {
                        dogubako_markup::convert(&input, r, w, &opts)
                            .map_err(|e| ToolError::input(e.to_string()))
                    })
                    .await
                    .map_err(|e| crate::pages::prefix_err(e, name))?;
                std::fs::write(&out, text)?;
            } else {
                #[cfg(not(target_os = "wasi"))]
                warnings.extend(
                    crate::convert::pandoc(
                        &ctx,
                        path,
                        reader,
                        &to,
                        p.bool("standalone"),
                        &out,
                        &title_of(name),
                    )
                    .await?,
                );
                #[cfg(target_os = "wasi")]
                return Err(ToolError::unsupported(format!(
                    "{name}: converting {reader} to {to} needs Pandoc"
                )));
            }
            if inputs.len() == 1 && !matches!(to.as_str(), "docx" | "odt" | "epub") {
                preview = std::fs::read_to_string(&out)
                    .ok()
                    .filter(|s| s.len() < 2 * 1024 * 1024);
            }
            arts.push(ctx.artifact(&out)?);
        }
        let mut o = ToolOutput::files(arts);
        if let Some(t) = preview {
            let mime = match to.as_str() {
                "html" => "text/html",
                "markdown" | "gfm" => "text/markdown",
                _ => "text/plain",
            };
            o = o.with_text(t, mime);
        }
        o.warnings = warnings;
        Ok(o)
    })
}

/// Listed after the markup converter, as it always was.
#[cfg(not(target_os = "wasi"))]
pub fn pdf_tools() -> Vec<Arc<dyn Tool>> {
    vec![markup_to_pdf()]
}

#[cfg(not(target_os = "wasi"))]
fn markup_to_pdf() -> Arc<dyn Tool> {
    let spec = markup_spec(
        "pdf.markup_to_pdf",
        "Markdown to PDF",
        "Typeset Markdown, HTML and other markup into PDF",
    )
    .keywords(&[
        "markdown to pdf",
        "md to pdf",
        "html to pdf",
        "typst",
        "pandoc",
        "convert",
    ])
    .optional_requires(&["pandoc", "libreoffice"])
    .output(OutputKind::Files)
    .progress()
    .timeout(3600);
    async_tool(spec, |ctx, p| async move {
        let inputs = markup_inputs(&ctx, &p)?;
        let mut arts = vec![];
        let mut warnings = vec![];
        for (i, (name, path, reader)) in inputs.iter().enumerate() {
            ctx.check_cancelled()?;
            progress_files(&ctx, i, inputs.len(), name);
            let out = ctx.output_path(&with_extension(name, "pdf"));
            let ours = dogubako_markup::Reader::named(reader).filter(|_| !pandoc_asked(&ctx));
            if let Some(r) = ours {
                let input = std::fs::read(path)?;
                let pdf = ctx
                    .blocking(move || typeset(&input, r))
                    .await
                    .map_err(|e| crate::pages::prefix_err(e, name))?;
                std::fs::write(&out, pdf)?;
            } else {
                warnings
                    .extend(crate::convert::pandoc_pdf(&ctx, i, name, path, reader, &out).await?);
            }
            arts.push(ctx.artifact(&out)?);
        }
        let mut o = ToolOutput::files(arts);
        o.warnings = warnings;
        Ok(o)
    })
}

/// Our reader, the Typst writer and Typst itself, all in-process.
#[cfg(not(target_os = "wasi"))]
fn typeset(input: &[u8], reader: dogubako_markup::Reader) -> ToolResult<Vec<u8>> {
    let mut doc =
        dogubako_markup::read(input, reader).map_err(|e| ToolError::input(e.to_string()))?;
    dogubako_markup::prepare_for_print(&mut doc);
    let files = dogubako_markup::detach_images(&mut doc, "/img/");
    let opts = dogubako_markup::Options {
        standalone: true,
        fallback_title: String::new(),
    };
    let source = dogubako_markup::write_text(&doc, dogubako_markup::Writer::Typst, &opts);
    dogubako_typeset::pdf(&source, files)
        .map_err(|e| ToolError::failed(format!("typesetting failed: {e}")))
}

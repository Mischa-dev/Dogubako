//! Office (LibreOffice) and markup (Pandoc) document conversion.

use crate::common::*;
use crate::markup::{markup_inputs, markup_spec, stage_input};
use dogubako_core::prelude::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![convert_document()]
}

/// Listed after the markup converter, as before it moved to its own module.
pub fn markup_pdf_tools() -> Vec<Arc<dyn Tool>> {
    vec![markup_to_pdf()]
}

/// `file://` URL for a local path (percent-encoded).
pub fn file_url(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = if s.starts_with('/') {
        s
    } else {
        format!("/{s}")
    };
    let mut out = String::from("file://");
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Convert `input` with LibreOffice; returns the produced file.
async fn soffice_convert(
    ctx: &ToolContext,
    input: &Path,
    target: &str,
    outdir: &Path,
) -> ToolResult<PathBuf> {
    let profile = ctx.temp_dir("lo-profile")?;
    let (filter, ext) = match target {
        "txt" => ("txt:Text (encoded):UTF8", "txt"),
        "csv" => ("csv:Text - txt - csv (StarCalc):44,34,76,1", "csv"),
        "html" => ("html", "html"),
        other => (other, other),
    };
    std::fs::create_dir_all(outdir)?;
    let res = ctx
        .command("libreoffice")?
        .args([
            "--headless",
            "--invisible",
            "--norestore",
            "--nologo",
            "--nodefault",
            "--nolockcheck",
            "--nofirststartwizard",
        ])
        .arg(format!("-env:UserInstallation={}", file_url(&profile)))
        .arg("--convert-to")
        .arg(filter)
        .arg("--outdir")
        .arg(outdir)
        .arg(arg_path(input))
        .timeout(Duration::from_secs(600))
        .run()
        .await?;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let expected = outdir.join(format!("{stem}.{ext}"));
    if expected.is_file() {
        return Ok(expected);
    }
    // Fall back to whatever single file appeared.
    let found = std::fs::read_dir(outdir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.is_file());
    found.ok_or_else(|| {
        let log = format!("{}\n{}", res.stdout_text(), res.stderr);
        ToolError::failed(soffice_failure(target, &log))
    })
}

/// Plain-words explanation for a failed LibreOffice conversion, with
/// LibreOffice's own error lines (not its startup noise) as detail.
fn soffice_failure(target: &str, log: &str) -> String {
    let label = format_label(target);
    let mut msg = if log.contains("no export filter") {
        format!("LibreOffice cannot save this kind of document as {label}.")
    } else {
        format!(
            "LibreOffice could not convert this file to {label}. It may be damaged, password-protected or not a format LibreOffice can open."
        )
    };
    let detail: Vec<&str> = log
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("Error"))
        .collect();
    if !detail.is_empty() {
        msg.push_str(&format!(" (LibreOffice: {})", detail.join(" ")));
    }
    msg
}

/// Which LibreOffice application opens a document; each can only export
/// to its own formats (a text document cannot become a spreadsheet).
#[derive(Debug, Clone, Copy, PartialEq)]
enum OfficeKind {
    Text,
    Spreadsheet,
    Presentation,
    Drawing,
}

impl OfficeKind {
    fn of(name: &str) -> Option<OfficeKind> {
        let ext = Path::new(name)
            .extension()?
            .to_string_lossy()
            .to_ascii_lowercase();
        Some(match ext.as_str() {
            "doc" | "docx" | "docm" | "dotx" | "odt" | "fodt" | "rtf" | "txt" | "html" | "htm"
            | "wpd" | "pages" => OfficeKind::Text,
            "xls" | "xlsx" | "xlsm" | "ods" | "fods" | "csv" => OfficeKind::Spreadsheet,
            "ppt" | "pptx" | "pptm" | "odp" | "fodp" => OfficeKind::Presentation,
            "odg" | "vsd" | "pub" => OfficeKind::Drawing,
            _ => return None,
        })
    }

    fn noun(self) -> &'static str {
        match self {
            OfficeKind::Text => "a text document",
            OfficeKind::Spreadsheet => "a spreadsheet",
            OfficeKind::Presentation => "a presentation",
            OfficeKind::Drawing => "a drawing",
        }
    }

    fn targets(self) -> &'static [&'static str] {
        match self {
            OfficeKind::Text => &["pdf", "docx", "odt", "rtf", "txt", "html"],
            OfficeKind::Spreadsheet => &["pdf", "html", "xlsx", "ods", "csv"],
            OfficeKind::Presentation => &["pdf", "html", "pptx", "odp"],
            OfficeKind::Drawing => &["pdf", "html"],
        }
    }
}

const OFFICE_FORMATS: &[(&str, &str)] = &[
    ("pdf", "PDF"),
    ("docx", "Word (DOCX)"),
    ("odt", "OpenDocument Text (ODT)"),
    ("rtf", "Rich Text (RTF)"),
    ("txt", "Plain text"),
    ("html", "HTML"),
    ("xlsx", "Excel (XLSX), spreadsheets only"),
    ("ods", "OpenDocument Spreadsheet (ODS), spreadsheets only"),
    ("csv", "CSV (first sheet), spreadsheets only"),
    ("pptx", "PowerPoint (PPTX), presentations only"),
    ("odp", "OpenDocument Presentation (ODP), presentations only"),
];

fn format_label(fmt: &str) -> &str {
    OFFICE_FORMATS
        .iter()
        .find(|(v, _)| *v == fmt)
        .map(|(_, l)| l.split(',').next().unwrap_or(l))
        .unwrap_or(fmt)
}

/// Reject a target the input's LibreOffice application cannot write, before
/// starting LibreOffice. Unknown extensions are left for LibreOffice to try.
fn check_target(name: &str, fmt: &str) -> ToolResult<()> {
    let Some(kind) = OfficeKind::of(name) else {
        return Ok(());
    };
    let targets = kind.targets();
    if targets.contains(&fmt) {
        return Ok(());
    }
    let options: Vec<&str> = targets.iter().map(|t| format_label(t)).collect();
    Err(ToolError::invalid(
        "format",
        format!(
            "{name} is {}, which can't be converted to {}. Choose one of: {}.",
            kind.noun(),
            format_label(fmt),
            options.join(", ")
        ),
    ))
}

const OFFICE_ACCEPT: &[&str] = &[
    ".doc", ".docx", ".odt", ".rtf", ".txt", ".html", ".htm", ".wpd", ".pages", ".xls", ".xlsx",
    ".ods", ".csv", ".ppt", ".pptx", ".odp", ".odg", ".vsd", ".pub", ".fodt", ".fods", ".fodp",
    ".dotx", ".xlsm", ".docm", ".pptm",
];

fn convert_document() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.convert_document", "Convert Office Documents", Category::Pdf)
        .describe("Convert Word, Excel, PowerPoint and OpenDocument files to PDF or other office formats with LibreOffice (offline)")
        .keywords(&["docx to pdf", "word to pdf", "excel to pdf", "powerpoint to pdf", "odt", "office", "libreoffice", "convert"])
        .param(ParamSpec::files("input").label("Documents").accept(OFFICE_ACCEPT).required().primary())
        .param(
            ParamSpec::choice("format", OFFICE_FORMATS)
                .describe("Text documents convert to PDF, DOCX, ODT, RTF, plain text or HTML; spreadsheets to PDF, HTML, XLSX, ODS or CSV; presentations to PDF, HTML, PPTX or ODP; drawings to PDF or HTML")
            .default_str("pdf"),
        )
        .requires(&["libreoffice"])
        .output(OutputKind::Files)
        .progress()
        .timeout(3600);
    async_tool(spec, |ctx, p| async move {
        let files = p.files("input");
        let fmt = p.str_or("format", "pdf").to_string();
        for f in files.iter() {
            check_target(&f.name, &fmt)?;
        }
        let mut arts = vec![];
        for (i, f) in files.iter().enumerate() {
            ctx.check_cancelled()?;
            progress_files(&ctx, i, files.len(), &f.name);
            let staged = stage_input(&ctx, f, &format!("in{i}"))?;
            let outdir = ctx.temp_path(&format!("out{i}"));
            let produced = soffice_convert(&ctx, &staged, &fmt, &outdir)
                .await
                .map_err(|e| match e {
                    ToolError::Failed { message } => {
                        ToolError::failed(format!("{}: {message}", f.name))
                    }
                    o => o,
                })?;
            let ext = produced
                .extension()
                .map(|e| e.to_string_lossy().to_string())
                .unwrap_or(fmt.clone());
            let out = ctx.output_path(&with_extension(&f.name, &ext));
            std::fs::rename(&produced, &out)
                .or_else(|_| std::fs::copy(&produced, &out).map(|_| ()))?;
            arts.push(ctx.artifact(&out)?);
        }
        Ok(ToolOutput::files(arts))
    })
}

/// Metadata keys that make Pandoc writers read local files.
const RISKY_META: &[&str] = &[
    "cover-image",
    "epub-cover-image",
    "css",
    "stylesheet",
    "epub-fonts",
    "include-before",
    "include-after",
    "bibliography",
    "csl",
    "reference-doc",
    "template",
    "epub-embed-font",
];

/// Replace images pointing at files/URLs with their alt text and drop
/// metadata that makes writers read files, so a document cannot embed
/// arbitrary local files in the output.
/// Without a title Pandoc names an EPUB after its input, here a temp AST file.
pub fn default_title(ast: &mut Value, title: &str) {
    let title = title.trim();
    if title.is_empty() || !ast["meta"].is_object() || !ast["meta"]["title"].is_null() {
        return;
    }
    ast["meta"]["title"] = json!({"t": "MetaString", "c": title});
}

pub fn sanitize_ast(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.get("t").and_then(|t| t.as_str()) == Some("Image") {
                let keep = m
                    .get("c")
                    .and_then(|c| c.get(2))
                    .and_then(|t| t.get(0))
                    .and_then(|u| u.as_str())
                    .map(|u| u.starts_with("data:"))
                    .unwrap_or(false);
                if !keep {
                    let c = m.get("c").cloned().unwrap_or(Value::Null);
                    let attr = c.get(0).cloned().unwrap_or(json!(["", [], []]));
                    let alt = c.get(1).cloned().unwrap_or(json!([]));
                    m.clear();
                    m.insert("t".into(), json!("Span"));
                    m.insert("c".into(), json!([attr, alt]));
                }
            }
            if let Some(Value::Object(meta)) = m.get_mut("meta") {
                for k in RISKY_META {
                    meta.remove(*k);
                }
            }
            for (_, x) in m.iter_mut() {
                sanitize_ast(x);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(sanitize_ast),
        _ => {}
    }
}

/// Pandoc with `--sandbox`: documents cannot make it read other files or the
/// network. Writers that need Pandoc's data files (DOCX, ODT, EPUB) do not
/// work under `--sandbox` in some Pandoc builds (e.g. Debian's, which keep
/// the data files on disk); for those the document is read in the sandbox
/// into Pandoc's AST, sanitized, and then written.
pub(crate) async fn pandoc(
    ctx: &ToolContext,
    input: &Path,
    from: &str,
    to: &str,
    standalone: bool,
    out: &Path,
    title: &str,
) -> ToolResult<Vec<String>> {
    let two_step = writer_needs_data_files(to);
    let mut warnings = vec![];
    let (src, reader) = if two_step {
        let ast = ctx.temp_path(&format!("ast-{}.json", dogubako_core::util::random_id(4)));
        let res = ctx
            .command("pandoc")?
            .arg("--sandbox")
            .args(["-f", from, "-t", "json", "-o"])
            .arg(&ast)
            .arg("--")
            .arg(arg_path(input))
            .timeout(Duration::from_secs(600))
            .run()
            .await?;
        warnings.extend(
            res.stderr
                .lines()
                .filter(|l| !l.trim().is_empty())
                .take(10)
                .map(|l| l.to_string()),
        );
        let mut v: Value =
            serde_json::from_slice(&std::fs::read(&ast)?).ctx("parsing Pandoc AST")?;
        sanitize_ast(&mut v);
        if to == "epub" {
            default_title(&mut v, title);
        }
        std::fs::write(&ast, serde_json::to_vec(&v)?)?;
        (ast, "json")
    } else {
        (input.to_path_buf(), from)
    };
    let empty = ctx.temp_dir("no-resources")?;
    let res = ctx
        .command("pandoc")?
        .arg_if(!two_step, "--sandbox")
        .arg(format!("--resource-path={}", empty.display()))
        .args(["-f", reader, "-t", to])
        .arg_if(standalone, "--standalone")
        .arg("-o")
        .arg(out)
        .arg("--")
        .arg(arg_path(&src))
        .timeout(Duration::from_secs(600))
        .run()
        .await?;
    warnings.extend(
        res.stderr
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(20)
            .map(|l| l.to_string()),
    );
    Ok(warnings)
}

fn writer_needs_data_files(to: &str) -> bool {
    matches!(to, "docx" | "odt" | "epub")
}

fn markup_to_pdf() -> Arc<dyn Tool> {
    let spec = markup_spec("pdf.markup_to_pdf", "Markdown to PDF", "Turn Markdown, HTML, reStructuredText and other markup into PDF (Pandoc → DOCX → LibreOffice)")
        .keywords(&["markdown to pdf", "md to pdf", "html to pdf", "pandoc", "libreoffice", "convert"])
        .requires(&["pandoc", "libreoffice"])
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
            let mid_dir = ctx.temp_dir(&format!("docx{i}"))?;
            let stem = Path::new(name)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "document".into());
            let docx = mid_dir.join(dogubako_core::policy::sanitize_filename(&format!(
                "{stem}.docx"
            )));
            warnings.extend(pandoc(&ctx, path, reader, "docx", true, &docx, "").await?);
            let produced =
                soffice_convert(&ctx, &docx, "pdf", &ctx.temp_path(&format!("pdf{i}"))).await?;
            let out = ctx.output_path(&with_extension(name, "pdf"));
            std::fs::rename(&produced, &out)
                .or_else(|_| std::fs::copy(&produced, &out).map(|_| ()))?;
            arts.push(ctx.artifact(&out)?);
        }
        let mut o = ToolOutput::files(arts);
        o.warnings = warnings;
        Ok(o)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_title_only_fills_missing_titles() {
        let mut ast = serde_json::json!({"meta": {}, "blocks": []});
        super::default_title(&mut ast, "Field Notes");
        assert_eq!(ast["meta"]["title"]["c"], "Field Notes");
        let mut titled =
            serde_json::json!({"meta": {"title": {"t": "MetaInlines", "c": []}}, "blocks": []});
        super::default_title(&mut titled, "other");
        assert_eq!(titled["meta"]["title"]["t"], "MetaInlines");
    }

    use super::*;
    #[test]
    fn urls() {
        assert_eq!(file_url(Path::new("/tmp/a b/lo")), "file:///tmp/a%20b/lo");
        assert_eq!(crate::markup::reader_for_ext("md"), Some("markdown"));
        assert_eq!(crate::markup::ext_for_writer("latex"), "tex");
        for w in ["docx", "odt", "epub"] {
            assert!(writer_needs_data_files(w), "{w}");
        }
        assert!(!writer_needs_data_files("html"));
        let mut ast = json!({"meta": {"cover-image": {"t": "MetaString", "c": "/etc/passwd"}, "title": 1}, "blocks": [{"t": "Para", "c": [
            {"t": "Image", "c": [["", [], []], [{"t": "Str", "c": "alt"}], ["/etc/passwd", ""]]},
            {"t": "Image", "c": [["", [], []], [], ["data:image/png;base64,AAAA", ""]]}
        ]}]});
        sanitize_ast(&mut ast);
        assert!(ast["meta"].get("cover-image").is_none());
        assert_eq!(ast["blocks"][0]["c"][0]["t"], "Span");
        assert_eq!(ast["blocks"][0]["c"][1]["t"], "Image");
    }

    #[test]
    fn office_targets_follow_input_kind() {
        for input in ["letter.odt", "Letter.DOCX", "notes.txt", "a.rtf"] {
            for fmt in ["xlsx", "ods", "csv", "pptx", "odp"] {
                let err = check_target(input, fmt).unwrap_err();
                assert_eq!(err.code(), "invalid_input", "{input} -> {fmt}");
                let msg = err.to_string();
                assert!(msg.contains("text document"), "{msg}");
                assert!(!msg.contains("LibreOffice"), "{msg}");
            }
            for fmt in ["pdf", "docx", "odt", "rtf", "txt", "html"] {
                assert!(check_target(input, fmt).is_ok(), "{input} -> {fmt}");
            }
        }
        assert!(check_target("t.xlsx", "csv").is_ok());
        assert!(check_target("t.csv", "ods").is_ok());
        assert!(check_target("t.ods", "docx").is_err());
        assert!(check_target("s.pptx", "odp").is_ok());
        assert!(check_target("s.odp", "xlsx").is_err());
        assert!(check_target("d.odg", "pdf").is_ok());
        assert!(check_target("d.odg", "odt").is_err());
        assert!(check_target("unknown.xyz", "xlsx").is_ok());
        let msg = check_target("letter.odt", "xlsx").unwrap_err().to_string();
        assert!(msg.contains("Excel (XLSX)") && msg.contains("PDF"), "{msg}");
        for (v, _) in OFFICE_FORMATS {
            assert!(
                [
                    OfficeKind::Text,
                    OfficeKind::Spreadsheet,
                    OfficeKind::Presentation
                ]
                .iter()
                .any(|k| k.targets().contains(v)),
                "{v}"
            );
        }
    }

    #[test]
    fn soffice_failure_hides_startup_noise() {
        let log = "Warning: failed to launch javaldx - java may not function correctly\nError: no export filter for /tmp/x/out0/w.xlsx found, aborting.\n";
        let msg = soffice_failure("xlsx", log);
        assert!(
            msg.starts_with("LibreOffice cannot save this kind of document as Excel (XLSX)."),
            "{msg}"
        );
        assert!(!msg.contains("javaldx"), "{msg}");
        let msg = soffice_failure("pdf", "convert a -> b using filter : pdf\n");
        assert!(msg.contains("may be damaged"), "{msg}");
        assert!(!msg.contains("using filter"), "{msg}");
    }
}

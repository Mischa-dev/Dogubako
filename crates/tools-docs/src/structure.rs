//! Structural PDF operations backed by qpdf.

use crate::common::*;
use crate::pages::prefix_err;
use dogubako_core::prelude::*;
use std::path::Path;

pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![repair(), linearize(), flatten(), protect(), unlock()]
}

fn pdf_name(f: &InputFile, suffix: &str) -> String {
    suffixed(&f.name, suffix, Some("pdf"))
}

pub(crate) fn map_qpdf_err(param: &str) -> impl Fn(ToolError) -> ToolError + '_ {
    move |e| match e {
        ToolError::External {
            stderr,
            program,
            exit_code,
        } => {
            let low = stderr.to_ascii_lowercase();
            let option_error = low.contains("unrecognized")
                || low.contains("unknown argument")
                || low.contains("unknown option")
                || low.contains("--help");
            if low.contains("invalid password") {
                ToolError::invalid(param, "the password is incorrect")
            } else if low.contains("password") && !option_error {
                ToolError::invalid(
                    param,
                    "the PDF is password protected; remove the password with pdf.unlock first",
                )
            } else if low.contains("not a pdf")
                || low.contains("can't find pdf header")
                || low.contains("unable to find trailer")
            {
                ToolError::invalid(param, format!("not a readable PDF: {stderr}"))
            } else {
                ToolError::External {
                    stderr,
                    program,
                    exit_code,
                }
            }
        }
        other => other,
    }
}

/// Batch helper: run qpdf with `args` + input + output for every file.
async fn batch_qpdf(
    ctx: &ToolContext,
    files: &[InputFile],
    suffix: &str,
    args: &[&str],
) -> ToolResult<ToolOutput> {
    let mut arts = vec![];
    let mut warnings = vec![];
    let mut report = vec![];
    for (i, f) in files.iter().enumerate() {
        ctx.check_cancelled()?;
        progress_files(ctx, i, files.len(), &f.name);
        let out = ctx.output_path(&pdf_name(f, suffix));
        let res = qpdf(ctx)?
            .args(args)
            .arg(arg_path(&f.path))
            .arg(&out)
            .run()
            .await
            .map_err(map_qpdf_err("input"))
            .map_err(|e| prefix_err(e, &f.name))?;
        let w = qpdf_warnings(&res);
        report.push(json!({"file": f.name, "warnings": w.len(), "input_size": f.size(), "output_size": std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0)}));
        warnings.extend(w.into_iter().map(|w| format!("{}: {w}", f.name)));
        arts.push(ctx.artifact(&out)?);
    }
    let mut o = ToolOutput::files(arts).with_data(json!({"files": report}));
    o.warnings = warnings;
    Ok(o)
}

fn repair() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.repair", "Repair PDF", Category::Pdf)
        .describe("Rebuild damaged PDFs (broken cross-reference tables, bad offsets) into clean, valid files")
        .keywords(&["fix", "recover", "corrupt", "broken", "damaged", "pdf"])
        .param(ParamSpec::files("input").label("PDF files").required().primary())
        .requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        batch_qpdf(
            &ctx,
            p.files("input"),
            "repaired",
            &["--object-streams=preserve"],
        )
        .await
    })
}

fn linearize() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.linearize", "Optimize for Web", Category::Pdf)
        .describe("Linearize PDFs (fast web view) so the first page displays before the whole file has downloaded")
        .keywords(&["linearize", "fast web view", "optimize", "web", "pdf"])
        .param(pdf_inputs())
        .requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        batch_qpdf(&ctx, p.files("input"), "web", &["--linearize"]).await
    })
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
        .requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        let which = format!("--flatten-annotations={}", p.str_or("which", "all"));
        batch_qpdf(
            &ctx,
            p.files("input"),
            "flattened",
            &["--generate-appearances", &which],
        )
        .await
    })
}

const PERMS: &[(&str, &str)] = &[
    ("print", "Print"),
    ("modify", "Modify content"),
    ("copy", "Copy text & images"),
    ("annotate", "Add comments"),
    ("forms", "Fill in forms"),
    ("assemble", "Assemble (insert, rotate, delete pages)"),
];

fn check_password(param: &str, s: &str) -> ToolResult<()> {
    if s.contains(['\n', '\r', '\0']) {
        return Err(ToolError::invalid(
            param,
            "password must not contain line breaks",
        ));
    }
    Ok(())
}

fn protect() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.protect", "Protect PDF", Category::Pdf)
        .describe("Encrypt PDFs with AES-256: require a password to open and/or restrict printing, copying and editing")
        .keywords(&["encrypt", "password", "lock", "secure", "permissions", "aes", "pdf"])
        .param(pdf_inputs())
        .param(ParamSpec::secret("user_password").label("Open password").describe("Required to open the document (leave empty to allow opening without a password)"))
        .param(ParamSpec::secret("owner_password").label("Permissions password").describe("Required to change permissions or remove the protection").required())
        .param(ParamSpec::multi_choice("allow", PERMS).label("Allowed actions").default_value(json!(["print", "copy"])))
        .requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        let user = p.text("user_password").to_string();
        let owner = p.str("owner_password")?.to_string();
        check_password("user_password", &user)?;
        check_password("owner_password", &owner)?;
        if owner == user {
            return Err(ToolError::invalid(
                "owner_password",
                "must differ from the open password",
            ));
        }
        let allow = p.list("allow");
        let yn = |k: &str| {
            if allow.iter().any(|a| a == k) {
                "y"
            } else {
                "n"
            }
        };
        let files = p.files("input");
        let mut arts = vec![];
        let mut warnings = vec![];
        for (i, f) in files.iter().enumerate() {
            ctx.check_cancelled()?;
            progress_files(&ctx, i, files.len(), &f.name);
            let out = ctx.output_path(&pdf_name(f, "protected"));
            // Options go through a private qpdf job-JSON file so passwords
            // never appear in the process list (`--job-json-file` is part of
            // qpdf's stable interface, unlike @argfile expansion which some
            // builds lack).
            let argfile = ctx.temp_path(&format!("encrypt-{i}.json"));
            let job = serde_json::json!({
                "inputFile": f.path.to_string_lossy(),
                "outputFile": out.to_string_lossy(),
                "warningExit0": "",
                "encrypt": {
                    "userPassword": user,
                    "ownerPassword": owner,
                    "256bit": {
                        "print": if allow.iter().any(|a| a == "print") { "full" } else { "none" },
                        "modifyOther": yn("modify"),
                        "extract": yn("copy"),
                        "annotate": yn("annotate"),
                        "form": yn("forms"),
                        "assemble": yn("assemble"),
                    }
                }
            });
            write_private(&argfile, job.to_string().as_bytes())?;
            let res = ctx
                .command("qpdf")?
                .arg(format!("--job-json-file={}", argfile.display()))
                .run()
                .await
                .map_err(map_qpdf_err("input"));
            let _ = std::fs::remove_file(&argfile);
            let res = res.map_err(|e| prefix_err(e, &f.name))?;
            warnings.extend(qpdf_warnings(&res));
            arts.push(ctx.artifact(&out)?);
        }
        let mut o = ToolOutput::files(arts).with_data(
            json!({"encryption": "AES-256", "open_password": !user.is_empty(), "allowed": allow}),
        );
        o.warnings = warnings;
        Ok(o)
    })
}

fn write_private(path: &Path, bytes: &[u8]) -> ToolResult<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    use std::io::Write;
    f.write_all(bytes)?;
    Ok(())
}

fn unlock() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.unlock", "Remove PDF Password", Category::Pdf)
        .describe("Remove password protection from a document you are authorized to open (the correct password is required)")
        .keywords(&["decrypt", "unlock", "password", "unprotect", "pdf"])
        .param(pdf_inputs())
        .param(ParamSpec::secret("password").label("Password").describe("The document's open or permissions password").required())
        .requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        let pw = p.str("password")?.to_string();
        check_password("password", &pw)?;
        let files = p.files("input");
        let mut arts = vec![];
        let mut warnings = vec![];
        for (i, f) in files.iter().enumerate() {
            ctx.check_cancelled()?;
            progress_files(&ctx, i, files.len(), &f.name);
            let out = ctx.output_path(&pdf_name(f, "unlocked"));
            // The password goes through a private qpdf job-JSON file, never argv
            // (`--job-json-file` is supported by every current qpdf build,
            // unlike `--password-file`).
            let job = serde_json::json!({
                "inputFile": f.path.to_string_lossy(),
                "outputFile": out.to_string_lossy(),
                "password": pw,
                "decrypt": "",
                "warningExit0": "",
            });
            let pwfile = ctx.temp_path(&format!("decrypt-{i}.json"));
            write_private(&pwfile, job.to_string().as_bytes())?;
            let res = ctx
                .command("qpdf")?
                .arg(format!("--job-json-file={}", pwfile.display()))
                .run()
                .await;
            let _ = std::fs::remove_file(&pwfile);
            let res = res
                .map_err(map_qpdf_err("password"))
                .map_err(|e| prefix_err(e, &f.name))?;
            warnings.extend(qpdf_warnings(&res));
            arts.push(ctx.artifact(&out)?);
        }
        let mut o = ToolOutput::files(arts);
        o.warnings = warnings;
        Ok(o)
    })
}

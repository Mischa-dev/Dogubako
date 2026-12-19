//! Protect (AES-256 encryption with permissions) and unlock, on lopdf.
//! `DOGUBAKO_PDF_ENGINE=qpdf` brings back qpdf for one release.

use crate::assemble::save;
use crate::common::*;
use crate::engine::dispatch;
use dogubako_core::prelude::*;
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{Document, EncryptionState, EncryptionVersion, Permissions};
use std::collections::BTreeMap;

pub fn tools() -> Vec<Arc<dyn Tool>> {
    vec![protect(), unlock()]
}

pub(crate) const PERMS: &[(&str, &str)] = &[
    ("print", "Print"),
    ("modify", "Modify content"),
    ("copy", "Copy text & images"),
    ("annotate", "Add comments"),
    ("forms", "Fill in forms"),
    ("assemble", "Assemble (insert, rotate, delete pages)"),
];

pub(crate) fn check_password(param: &str, s: &str) -> ToolResult<()> {
    if s.contains(['\n', '\r', '\0']) {
        return Err(ToolError::invalid(
            param,
            "password must not contain line breaks",
        ));
    }
    Ok(())
}

fn pdf_name(f: &InputFile, suffix: &str) -> String {
    suffixed(&f.name, suffix, Some("pdf"))
}

#[cfg(not(target_os = "wasi"))]
async fn protect_qpdf(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    crate::structure::protect_qpdf(ctx, p).await
}

#[cfg(not(target_os = "wasi"))]
async fn unlock_qpdf(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    crate::structure::unlock_qpdf(ctx, p).await
}

fn protect() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.protect", "Protect PDF", Category::Pdf)
        .describe("Encrypt PDFs with AES-256: require a password to open and/or restrict printing, copying and editing")
        .keywords(&["encrypt", "password", "lock", "secure", "permissions", "aes", "pdf"])
        .param(pdf_inputs())
        .param(ParamSpec::secret("user_password").label("Open password").describe("Required to open the document (leave empty to allow opening without a password)"))
        .param(ParamSpec::secret("owner_password").label("Permissions password").describe("Required to change permissions or remove the protection").required())
        .param(ParamSpec::multi_choice("allow", PERMS).label("Allowed actions").default_value(json!(["print", "copy"])))
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, protect_builtin, protect_qpdf)
    })
}

/// The permission bits for the allowed actions (as qpdf sets them for
/// AES-256: printing is all or nothing, accessibility is always allowed).
fn permissions(allow: &[String]) -> Permissions {
    let has = |k: &str| allow.iter().any(|a| a == k);
    let mut p = Permissions::COPYABLE_FOR_ACCESSIBILITY;
    for (key, bits) in [
        (
            "print",
            Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY,
        ),
        ("modify", Permissions::MODIFIABLE),
        ("copy", Permissions::COPYABLE),
        ("annotate", Permissions::ANNOTABLE),
        ("forms", Permissions::FILLABLE),
        ("assemble", Permissions::ASSEMBLABLE),
    ] {
        if has(key) {
            p |= bits;
        }
    }
    p
}

/// AES-256 (PDF 2.0, revision 6) with a fresh random file key.
pub(crate) fn aes256(user: &str, owner: &str, allow: &[String]) -> ToolResult<EncryptionState> {
    let mut key = [0u8; 32];
    rand::fill(&mut key);
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: owner,
        user_password: user,
        permissions: permissions(allow),
    })
    .map_err(|e| ToolError::failed(format!("could not set up encryption: {e}")))
}

fn protect_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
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
    let files = p.files("input");
    let mut arts = vec![];
    for (i, f) in files.iter().enumerate() {
        ctx.check_cancelled()?;
        progress_files(ctx, i, files.len(), &f.name);
        let mut doc =
            load_pdf(&f.path, "input").map_err(|e| crate::pages::prefix_err(e, &f.name))?;
        let state = aes256(&user, &owner, &allow)?;
        let out = ctx.output_path(&pdf_name(f, "protected"));
        save(&mut doc, &out, Some(&state))?;
        arts.push(ctx.artifact(&out)?);
    }
    Ok(ToolOutput::files(arts).with_data(
        json!({"encryption": "AES-256", "open_password": !user.is_empty(), "allowed": allow}),
    ))
}

fn unlock() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("pdf.unlock", "Remove PDF Password", Category::Pdf)
        .describe("Remove password protection from a document you are authorized to open (the correct password is required)")
        .keywords(&["decrypt", "unlock", "password", "unprotect", "pdf"])
        .param(pdf_inputs())
        .param(ParamSpec::secret("password").label("Password").describe("The document's open or permissions password").required())
        .optional_requires(&["qpdf"])
        .output(OutputKind::Files)
        .progress()
        .timeout(1800);
    async_tool(spec, |ctx, p| async move {
        dispatch!(ctx, p, unlock_builtin, unlock_qpdf)
    })
}

/// Open an encrypted PDF with `password` (open or permissions password),
/// decrypted. A wrong password is refused even when the file would open
/// without one, as with qpdf.
fn open_with_password(data: &[u8], password: &str) -> ToolResult<Document> {
    let opts = lopdf::LoadOptions {
        password: Some(password.to_string()),
        max_decompressed_size: Some(512 * 1024 * 1024),
        ..Default::default()
    };
    let doc = Document::load_mem_with_options(data, opts).map_err(|e| match e {
        lopdf::Error::Decryption(_) | lopdf::Error::InvalidPassword => {
            ToolError::invalid("password", "the password is incorrect")
        }
        e => ToolError::invalid("input", format!("cannot parse PDF: {e}")),
    })?;
    if doc.was_encrypted() {
        // lopdf opens files with an empty open password whatever password it
        // gets, so check the password against the encryption dictionary.
        let ok = encryption_check(data, &doc)
            .map(|probe| probe.authenticate_password(password).is_ok())
            .unwrap_or(true);
        if !ok {
            return Err(ToolError::invalid("password", "the password is incorrect"));
        }
    }
    Ok(doc)
}

/// A document holding only the original encryption dictionary and file ID,
/// enough to check passwords against (lopdf drops both after decrypting).
fn encryption_check(data: &[u8], doc: &Document) -> Option<Document> {
    // The last trailer naming /Encrypt is the one in force.
    let re = regex::bytes::Regex::new(r"/Encrypt\s+(\d+)\s+(\d+)\s+R").ok()?;
    let cap = re.captures_iter(data).last()?;
    let num: u32 = std::str::from_utf8(&cap[1]).ok()?.parse().ok()?;
    let generation: u16 = std::str::from_utf8(&cap[2]).ok()?.parse().ok()?;
    let lopdf::xref::XrefEntry::Normal { offset, .. } = doc.reference_table.get(num)? else {
        return None;
    };
    let raw = data.get(*offset as usize..)?;
    let start = raw.windows(3).position(|w| w == b"obj")? + 3;
    let end = raw.windows(6).position(|w| w == b"endobj")?;
    let body = raw.get(start..end)?;
    // Parse the dictionary with lopdf's object-stream reader.
    let header = format!("{num} 0 ");
    let mut content = header.clone().into_bytes();
    content.extend_from_slice(body);
    let mut dict = lopdf::Dictionary::new();
    dict.set("Type", lopdf::Object::Name(b"ObjStm".to_vec()));
    dict.set("N", 1);
    dict.set("First", header.len() as i64);
    let stream = lopdf::Stream::new(dict, content);
    let parsed = lopdf::ObjectStream::new(&stream).ok()?;
    let enc = parsed.objects.get(&(num, 0))?.clone();
    let mut probe = Document::new();
    probe.objects.insert((num, generation), enc);
    probe
        .trailer
        .set("Encrypt", lopdf::Object::Reference((num, generation)));
    if let Ok(id) = doc.trailer.get(b"ID") {
        probe.trailer.set("ID", id.clone());
    }
    Some(probe)
}

fn unlock_builtin(ctx: &ToolContext, p: &Params) -> ToolResult<ToolOutput> {
    let pw = p.str("password")?.to_string();
    check_password("password", &pw)?;
    let files = p.files("input");
    let mut arts = vec![];
    let mut warnings = vec![];
    for (i, f) in files.iter().enumerate() {
        ctx.check_cancelled()?;
        progress_files(ctx, i, files.len(), &f.name);
        let data = std::fs::read(&f.path)?;
        let mut doc =
            open_with_password(&data, &pw).map_err(|e| crate::pages::prefix_err(e, &f.name))?;
        if !doc.was_encrypted() {
            warnings.push(format!("{}: the file was not encrypted", f.name));
        }
        doc.encryption_state = None;
        let out = ctx.output_path(&pdf_name(f, "unlocked"));
        save(&mut doc, &out, None)?;
        arts.push(ctx.artifact(&out)?);
    }
    let mut o = ToolOutput::files(arts);
    o.warnings = warnings;
    Ok(o)
}

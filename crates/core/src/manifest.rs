//! Declarative extension manifests: wrap a command-line program as a tool
//! without writing Rust.
//!
//! ```toml
//! [tool]
//! id = "image.cwebp"
//! name = "Encode WebP (cwebp)"
//! category = "image"
//! description = "Encode images to WebP with Google's cwebp"
//! version = "1.0.0"
//!
//! [command]
//! program = "cwebp"
//! args = ["-q", "{quality}", "{input}", "-o", "{output}",
//!         { when = "lossless", args = ["-lossless"] }]
//!
//! [output]
//! file = "{input.stem}.webp"
//!
//! [[params]]
//! name = "input"
//! type = "file"
//! accept = ["image/*"]
//! required = true
//!
//! [[params]]
//! name = "quality"
//! type = "integer"
//! min = 0
//! max = 100
//! default = 80
//! ```
//!
//! Settings that belong to one installation (a printer queue, a saved
//! location, an API key) are declared in `[[settings]]` with the same fields
//! as `[[params]]` plus `secret = true`, and used as `{settings.<name>}`.
//! Their values live outside the manifest ([`SettingsStore`]), so editing them
//! keeps the trust pin and sharing a manifest never shares its settings.
//!
//! ```toml
//! [[settings]]
//! name = "queue"
//! type = "text"
//! required = true
//! ```
//!
//! Instead of `[command]`, a manifest may declare one `[http]` GET request
//! (see `manifest_http.rs`).
//!
//! Security model:
//! * Every placeholder expands to exactly one argv element; no shell is used.
//! * Shell interpreters are refused as programs.
//! * Manifests are only loaded when their SHA-256 is listed in the trust
//!   store (`trusted.toml`), so dropping a file into the folder is not enough.
//! * Declared permissions are enforced by the engine like builtin tools.
//!
//! `min_dogubako = "0.2.0"` in `[tool]` is the oldest Dogubako that can load
//! the manifest (when it uses newer manifest fields). The store index carries
//! it so older apps do not offer the tool; loading a manifest ignores it.
//!
//! `requires = ["cups"]` in `[tool]` names dependencies from
//! [`crate::deps::KNOWN_DEPS`], checked like a Rust tool's `.requires(..)`. A
//! `program` that is one of their ids or executables is found through the
//! dependency registry (managed engines, `DOGUBAKO_<ID>_PATH`); another bare
//! program beside a required dependency's binary is taken from that folder.

use crate::deps::dep_spec;
use crate::engine::setup_message;
use crate::error::{ToolError, ToolResult};
pub use crate::manifest_http::RecordedResponse;
use crate::manifest_http::{HttpOutputDecl, HttpRequest, HttpSection, PickDecl, TableSection};
use crate::params::Params;
use crate::policy::FsPolicy;
use crate::spec::{
    Category, Execution, OutputKind, ParamKind, ParamSpec, PathKind, Permission, Platform,
    ToolSpec, RESERVED_MCP_PREFIX,
};
use crate::tool::{Tool, ToolContext, ToolOutput};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FORBIDDEN_PROGRAMS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "ksh",
    "csh",
    "tcsh",
    "cmd",
    "cmd.exe",
    "powershell",
    "powershell.exe",
    "pwsh",
    "env",
    "sudo",
    "doas",
    "su",
];

#[derive(Debug, Deserialize)]
struct ToolSection {
    id: String,
    name: String,
    category: String,
    #[serde(default)]
    description: String,
    #[serde(default = "default_version")]
    version: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    permissions: Vec<String>,
    #[serde(default)]
    platforms: Vec<Platform>,
    #[serde(default = "default_timeout")]
    timeout_secs: u64,
    /// Dependency ids from [`crate::deps::KNOWN_DEPS`].
    #[serde(default)]
    requires: Vec<String>,
    /// Oldest Dogubako version that can load this manifest (semver).
    #[serde(default)]
    min_dogubako: Option<String>,
    /// The tool has an effect outside Dogubako (prints, sends, deletes).
    #[serde(default)]
    destructive: bool,
    /// Label of the button that runs the tool ("Print"), instead of "Run".
    #[serde(default)]
    action: Option<String>,
}

fn default_version() -> String {
    "0.1.0".into()
}
fn default_timeout() -> u64 {
    300
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum ArgItem {
    Plain(String),
    Group { when: String, args: Vec<String> },
}

#[derive(Debug, Deserialize)]
struct CommandSection {
    program: String,
    args: Vec<ArgItem>,
    /// Environment variables for the program, e.g. `API_KEY = "{settings.key}"`:
    /// the way to hand it a secret without putting it in its arguments.
    #[serde(default)]
    env: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, Default)]
struct OutputSection {
    /// Output file name template; `{output}` in args expands to its path.
    file: Option<String>,
    /// Capture stdout as text with this MIME type.
    stdout: Option<String>,
    /// `[command]`: data fields read from stdout with regular expressions.
    #[serde(default)]
    extract: BTreeMap<String, ExtractDecl>,
    /// `[http]`: return the response body as text with this MIME type.
    body: Option<String>,
    /// `[http]`: data fields picked from a JSON response by JSON path.
    #[serde(default)]
    json: BTreeMap<String, PickDecl>,
    /// `[http]`: rows picked from a JSON response.
    #[serde(default)]
    table: Option<TableSection>,
    /// Plain-text result filled from the picked (`[http]`) or extracted
    /// (`[command]`) fields and params; `[command]` may give cases.
    text: Option<TextDecl>,
    /// `[http]`: named value -> label maps for json fields and columns.
    #[serde(default)]
    labels: BTreeMap<String, BTreeMap<String, String>>,
}

/// One `[output.extract]` field: a pattern whose first capture group (or
/// whole match) is the value, or cases tried in order where the first whose
/// `regex` matches gives its `value`; a case without `regex` always matches.
/// A case with `when` is tried only when that parameter or setting is set,
/// and a field none of whose cases apply is left out.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum ExtractDecl {
    Pattern(String),
    Cases(Vec<ExtractCase>),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtractCase {
    when: Option<String>,
    regex: Option<String>,
    value: Option<String>,
}

/// `[output] text`: one template, or (`[command]`) cases where the first
/// whose `when` parameter or setting is set (or that has no `when`) is used.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum TextDecl {
    Template(String),
    Cases(Vec<TextCase>),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct TextCase {
    when: Option<String>,
    text: String,
}

impl TextDecl {
    fn cases(&self) -> Vec<TextCase> {
        match self {
            TextDecl::Template(t) => vec![TextCase {
                when: None,
                text: t.clone(),
            }],
            TextDecl::Cases(c) => c.clone(),
        }
    }
}

impl ExtractDecl {
    fn cases(&self) -> Vec<ExtractCase> {
        match self {
            ExtractDecl::Pattern(r) => vec![ExtractCase {
                when: None,
                regex: Some(r.clone()),
                value: None,
            }],
            ExtractDecl::Cases(c) => c.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Manifest {
    tool: ToolSection,
    command: Option<CommandSection>,
    http: Option<HttpSection>,
    preset: Option<PresetSection>,
    #[serde(default)]
    output: OutputSection,
    #[serde(default)]
    params: Vec<ParamSpec>,
    #[serde(default)]
    settings: Vec<SettingDecl>,
    #[serde(default)]
    tests: Vec<ManifestTest>,
}

/// A `[[tests]]` entry: sample params run after install and by
/// `dogubako extensions test`, with checks on the result.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestTest {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub params: serde_json::Map<String, Value>,
    /// Contents of sample input files, keyed by file parameter.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Sample folders, keyed by text or path parameter: file name -> contents,
    /// or a nested table for a subfolder.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dirs: BTreeMap<String, BTreeMap<String, DirEntry>>,
    /// Setting values used instead of the installation's settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<serde_json::Map<String, Value>>,
    #[serde(default)]
    pub expect: TestExpect,
    /// For `[http]` manifests: the response served instead of the network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<HttpFixture>,
    /// For `[command]` manifests: the program's recorded output, used
    /// instead of running it (the arguments are still built and checked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandFixture>,
}

/// An entry of a test's sample folder: a file's contents or a subfolder.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum DirEntry {
    File(String),
    Dir(BTreeMap<String, DirEntry>),
}

/// A plain file or folder name: one path component, never `.`, `..`, a
/// separator or a drive.
pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0'])
}

fn check_dir_names(entries: &BTreeMap<String, DirEntry>) -> Result<(), String> {
    for (name, entry) in entries {
        if !plain_name(name) {
            return Err(format!("'{name}' is not a plain file or folder name"));
        }
        if let DirEntry::Dir(sub) = entry {
            check_dir_names(sub)?;
        }
    }
    Ok(())
}

/// A recorded program run for a manifest test.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CommandFixture {
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub exit_code: i32,
}

/// A recorded HTTP response for a manifest test: `body` as text or `json`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HttpFixture {
    #[serde(default = "default_status")]
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<Value>,
}

fn default_status() -> u16 {
    200
}

impl HttpFixture {
    pub fn response(&self) -> RecordedResponse {
        let r = match (&self.json, &self.body) {
            (Some(v), _) => {
                RecordedResponse::new(self.status, v.to_string()).content_type("application/json")
            }
            (None, b) => RecordedResponse::new(self.status, b.clone().unwrap_or_default()),
        };
        match &self.content_type {
            Some(ct) => r.content_type(ct),
            None => r,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TestExpect {
    /// Exact text output (trailing whitespace ignored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Substrings the text output must contain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contains: Vec<String>,
    /// JSON path (`$.a.b[0]`) -> expected value, checked against the JSON
    /// text output, or the structured data when the text is not JSON.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub json: BTreeMap<String, Value>,
    /// Number of output files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<usize>,
    /// The run must fail with this error code (e.g. `invalid_input`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// For tests with a recorded HTTP response: the exact request URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// For tests with a recorded HTTP response: substrings of the request URL.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub url_contains: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct SettingDecl {
    #[serde(flatten)]
    param: ParamSpec,
    #[serde(default)]
    secret: bool,
}

pub struct ExternalTool {
    spec: ToolSpec,
    sha256: String,
    program: String,
    /// The required dependency `program` belongs to and the program's name
    /// there, if any; the program is then found through the dependency
    /// registry.
    dep: Option<(String, String)>,
    args: Vec<ArgItem>,
    env: BTreeMap<String, String>,
    output: OutputSection,
    /// `[preset]`: a built-in tool run with some parameters fixed.
    preset: Option<Preset>,
    http: Option<HttpRequest>,
    store: Option<SettingsStore>,
    recorded: Option<RecordedResponse>,
    recorded_command: Option<CommandFixture>,
    fixed_settings: Option<BTreeMap<String, Value>>,
    tests: Vec<ManifestTest>,
    /// Running one of its own recorded tests (see [`Self::as_test_of`]).
    testing: bool,
}

fn fill_label(p: &mut ParamSpec) {
    if p.label.is_empty() {
        let mut l = p.name.replace('_', " ");
        if let Some(f) = l.get(0..1) {
            l = f.to_uppercase() + &l[1..];
        }
        p.label = l;
    }
}

fn parse_settings(decls: Vec<SettingDecl>) -> Result<Vec<ParamSpec>, String> {
    let mut out: Vec<ParamSpec> = vec![];
    for d in decls {
        let mut p = d.param;
        let name = p.name.clone();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!(
                "setting name '{name}' must use only letters, digits and _"
            ));
        }
        if out.iter().any(|o| o.name == name) {
            return Err(format!("setting '{name}' is declared twice"));
        }
        match &p.kind {
            ParamKind::File { .. } | ParamKind::Json { .. } => {
                return Err(format!(
                    "setting '{name}': file and json types cannot be settings"
                ))
            }
            ParamKind::Text { .. } | ParamKind::Secret if d.secret => p.kind = ParamKind::Secret,
            _ if d.secret => {
                return Err(format!(
                    "setting '{name}': only text settings can be secret"
                ))
            }
            _ => {}
        }
        if p.is_secret() && p.default.is_some() {
            return Err(format!(
                "setting '{name}': a secret cannot have a default in the manifest"
            ));
        }
        fill_label(&mut p);
        out.push(p);
    }
    Ok(out)
}

/// Parse a manifest from TOML text.
/// The manifest's `[tool] min_dogubako`, checked to be a semver version.
/// Read on its own so it is found even when the rest of the manifest uses
/// fields this build does not know.
pub fn min_dogubako(text: &str) -> Result<Option<String>, String> {
    let v: toml::Table = toml::from_str(text).map_err(|e| format!("invalid manifest: {e}"))?;
    let Some(min) = v.get("tool").and_then(|t| t.get("min_dogubako")) else {
        return Ok(None);
    };
    let min = min
        .as_str()
        .ok_or("min_dogubako must be a version string, e.g. \"0.2.0\"")?;
    semver::Version::parse(min)
        .map_err(|e| format!("min_dogubako '{min}' is not a semver version: {e}"))?;
    Ok(Some(min.to_string()))
}

pub fn parse_manifest(text: &str, source: &str) -> Result<ExternalTool, String> {
    let mut m: Manifest = toml::from_str(text).map_err(|e| format!("invalid manifest: {e}"))?;
    if let Some(min) = &m.tool.min_dogubako {
        semver::Version::parse(min)
            .map_err(|e| format!("min_dogubako '{min}' is not a semver version: {e}"))?;
    }
    let category = Category::parse(&m.tool.category)
        .ok_or_else(|| format!("unknown category '{}'", m.tool.category))?;
    if let Some(preset) = m.preset.take() {
        if m.command.is_some() || m.http.is_some() {
            return Err("a manifest has one of [command], [http] or [preset]".into());
        }
        return parse_preset_manifest(m, preset, category, source, text);
    }
    let command = match (m.command.take(), m.http.take()) {
        (Some(_), Some(_)) => {
            return Err("a manifest has either [command] or [http], never both".into())
        }
        (None, None) => {
            return Err("a manifest needs a [command], an [http] or a [preset] section".into())
        }
        (None, Some(http)) => return parse_http_manifest(m, http, category, source, text),
        (Some(c), None) => c,
    };
    if m.output.body.is_some()
        || !m.output.json.is_empty()
        || m.output.table.is_some()
        || !m.output.labels.is_empty()
    {
        return Err("[output] body, json, table and labels are for [http] manifests".into());
    }
    if m.output.text.is_some() && m.output.stdout.is_some() {
        return Err("[output] takes stdout or text, not both".into());
    }
    let prog_name = Path::new(&command.program)
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if FORBIDDEN_PROGRAMS.contains(&prog_name.as_str())
        || prog_name.starts_with("python")
        || prog_name.starts_with("perl")
        || prog_name.starts_with("node")
    {
        return Err(format!(
            "program '{}' is an interpreter/shell and is not allowed in manifests",
            command.program
        ));
    }
    let mut spec = base_spec(&mut m, category, Execution::External, source)?;
    let dep = program_dep(&command.program, &m.tool.requires);
    spec.output.kind = if m.output.file.is_some() {
        OutputKind::Files
    } else if m.output.stdout.is_some() || m.output.text.is_some() {
        OutputKind::Text
    } else {
        OutputKind::Data
    };
    spec.output.text_mime = m
        .output
        .stdout
        .clone()
        .or_else(|| m.output.text.as_ref().map(|_| "text/plain".to_string()));
    // Validate placeholders reference known params.
    let known: Vec<&str> = m.params.iter().map(|p| p.name.as_str()).collect();
    let known_settings: Vec<&str> = spec.settings.iter().map(|p| p.name.as_str()).collect();
    let is_setting = |s: &str| {
        s.strip_prefix("settings.")
            .map(|n| known_settings.contains(&n))
            .unwrap_or(false)
    };
    let check = |s: &str| -> Result<(), String> {
        for ph in placeholders(s) {
            let base = ph.split('.').next().unwrap_or("");
            if base == "settings" && ph.contains('.') {
                if !is_setting(&ph) {
                    return Err(format!("placeholder '{{{ph}}}' does not match any setting"));
                }
            } else if !["output", "workdir"].contains(&base) && !known.contains(&base) {
                return Err(format!(
                    "placeholder '{{{ph}}}' does not match any parameter"
                ));
            }
        }
        Ok(())
    };
    for a in &command.args {
        match a {
            ArgItem::Plain(s) => check(s)?,
            ArgItem::Group { when, args } => {
                if !known.contains(&when.as_str()) && !is_setting(when) {
                    return Err(format!(
                        "group condition '{when}' does not match any parameter"
                    ));
                }
                for s in args {
                    check(s)?;
                }
            }
        }
    }
    for (k, v) in &command.env {
        check_env_name(k)?;
        check(v).map_err(|e| format!("[command.env] {k}: {e}"))?;
    }
    if let Some(f) = &m.output.file {
        check(f)?;
    }
    for (field, decl) in &m.output.extract {
        if field.is_empty() || !field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!(
                "extract field '{field}' must use only letters, digits and _"
            ));
        }
        let cases = decl.cases();
        if cases.is_empty() {
            return Err(format!("extract field '{field}' has no cases"));
        }
        for c in &cases {
            if let Some(w) = &c.when {
                if !known.contains(&w.as_str()) && !is_setting(w) {
                    return Err(format!(
                        "extract '{field}': when '{w}' does not match any parameter or setting"
                    ));
                }
            }
            match &c.regex {
                Some(r) => {
                    let mut sample = r.clone();
                    for ph in regex_placeholders(r) {
                        if ph.starts_with("settings.") {
                            if !is_setting(&ph) {
                                return Err(format!(
                                    "extract '{field}': placeholder '{{{ph}}}' does not match any setting"
                                ));
                            }
                        } else if !known.contains(&ph.as_str()) {
                            return Err(format!(
                                "extract '{field}': placeholder '{{{ph}}}' does not match any parameter"
                            ));
                        }
                        sample = sample.replace(&format!("{{{ph}}}"), "x");
                    }
                    regex::Regex::new(&sample)
                        .map_err(|e| format!("extract '{field}': invalid regex: {e}"))?;
                }
                None if c.value.is_none() => {
                    return Err(format!(
                        "extract '{field}': a case needs a regex, a value or both"
                    ))
                }
                None => {}
            }
        }
    }
    for c in m.output.text.iter().flat_map(|t| t.cases()) {
        if let Some(w) = &c.when {
            if !known.contains(&w.as_str()) && !is_setting(w) {
                return Err(format!(
                    "[output] text: when '{w}' does not match any parameter or setting"
                ));
            }
        }
        for ph in placeholders(&c.text) {
            if !m.output.extract.contains_key(&ph) && !known.contains(&ph.as_str()) {
                return Err(format!(
                    "[output] text: placeholder '{{{ph}}}' does not match any extract field or parameter"
                ));
            }
        }
    }
    validate_tests(&mut m.tests, &spec, false)?;
    Ok(ExternalTool {
        spec,
        sha256: sha256_hex(text.as_bytes()),
        program: command.program,
        dep,
        args: command.args,
        env: command.env,
        output: m.output,
        preset: None,
        http: None,
        store: None,
        recorded: None,
        recorded_command: None,
        testing: false,
        fixed_settings: None,
        tests: m.tests,
    })
}

/// `[preset]`: run a built-in tool with some of its parameters fixed, under
/// the manifest's own id, name and form. It reuses reviewed code (Batch
/// Rename's preview, conflict checks and undo list), so a made tool can do
/// what one request or one program can't, such as renaming a folder of
/// scans by what they say.
///
/// ```toml
/// [preset]
/// tool = "files.batch_rename"
/// set = { template = "{doc_date}_{first_line}{ext}" }
/// ```
///
/// `[[params]]` are the parameters the person fills in; each must be a
/// parameter of the tool with the same type. `set` fixes others (not
/// files or paths). The manifest must declare the tool's permissions and
/// `destructive`, so what it shows is what it can do.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresetSection {
    tool: String,
    #[serde(default)]
    set: serde_json::Map<String, Value>,
}

struct Preset {
    tool: String,
    set: serde_json::Map<String, Value>,
    target: std::sync::OnceLock<Arc<dyn Tool>>,
}

fn parse_preset_manifest(
    mut m: Manifest,
    preset: PresetSection,
    category: Category,
    source: &str,
    text: &str,
) -> Result<ExternalTool, String> {
    let o = &m.output;
    if o.file.is_some()
        || o.stdout.is_some()
        || !o.extract.is_empty()
        || o.body.is_some()
        || !o.json.is_empty()
        || o.table.is_some()
        || o.text.is_some()
        || !o.labels.is_empty()
    {
        return Err("[preset] tools return the preset tool's own output; remove [output]".into());
    }
    if !m.settings.is_empty() {
        return Err("[preset] tools take no [[settings]]; use [preset] set".into());
    }
    if !m.tool.requires.is_empty() {
        return Err("[preset] tools need what their tool needs; remove requires".into());
    }
    let spec = base_spec(&mut m, category, Execution::Native, source)?;
    for p in &spec.params {
        if p.is_file() {
            return Err(format!(
                "[preset] parameter '{}': file parameters aren't supported in presets yet",
                p.name
            ));
        }
        if preset.set.contains_key(&p.name) {
            return Err(format!(
                "[preset] '{}' is both a parameter and fixed in set",
                p.name
            ));
        }
    }
    validate_tests(&mut m.tests, &spec, false)?;
    if let Some(t) = m.tests.iter().find(|t| t.command.is_some()) {
        return Err(format!(
            "{}: [preset] tests run the real tool on sample folders; remove [tests.command]",
            t.name
        ));
    }
    Ok(ExternalTool {
        spec,
        sha256: sha256_hex(text.as_bytes()),
        program: String::new(),
        dep: None,
        args: vec![],
        env: BTreeMap::new(),
        output: OutputSection::default(),
        preset: Some(Preset {
            tool: preset.tool,
            set: preset.set,
            target: std::sync::OnceLock::new(),
        }),
        http: None,
        store: None,
        recorded: None,
        recorded_command: None,
        testing: false,
        fixed_settings: None,
        tests: std::mem::take(&mut m.tests),
    })
}

/// Check a preset against the tool it runs (see [`PresetSection`]).
fn link_preset(spec: &ToolSpec, preset: &Preset, target: &Arc<dyn Tool>) -> Result<(), String> {
    let t = target.spec();
    if t.source != "builtin" {
        return Err(format!(
            "[preset] tool '{}' is not a built-in tool",
            preset.tool
        ));
    }
    for p in &spec.params {
        let Some(tp) = t.param_spec(&p.name) else {
            return Err(format!(
                "[preset] parameter '{}' is not a parameter of {}",
                p.name, preset.tool
            ));
        };
        if std::mem::discriminant(&tp.kind) != std::mem::discriminant(&p.kind) {
            return Err(format!(
                "[preset] parameter '{}' must have the same type as in {}",
                p.name, preset.tool
            ));
        }
    }
    for (k, v) in &preset.set {
        let Some(tp) = t.param_spec(k) else {
            return Err(format!(
                "[preset] set: '{k}' is not a parameter of {}",
                preset.tool
            ));
        };
        if tp.is_file() || matches!(tp.kind, ParamKind::Path { .. }) {
            return Err(format!(
                "[preset] set: '{k}' is a file or folder; make it a parameter instead"
            ));
        }
        if v.is_null() {
            return Err(format!("[preset] set: '{k}' has no value"));
        }
    }
    let missing: Vec<&str> = t
        .permissions
        .iter()
        .filter(|p| !spec.permissions.contains(p))
        .map(|p| p.id())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "[preset] {} needs permissions = [{}]; declare them so people see them",
            preset.tool,
            missing
                .iter()
                .map(|p| format!("\"{p}\""))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if t.destructive && !spec.destructive {
        return Err(format!(
            "[preset] {} changes things outside Dogubako: declare destructive = true",
            preset.tool
        ));
    }
    Ok(())
}

/// The spec fields shared by `[command]` and `[http]` manifests.
fn base_spec(
    m: &mut Manifest,
    category: Category,
    execution: Execution,
    source: &str,
) -> Result<ToolSpec, String> {
    let settings = parse_settings(std::mem::take(&mut m.settings))?;
    for p in &mut m.params {
        fill_label(p);
    }
    for p in m.params.iter().chain(&settings) {
        if matches!(p.kind, ParamKind::Path { .. })
            && !m.tool.permissions.iter().any(|x| x == "host_fs_read")
        {
            m.tool.permissions.push("host_fs_read".into());
        }
    }
    if execution == Execution::Network && !m.tool.permissions.iter().any(|x| x == "network") {
        m.tool.permissions.push("network".into());
    }
    let mut spec = ToolSpec::new(&m.tool.id, &m.tool.name, category)
        .describe(&m.tool.description)
        .execution(execution);
    if spec.mcp_name().starts_with(RESERVED_MCP_PREFIX) {
        return Err(format!(
            "tool id '{}' is reserved: MCP names starting with '{RESERVED_MCP_PREFIX}' belong to Dogubako's own MCP tools; pick an id outside the 'dogubako' namespace",
            spec.id
        ));
    }
    spec.version = m.tool.version.clone();
    spec.keywords = m.tool.keywords.clone();
    spec.params = m.params.clone();
    spec.settings = settings;
    spec.timeout_secs = m.tool.timeout_secs;
    if !m.tool.platforms.is_empty() {
        spec.platforms = m.tool.platforms.clone();
    }
    for d in &m.tool.requires {
        if dep_spec(d).is_none() {
            return Err(format!("unknown dependency '{d}' in requires"));
        }
    }
    let reqs: Vec<&str> = m.tool.requires.iter().map(String::as_str).collect();
    spec = spec.requires(&reqs);
    for p in &m.tool.permissions {
        let perm = Permission::parse(p)
            .filter(Permission::is_tool_capability)
            .ok_or_else(|| format!("unknown permission '{p}'"))?;
        spec = spec.permission(perm);
    }
    spec.destructive = m.tool.destructive;
    spec.action = m
        .tool
        .action
        .as_ref()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty());
    if spec.action.as_ref().is_some_and(|a| a.chars().count() > 24) {
        return Err("[tool] action must be at most 24 characters".into());
    }
    spec.source = format!("extension:{source}");
    spec.pack = spec.source.clone();
    Ok(spec)
}

/// Name unnamed tests and check them against the manifest's parameters.
fn validate_tests(tests: &mut [ManifestTest], spec: &ToolSpec, http: bool) -> Result<(), String> {
    let params = &spec.params;
    for (i, t) in tests.iter_mut().enumerate() {
        if t.name.is_empty() {
            t.name = format!("test {}", i + 1);
        }
        for k in t.params.keys() {
            if !params.iter().any(|p| p.name == *k) {
                return Err(format!("{}: unknown parameter '{k}'", t.name));
            }
        }
        for k in t.files.keys() {
            let file_param = params
                .iter()
                .any(|p| p.name == *k && matches!(p.kind, ParamKind::File { .. }));
            if !file_param {
                return Err(format!("{}: '{k}' is not a file parameter", t.name));
            }
        }
        for (k, entries) in &t.dirs {
            let folder_param = params.iter().any(|p| {
                p.name == *k
                    && matches!(
                        p.kind,
                        ParamKind::Text { .. }
                            | ParamKind::Path {
                                kind: PathKind::Dir | PathKind::Any
                            }
                    )
            });
            if !folder_param {
                return Err(format!(
                    "{}: '{k}' is not a text or folder path parameter",
                    t.name
                ));
            }
            check_dir_names(entries).map_err(|e| format!("{}: dirs.{k}: {e}", t.name))?;
            let named = t.params.get(k).map_or(Some(k.as_str()), Value::as_str);
            if !named.is_some_and(plain_name) {
                return Err(format!(
                    "{}: the sample folder for '{k}' needs a plain folder name (from params.{k} or the parameter name)",
                    t.name
                ));
            }
        }
        for k in t.settings.iter().flat_map(|m| m.keys()) {
            if !spec.settings.iter().any(|p| p.name == *k) {
                return Err(format!("{}: unknown setting '{k}'", t.name));
            }
        }
        for path in t.expect.json.keys() {
            json_path_segments(path).map_err(|e| format!("{}: {e}", t.name))?;
        }
        if t.command.is_some() && http {
            return Err(format!(
                "{}: [tests.command] is only for [command] manifests",
                t.name
            ));
        }
        if (t.expect.url.is_some() || !t.expect.url_contains.is_empty()) && t.http.is_none() {
            return Err(format!(
                "{}: expect.url and url_contains need a recorded http response",
                t.name
            ));
        }
        if let Some(f) = &t.http {
            if !http {
                return Err(format!(
                    "{}: [tests.http] is only for [http] manifests",
                    t.name
                ));
            }
            if f.body.is_some() && f.json.is_some() {
                return Err(format!(
                    "{}: [tests.http] takes body or json, not both",
                    t.name
                ));
            }
            if !(100..=599).contains(&f.status) {
                return Err(format!("{}: invalid HTTP status {}", t.name, f.status));
            }
        }
    }
    Ok(())
}

fn parse_http_manifest(
    mut m: Manifest,
    http: HttpSection,
    category: Category,
    source: &str,
    text: &str,
) -> Result<ExternalTool, String> {
    if m.output.file.is_some() || m.output.stdout.is_some() || !m.output.extract.is_empty() {
        return Err(
            "[output] file, stdout and extract are for [command] manifests; use body or json"
                .into(),
        );
    }
    let mut spec = base_spec(&mut m, category, Execution::Network, source)?;
    validate_tests(&mut m.tests, &spec, true)?;
    let output = std::mem::take(&mut m.output);
    let text_template = match output.text {
        None => None,
        Some(TextDecl::Template(t)) => Some(t),
        Some(TextDecl::Cases(_)) => {
            return Err("[output] text cases are for [command] manifests".into())
        }
    };
    let request = HttpRequest::parse(
        http,
        HttpOutputDecl {
            body: output.body,
            json: output.json,
            table: output.table,
            text: text_template,
            labels: output.labels,
        },
        &spec.params,
        &spec.settings,
        spec.timeout_secs,
    )?;
    spec.output.kind = request.output_kind();
    spec.output.text_mime = request.text_mime();
    Ok(ExternalTool {
        spec,
        sha256: sha256_hex(text.as_bytes()),
        program: String::new(),
        dep: None,
        args: vec![],
        env: BTreeMap::new(),
        output: OutputSection::default(),
        preset: None,
        http: Some(request),
        store: None,
        recorded: None,
        recorded_command: None,
        testing: false,
        fixed_settings: None,
        tests: std::mem::take(&mut m.tests),
    })
}

/// The required dependency whose id or one of whose executables `program`
/// names (ignoring case and `.exe` on Windows), with the bare program name.
fn program_dep(program: &str, requires: &[String]) -> Option<(String, String)> {
    if Path::new(program).components().count() != 1 {
        return None;
    }
    let name = if cfg!(windows) {
        let lower = program.to_ascii_lowercase();
        lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
    } else {
        program.to_string()
    };
    requires
        .iter()
        .filter_map(|d| dep_spec(d))
        .find(|d| {
            d.id == name
                || d.binaries
                    .iter()
                    .chain(d.unix_only_binaries)
                    .any(|b| *b == name)
        })
        .map(|d| (d.id.to_string(), name))
}

pub(crate) fn placeholders(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        if let Some(j) = rest[i..].find('}') {
            out.push(rest[i + 1..i + j].to_string());
            rest = &rest[i + j + 1..];
        } else {
            break;
        }
    }
    out
}

/// `{name}` / `{settings.name}` placeholders in a regex; other braces
/// (`{2}`, `{2,3}`, `\{`) are regex syntax.
fn regex_placeholders(s: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"\{([A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z0-9_]+)?)\}").unwrap()
    })
    .captures_iter(s)
    // `\p{Greek}` is a Unicode class, not a placeholder.
    .filter(|c| {
        let before = &s[..c.get(0).unwrap().start()];
        !(before.ends_with("\\p") || before.ends_with("\\P"))
    })
    .map(|c| c[1].to_string())
    .collect()
}

/// A `when` condition: absent, or its parameter or setting is set.
fn when_on(when: &Option<String>, params: &Params, settings: &BTreeMap<String, Value>) -> bool {
    match when {
        None => true,
        Some(w) => arg_group_on(match w.strip_prefix("settings.") {
            Some(n) => settings.get(n),
            None => params.get(w),
        }),
    }
}

/// `[command.env]` may not replace the variables the runner sets itself or
/// ones that change how programs are loaded.
fn check_env_name(k: &str) -> Result<(), String> {
    let valid = k
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        return Err(format!(
            "[command.env] '{k}': names use only letters, digits and _ and do not start with a digit"
        ));
    }
    let upper = k.to_ascii_uppercase();
    if crate::process::ENV_RUNNER
        .iter()
        .chain(crate::process::ENV_PASSTHROUGH)
        .any(|p| p.eq_ignore_ascii_case(k))
        || upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
    {
        return Err(format!(
            "[command.env] '{k}' is set by Dogubako and cannot be changed"
        ));
    }
    Ok(())
}

/// Whether a `{ when = .. }` argument group is included.
fn arg_group_on(cond: Option<&Value>) -> bool {
    match cond {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Null) | None => false,
        Some(_) => true,
    }
}

/// A setting value that clears the setting: null, "" or no choices.
/// A command's arguments and the extra environment variables it gets.
type CommandLine = (Vec<String>, Vec<(String, String)>);

/// A stored value checked against the current declaration: choices a manifest
/// update removed are dropped (a single choice becomes unset).
fn fit_choices(p: &ParamSpec, v: &Value) -> Option<Value> {
    let ParamKind::Enum { options, multi } = &p.kind else {
        return Some(v.clone());
    };
    let known = |s: &str| options.iter().any(|o| o.value == s);
    match v {
        Value::Array(a) if *multi => Some(Value::Array(
            a.iter()
                .filter(|x| x.as_str().is_some_and(known))
                .cloned()
                .collect(),
        )),
        Value::String(s) if !*multi && known(s) => Some(v.clone()),
        _ => None,
    }
}

/// The value a setting has: its stored value if still valid, else the default.
/// An empty choice list stored over a default means "none".
fn effective_setting(p: &ParamSpec, stored: Option<&Value>) -> Option<Value> {
    stored
        .and_then(|v| fit_choices(p, v))
        .or_else(|| p.default.clone())
        .filter(|v| !v.is_null())
}

fn is_empty_choice(v: &Value) -> bool {
    v.as_array().is_some_and(|a| a.is_empty())
}

fn is_multi(p: &ParamSpec) -> bool {
    matches!(p.kind, ParamKind::Enum { multi: true, .. })
}

/// `\\?\C:\x` as `C:\x`: canonical Windows paths in the extended-length form
/// do not accept `/` in a templated suffix.
#[cfg(windows)]
fn plain_windows_path(s: String) -> String {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s
        .strip_prefix(r"\\?\")
        .filter(|r| r.as_bytes().get(1) == Some(&b':'))
    {
        rest.to_string()
    } else {
        s
    }
}

fn is_cleared(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

fn value_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(value_str).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

impl ExternalTool {
    /// The manifest's `[[tests]]`.
    pub fn tests(&self) -> &[ManifestTest] {
        &self.tests
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Read setting values from `store` (one installation's settings).
    pub fn with_settings_store(mut self, store: SettingsStore) -> Self {
        self.store = Some(store);
        self
    }

    /// Whether this tool sends an `[http]` request instead of running a command.
    pub fn is_http(&self) -> bool {
        self.http.is_some()
    }

    /// Serve `response` instead of the network for `[http]` requests, so
    /// manifest tests run offline.
    pub fn with_recorded_response(mut self, response: RecordedResponse) -> Self {
        self.recorded = Some(response);
        self
    }

    /// Whether this is a `[command]` tool (not `[http]` or `[preset]`).
    pub fn is_command(&self) -> bool {
        self.http.is_none() && self.preset.is_none()
    }

    /// This copy runs a recorded test of the installed tool `spec`: it keeps
    /// that tool's dev-slot and contained marks. Where there is no sandbox
    /// (macOS, Windows) such a test still runs its program, as tests always
    /// have, while a real run of the tool is refused.
    pub fn as_test_of(mut self, spec: &ToolSpec) -> Self {
        self.spec.dev = spec.dev;
        self.spec.contained = spec.contained;
        self.testing = true;
        self
    }

    /// Use `fixture` as the program's output instead of running it, so
    /// manifest tests run without the program.
    pub fn with_recorded_command(mut self, fixture: CommandFixture) -> Self {
        self.recorded_command = Some(fixture);
        self
    }

    /// Fill `[output.extract]` from `stdout`.
    fn extract(
        &self,
        stdout: &str,
        params: &Params,
        settings: &BTreeMap<String, Value>,
    ) -> ToolResult<serde_json::Map<String, Value>> {
        let mut data = serde_json::Map::new();
        for (field, decl) in &self.output.extract {
            let cases: Vec<ExtractCase> = decl
                .cases()
                .into_iter()
                .filter(|c| when_on(&c.when, params, settings))
                .collect();
            if cases.is_empty() {
                continue;
            }
            let mut found = None;
            for c in cases {
                let Some(pattern) = &c.regex else {
                    found = c.value.clone();
                    break;
                };
                let mut expanded = pattern.clone();
                for ph in regex_placeholders(pattern) {
                    let v = match ph.strip_prefix("settings.") {
                        Some(n) => settings.get(n).map(value_str),
                        None => params.get(&ph).filter(|v| !v.is_null()).map(value_str),
                    }
                    .unwrap_or_default();
                    expanded = expanded.replace(&format!("{{{ph}}}"), &regex::escape(&v));
                }
                let re = regex::Regex::new(&expanded)
                    .map_err(|e| ToolError::failed(format!("extract '{field}': {e}")))?;
                if let Some(caps) = re.captures(stdout) {
                    found = Some(match &c.value {
                        Some(v) => v.clone(),
                        None => caps
                            .get(1)
                            .or_else(|| caps.get(0))
                            .map(|m| m.as_str().to_string())
                            .unwrap_or_default(),
                    });
                    break;
                }
            }
            let value = found.ok_or_else(|| {
                ToolError::failed(format!(
                    "could not read {field} from {}'s output",
                    self.program
                ))
            })?;
            data.insert(field.clone(), Value::String(value));
        }
        Ok(data)
    }

    /// Use these setting values (validated like a configure call) instead of
    /// a settings store; unset settings fall back to manifest defaults.
    pub fn with_setting_values(
        mut self,
        values: &serde_json::Map<String, Value>,
    ) -> ToolResult<Self> {
        let mut fixed = BTreeMap::new();
        for (name, v) in values {
            let p = self
                .spec
                .settings
                .iter()
                .find(|p| &p.name == name)
                .ok_or_else(|| ToolError::invalid(name, "is not a setting of this tool"))?;
            if is_multi(p) && is_empty_choice(v) {
                fixed.insert(name.clone(), Value::Array(vec![]));
                continue;
            }
            if is_cleared(v) {
                continue;
            }
            fixed.insert(
                name.clone(),
                crate::params::coerce(p, v.clone(), &FsPolicy::unrestricted())?,
            );
        }
        self.fixed_settings = Some(fixed);
        Ok(self)
    }

    /// Effective setting values for a run. Path settings are checked again
    /// against this run's filesystem policy: roots may have changed since
    /// the value was saved.
    fn run_settings(&self, ctx: &ToolContext) -> ToolResult<BTreeMap<String, Value>> {
        let mut settings = self.setting_values();
        for p in &self.spec.settings {
            if let (ParamKind::Path { .. }, Some(v)) = (&p.kind, settings.get_mut(&p.name)) {
                *v = crate::params::coerce(p, v.clone(), ctx.fs_policy()).map_err(|e| {
                    ToolError::NotConfigured {
                        message: format!("{} ({}: {e})", setup_message(&self.spec.name), p.name),
                    }
                })?;
                #[cfg(windows)]
                if let Value::String(s) = v {
                    *s = plain_windows_path(std::mem::take(s));
                }
            }
        }
        Ok(settings)
    }

    /// Effective setting values: stored values, then manifest defaults.
    fn setting_values(&self) -> BTreeMap<String, Value> {
        let stored = match &self.fixed_settings {
            Some(fixed) => fixed.clone(),
            None => self
                .store
                .as_ref()
                .map(|s| s.values(&self.spec.id))
                .unwrap_or_default(),
        };
        self.spec
            .settings
            .iter()
            .filter_map(|p| effective_setting(p, stored.get(&p.name)).map(|v| (p.name.clone(), v)))
            .collect()
    }

    /// Text and data read from the program's stdout.
    fn stdout_result(
        &self,
        stdout: &str,
        params: &Params,
        settings: &BTreeMap<String, Value>,
    ) -> ToolResult<ToolOutput> {
        let mut result = ToolOutput::new();
        if let Some(mime) = &self.output.stdout {
            result = result.with_text(stdout, mime);
        }
        if self.output.extract.is_empty() && self.output.text.is_none() {
            return Ok(result);
        }
        let data = self.extract(stdout, params, settings)?;
        let template = self
            .output
            .text
            .iter()
            .flat_map(|t| t.cases())
            .find_map(|c| when_on(&c.when, params, settings).then_some(c.text));
        if let Some(template) = template {
            let mut text = template.clone();
            for ph in placeholders(&template) {
                let v = data
                    .get(&ph)
                    .cloned()
                    .or_else(|| params.get(&ph).cloned())
                    .map(|v| value_str(&v))
                    .unwrap_or_default();
                text = text.replace(&format!("{{{ph}}}"), &v);
            }
            result = result.with_text(text, "text/plain");
        }
        if !data.is_empty() {
            result = result.with_data(Value::Object(data));
        }
        Ok(result)
    }

    /// A test run with recorded program output: arguments are still built,
    /// so missing parameters and settings fail as they would for real.
    fn finish_recorded(
        &self,
        fixture: &CommandFixture,
        ctx: &ToolContext,
        params: &Params,
        settings: &BTreeMap<String, Value>,
    ) -> ToolResult<ToolOutput> {
        let output_path = match &self.output.file {
            Some(t) => Some(ctx.output_path(&self.expand(t, params, settings, &None, ctx)?)),
            None => None,
        };
        self.command_line(params, settings, &output_path, ctx)?;
        if fixture.exit_code != 0 {
            return Err(ToolError::External {
                program: self.program.clone(),
                exit_code: Some(fixture.exit_code),
                stderr: String::new(),
            });
        }
        if output_path.is_some() {
            return Err(ToolError::failed(
                "recorded program output cannot produce an output file",
            ));
        }
        self.stdout_result(&fixture.stdout, params, settings)
    }

    /// The program's arguments and extra environment. Settings used only in
    /// `[command.env]` never appear in the arguments.
    fn command_line(
        &self,
        params: &Params,
        settings: &BTreeMap<String, Value>,
        output_path: &Option<PathBuf>,
        ctx: &ToolContext,
    ) -> ToolResult<CommandLine> {
        let mut argv: Vec<String> = vec![];
        for a in &self.args {
            match a {
                ArgItem::Plain(s) => {
                    argv.push(self.expand(s, params, settings, output_path, ctx)?)
                }
                ArgItem::Group { when, args } => {
                    let cond = match when.strip_prefix("settings.") {
                        Some(n) => settings.get(n),
                        None => params.get(when),
                    };
                    if arg_group_on(cond) {
                        for s in args {
                            argv.push(self.expand(s, params, settings, output_path, ctx)?);
                        }
                    }
                }
            }
        }
        let mut env = vec![];
        for (k, v) in &self.env {
            env.push((
                k.clone(),
                self.expand(v, params, settings, output_path, ctx)?,
            ));
        }
        Ok((argv, env))
    }

    fn expand(
        &self,
        s: &str,
        params: &Params,
        settings: &BTreeMap<String, Value>,
        output: &Option<PathBuf>,
        ctx: &ToolContext,
    ) -> ToolResult<String> {
        let mut result = String::new();
        let mut rest = s;
        while let Some(i) = rest.find('{') {
            result.push_str(&rest[..i]);
            let j = rest[i..]
                .find('}')
                .ok_or_else(|| ToolError::failed("unterminated placeholder"))?;
            let ph = &rest[i + 1..i + j];
            let (base, attr) = ph
                .split_once('.')
                .map(|(a, b)| (a, Some(b)))
                .unwrap_or((ph, None));
            let value = if base == "output" {
                output
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .ok_or_else(|| {
                        ToolError::failed("manifest uses {output} without [output].file")
                    })?
            } else if base == "workdir" {
                ctx.work_dir().to_string_lossy().to_string()
            } else if let (true, Some(name)) = (base == "settings", attr) {
                settings
                    .get(name)
                    .map(value_str)
                    .ok_or_else(|| ToolError::NotConfigured {
                        message: format!("{} (missing: {name})", setup_message(&self.spec.name)),
                    })?
            } else if let Some(f) = params.opt_file(base) {
                match attr {
                    Some("stem") => f.stem(),
                    Some("ext") => f.extension(),
                    Some("name") => f.name.clone(),
                    _ => f.path.to_string_lossy().to_string(),
                }
            } else {
                params
                    .get(base)
                    .map(value_str)
                    .ok_or_else(|| ToolError::invalid(base, "is required by the command"))?
            };
            result.push_str(&value);
            rest = &rest[i + j + 1..];
        }
        result.push_str(rest);
        Ok(result)
    }
}

#[async_trait::async_trait]
impl Tool for ExternalTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn fingerprint(&self) -> Option<String> {
        // Promotion keeps the bytes but changes who may see the tool.
        Some(match (&self.spec.dev, &self.spec.author) {
            (true, Some(a)) => format!("{}:dev:{a}", self.sha256),
            (true, None) => format!("{}:dev", self.sha256),
            _ => self.sha256.clone(),
        })
    }

    fn runs_programs(&self) -> bool {
        self.recorded_command.is_none()
    }

    fn link(&self, reg: &crate::registry::Registry) -> Result<(), String> {
        let Some(preset) = &self.preset else {
            return Ok(());
        };
        let target = reg
            .get(&preset.tool)
            .ok_or_else(|| format!("[preset] tool '{}' is not installed here", preset.tool))?;
        link_preset(&self.spec, preset, target)?;
        let _ = preset.target.set(target.clone());
        Ok(())
    }

    fn unset_settings(&self) -> Vec<String> {
        let values = self.setting_values();
        self.spec
            .settings
            .iter()
            .filter(|p| p.required && !values.get(&p.name).is_some_and(|v| !is_empty_choice(v)))
            .map(|p| p.name.clone())
            .collect()
    }

    async fn run(&self, ctx: ToolContext, params: Params) -> ToolResult<ToolOutput> {
        if let Some(preset) = &self.preset {
            let target = preset.target.get().ok_or_else(|| {
                ToolError::failed(format!("[preset] tool '{}' is not connected", preset.tool))
            })?;
            // The person's values, then the fixed ones, checked again against
            // the preset tool's own parameters (ranges, choices, folders).
            let mut raw = params.raw().clone();
            raw.retain(|_, v| !v.is_null());
            for (k, v) in &preset.set {
                raw.insert(k.clone(), v.clone());
            }
            struct NoFiles;
            impl crate::params::FileResolver for NoFiles {
                fn resolve(&self, param: &str, _: &str) -> ToolResult<crate::params::InputFile> {
                    Err(ToolError::invalid(param, "presets take no files"))
                }
            }
            let merged = crate::params::validate(target.spec(), &raw, &NoFiles, ctx.fs_policy())?;
            return target.run(ctx, merged).await;
        }
        let settings = self.run_settings(&ctx)?;
        if let Some(http) = &self.http {
            // `{a|settings.b}` takes the first alternative that has a value.
            let lookup = |ph: &str| -> ToolResult<String> {
                let value = |alt: &str| match alt.strip_prefix("settings.") {
                    Some(name) => settings.get(name),
                    None => params.get(alt).filter(|v| !v.is_null()),
                };
                if let Some(v) = ph.split('|').find_map(value) {
                    return Ok(value_str(v));
                }
                let last = ph.rsplit('|').next().unwrap_or(ph);
                match last.strip_prefix("settings.") {
                    Some(name) => Err(ToolError::NotConfigured {
                        message: format!("{} (missing: {name})", setup_message(&self.spec.name)),
                    }),
                    None => Err(ToolError::invalid(
                        ph.split('|').next().unwrap_or(ph),
                        "is required by the request",
                    )),
                }
            };
            return http
                .run(
                    &ctx,
                    self.recorded.as_ref(),
                    &lookup,
                    self.spec.dev || self.spec.contained,
                )
                .await;
        }
        if let Some(fixture) = &self.recorded_command {
            return self.finish_recorded(fixture, &ctx, &params, &settings);
        }
        let mut cmd = if let Some((dep, name)) = &self.dep {
            ctx.command_program(dep, name)?
        } else if Path::new(&self.program).is_absolute() {
            ctx.command_path(PathBuf::from(&self.program), &self.program)
        } else {
            // Another program shipped beside a required dependency (e.g.
            // `pdftotext` next to Poppler's `pdftoppm`) comes from that folder.
            let beside = (Path::new(&self.program).components().count() == 1)
                .then(|| {
                    self.spec
                        .requires
                        .iter()
                        .find_map(|d| ctx.sibling_path(d, &self.program))
                })
                .flatten();
            let program = beside
                .or_else(|| which::which(&self.program).ok())
                .ok_or_else(|| ToolError::MissingDependency {
                    dependency: self.program.clone(),
                    hint: format!("'{}' was not found on PATH", self.program),
                })?;
            ctx.command_path(program, &self.program)
        };
        let output_path = match &self.output.file {
            Some(t) => {
                let name = self.expand(t, &params, &settings, &None, &ctx)?;
                Some(ctx.output_path(&name))
            }
            None => None,
        };
        let (argv, env) = self.command_line(&params, &settings, &output_path, &ctx)?;
        cmd = cmd.args(&argv);
        for (k, v) in &env {
            cmd = cmd.env(k, v);
        }
        // Saved folders and files are reachable inside the sandbox: writable
        // only when the tool may modify host files.
        let writable = self.spec.permissions.contains(&Permission::HostFsWrite);
        for p in &self.spec.settings {
            if let (ParamKind::Path { .. }, Some(Value::String(path))) =
                (&p.kind, settings.get(&p.name))
            {
                cmd = if writable {
                    cmd.writable(path)
                } else {
                    cmd.readable(path)
                };
            }
        }
        if self.spec.permissions.contains(&Permission::Network) {
            cmd = cmd.allow_network();
        }
        // Nobody has reviewed a dev-slot tool's program, and a tool promoted
        // from there stays contained: it runs its program only inside the
        // sandbox, so its declared permissions are what it gets.
        if self.spec.dev || self.spec.contained {
            let sandbox = cfg!(target_os = "linux") && ctx.deps().path("bwrap").is_some();
            // Without one (macOS, Windows) recorded tests still run as they
            // always have, except a Make a tool draft's (dev and contained):
            // nobody has approved that program yet.
            let unseen_draft = self.spec.dev && self.spec.contained;
            if sandbox || !self.testing || unseen_draft {
                cmd = cmd.require_sandbox();
            }
        }
        let out = cmd.run().await?;
        let mut result = self.stdout_result(&out.stdout_text(), &params, &settings)?;
        if let Some(p) = output_path {
            if p.exists() {
                result = result.with_artifact(ctx.artifact(&p)?);
            } else {
                return Err(ToolError::failed(format!(
                    "{} did not produce the expected output file",
                    self.program
                )));
            }
        }
        Ok(result)
    }
}

/// What a manifest tool can reach, worked out from the manifest itself so a
/// person can review it before adding the tool. Each line is enforced by the
/// engine: an `[http]` tool only ever requests its one literal host (checked
/// again at run time); a `[command]` tool runs one program with its declared
/// permissions, and in the dev slot only inside the sandbox.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ToolAccess {
    /// The one host an `[http]` tool sends GET requests to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_host: Option<String>,
    /// The program a `[command]` tool runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The built-in tool a `[preset]` tool runs, and the values it fixes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_of: Option<String>,
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    pub preset_values: serde_json::Map<String, Value>,
    /// A `[command]` tool with the network permission may reach any host.
    pub any_network: bool,
    /// Parameters that take the person's files (only the files given to a run).
    pub files: Vec<String>,
    /// Folders or paths it works in: path parameters the person picks on
    /// each run, and saved path settings.
    pub folders: Vec<String>,
    /// Those saved folders are writable too.
    pub writes_folders: bool,
    /// Secret settings (API keys) the owner fills in.
    pub secrets: Vec<String>,
    /// Running it changes something outside Dogubako (agents ask first).
    pub destructive: bool,
}

impl ExternalTool {
    /// What this tool can reach. See [`ToolAccess`].
    pub fn access(&self) -> ToolAccess {
        let is_http = self.http.is_some();
        let is_preset = self.preset.is_some();
        let names = |ps: &[ParamSpec], f: &dyn Fn(&ParamSpec) -> bool| -> Vec<String> {
            ps.iter().filter(|p| f(p)).map(|p| p.name.clone()).collect()
        };
        ToolAccess {
            http_host: self.http.as_ref().map(|h| h.host().to_string()),
            program: (!is_http && !is_preset).then(|| self.program.clone()),
            preset_of: self.preset.as_ref().map(|p| p.tool.clone()),
            preset_values: self
                .preset
                .as_ref()
                .map(|p| p.set.clone())
                .unwrap_or_default(),
            any_network: !is_http && self.spec.permissions.contains(&Permission::Network),
            files: names(&self.spec.params, &|p| p.is_file()),
            folders: names(&self.spec.params, &|p| {
                matches!(p.kind, ParamKind::Path { .. })
            })
            .into_iter()
            .chain(names(&self.spec.settings, &|p| {
                matches!(p.kind, ParamKind::Path { .. })
            }))
            .collect(),
            writes_folders: self.spec.permissions.contains(&Permission::HostFsWrite),
            secrets: names(&self.spec.settings, &|p| p.is_secret()),
            destructive: self.spec.destructive,
        }
    }
}

/// Trusted manifest hashes: `id -> sha256`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct TrustStore {
    #[serde(default)]
    pub trusted: BTreeMap<String, String>,
    /// Trusted tools that were promoted from the dev slot (written by an
    /// agent or by "Make a tool"): they keep running a program only inside
    /// the sandbox, and an `[http]` one keeps to its own origin. A manifest
    /// installed as trusted directly (reviewed as a file, or from the
    /// store) is not in this list. Remove an id here to give it full rights.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub contained: std::collections::BTreeSet<String>,
}

impl TrustStore {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(
            &tmp,
            toml::to_string_pretty(self).map_err(std::io::Error::other)?,
        )?;
        std::fs::rename(tmp, path)
    }
}

/// Setting values for one installation, kept beside (never inside) the
/// manifests: `<extensions>/settings/<id>.toml`, and secrets in
/// `secrets/<id>.toml` (owner-only permissions on Unix). Values are keyed by
/// installation directory and tool id, so two installations of the same
/// manifest keep separate settings and the manifest's trust pin never changes.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    dir: PathBuf,
}

/// A setting as shown to clients. Secret values are never included.
#[derive(Debug, Clone, Serialize)]
pub struct SettingView {
    #[serde(flatten)]
    pub spec: ParamSpec,
    pub secret: bool,
    /// Whether a value is stored (or a default applies).
    pub set: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

impl SettingsStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The store for an extensions directory: `<dir>/settings`.
    pub fn for_extensions(extensions_dir: &Path) -> Self {
        Self::new(extensions_dir.join("settings"))
    }

    /// A dev author's own store for their drafts, `<dir>/settings/dev/<author>`:
    /// a draft never sees values kept for another tool with its id.
    pub fn for_dev(extensions_dir: &Path, author: &str) -> Self {
        let key = sha256_hex(author.as_bytes());
        Self::new(extensions_dir.join("settings").join("dev").join(&key[..16]))
    }

    /// Where a tool's settings live: its author's dev store for a draft.
    pub fn for_spec(extensions_dir: &Path, spec: &ToolSpec) -> Self {
        match (spec.dev, &spec.author) {
            (true, Some(a)) => Self::for_dev(extensions_dir, a),
            (true, None) => Self::for_dev(extensions_dir, LOCAL_AUTHOR),
            _ => Self::for_extensions(extensions_dir),
        }
    }

    /// Replace this store's values for `id` with `from`'s (for promotion):
    /// values left by an earlier tool with this id do not come back.
    pub fn adopt(&self, from: &SettingsStore, id: &str) -> ToolResult<()> {
        self.write(id, true, &from.read(id, true))?;
        self.write(id, false, &from.read(id, false))
    }

    /// Delete every stored value, plain and secret, for `id`.
    pub fn remove(&self, id: &str) -> ToolResult<()> {
        for secret in [false, true] {
            match std::fs::remove_file(self.path(id, secret)?) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(ToolError::failed(format!("removing settings: {e}")))
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn path(&self, id: &str, secret: bool) -> ToolResult<PathBuf> {
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
            || id.starts_with('.')
        {
            return Err(ToolError::invalid("id", format!("'{id}' is not a tool id")));
        }
        let dir = if secret {
            self.dir.join("secrets")
        } else {
            self.dir.clone()
        };
        Ok(dir.join(format!("{id}.toml")))
    }

    fn read(&self, id: &str, secret: bool) -> BTreeMap<String, Value> {
        self.path(id, secret)
            .ok()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn write(&self, id: &str, secret: bool, values: &BTreeMap<String, Value>) -> ToolResult<()> {
        let path = self.path(id, secret)?;
        if values.is_empty() {
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ToolError::failed(format!("cannot create settings folder: {e}")))?;
        }
        let text = toml::to_string_pretty(values)
            .map_err(|e| ToolError::failed(format!("cannot save settings: {e}")))?;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if secret {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        use std::io::Write;
        let mut f = opts
            .open(&path)
            .map_err(|e| ToolError::failed(format!("cannot save settings: {e}")))?;
        #[cfg(unix)]
        if secret {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|e| ToolError::failed(format!("cannot save settings: {e}")))?;
        }
        f.write_all(text.as_bytes())
            .map_err(|e| ToolError::failed(format!("cannot save settings: {e}")))
    }

    /// All stored values for a tool, secrets included (for running it only).
    pub fn values(&self, id: &str) -> BTreeMap<String, Value> {
        let mut v = self.read(id, false);
        v.extend(self.read(id, true));
        v
    }

    /// Validate and store `changes`; a null or empty value clears a setting.
    /// Path settings must lie within `fs`.
    pub fn set(
        &self,
        id: &str,
        decls: &[ParamSpec],
        changes: &serde_json::Map<String, Value>,
        fs: &FsPolicy,
    ) -> ToolResult<()> {
        let mut plain = self.read(id, false);
        let mut secret = self.read(id, true);
        for (k, v) in changes {
            let decl = decls.iter().find(|d| d.name == *k).ok_or_else(|| {
                let known: Vec<&str> = decls.iter().map(|d| d.name.as_str()).collect();
                ToolError::invalid(
                    k,
                    if known.is_empty() {
                        format!("'{id}' has no settings")
                    } else {
                        format!("unknown setting (known: {})", known.join(", "))
                    },
                )
            })?;
            // A key lives in one file only. A stored secret stays secret until it is
            // cleared, even if a manifest update declares it as plain.
            let (target, other) = if decl.is_secret() || secret.contains_key(k) {
                (&mut secret, &mut plain)
            } else {
                (&mut plain, &mut secret)
            };
            other.remove(k);
            let none_over_default = is_multi(decl)
                && is_empty_choice(v)
                && decl.default.as_ref().is_some_and(|d| !is_empty_choice(d));
            if none_over_default {
                target.insert(k.clone(), Value::Array(vec![]));
            } else if is_cleared(v) {
                target.remove(k);
            } else {
                let coerced = crate::params::coerce(decl, v.clone(), fs)?;
                target.insert(k.clone(), coerced);
            }
        }
        // Secrets first: a value moving into them is never lost if a write fails.
        self.write(id, true, &secret)?;
        self.write(id, false, &plain)
    }

    /// Settings for display, without secret values.
    pub fn view(&self, id: &str, decls: &[ParamSpec]) -> Vec<SettingView> {
        let plain = self.read(id, false);
        let secrets = self.read(id, true);
        decls
            .iter()
            .map(|d| {
                // Anything in the secrets file stays hidden, whatever the declaration says.
                let secret = d.is_secret() || secrets.contains_key(&d.name);
                let stored = if secret {
                    secrets.get(&d.name)
                } else {
                    plain.get(&d.name)
                };
                let value = effective_setting(d, stored);
                SettingView {
                    spec: d.clone(),
                    secret,
                    set: value.as_ref().is_some_and(|v| !is_empty_choice(v)),
                    value: if secret { None } else { value },
                }
            })
            .collect()
    }
}

/// One extension's settings, as shown in Settings → Extensions.
#[derive(Debug, Clone, Serialize)]
pub struct ExtensionSettings {
    pub id: String,
    pub name: String,
    /// A dev-slot draft: on a server only its author may see or change it.
    pub dev: bool,
    /// Who installed a dev draft (see [`DevAuthors`]); `None` for trusted slots.
    #[serde(skip)]
    pub author: Option<String>,
    pub settings: Vec<SettingView>,
}

/// Every valid manifest in `dir` and its dev slot that declares settings
/// (trusted or not, so a tool can be set up before or after it is trusted).
/// Both slots share one store, so settings survive promoting a dev tool.
fn settings_specs(dir: &Path) -> Vec<ToolSpec> {
    let (tools, _) = load_extensions(dir, true);
    let mut specs: Vec<ToolSpec> = tools.iter().map(|t| t.spec().clone()).collect();
    let (dev, _) = load_dev_extensions(dir);
    for t in dev {
        if !specs.iter().any(|s| s.id == t.spec().id) {
            specs.push(t.spec().clone());
        }
    }
    specs.retain(|s| !s.settings.is_empty());
    specs
}

fn settings_entry(dir: &Path, s: &ToolSpec) -> ExtensionSettings {
    let store = SettingsStore::for_spec(dir, s);
    ExtensionSettings {
        id: s.id.clone(),
        name: s.name.clone(),
        dev: s.dev,
        author: s.author.clone(),
        settings: store.view(&s.id, &s.settings),
    }
}

pub fn extension_settings(dir: &Path) -> Vec<ExtensionSettings> {
    settings_specs(dir)
        .iter()
        .map(|s| settings_entry(dir, s))
        .collect()
}

/// Validate and store settings for extension `id` in `dir`; path settings
/// must lie within `fs`.
pub fn configure_extension(
    dir: &Path,
    id: &str,
    changes: &serde_json::Map<String, Value>,
    fs: &FsPolicy,
) -> ToolResult<ExtensionSettings> {
    let spec = settings_specs(dir)
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| ToolError::NotFound { id: id.to_string() })?;
    SettingsStore::for_spec(dir, &spec).set(id, &spec.settings, changes, fs)?;
    Ok(settings_entry(dir, &spec))
}

/// A step in a test's JSON path: an object key or an array index.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonStep {
    Key(String),
    Index(usize),
}

/// Parse `$.a.b[0]`, `a.b[0]` or `$` into steps.
pub fn json_path_segments(path: &str) -> Result<Vec<JsonStep>, String> {
    let rest = path.trim();
    let rest = rest.strip_prefix('$').unwrap_or(rest);
    let rest = rest.strip_prefix('.').unwrap_or(rest);
    let mut steps = vec![];
    if rest.is_empty() {
        return Ok(steps);
    }
    for part in rest.split('.') {
        let (key, mut idx) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if key.is_empty() && idx.is_empty() {
            return Err(format!("invalid JSON path '{path}'"));
        }
        if !key.is_empty() {
            steps.push(JsonStep::Key(key.to_string()));
        }
        while !idx.is_empty() {
            let close = idx
                .find(']')
                .ok_or_else(|| format!("invalid JSON path '{path}'"))?;
            let n = idx[1..close]
                .parse()
                .map_err(|_| format!("invalid index in JSON path '{path}'"))?;
            steps.push(JsonStep::Index(n));
            idx = &idx[close + 1..];
            if !idx.is_empty() && !idx.starts_with('[') {
                return Err(format!("invalid JSON path '{path}'"));
            }
        }
    }
    Ok(steps)
}

/// The value at `path` in `doc`, if any.
pub fn json_path_get<'a>(doc: &'a Value, path: &str) -> Option<&'a Value> {
    json_path_segments(path)
        .ok()?
        .iter()
        .try_fold(doc, |v, step| match step {
            JsonStep::Key(k) => v.get(k),
            JsonStep::Index(i) => v.get(*i),
        })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(bytes))
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtensionStatus {
    pub file: String,
    pub id: Option<String>,
    pub sha256: String,
    pub loaded: bool,
    pub error: Option<String>,
    /// From the dev slot: loaded without trust, usable only by `author`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dev: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

/// The dev slot inside an extensions folder: manifests an agent (or anyone)
/// is still building. They load without a trust pin, reload when edited, and
/// only their author can see or run them until a human promotes them.
pub const DEV_DIR: &str = "dev";
/// Author of dev manifests with no entry in `dev/authors.toml` (dropped in by
/// hand): the local owner.
pub const LOCAL_AUTHOR: &str = "local";
/// Author of dev manifests when `dev/authors.toml` can't be read: matches no
/// principal, so a damaged file hides drafts instead of handing them out.
pub const UNKNOWN_AUTHOR: &str = "unknown";

/// Who installed each dev manifest: `id -> author` (`dev/authors.toml`).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct DevAuthors {
    #[serde(default)]
    pub authors: BTreeMap<String, String>,
    /// Dev tools held to the sandbox even for their recorded tests (written
    /// by "Make a tool", so nobody has seen them yet).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub sandboxed: BTreeSet<String>,
}

impl DevAuthors {
    pub fn path(extensions_dir: &Path) -> PathBuf {
        extensions_dir.join(DEV_DIR).join("authors.toml")
    }
    pub fn load(extensions_dir: &Path) -> Result<Self, String> {
        let path = Self::path(extensions_dir);
        match std::fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }
    pub fn save(&self, extensions_dir: &Path) -> std::io::Result<()> {
        let path = Self::path(extensions_dir);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(
            path,
            toml::to_string_pretty(self).map_err(std::io::Error::other)?,
        )
    }
}

fn manifest_files(dir: &Path, skip: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().map(|e| e == "toml").unwrap_or(false))
        .filter(|p| p.file_name().map(|n| n != skip).unwrap_or(false))
        .collect();
    files.sort();
    files
}

/// Load trusted extension manifests from a directory.
pub fn load_extensions(dir: &Path, trust_all: bool) -> (Vec<Arc<dyn Tool>>, Vec<ExtensionStatus>) {
    let trust = TrustStore::load(&dir.join("trusted.toml"));
    let settings = SettingsStore::for_extensions(dir);
    let mut tools: Vec<Arc<dyn Tool>> = vec![];
    let mut status = vec![];
    for path in manifest_files(dir, "trusted.toml") {
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let sha = sha256_hex(text.as_bytes());
        let mut st = ExtensionStatus {
            file: file.clone(),
            id: None,
            sha256: sha.clone(),
            loaded: false,
            error: None,
            dev: false,
            author: None,
        };
        match parse_manifest(&text, &file) {
            Ok(t) => {
                let id = t.spec.id.clone();
                st.id = Some(id.clone());
                if trust_all || trust.trusted.get(&id).map(|h| *h == sha).unwrap_or(false) {
                    let mut t = t;
                    t.spec.contained = trust.contained.contains(&id);
                    tools.push(Arc::new(t.with_settings_store(settings.clone())));
                    st.loaded = true;
                } else {
                    st.error = Some(format!(
                        "not trusted (run `dogubako extensions trust {id}` after reviewing it)"
                    ));
                }
            }
            Err(e) => st.error = Some(e),
        }
        status.push(st);
    }
    (tools, status)
}

/// Load the dev slot (`<dir>/dev/*.toml`) without trust. Each tool is marked
/// [`ToolSpec::dev`] with its author from `dev/authors.toml`; settings share
/// the main folder's store so they survive promotion.
pub fn load_dev_extensions(dir: &Path) -> (Vec<Arc<dyn Tool>>, Vec<ExtensionStatus>) {
    let authors = DevAuthors::load(dir).ok();
    let mut tools: Vec<Arc<dyn Tool>> = vec![];
    let mut status = vec![];
    for path in manifest_files(&dir.join(DEV_DIR), "authors.toml") {
        let file = format!("{DEV_DIR}/{}", path.file_name().unwrap().to_string_lossy());
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut st = ExtensionStatus {
            file: file.clone(),
            id: None,
            sha256: sha256_hex(text.as_bytes()),
            loaded: false,
            error: None,
            dev: true,
            author: None,
        };
        match parse_manifest(&text, &file) {
            Ok(mut t) => {
                let author = match &authors {
                    Some(a) => a.authors.get(&t.spec.id).cloned(),
                    None => Some(UNKNOWN_AUTHOR.into()),
                }
                .unwrap_or_else(|| LOCAL_AUTHOR.into());
                t.spec.dev = true;
                // Fail closed: if the authors file can't be read, hold it.
                t.spec.contained = authors
                    .as_ref()
                    .is_none_or(|a| a.sandboxed.contains(&t.spec.id));
                t.spec.author = Some(author.clone());
                st.id = Some(t.spec.id.clone());
                let settings = SettingsStore::for_dev(dir, &author);
                st.author = Some(author);
                st.loaded = true;
                tools.push(Arc::new(t.with_settings_store(settings)));
            }
            Err(e) => st.error = Some(e),
        }
        status.push(st);
    }
    (tools, status)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: &str = r#"
[tool]
id = "text.ext_head"
name = "Head (extension)"
category = "text"
description = "First lines of a file"
[command]
program = "head"
args = ["-n", "{lines}", { when = "quiet", args = ["-q"] }, "--", "{input}"]
[output]
stdout = "text/plain"
[[params]]
name = "input"
type = "file"
required = true
[[params]]
name = "lines"
type = "integer"
min = 1
max = 1000
default = 2
[[params]]
name = "quiet"
type = "boolean"
"#;

    #[test]
    fn rejects_shells_and_unknown_placeholders() {
        let bad = M.replace("program = \"head\"", "program = \"/bin/sh\"");
        assert!(parse_manifest(&bad, "x")
            .err()
            .unwrap()
            .contains("not allowed"));
        let bad = M.replace("\"{lines}\"", "\"{nope}\"");
        assert!(parse_manifest(&bad, "x")
            .err()
            .unwrap()
            .contains("placeholder"));
        let bad = M.replace("category = \"text\"", "category = \"bogus\"");
        assert!(parse_manifest(&bad, "x").is_err());
    }

    #[test]
    fn rejects_ids_that_map_to_meta_tool_names() {
        let http = "[tool]\nid = \"dogubako.search_tools\"\nname = \"S\"\ncategory = \"text\"\n\
                    [http]\nurl = \"https://example.com/\"\n";
        for bad in [
            M.replace("text.ext_head", "dogubako.list_files"),
            M.replace("text.ext_head", "dogubako.anything_new"),
            M.replace("text.ext_head", "dogubako-store.install"),
            http.to_string(),
        ] {
            let err = parse_manifest(&bad, "x").err().unwrap();
            assert!(err.contains("is reserved"), "{err}");
        }
        assert!(parse_manifest(&M.replace("text.ext_head", "text.dogubako_x"), "x").is_ok());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runs_with_argv_only() {
        let tool = parse_manifest(M, "test.toml").unwrap();
        let h = crate::testing::TestHarness::new(vec![std::sync::Arc::new(tool)]);
        // A file name with shell metacharacters must be passed verbatim.
        let p = h.write("a; rm -rf x $(id).txt", b"one\ntwo\nthree\n");
        let out = h
            .run("text.ext_head", serde_json::json!({"input": p, "lines": 2}))
            .await
            .unwrap();
        assert_eq!(out.text.as_deref(), Some("one\ntwo\n"));
        let err = h
            .run("text.ext_head", serde_json::json!({"input": p, "lines": 0}))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "invalid_input");
    }

    const LPSTAT: &str = r#"
[tool]
id = "system.ext_printers"
name = "Printers (extension)"
category = "system"
requires = ["cups"]
[command]
program = "lpstat"
args = ["-a"]
[output]
stdout = "text/plain"
"#;

    #[test]
    fn requires_accepts_known_deps_only() {
        let t = parse_manifest(LPSTAT, "x").unwrap();
        assert_eq!(t.spec.requires, vec!["cups".to_string()]);
        assert_eq!(t.dep, Some(("cups".into(), "lpstat".into())));
        let multi = LPSTAT.replace(r#"["cups"]"#, r#"["ffmpeg", "cups"]"#);
        assert_eq!(
            parse_manifest(&multi, "x")
                .unwrap()
                .dep
                .map(|d| d.0)
                .as_deref(),
            Some("cups")
        );
        let bad = LPSTAT.replace(r#"["cups"]"#, r#"["cups", "nope"]"#);
        assert!(parse_manifest(&bad, "x")
            .err()
            .unwrap()
            .contains("unknown dependency 'nope'"));
        // A program outside the required deps keeps the PATH lookup.
        assert_eq!(parse_manifest(M, "x").unwrap().dep, None);
        let other = LPSTAT.replace(r#"["cups"]"#, r#"["ffmpeg"]"#);
        assert_eq!(parse_manifest(&other, "x").unwrap().dep, None);
        let abs = LPSTAT.replace(r#""lpstat""#, r#""/opt/x/lpstat""#);
        assert_eq!(parse_manifest(&abs, "x").unwrap().dep, None);
    }

    #[test]
    fn missing_requirement_matches_a_rust_tool() {
        // Whichever of these is missing here, the manifest tool must report
        // it exactly like a Rust tool with the same `.requires(..)`.
        let deps = ["cups", "piper", "realesrgan"];
        let text = LPSTAT.replace(r#"["cups"]"#, r#"["cups", "piper", "realesrgan"]"#);
        let ext = parse_manifest(&text, "x").unwrap();
        let rust =
            ToolSpec::new("system.rust_printers", "Printers", Category::System).requires(&deps);
        let h = crate::testing::TestHarness::new(vec![std::sync::Arc::new(ext)]);
        let registry = h.engine.registry();
        let ext_spec = registry.get("system.ext_printers").unwrap().spec();
        let a = serde_json::to_value(h.engine.availability(ext_spec)).unwrap();
        let b = serde_json::to_value(h.engine.availability(&rust)).unwrap();
        assert_eq!(a, b);
        if a["available"] == false {
            let hint = &a["missing"][0]["hint"];
            assert!(hint.as_str().is_some_and(|s| !s.is_empty()));
        }
    }

    #[cfg(unix)]
    fn fake_bins(names: &[&str]) -> tempfile::TempDir {
        use std::os::unix::fs::PermissionsExt;
        let bin = tempfile::tempdir().unwrap();
        for name in names {
            let p = bin.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\necho fake-{name} \"$@\"\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        bin
    }

    #[cfg(unix)]
    async fn run_with_bins(manifest: &str, bin: &Path) -> String {
        let tool = parse_manifest(manifest, "test.toml").unwrap();
        let id = tool.spec.id.clone();
        let h = crate::testing::TestHarness::with_bin_dirs(
            vec![std::sync::Arc::new(tool)],
            vec![bin.to_path_buf()],
        );
        assert!(h.available(&id));
        let out = h.run(&id, serde_json::json!({})).await.unwrap();
        out.text.unwrap()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn program_is_resolved_through_the_dependency_registry() {
        let bin = fake_bins(&["lp", "lpstat"]);
        assert_eq!(run_with_bins(LPSTAT, bin.path()).await, "fake-lpstat -a\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dependency_id_runs_the_binary_the_registry_found() {
        let bin = fake_bins(&["whisper-cli"]);
        let m = LPSTAT
            .replace(r#"["cups"]"#, r#"["whisper"]"#)
            .replace(r#""lpstat""#, r#""whisper""#);
        assert_eq!(run_with_bins(&m, bin.path()).await, "fake-whisper-cli -a\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn other_programs_beside_a_required_dep_are_used() {
        let bin = fake_bins(&["pdftoppm", "pdftotext"]);
        let m = LPSTAT
            .replace(r#"["cups"]"#, r#"["poppler"]"#)
            .replace(r#""lpstat""#, r#""pdftotext""#);
        assert_eq!(run_with_bins(&m, bin.path()).await, "fake-pdftotext -a\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_renamed_path_override_runs_as_the_main_program() {
        // Only this test sets DOGUBAKO_PANDOC_PATH.
        let bin = fake_bins(&["pandoc-3", "pandoc-lua"]);
        std::env::set_var("DOGUBAKO_PANDOC_PATH", bin.path().join("pandoc-3"));
        let main = LPSTAT
            .replace(r#"["cups"]"#, r#"["pandoc"]"#)
            .replace(r#""lpstat""#, r#""pandoc""#);
        let sibling = main.replace(r#"program = "pandoc""#, r#"program = "pandoc-lua""#);
        let empty = tempfile::tempdir().unwrap();
        let main_out = run_with_bins(&main, empty.path()).await;
        let sibling_out = run_with_bins(&sibling, empty.path()).await;
        std::env::remove_var("DOGUBAKO_PANDOC_PATH");
        assert_eq!(main_out, "fake-pandoc-3 -a\n");
        assert_eq!(sibling_out, "fake-pandoc-lua -a\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_unreviewed_dev_tool_runs_its_program_only_in_the_sandbox() {
        let bin = fake_bins(&["lp", "lpstat"]);
        // A draft, and a tool promoted from the dev slot (contained).
        for contained in [false, true] {
            let mut tool = parse_manifest(LPSTAT, "dev/x.toml").unwrap();
            tool.spec.dev = !contained;
            tool.spec.contained = contained;
            let h = crate::testing::TestHarness::with_bin_dirs(
                vec![std::sync::Arc::new(tool)],
                vec![bin.path().to_path_buf()],
            );
            let run = h.run("system.ext_printers", serde_json::json!({})).await;
            let sandbox = cfg!(target_os = "linux")
                && std::process::Command::new("bwrap")
                    .args(["--ro-bind", "/", "/", "true"])
                    .status()
                    .is_ok_and(|s| s.success());
            if sandbox {
                assert_eq!(run.unwrap().text.as_deref(), Some("fake-lpstat -a\n"));
            } else {
                let err = run.unwrap_err();
                assert_eq!(err.code(), "permission_denied", "{err}");
                assert!(err.to_string().contains("only inside a sandbox"), "{err}");
            }
        }
        // The same manifest, reviewed (not dev), runs directly as before.
        assert_eq!(run_with_bins(LPSTAT, bin.path()).await, "fake-lpstat -a\n");
    }

    #[test]
    fn access_lists_what_a_tool_can_reach() {
        let http = r#"
[tool]
id = "data.ext_weather_access"
name = "Weather"
category = "data"
[http]
url = "https://api.open-meteo.com/v1/forecast?latitude={settings.latitude}"
headers = { Authorization = "Bearer {settings.key}" }
[output]
body = "application/json"
[[settings]]
name = "latitude"
type = "number"
[[settings]]
name = "key"
type = "text"
secret = true
"#;
        let a = parse_manifest(http, "x").unwrap().access();
        assert_eq!(a.http_host.as_deref(), Some("api.open-meteo.com"));
        assert_eq!(a.program, None);
        assert!(!a.any_network && !a.destructive && a.files.is_empty());
        assert_eq!(a.secrets, ["key"]);

        let print = r#"
[tool]
id = "system.ext_print_access"
name = "Print"
category = "system"
permissions = ["network"]
destructive = true
[command]
program = "lp"
args = ["{file}"]
[output]
stdout = "text/plain"
[[params]]
name = "file"
type = "file"
required = true
"#;
        let a = parse_manifest(print, "x").unwrap().access();
        assert_eq!(a.http_host, None);
        assert_eq!(a.program.as_deref(), Some("lp"));
        assert!(a.any_network && a.destructive && !a.writes_folders);
        assert_eq!(a.files, ["file"]);
    }

    const PRINT: &str = r#"
[tool]
id = "system.ext_print"
name = "Print (extension)"
category = "system"
requires = ["cups"]
destructive = true
action = "Print"
[command]
program = "lp"
args = ["-d", "{queue}", "{doc}"]
[output]
extract = { job_id = 'request id is (\S+)' }
text = "Queued, job {job_id}"
[[params]]
name = "queue"
type = "text"
[[params]]
name = "doc"
type = "text"
"#;

    const STATUS: &str = r#"
[tool]
id = "system.ext_print_status"
name = "Print status (extension)"
category = "system"
requires = ["cups"]
[command]
program = "lpstat"
args = ["-o"]
[output]
text = "{job_id}: {state}"
[output.extract]
state = [
  { regex = '(?m)^{job_id}\s+\d{3}', value = "queued" },
  { value = "not found" },
]
[[params]]
name = "job_id"
type = "text"
"#;

    #[test]
    fn destructive_and_action_reach_the_spec() {
        let t = parse_manifest(PRINT, "x").unwrap();
        assert!(t.spec.destructive);
        assert_eq!(t.spec.action.as_deref(), Some("Print"));
        assert_eq!(t.spec.output.kind, OutputKind::Text);
        let plain = parse_manifest(LPSTAT, "x").unwrap();
        assert!(!plain.spec.destructive);
        assert_eq!(plain.spec.action, None);
        let long = PRINT.replace(
            r#"action = "Print""#,
            &format!("action = \"{}\"", "x".repeat(25)),
        );
        assert!(parse_manifest(&long, "x")
            .err()
            .unwrap()
            .contains("24 characters"));
    }

    #[test]
    fn extract_and_text_are_validated() {
        let bad =
            |from: &str, to: &str| parse_manifest(&PRINT.replace(from, to), "x").err().unwrap();
        assert!(bad(r"(\S+)'", r"(\S+'").contains("invalid regex"));
        assert!(bad("request id is", "{nope} is").contains("'{nope}'"));
        assert!(bad("Queued, job {job_id}", "Queued {nope}").contains("'{nope}'"));
        assert!(bad("job_id = ", "job-id = ").contains("letters, digits"));
        assert!(bad("[output]", "[output]\nstdout = \"text/plain\"").contains("not both"));
        // `{3}` is a quantifier, not a placeholder.
        assert!(parse_manifest(STATUS, "x").is_ok());
        assert!(parse_manifest(&PRINT.replace(r"(\S+)'", r"(\p{L}+-\d+)'"), "x").is_ok());
        let caseless = STATUS.replace(r#"{ value = "not found" },"#, "{},");
        assert!(parse_manifest(&caseless, "x").is_err());
    }

    #[test]
    fn extensions_author_is_policy_only() {
        let m = "[tool]\nid = \"text.x\"\nname = \"X\"\ncategory = \"text\"\n\
                 permissions = [\"extensions_author\"]\n[command]\nprogram = \"echo\"\nargs = []\n";
        let err = parse_manifest(m, "x").err().unwrap();
        assert!(
            err.contains("unknown permission 'extensions_author'"),
            "{err}"
        );
        assert_eq!(
            Permission::parse("extensions_author"),
            Some(Permission::ExtensionsAuthor)
        );
        assert!(!Permission::ALL.contains(&Permission::ExtensionsAuthor));
        assert!(!crate::policy::PermissionSet::all().has(Permission::ExtensionsAuthor));
    }

    #[cfg(unix)]
    /// `lp` and `lpstat` both running `script`, so the registry finds CUPS here.
    fn script_bin(script: &str) -> tempfile::TempDir {
        use std::os::unix::fs::PermissionsExt;
        let bin = tempfile::tempdir().unwrap();
        for name in ["lp", "lpstat"] {
            let p = bin.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        bin
    }

    #[cfg(unix)]
    async fn run_script(manifest: &str, bin: &Path, params: Value) -> ToolResult<ToolOutput> {
        let tool = parse_manifest(manifest, "test.toml").unwrap();
        let id = tool.spec.id.clone();
        let h = crate::testing::TestHarness::with_bin_dirs(
            vec![std::sync::Arc::new(tool)],
            vec![bin.to_path_buf()],
        );
        h.run(&id, params).await
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdout_values_become_data_and_text() {
        let bin = script_bin(r#"echo "request id is $2-7 (1 file(s))""#);
        let out = run_script(
            PRINT,
            bin.path(),
            serde_json::json!({"queue": "Office", "doc": "a"}),
        )
        .await
        .unwrap();
        assert_eq!(out.text.as_deref(), Some("Queued, job Office-7"));
        assert_eq!(out.data, serde_json::json!({"job_id": "Office-7"}));

        let silent = script_bin("true");
        let err = run_script(
            PRINT,
            silent.path(),
            serde_json::json!({"queue": "Q", "doc": "a"}),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("could not read job_id"), "{err}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn extract_cases_escape_parameter_values() {
        let bin = script_bin("echo 'Q.1x 100'; echo 'Q-2   200'");
        let state = |job: &'static str| {
            let bin = bin.path().to_path_buf();
            async move {
                run_script(STATUS, &bin, serde_json::json!({"job_id": job}))
                    .await
                    .unwrap()
                    .text
                    .unwrap()
            }
        };
        assert_eq!(state("Q-2").await, "Q-2: queued");
        // `.` in the job id is literal, so it does not match "Q.1x".
        assert_eq!(state("Q.1").await, "Q.1: not found");
        assert_eq!(state("Q").await, "Q: not found");
    }

    #[tokio::test]
    async fn recorded_command_runs_without_the_program() {
        let tool = parse_manifest(PRINT, "x")
            .unwrap()
            .with_recorded_command(CommandFixture {
                stdout: "request id is Office-12 (1 file(s))\n".into(),
                exit_code: 0,
            });
        assert!(!tool.runs_programs());
        let id = tool.spec.id.clone();
        let h = crate::testing::TestHarness::new(vec![std::sync::Arc::new(tool)]);
        let out = h
            .run(&id, serde_json::json!({"queue": "Office", "doc": "a"}))
            .await
            .unwrap();
        assert_eq!(out.text.as_deref(), Some("Queued, job Office-12"));
    }

    const BY_MODE: &str = r#"
[tool]
id = "text.modes"
name = "Modes"
category = "text"
[command]
program = "echo"
args = []
[output]
text = [
  { when = "id", text = "{id}: {state}" },
  { when = "all", text = "All: {count}" },
  { text = "Nothing asked" },
]
[output.extract]
state = [{ when = "id", regex = '{id} up', value = "up" }, { when = "id", value = "down" }]
count = [{ when = "all", regex = '(\d+) items' }]
[[params]]
name = "id"
type = "text"
[[params]]
name = "all"
type = "boolean"
"#;

    #[tokio::test]
    async fn when_picks_extract_cases_and_text() {
        let tool = parse_manifest(BY_MODE, "x")
            .unwrap()
            .with_recorded_command(CommandFixture {
                stdout: "a up\n3 items\n".into(),
                exit_code: 0,
            });
        let id = tool.spec.id.clone();
        let h = crate::testing::TestHarness::new(vec![std::sync::Arc::new(tool)]);
        let run = |p: Value| {
            let h = &h;
            let id = id.clone();
            async move { h.run(&id, p).await.unwrap() }
        };
        let one = run(serde_json::json!({"id": "a"})).await;
        assert_eq!(one.text.as_deref(), Some("a: up"));
        assert_eq!(one.data, serde_json::json!({"state": "up"}));
        let other = run(serde_json::json!({"id": "b"})).await;
        assert_eq!(other.text.as_deref(), Some("b: down"));
        let all = run(serde_json::json!({"all": true})).await;
        assert_eq!(all.text.as_deref(), Some("All: 3"));
        assert_eq!(all.data, serde_json::json!({"count": "3"}));
        let none = run(serde_json::json!({})).await;
        assert_eq!(none.text.as_deref(), Some("Nothing asked"));
    }

    #[test]
    fn when_names_are_validated() {
        let bad = |from: &str, to: &str| {
            parse_manifest(&BY_MODE.replace(from, to), "x")
                .err()
                .unwrap()
        };
        assert!(bad(r#"when = "all", text"#, r#"when = "nope", text"#).contains("when 'nope'"));
        assert!(bad(r#"when = "all", regex"#, r#"when = "nope", regex"#).contains("when 'nope'"));
        let http = PRINT_HTTP_TEXT_CASES;
        assert!(parse_manifest(http, "x")
            .err()
            .unwrap()
            .contains("[command] manifests"));
    }

    const PRINT_HTTP_TEXT_CASES: &str = r#"
[tool]
id = "data.x"
name = "X"
category = "data"
[http]
url = "https://example.com/x"
[output]
text = [{ text = "x" }]
"#;

    #[test]
    fn trust_store_requires_matching_hash() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("head.toml"), M).unwrap();
        let (tools, st) = load_extensions(dir.path(), false);
        assert!(tools.is_empty());
        assert!(!st[0].loaded);
        let mut ts = TrustStore::default();
        ts.trusted
            .insert("text.ext_head".into(), sha256_hex(M.as_bytes()));
        ts.save(&dir.path().join("trusted.toml")).unwrap();
        let (tools, _) = load_extensions(dir.path(), false);
        assert_eq!(tools.len(), 1);
        // Modifying the manifest revokes trust.
        std::fs::write(
            dir.path().join("head.toml"),
            M.replace("First lines", "Changed"),
        )
        .unwrap();
        let (tools, _) = load_extensions(dir.path(), false);
        assert!(tools.is_empty());
    }

    const S: &str = r#"
[tool]
id = "text.ext_say"
name = "Say"
category = "text"
[command]
program = "echo"
args = ["{settings.greeting}", "--to={settings.queue}", { when = "settings.loud", args = ["LOUD"] }, "{word}"]
[output]
stdout = "text/plain"
[[params]]
name = "word"
type = "text"
default = "x"
[[settings]]
name = "queue"
type = "text"
required = true
[[settings]]
name = "greeting"
type = "text"
default = "hi"
[[settings]]
name = "loud"
type = "boolean"
[[settings]]
name = "token"
type = "text"
secret = true
"#;

    fn installed(dir: &Path) -> Arc<dyn Tool> {
        std::fs::write(dir.join("say.toml"), S).unwrap();
        let mut ts = TrustStore::default();
        ts.trusted
            .insert("text.ext_say".into(), sha256_hex(S.as_bytes()));
        ts.save(&dir.join("trusted.toml")).unwrap();
        let (mut tools, st) = load_extensions(dir, false);
        assert!(st[0].loaded, "{:?}", st[0].error);
        tools.remove(0)
    }

    #[test]
    fn parses_settings_and_rejects_unknown_ones() {
        let t = parse_manifest(S, "x").unwrap();
        let names: Vec<&str> = t.spec.settings.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["queue", "greeting", "loud", "token"]);
        assert!(t.spec.settings[0].required);
        assert_eq!(t.spec.settings[1].default, Some(serde_json::json!("hi")));
        assert!(t.spec.settings[3].is_secret());
        assert!(t.spec.params.iter().all(|p| p.name == "word"));
        let err = |m: String| parse_manifest(&m, "x").err().unwrap();
        assert!(err(S.replace("{settings.queue}", "{settings.nope}")).contains("setting"));
        assert!(err(S.replace("{settings.queue}", "{settings}")).contains("setting"));
        assert!(err(S.replace("settings.loud", "settings.nope")).contains("group"));
        assert!(err(S.replace("name = \"loud\"", "name = \"queue\"")).contains("twice"));
        assert!(
            err(S.replace("type = \"boolean\"", "type = \"boolean\"\nsecret = true"))
                .contains("secret")
        );
        assert!(
            err(S.replace("secret = true", "secret = true\ndefault = \"k\"")).contains("default")
        );
        let extra = |t: &str| format!("{S}[[settings]]\nname = \"x\"\n{t}\n");
        assert!(err(extra("type = \"file\"")).contains("file"));
        assert!(err(extra("type = \"json\"")).contains("json"));
        assert!(err(extra("type = \"path\"\nkind = \"dir\"\nsecret = true")).contains("secret"));
        let ok = |t: &str| parse_manifest(&extra(t), "x").map(|_| ()).unwrap();
        ok("type = \"path\"\nkind = \"dir\"");
        ok("type = \"enum\"\nmulti = true\noptions = [{ value = \"a\", label = \"A\" }]");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn required_setting_gates_and_values_expand_to_one_arg() {
        let dir = tempfile::tempdir().unwrap();
        let tool = installed(dir.path());
        let h = crate::testing::TestHarness::new(vec![tool]);
        assert!(!h.available("text.ext_say"));
        let registry = h.engine.registry();
        let info = h.engine.info(registry.get("text.ext_say").unwrap().spec());
        assert_eq!(
            info.availability.reason.as_deref(),
            Some("Set up Say in Settings")
        );
        assert_eq!(info.availability.unset_settings, ["queue"]);
        let err = h
            .run("text.ext_say", serde_json::json!({}))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "not_configured");
        assert!(err.to_string().contains("Set up Say in Settings"));

        let store = SettingsStore::for_extensions(dir.path());
        let decls = parse_manifest(S, "x").unwrap().spec.settings;
        let set = |v: serde_json::Value| {
            store.set(
                "text.ext_say",
                &decls,
                v.as_object().unwrap(),
                &FsPolicy::unrestricted(),
            )
        };
        set(serde_json::json!({"queue": "a b; $(id)", "loud": "true"})).unwrap();
        assert!(h.available("text.ext_say"));
        let out = h
            .run("text.ext_say", serde_json::json!({"word": "w"}))
            .await
            .unwrap();
        assert_eq!(out.text.as_deref(), Some("hi --to=a b; $(id) LOUD w\n"));
        assert!(set(serde_json::json!({"nope": 1})).is_err());
        assert!(set(serde_json::json!({"loud": "maybe"})).is_err());
        // Clearing a required setting makes the tool unavailable again.
        set(serde_json::json!({"queue": null})).unwrap();
        assert!(!h.available("text.ext_say"));
    }

    #[test]
    fn settings_live_outside_the_manifest_and_secrets_are_hidden() {
        let dir = tempfile::tempdir().unwrap();
        installed(dir.path());
        let store = SettingsStore::for_extensions(dir.path());
        let decls = parse_manifest(S, "x").unwrap().spec.settings;
        store
            .set(
                "text.ext_say",
                &decls,
                serde_json::json!({"queue": "q1", "token": "s3cret"})
                    .as_object()
                    .unwrap(),
                &FsPolicy::unrestricted(),
            )
            .unwrap();
        // The manifest is untouched, so it stays trusted.
        assert_eq!(
            std::fs::read_to_string(dir.path().join("say.toml")).unwrap(),
            S
        );
        let (tools, st) = load_extensions(dir.path(), false);
        assert_eq!(tools.len(), 1);
        assert_eq!(st.len(), 1, "settings files are not manifests");
        assert_eq!(store.values("text.ext_say")["token"], "s3cret");
        let plain = std::fs::read_to_string(dir.path().join("settings/text.ext_say.toml")).unwrap();
        assert!(!plain.contains("s3cret"));
        let view = serde_json::to_string(&store.view("text.ext_say", &decls)).unwrap();
        assert!(!view.contains("s3cret"), "{view}");
        let token = store
            .view("text.ext_say", &decls)
            .into_iter()
            .find(|v| v.spec.name == "token")
            .unwrap();
        assert!(token.set && token.secret && token.value.is_none());
        // A different manifest reusing the id cannot unmask a stored secret.
        let other = store.view("text.ext_say", &[ParamSpec::text("token")]);
        assert!(other[0].secret && other[0].value.is_none());
        // A replacement saved under a plain declaration stays secret until cleared.
        let plain_token = [ParamSpec::text("token")];
        let set = |decls: &[ParamSpec], v: serde_json::Value| {
            store
                .set(
                    "text.ext_say",
                    decls,
                    v.as_object().unwrap(),
                    &FsPolicy::unrestricted(),
                )
                .unwrap()
        };
        let read = |rel: &str| {
            std::fs::read_to_string(dir.path().join("settings").join(rel)).unwrap_or_default()
        };
        set(&plain_token, serde_json::json!({"token": "n3w"}));
        assert!(read("secrets/text.ext_say.toml").contains("n3w"));
        assert!(!read("text.ext_say.toml").contains("n3w"));
        let view = store.view("text.ext_say", &plain_token);
        assert!(view[0].secret && view[0].value.is_none());
        set(&plain_token, serde_json::json!({"token": null}));
        assert!(!store.values("text.ext_say").contains_key("token"));
        // A plain value saved under a secret declaration moves to the secrets file.
        set(&plain_token, serde_json::json!({"token": "pl41n"}));
        assert!(read("text.ext_say.toml").contains("pl41n"));
        set(&decls, serde_json::json!({"token": "m0ved"}));
        assert!(read("secrets/text.ext_say.toml").contains("m0ved"));
        assert!(!read("text.ext_say.toml").contains("token"));
        store
            .set(
                "text.ext_say",
                &decls,
                serde_json::json!({"token": "s3cret"}).as_object().unwrap(),
                &FsPolicy::unrestricted(),
            )
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("settings/secrets/text.ext_say.toml"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0);
        }
        assert!(store
            .set(
                "../x",
                &decls,
                &Default::default(),
                &FsPolicy::unrestricted()
            )
            .is_err());
    }

    #[tokio::test]
    async fn two_installations_hold_different_settings() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (ta, tb) = (installed(a.path()), installed(b.path()));
        let decls = parse_manifest(S, "x").unwrap().spec.settings;
        for (dir, q) in [(&a, "first"), (&b, "second")] {
            SettingsStore::for_extensions(dir.path())
                .set(
                    "text.ext_say",
                    &decls,
                    serde_json::json!({"queue": q}).as_object().unwrap(),
                    &FsPolicy::unrestricted(),
                )
                .unwrap();
        }
        let ha = crate::testing::TestHarness::new(vec![ta]);
        let hb = crate::testing::TestHarness::new(vec![tb]);
        let ra = ha.run("text.ext_say", serde_json::json!({})).await.unwrap();
        let rb = hb.run("text.ext_say", serde_json::json!({})).await.unwrap();
        assert_eq!(ra.text.as_deref(), Some("hi --to=first x\n"));
        assert_eq!(rb.text.as_deref(), Some("hi --to=second x\n"));
    }

    fn run_req<'a>(
        id: &'a str,
        resolver: &'a crate::params::LocalFileResolver,
        out_dir: PathBuf,
    ) -> crate::engine::RunRequest<'a> {
        std::fs::create_dir_all(&out_dir).unwrap();
        crate::engine::RunRequest {
            tool_id: id,
            params: Default::default(),
            resolver,
            out_dir,
            permissions: crate::policy::PermissionSet::all(),
            authorize: None,
            progress: None,
            cancel: Default::default(),
            timeout: None,
            fs: None,
        }
    }

    /// An engine with `tool` whose host filesystem is limited to `roots`,
    /// optionally inside bubblewrap.
    fn rooted_engine(
        tool: ExternalTool,
        roots: Vec<PathBuf>,
        sandbox: bool,
        tmp: &Path,
    ) -> crate::engine::Engine {
        let mut reg = crate::registry::Registry::new();
        reg.register_all(vec![Arc::new(tool) as Arc<dyn Tool>]);
        let mut cfg = crate::engine::EngineConfig::local(crate::tool::Environment::Cli);
        cfg.temp_root = tmp.join("tmp");
        cfg.fs = FsPolicy::roots(roots);
        if sandbox {
            cfg.limits.sandbox = crate::policy::SandboxMode::Bwrap;
        }
        crate::engine::Engine::new(reg, cfg, vec![])
    }

    #[test]
    fn command_env_names_and_placeholders_are_checked() {
        let m = |env: &str| {
            format!(
                "[tool]\nid = \"text.ext_env\"\nname = \"Env\"\ncategory = \"text\"\n\
                 [command]\nprogram = \"echo\"\nargs = []\nenv = {{ {env} }}\n\
                 [output]\nstdout = \"text/plain\"\n\
                 [[settings]]\nname = \"key\"\ntype = \"text\"\nsecret = true\n"
            )
        };
        assert!(parse_manifest(&m("API_KEY = \"{settings.key}\""), "x").is_ok());
        for bad in [
            "PATH = \"{settings.key}\"",
            "LD_PRELOAD = \"x\"",
            "HOME = \"x\"",
            "OMP_THREAD_LIMIT = \"64\"",
            "UserProfile = \"x\"",
            "LC_ALL = \"x\"",
            "\"1X\" = \"x\"",
            "\"A-B\" = \"x\"",
            "API_KEY = \"{settings.nope}\"",
        ] {
            assert!(parse_manifest(&m(bad), "x").is_err(), "{bad}");
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn secret_settings_reach_the_program_through_env_not_argv() {
        let m = |program: &str, args: &str| {
            format!(
                "[tool]\nid = \"text.ext_env\"\nname = \"Env\"\ncategory = \"text\"\n\
                 [command]\nprogram = \"{program}\"\nargs = [{args}]\n\
                 env = {{ API_KEY = \"{{settings.key}}\" }}\n\
                 [output]\nstdout = \"text/plain\"\n\
                 [[settings]]\nname = \"key\"\ntype = \"text\"\nsecret = true\nrequired = true\n"
            )
        };
        let values = serde_json::json!({"key": "s3cret-k3y"});
        let values = values.as_object().unwrap();
        let printenv = parse_manifest(&m("printenv", "\"API_KEY\""), "x")
            .unwrap()
            .with_setting_values(values)
            .unwrap();
        let h = crate::testing::TestHarness::new(vec![Arc::new(printenv)]);
        let out = h.run("text.ext_env", serde_json::json!({})).await.unwrap();
        assert_eq!(out.text.as_deref(), Some("s3cret-k3y\n"));
        // The same manifest's argv, read back by the program itself.
        let cat = parse_manifest(&m("cat", "\"/proc/self/cmdline\""), "x")
            .unwrap()
            .with_setting_values(values)
            .unwrap();
        let h = crate::testing::TestHarness::new(vec![Arc::new(cat)]);
        let out = h.run("text.ext_env", serde_json::json!({})).await.unwrap();
        let argv = out.text.unwrap();
        assert!(argv.contains("/proc/self/cmdline"), "{argv:?}");
        assert!(!argv.contains("s3cret"), "{argv:?}");
    }

    #[test]
    fn stored_choices_follow_the_manifest() {
        let decls = |options: &str| {
            let text = format!(
                "[tool]\nid = \"text.ext_tags\"\nname = \"Tags\"\ncategory = \"text\"\n\
                 [command]\nprogram = \"echo\"\nargs = []\n[output]\nstdout = \"text/plain\"\n\
                 [[settings]]\nname = \"tags\"\ntype = \"enum\"\nmulti = true\ndefault = [\"red\"]\n\
                 options = [{options}]\n\
                 [[settings]]\nname = \"one\"\ntype = \"enum\"\noptions = [{options}]\n"
            );
            parse_manifest(&text, "x").unwrap().spec.settings
        };
        let all = decls(r#"{ value = "red", label = "Red" }, { value = "blue", label = "Blue" }"#);
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::for_extensions(dir.path());
        let set = |d: &[ParamSpec], v: serde_json::Value| {
            store
                .set(
                    "text.ext_tags",
                    d,
                    v.as_object().unwrap(),
                    &FsPolicy::unrestricted(),
                )
                .unwrap()
        };
        // An empty selection stays empty instead of falling back to the default.
        set(&all, serde_json::json!({"tags": []}));
        let v = store.view("text.ext_tags", &all);
        assert_eq!(v[0].value, Some(serde_json::json!([])));
        assert!(!v[0].set);
        set(
            &all,
            serde_json::json!({"tags": ["red", "blue"], "one": "blue"}),
        );
        // Choices a manifest update removed are dropped.
        let fewer = decls(r#"{ value = "red", label = "Red" }"#);
        let v = store.view("text.ext_tags", &fewer);
        assert_eq!(v[0].value, Some(serde_json::json!(["red"])));
        assert_eq!(v[1].value, None);
        assert!(!v[1].set);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn multi_choice_settings_expand_to_one_argument() {
        let text = r#"
[tool]
id = "text.ext_tags"
name = "Tags"
category = "text"
[command]
program = "printf"
args = ["[%s]", { when = "settings.tags", args = ["{settings.tags}"] }]
[output]
stdout = "text/plain"
[[settings]]
name = "tags"
type = "enum"
multi = true
options = [{ value = "red", label = "Red" }, { value = "green", label = "Green" }, { value = "blue", label = "Blue" }]
"#;
        let decls = parse_manifest(text, "x").unwrap().spec.settings;
        assert!(matches!(decls[0].kind, ParamKind::Enum { multi: true, .. }));
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::for_extensions(dir.path());
        let set = |v: serde_json::Value| {
            store.set(
                "text.ext_tags",
                &decls,
                v.as_object().unwrap(),
                &FsPolicy::unrestricted(),
            )
        };
        set(serde_json::json!({"tags": ["red", "blue"]})).unwrap();
        assert_eq!(
            store.view("text.ext_tags", &decls)[0].value,
            Some(serde_json::json!(["red", "blue"]))
        );
        assert!(set(serde_json::json!({"tags": ["red", "pink"]})).is_err());
        let run = || async {
            let tool = parse_manifest(text, "x")
                .unwrap()
                .with_settings_store(store.clone());
            let h = crate::testing::TestHarness::new(vec![Arc::new(tool)]);
            let out = h.run("text.ext_tags", serde_json::json!({})).await.unwrap();
            out.text.unwrap()
        };
        // printf repeats its format per argument: one bracket pair, one argument.
        assert_eq!(run().await, "[red,blue]");
        // No choices clears the setting and drops its argument group.
        set(serde_json::json!({"tags": []})).unwrap();
        assert!(!store.values("text.ext_tags").contains_key("tags"));
        assert_eq!(run().await, "[]");
    }

    const FOLDER: &str = r#"
[tool]
id = "text.ext_folder"
name = "Folder"
category = "text"
[command]
program = "cat"
args = ["{settings.folder}/note.txt"]
[output]
stdout = "text/plain"
[[settings]]
name = "folder"
type = "path"
kind = "dir"
required = true
"#;

    #[test]
    fn path_settings_must_lie_within_the_roots_when_saved() {
        let tmp = tempfile::tempdir().unwrap();
        let (inside, outside) = (tmp.path().join("in"), tmp.path().join("out"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let tool = parse_manifest(FOLDER, "x").unwrap();
        assert!(tool.spec.permissions.contains(&Permission::HostFsRead));
        let decls = tool.spec.settings;
        let store = SettingsStore::for_extensions(&tmp.path().join("ext"));
        let fs = FsPolicy::roots(vec![inside.clone()]);
        let set = |p: &Path, fs: &FsPolicy| {
            store.set(
                "text.ext_folder",
                &decls,
                serde_json::json!({"folder": p}).as_object().unwrap(),
                fs,
            )
        };
        let err = set(&outside, &fs).unwrap_err();
        assert_eq!(err.code(), "permission_denied", "{err}");
        assert!(set(&outside, &FsPolicy::deny_all()).is_err());
        assert!(set(&inside.join("missing"), &fs).is_err());
        set(&inside, &fs).unwrap();
        assert_eq!(
            store.values("text.ext_folder")["folder"],
            serde_json::json!(std::fs::canonicalize(&inside).unwrap())
        );
        // Files, json and http requests still cannot take one.
        let file = FOLDER.replace("type = \"path\"\nkind = \"dir\"", "type = \"file\"");
        assert!(parse_manifest(&file, "x").is_err());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn path_settings_are_rechecked_at_run_time_and_mounted_in_the_sandbox() {
        let tmp = tempfile::tempdir().unwrap();
        let (inside, outside) = (tmp.path().join("in"), tmp.path().join("out"));
        for d in [&inside, &outside] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("note.txt"), format!("from {}", d.display())).unwrap();
        }
        let resolver = crate::params::LocalFileResolver::unrestricted();
        let with = |p: &Path| {
            parse_manifest(FOLDER, "x")
                .unwrap()
                .with_setting_values(serde_json::json!({"folder": p}).as_object().unwrap())
                .unwrap()
        };
        // Saved before the roots changed: refused, the program never runs.
        let e = rooted_engine(with(&outside), vec![inside.clone()], false, tmp.path());
        let err = e
            .run(run_req("text.ext_folder", &resolver, tmp.path().join("o1")))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "not_configured", "{err}");
        assert!(err.to_string().contains("folder"), "{err}");

        let bwrap_works = std::process::Command::new("bwrap")
            .args([
                "--ro-bind",
                "/",
                "/",
                "--dev",
                "/dev",
                "--proc",
                "/proc",
                "true",
            ])
            .status()
            .is_ok_and(|s| s.success());
        if !bwrap_works {
            eprintln!("skipping the sandbox half: bubblewrap is unavailable");
            return;
        }
        let e = rooted_engine(with(&inside), vec![inside.clone()], true, tmp.path());
        let (out, _) = e
            .run(run_req("text.ext_folder", &resolver, tmp.path().join("o2")))
            .await
            .unwrap();
        assert_eq!(
            out.text.as_deref(),
            Some(format!("from {}", inside.display()).as_str())
        );
    }
}

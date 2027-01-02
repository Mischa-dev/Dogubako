//! The tool execution interface.

#[cfg(not(target_os = "wasi"))]
use crate::deps::DepRegistry;
use crate::error::{ToolError, ToolResult};
#[cfg(not(target_os = "wasi"))]
use crate::models::ModelRegistry;
use crate::params::Params;
use crate::policy::{sanitize_filename, ExecLimits};
#[cfg(not(target_os = "wasi"))]
use crate::policy::{FsPolicy, NetPolicy, PermissionSet};
#[cfg(not(target_os = "wasi"))]
use crate::process::Exec;
#[cfg(not(target_os = "wasi"))]
use crate::spec::Permission;
use crate::spec::ToolSpec;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
#[cfg(not(target_os = "wasi"))]
use tokio_util::sync::CancellationToken;

/// Where the engine is running. Tools may adapt (e.g. system tools note
/// they report the *server's* hardware when hosted).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    Desktop,
    Cli,
    Server,
    Mcp,
}

/// Every tool implements this.
#[async_trait::async_trait]
pub trait Tool: Send + Sync + 'static {
    fn spec(&self) -> &ToolSpec;
    async fn run(&self, ctx: ToolContext, params: Params) -> ToolResult<ToolOutput>;
    /// Quick checks of the chosen inputs (e.g. probing a file) that UIs run
    /// before Run, for problems the spec alone cannot express. Tools that
    /// override this set [`ToolSpec::prechecks`].
    async fn check(&self, _ctx: ToolContext, _params: Params) -> ToolResult<()> {
        Ok(())
    }
    /// Identifies this version of the tool's code or manifest, so a registry
    /// reload can tell a changed tool from an unchanged one. `None` falls back
    /// to a hash of the spec.
    fn fingerprint(&self) -> Option<String> {
        None
    }

    /// Required settings ([`ToolSpec::settings`]) that have no value yet.
    fn unset_settings(&self) -> Vec<String> {
        vec![]
    }

    /// Whether a run needs the spec's external programs (false for a test
    /// run that replays recorded program output).
    fn runs_programs(&self) -> bool {
        true
    }

    /// The spec of a retired tool this one now runs as a task (see
    /// [`crate::merged`]), so interfaces can keep offering it as it was: the
    /// CLI keeps the retired command's options.
    fn retired_spec(&self, _id: &str) -> Option<&ToolSpec> {
        None
    }

    /// The spec a call with these (raw) params is authorized as: a merged
    /// tool answers with the spec of the task it would run, so permission
    /// rules keep their meaning for each task.
    fn spec_for(&self, _params: &serde_json::Map<String, serde_json::Value>) -> &ToolSpec {
        self.spec()
    }

    /// The specs of the tasks a merged tool runs (empty for other tools), so
    /// a listing can show it to anyone granted one of its tasks.
    fn task_specs(&self) -> Vec<&ToolSpec> {
        vec![]
    }
}

/// An output file produced by a tool.
#[derive(Debug, Clone, Serialize)]
pub struct Artifact {
    /// Absolute path inside the run's output directory.
    pub path: PathBuf,
    /// File name presented to users.
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// Optional short label ("compressed", "page 3", "preview").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Path with folders ("docs/a.txt") for saving the whole result set with
    /// its structure; `path` itself is flat inside the run directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rel_path: Option<String>,
}

/// Result of a tool run.
#[derive(Debug, Clone, Serialize, Default)]
pub struct ToolOutput {
    /// Primary textual result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// MIME type of `text` (text/plain, application/json, text/markdown...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_mime: Option<String>,
    /// Structured result.
    pub data: Value,
    pub artifacts: Vec<Artifact>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl ToolOutput {
    pub fn new() -> Self {
        ToolOutput {
            data: Value::Null,
            ..Default::default()
        }
    }
    pub fn text(s: impl Into<String>) -> Self {
        ToolOutput {
            text: Some(s.into()),
            text_mime: Some("text/plain".into()),
            data: Value::Null,
            ..Default::default()
        }
    }
    pub fn text_as(s: impl Into<String>, mime: &str) -> Self {
        ToolOutput {
            text: Some(s.into()),
            text_mime: Some(mime.into()),
            data: Value::Null,
            ..Default::default()
        }
    }
    pub fn data(v: Value) -> Self {
        ToolOutput {
            data: v,
            ..Default::default()
        }
    }
    pub fn files(a: Vec<Artifact>) -> Self {
        ToolOutput {
            data: Value::Null,
            artifacts: a,
            ..Default::default()
        }
    }
    pub fn with_text(mut self, s: impl Into<String>, mime: &str) -> Self {
        self.text = Some(s.into());
        self.text_mime = Some(mime.into());
        self
    }
    pub fn with_data(mut self, v: Value) -> Self {
        self.data = v;
        self
    }
    pub fn with_artifact(mut self, a: Artifact) -> Self {
        self.artifacts.push(a);
        self
    }
    pub fn with_artifacts(mut self, a: Vec<Artifact>) -> Self {
        self.artifacts.extend(a);
        self
    }
    pub fn warn(mut self, w: impl Into<String>) -> Self {
        self.warnings.push(w.into());
        self
    }
}

pub type ProgressFn = Arc<dyn Fn(ProgressEvent) + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
pub struct ProgressEvent {
    /// 0.0 ..= 1.0 when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fraction: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[cfg(not(target_os = "wasi"))]
pub(crate) struct CtxInner {
    pub work_dir: PathBuf,
    pub out_dir: PathBuf,
    pub models_dir: PathBuf,
    pub cancel: CancellationToken,
    pub progress: Option<ProgressFn>,
    pub deps: Arc<DepRegistry>,
    pub models: Arc<ModelRegistry>,
    pub limits: ExecLimits,
    pub fs: FsPolicy,
    pub net: NetPolicy,
    pub env: Environment,
    pub permissions: PermissionSet,
    pub input_paths: Vec<PathBuf>,
    pub used_names: Mutex<HashSet<String>>,
    pub worker_exe: Option<PathBuf>,
    /// Blocking workers started through [`ToolContext::blocking`]. They
    /// cannot be aborted, so the engine waits for them after interrupting a
    /// tool (async work and child processes stop when the run is dropped).
    pub blocking: tokio_util::task::TaskTracker,
}

// WASI only sees the current job's isolated virtual filesystem. The browser
// cancels an in-process computation by terminating its dedicated worker.
#[cfg(target_os = "wasi")]
pub(crate) struct CtxInner {
    work_dir: PathBuf,
    out_dir: PathBuf,
    used_names: Mutex<HashSet<String>>,
    limits: ExecLimits,
    progress: Option<ProgressFn>,
}

#[cfg(target_os = "wasi")]
impl ToolContext {
    pub fn browser(work_dir: PathBuf, out_dir: PathBuf, progress: ProgressFn) -> Self {
        Self {
            inner: Arc::new(CtxInner {
                work_dir,
                out_dir,
                used_names: Mutex::default(),
                limits: ExecLimits {
                    max_extract_bytes: 128 * 1024 * 1024,
                    max_extract_entries: 4096,
                    max_image_pixels: 32_000_000,
                    ..ExecLimits::default()
                },
                progress: Some(progress),
            }),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        false
    }

    pub async fn blocking<T>(&self, work: impl FnOnce() -> ToolResult<T>) -> ToolResult<T> {
        work()
    }
}

/// Per-run execution context. Cheap to clone.
#[derive(Clone)]
pub struct ToolContext {
    pub(crate) inner: Arc<CtxInner>,
}

impl ToolContext {
    pub fn work_dir(&self) -> &Path {
        &self.inner.work_dir
    }
    pub fn out_dir(&self) -> &Path {
        &self.inner.out_dir
    }
}

#[cfg(not(target_os = "wasi"))]
impl ToolContext {
    pub fn models_dir(&self) -> &Path {
        &self.inner.models_dir
    }
    pub fn deps(&self) -> &DepRegistry {
        &self.inner.deps
    }
    pub fn models(&self) -> &ModelRegistry {
        &self.inner.models
    }
}

impl ToolContext {
    pub fn limits(&self) -> &ExecLimits {
        &self.inner.limits
    }
}

#[cfg(not(target_os = "wasi"))]
impl ToolContext {
    pub fn fs_policy(&self) -> &FsPolicy {
        &self.inner.fs
    }
    pub fn net_policy(&self) -> &NetPolicy {
        &self.inner.net
    }
    pub fn environment(&self) -> Environment {
        self.inner.env
    }
    pub fn has_permission(&self, p: Permission) -> bool {
        self.inner.permissions.has(p)
    }
    pub(crate) fn input_paths(&self) -> &[PathBuf] {
        &self.inner.input_paths
    }
    pub fn cancel_token(&self) -> CancellationToken {
        self.inner.cancel.clone()
    }
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancel.is_cancelled()
    }
}

impl ToolContext {
    pub fn check_cancelled(&self) -> ToolResult<()> {
        if self.is_cancelled() {
            Err(ToolError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Report progress (fraction 0..=1).
    pub fn progress(&self, fraction: f32, message: impl Into<String>) {
        if let Some(p) = &self.inner.progress {
            let m: String = message.into();
            p(ProgressEvent {
                fraction: Some(fraction.clamp(0.0, 1.0)),
                message: if m.is_empty() { None } else { Some(m) },
            });
        }
    }

    /// Report a status message without a fraction.
    pub fn message(&self, message: impl Into<String>) {
        if let Some(p) = &self.inner.progress {
            p(ProgressEvent {
                fraction: None,
                message: Some(message.into()),
            });
        }
    }

    /// A unique, sanitized path in the output directory for `name`.
    pub fn output_path(&self, name: &str) -> PathBuf {
        let clean = sanitize_filename(name);
        let mut used = self.inner.used_names.lock().unwrap();
        let p = Path::new(&clean);
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        let ext = p
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let mut candidate = clean.clone();
        let mut i = 2;
        while used.contains(&candidate.to_lowercase())
            || self.inner.out_dir.join(&candidate).exists()
        {
            candidate = format!("{stem}-{i}{ext}");
            i += 1;
        }
        used.insert(candidate.to_lowercase());
        self.inner.out_dir.join(candidate)
    }

    /// A path in the private scratch directory.
    pub fn temp_path(&self, name: &str) -> PathBuf {
        self.inner.work_dir.join(sanitize_filename(name))
    }

    /// Create a scratch subdirectory.
    pub fn temp_dir(&self, name: &str) -> ToolResult<PathBuf> {
        let d = self.temp_path(name);
        std::fs::create_dir_all(&d)?;
        Ok(d)
    }

    /// Describe a produced file as an artifact.
    pub fn artifact(&self, path: impl AsRef<Path>) -> ToolResult<Artifact> {
        let path = path.as_ref();
        let meta = std::fs::metadata(path).map_err(|e| {
            ToolError::failed(format!("output file missing ({}): {e}", path.display()))
        })?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "output".into());
        Ok(Artifact {
            path: path.to_path_buf(),
            mime: crate::util::mime_for_path(path),
            name,
            size: meta.len(),
            label: None,
            rel_path: None,
        })
    }

    pub fn artifact_labeled(&self, path: impl AsRef<Path>, label: &str) -> ToolResult<Artifact> {
        let mut a = self.artifact(path)?;
        a.label = Some(label.to_string());
        Ok(a)
    }

    /// Write bytes to an output file and return the artifact.
    pub fn write_output(&self, name: &str, bytes: &[u8]) -> ToolResult<Artifact> {
        let p = self.output_path(name);
        std::fs::write(&p, bytes)?;
        self.artifact(&p)
    }
}

#[cfg(not(target_os = "wasi"))]
impl ToolContext {
    /// Start building an external command for a known dependency id.
    pub fn command(&self, dep_id: &str) -> ToolResult<Exec> {
        let status = self.inner.deps.status(dep_id);
        match status.path {
            Some(p) => Ok(Exec::new(self.clone(), p, status.name)),
            None => Err(ToolError::MissingDependency {
                dependency: dep_id.to_string(),
                hint: status.install_hint,
            }),
        }
    }

    /// Command for a specific sibling binary of a dependency (e.g. `pdftotext`
    /// next to `pdftoppm` for Poppler, `ffprobe` next to `ffmpeg`).
    pub fn command_sibling(&self, dep_id: &str, binary: &str) -> ToolResult<Exec> {
        let status = self.inner.deps.status(dep_id);
        if status.path.is_none() {
            return Err(ToolError::MissingDependency {
                dependency: dep_id.to_string(),
                hint: status.install_hint,
            });
        }
        // An app-managed engine's siblings come from the same folder only.
        let system = self.inner.deps.system_lookup_allowed(dep_id);
        let path = self
            .sibling_path(dep_id, binary)
            .or_else(|| system.then(|| self.inner.deps.search(binary)).flatten())
            .ok_or_else(|| ToolError::MissingDependency {
                dependency: binary.to_string(),
                hint: status.install_hint.clone(),
            })?;
        Ok(Exec::new(self.clone(), path, binary.to_string()))
    }

    /// `binary` in the folder the dependency's own binary was found in.
    pub fn sibling_path(&self, dep_id: &str, binary: &str) -> Option<PathBuf> {
        let p = self.inner.deps.path(dep_id)?;
        let exe = if cfg!(windows) {
            format!("{binary}.exe")
        } else {
            binary.to_string()
        };
        p.parent().map(|d| d.join(exe)).filter(|c| c.is_file())
    }

    /// Command for `program` of a dependency: the binary the registry found
    /// when `program` is the dependency id, that binary's own name, or the
    /// main executable a renamed `DOGUBAKO_<ID>_PATH` stands in for;
    /// otherwise the sibling of that name.
    pub fn command_program(&self, dep_id: &str, program: &str) -> ToolResult<Exec> {
        let same = |a: &str, b: &str| {
            if cfg!(windows) {
                a.eq_ignore_ascii_case(b)
            } else {
                a == b
            }
        };
        if let (Some(p), Some(spec)) = (self.inner.deps.path(dep_id), crate::deps::dep_spec(dep_id))
        {
            let file = p
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            let found = if cfg!(windows) && file.to_ascii_lowercase().ends_with(".exe") {
                &file[..file.len() - 4]
            } else {
                &file
            };
            let mut names = spec.binaries.iter().chain(spec.unix_only_binaries);
            let renamed = !names.any(|b| same(b, found));
            let main = spec.binaries.first().is_some_and(|b| same(b, program));
            if same(spec.id, program) || same(found, program) || (renamed && main) {
                return self.command(dep_id);
            }
        }
        self.command_sibling(dep_id, program)
    }

    /// A separate, killable worker process for in-process engines that cannot
    /// observe cancellation (e.g. jq evaluation). `None` when the host binary
    /// does not provide workers (tests, other embedders); callers then run
    /// the work in-process. The worker runs under the same limits, timeout
    /// and cancellation as any other external command.
    pub fn worker(&self, name: &str) -> Option<Exec> {
        let exe = self.inner.worker_exe.clone()?;
        Some(
            Exec::new(self.clone(), exe, format!("dogubako worker {name}"))
                .arg(WORKER_ARG)
                .arg(name),
        )
    }

    /// Command for an arbitrary program path (used by trusted extension manifests).
    pub fn command_path(&self, program: PathBuf, display: &str) -> Exec {
        Exec::new(self.clone(), program, display.to_string())
    }

    /// Run CPU-bound work on the blocking pool.
    pub async fn blocking<T, F>(&self, f: F) -> ToolResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> ToolResult<T> + Send + 'static,
    {
        self.inner
            .blocking
            .spawn_blocking(f)
            .await
            .map_err(|e| ToolError::failed(format!("worker panicked: {e}")))?
    }

    /// HTTP client that enforces the network policy (SSRF guard).
    pub fn http_client(&self) -> ToolResult<reqwest::Client> {
        if !self.has_permission(Permission::Network) {
            return Err(ToolError::denied("network access was not granted"));
        }
        crate::net::guarded_client(self.inner.net.clone())
    }
}

/// Builder for contexts (used by the engine and by tests).
#[cfg(not(target_os = "wasi"))]
pub struct ContextBuilder {
    pub work_dir: PathBuf,
    pub out_dir: PathBuf,
    pub models_dir: PathBuf,
    pub cancel: CancellationToken,
    pub progress: Option<ProgressFn>,
    pub deps: Arc<DepRegistry>,
    pub models: Arc<ModelRegistry>,
    pub limits: ExecLimits,
    pub fs: FsPolicy,
    pub net: NetPolicy,
    pub env: Environment,
    pub permissions: PermissionSet,
    pub input_paths: Vec<PathBuf>,
    pub worker_exe: Option<PathBuf>,
}

/// First argument that makes a host binary act as a tool worker.
pub const WORKER_ARG: &str = "__dogubako-worker";

#[cfg(not(target_os = "wasi"))]
impl ContextBuilder {
    pub fn build(self) -> ToolContext {
        ToolContext {
            inner: Arc::new(CtxInner {
                work_dir: self.work_dir,
                out_dir: self.out_dir,
                models_dir: self.models_dir,
                cancel: self.cancel,
                progress: self.progress,
                deps: self.deps,
                models: self.models,
                limits: self.limits,
                fs: self.fs,
                net: self.net,
                env: self.env,
                permissions: self.permissions,
                input_paths: self.input_paths,
                used_names: Mutex::new(HashSet::new()),
                worker_exe: self.worker_exe,
                blocking: tokio_util::task::TaskTracker::new(),
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// Closure-based tools, so most tools are a spec + a function.

type SyncFn = dyn Fn(&ToolContext, &Params) -> ToolResult<ToolOutput> + Send + Sync;
type AsyncFn = dyn Fn(ToolContext, Params) -> Pin<Box<dyn Future<Output = ToolResult<ToolOutput>> + Send>>
    + Send
    + Sync;
type CheckFn = dyn Fn(ToolContext, Params) -> Pin<Box<dyn Future<Output = ToolResult<()>> + Send>>
    + Send
    + Sync;

/// A tool whose body is a synchronous function, run on the blocking pool.
pub struct SyncTool {
    spec: ToolSpec,
    f: Arc<SyncFn>,
}

#[async_trait::async_trait]
impl Tool for SyncTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    async fn run(&self, ctx: ToolContext, params: Params) -> ToolResult<ToolOutput> {
        let f = self.f.clone();
        let c = ctx.clone();
        ctx.blocking(move || f(&c, &params)).await
    }
}

/// A tool whose body is an async function.
pub struct AsyncTool {
    spec: ToolSpec,
    f: Box<AsyncFn>,
    check: Option<Box<CheckFn>>,
}

#[async_trait::async_trait]
impl Tool for AsyncTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    async fn run(&self, ctx: ToolContext, params: Params) -> ToolResult<ToolOutput> {
        (self.f)(ctx, params).await
    }
    async fn check(&self, ctx: ToolContext, params: Params) -> ToolResult<()> {
        match &self.check {
            Some(c) => c(ctx, params).await,
            None => Ok(()),
        }
    }
}

/// Create a tool from a synchronous function.
pub fn sync_tool<F>(spec: ToolSpec, f: F) -> Arc<dyn Tool>
where
    F: Fn(&ToolContext, &Params) -> ToolResult<ToolOutput> + Send + Sync + 'static,
{
    Arc::new(SyncTool {
        spec,
        f: Arc::new(f),
    })
}

/// Create a tool from an async function.
pub fn async_tool<F, Fut>(spec: ToolSpec, f: F) -> Arc<dyn Tool>
where
    F: Fn(ToolContext, Params) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ToolResult<ToolOutput>> + Send + 'static,
{
    Arc::new(AsyncTool {
        spec,
        f: Box::new(move |c, p| Box::pin(f(c, p))),
        check: None,
    })
}

/// Create a tool from an async function plus a pre-run `check` of its
/// inputs, which UIs call before Run (the tool should repeat it in `f`).
pub fn checked_tool<C, CFut, F, Fut>(mut spec: ToolSpec, check: C, f: F) -> Arc<dyn Tool>
where
    C: Fn(ToolContext, Params) -> CFut + Send + Sync + 'static,
    CFut: Future<Output = ToolResult<()>> + Send + 'static,
    F: Fn(ToolContext, Params) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ToolResult<ToolOutput>> + Send + 'static,
{
    spec.prechecks = true;
    Arc::new(AsyncTool {
        spec,
        f: Box::new(move |c, p| Box::pin(f(c, p))),
        check: Some(Box::new(move |c, p| Box::pin(check(c, p)))),
    })
}

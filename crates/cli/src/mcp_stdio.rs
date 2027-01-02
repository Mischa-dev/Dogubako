//! MCP over stdio for local agents. File parameters take local paths;
//! outputs are written to an output directory and returned as paths and
//! `dogubako://files/<id>` resources.

use crate::render::Out;
use clap::ArgMatches;
use dogubako_core::engine::{Engine, RunRequest, ToolInfo};
use dogubako_core::error::{ToolError, ToolResult};
use dogubako_core::extensions::ExtensionReport;
use dogubako_core::params::{FileResolver, InputFile, LocalFileResolver};
use dogubako_core::policy::{FsPolicy, PermissionSet};
use dogubako_core::spec::{Permission, ToolSpec};
use dogubako_core::tool::ProgressFn;
use dogubako_mcp::{
    ArtifactView, DiscoveryMode, ExtensionView, FileView, JobStatus, JobView, McpBackend,
    McpServer, ResultView,
};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

struct LocalBackend {
    engine: Arc<Engine>,
    allow: Vec<String>,
    deny: Vec<String>,
    /// Offer dev-slot tools (`--dev`).
    dev: bool,
    permissions: PermissionSet,
    fs: FsPolicy,
    output_dir: PathBuf,
    jobs: Mutex<HashMap<String, (watch::Sender<JobView>, CancellationToken)>>,
    files: Arc<Mutex<HashMap<String, (FileView, PathBuf)>>>,
}

/// Whether rule `p` names `spec`, by its own id or by a retired id it
/// replaced (`dev.*` still covers `files.hash`). Allow rules skip narrower
/// retired views; deny rules follow every one.
fn matches(p: &str, spec: &ToolSpec, deny: bool) -> bool {
    let names = |id: &str| {
        p == "*"
            || p.strip_suffix(".*")
                .is_some_and(|pre| id.starts_with(&format!("{pre}.")))
            || p == id
    };
    names(&spec.id)
        || (deny && dogubako_core::merged::denies_whole(p, &spec.id))
        || dogubako_core::aliases::retired_for(&spec.id)
            .filter(|old| deny || !dogubako_core::aliases::narrows(old))
            // A merged tool's tasks are checked as their own tools.
            .filter(|old| dogubako_core::merged::retired(old).is_none())
            .any(|old| names(old) || dogubako_core::aliases::mcp_name(old) == p)
}

impl LocalBackend {
    fn ext_dir() -> PathBuf {
        dogubako_core::paths::AppDirs::default_local().extensions
    }

    fn author_allowed(&self) -> Result<(), ToolError> {
        if self.can_author() {
            Ok(())
        } else {
            Err(dogubako_mcp::author_denied())
        }
    }

    fn visible_extensions(&self, id: Option<&str>) -> Vec<ExtensionView> {
        dogubako_mcp::extension_views(&self.engine, id, |st, spec| {
            st.dev || spec.is_some_and(|s| self.permitted(s))
        })
    }
    /// Whether the tool is offered: a merged tool when any of its tasks is
    /// permitted (each as its own tool); runs check the chosen task.
    fn permitted(&self, spec: &ToolSpec) -> bool {
        self.permitted_via(spec, &spec.id)
            || dogubako_core::merged::task_views(spec)
                .iter()
                .any(|v| self.permitted_via(v, &v.id))
    }

    /// A grant for a narrower retired id admits calls by that id, which run
    /// only its own operation (see `aliases::narrow_grant`).
    fn permitted_via(&self, spec: &ToolSpec, requested: &str) -> bool {
        let granted = |s: &ToolSpec| self.allow.iter().any(|p| matches(p, s, false));
        let allowed = granted(spec)
            || dogubako_core::aliases::narrow_grant(requested, &spec.id).is_some_and(|old| {
                let mut narrow = spec.clone();
                narrow.id = old.to_string();
                granted(&narrow)
            });
        (self.dev || self.can_author() || !spec.dev)
            && allowed
            && !self.deny.iter().any(|p| matches(p, spec, true))
            && self.permissions.missing(&spec.permissions).is_empty()
    }
}

/// Accepts local paths, or ids of files produced/uploaded in this session.
struct SessionResolver {
    local: LocalFileResolver,
    files: Arc<Mutex<HashMap<String, (FileView, PathBuf)>>>,
}

impl FileResolver for SessionResolver {
    fn resolve(&self, param: &str, value: &str) -> ToolResult<InputFile> {
        let id = value.trim_start_matches("dogubako://files/");
        if let Some((v, p)) = self.files.lock().unwrap().get(id) {
            return Ok(InputFile {
                path: p.clone(),
                name: v.name.clone(),
            });
        }
        self.local.resolve(param, value)
    }
}

#[async_trait::async_trait]
impl McpBackend for LocalBackend {
    fn tools(&self) -> Vec<ToolInfo> {
        self.engine
            .registry()
            .specs()
            .filter(|s| self.permitted(s))
            .map(|s| self.engine.info(s))
            .collect()
    }

    fn not_installed(&self, name: &str) -> Option<ToolError> {
        self.engine.not_installed(name)
    }
    async fn available_tools(&self) -> Vec<dogubako_core::store::AvailableTool> {
        use dogubako_core::store;
        let index = match store::local_url() {
            Some(u) => store::index_for_search(&u, &Self::ext_dir(), &self.engine.config.net).await,
            None => None,
        };
        store::available(&self.engine, index.as_ref(), |s| self.permitted(s))
    }
    fn file_mode(&self) -> &'static str {
        "path"
    }

    fn can_author(&self) -> bool {
        self.permissions.has(Permission::ExtensionsAuthor)
    }

    async fn extension_install(
        &self,
        manifest: &str,
        replace: bool,
    ) -> Result<ExtensionReport, ToolError> {
        use dogubako_core::extensions as ext;
        self.author_allowed()?;
        if let Ok(tool) = dogubako_core::manifest::parse_manifest(manifest, "dev") {
            let mut spec = dogubako_core::tool::Tool::spec(&tool).clone();
            spec.dev = true;
            if !self.permitted(&spec) {
                return Err(ToolError::denied(format!(
                    "'{}' or its permissions are not permitted for this MCP server",
                    spec.id
                )));
            }
        }
        ext::install_dev(
            &self.engine,
            &Self::ext_dir(),
            manifest,
            dogubako_core::manifest::LOCAL_AUTHOR,
            ext::InstallOptions { replace },
        )
        .await
    }

    async fn extension_test(&self, id: &str) -> Result<ExtensionReport, ToolError> {
        self.author_allowed()?;
        if self.visible_extensions(Some(id)).is_empty() {
            return Err(ToolError::NotFound {
                id: format!("{id} (no extension you can see)"),
            });
        }
        dogubako_core::extensions::test(&self.engine, &Self::ext_dir(), id).await
    }

    async fn extension_status(&self, id: Option<&str>) -> Result<Vec<ExtensionView>, ToolError> {
        self.author_allowed()?;
        Ok(self.visible_extensions(id))
    }

    async fn store_install(
        &self,
        id: &str,
        pin: &dogubako_core::store::Pin,
    ) -> Result<ExtensionReport, ToolError> {
        use dogubako_core::store;
        self.author_allowed()?;
        let url = store::local_url().ok_or_else(store::disabled_error)?;
        let dir = Self::ext_dir();
        let index = store::load_index(&url, &dir, &self.engine.config.net).await?;
        // Checked against the fetched manifest, not the index's summary.
        store::install_if(&self.engine, &dir, &index, id, pin, &|spec| {
            if self.permitted(spec) {
                Ok(())
            } else {
                Err(ToolError::denied(format!(
                    "'{id}' or its permissions are not permitted for this MCP server"
                )))
            }
        })
        .await
    }

    async fn run_tool(
        &self,
        tool_id: &str,
        args: Map<String, Value>,
        progress: Option<ProgressFn>,
        wait: Duration,
    ) -> Result<JobView, ToolError> {
        let tool = self.engine.find(tool_id)?;
        let spec = tool.spec().clone();
        // A merged tool is authorized as the task the call runs.
        let mut raw = args.clone();
        if spec.id != tool_id {
            dogubako_core::aliases::apply(tool_id, &mut raw);
        }
        if !self.permitted_via(tool.spec_for(&raw), tool_id) {
            return Err(ToolError::denied(format!(
                "'{}' is not permitted for this MCP server",
                spec.id
            )));
        }
        let id = format!("j_{}", dogubako_core::util::random_id(8));
        let view = JobView {
            id: id.clone(),
            tool_id: spec.id.clone(),
            status: JobStatus::Running,
            progress: None,
            message: None,
            result: None,
            error: None,
            created_at: now(),
            finished_at: None,
            params: Value::Null,
            owner: None,
        };
        let (tx, mut rx) = watch::channel(view);
        let cancel = CancellationToken::new();
        self.jobs
            .lock()
            .unwrap()
            .insert(id.clone(), (tx.clone(), cancel.clone()));
        let engine = self.engine.clone();
        let out_dir = self.output_dir.join(&id);
        let permissions = self.permissions.clone();
        let fs = self.fs.clone();
        let files = self.files.clone();
        let allow = self.allow.clone();
        let deny = self.deny.clone();
        let requested = tool_id.to_string();
        let tx2 = tx.clone();
        tokio::spawn(async move {
            let txp = tx2.clone();
            let progress_fn: ProgressFn =
                Arc::new(move |ev: dogubako_core::tool::ProgressEvent| {
                    txp.send_modify(|v| {
                        if ev.fraction.is_some() {
                            v.progress = ev.fraction;
                        }
                        if ev.message.is_some() {
                            v.message = ev.message.clone();
                        }
                    });
                    if let Some(p) = &progress {
                        p(ev);
                    }
                });
            let resolver = SessionResolver {
                local: LocalFileResolver { policy: fs.clone() },
                files: files.clone(),
            };
            let authorize = move |s: &ToolSpec| {
                let granted = |s: &ToolSpec| allow.iter().any(|p| matches(p, s, false));
                (granted(s)
                    || dogubako_core::aliases::narrow_grant(&requested, &s.id).is_some_and(|old| {
                        let mut narrow = s.clone();
                        narrow.id = old.to_string();
                        granted(&narrow)
                    }))
                    && !deny.iter().any(|p| matches(p, s, true))
            };
            let res = engine
                .run_tool(
                    tool,
                    RunRequest {
                        tool_id: &spec.id,
                        params: args,
                        resolver: &resolver,
                        out_dir,
                        permissions,
                        authorize: Some(&authorize),
                        progress: Some(progress_fn),
                        cancel,
                        timeout: None,
                        fs: Some(fs),
                    },
                )
                .await;
            let mut v = tx2.borrow().clone();
            v.finished_at = Some(now());
            match res {
                Ok((out, stats)) => {
                    let mut arts = vec![];
                    for a in &out.artifacts {
                        let fid = format!("f_{}", dogubako_core::util::random_id(16));
                        let fv = FileView {
                            id: fid.clone(),
                            name: a.name.clone(),
                            mime: a.mime.clone(),
                            size: a.size,
                            created_at: now(),
                            expires_at: None,
                            source: "artifact".into(),
                            job_id: Some(v.id.clone()),
                            url: None,
                        };
                        files
                            .lock()
                            .unwrap()
                            .insert(fid.clone(), (fv, a.path.clone()));
                        arts.push(ArtifactView {
                            id: Some(fid),
                            name: a.name.clone(),
                            mime: a.mime.clone(),
                            size: a.size,
                            label: a.label.clone(),
                            url: None,
                            path: Some(a.path.to_string_lossy().to_string()),
                            rel_path: a.rel_path.clone(),
                        });
                    }
                    v.status = JobStatus::Succeeded;
                    v.progress = Some(1.0);
                    v.result = Some(ResultView {
                        text: out.text,
                        text_mime: out.text_mime,
                        data: out.data,
                        artifacts: arts,
                        warnings: out.warnings,
                        duration_ms: stats.duration_ms,
                    });
                }
                Err(e) => {
                    v.status = if matches!(e, ToolError::Cancelled) {
                        JobStatus::Cancelled
                    } else {
                        JobStatus::Failed
                    };
                    v.error = Some(e);
                }
            }
            tx2.send_replace(v);
        });
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if rx.borrow().status.is_terminal() {
                break;
            }
            match tokio::time::timeout_at(deadline, rx.changed()).await {
                Ok(Ok(())) => continue,
                _ => break,
            }
        }
        let v = rx.borrow().clone();
        Ok(v)
    }

    async fn job(&self, job_id: &str, wait: Duration) -> Result<JobView, ToolError> {
        let mut rx = self
            .jobs
            .lock()
            .unwrap()
            .get(job_id)
            .map(|(tx, _)| tx.subscribe())
            .ok_or_else(|| ToolError::NotFound { id: job_id.into() })?;
        let deadline = tokio::time::Instant::now() + wait;
        while !rx.borrow().status.is_terminal() {
            match tokio::time::timeout_at(deadline, rx.changed()).await {
                Ok(Ok(())) => continue,
                _ => break,
            }
        }
        let v = rx.borrow().clone();
        Ok(v)
    }

    async fn cancel_job(&self, job_id: &str) -> Result<JobView, ToolError> {
        if let Some((_, c)) = self.jobs.lock().unwrap().get(job_id) {
            c.cancel();
        }
        self.job(job_id, Duration::from_secs(5)).await
    }

    async fn upload(&self, name: &str, bytes: Vec<u8>) -> Result<FileView, ToolError> {
        let dir = self.output_dir.join("uploads");
        std::fs::create_dir_all(&dir)?;
        let id = format!("f_{}", dogubako_core::util::random_id(16));
        let clean = dogubako_core::policy::sanitize_filename(name);
        let path = dir.join(format!("{id}-{clean}"));
        std::fs::write(&path, &bytes)?;
        let fv = FileView {
            id: id.clone(),
            name: clean,
            mime: dogubako_core::util::mime_for_path(&path),
            size: bytes.len() as u64,
            created_at: now(),
            expires_at: None,
            source: "upload".into(),
            job_id: None,
            url: None,
        };
        self.files.lock().unwrap().insert(id, (fv.clone(), path));
        Ok(fv)
    }

    async fn list_files(&self) -> Result<Vec<FileView>, ToolError> {
        Ok(self
            .files
            .lock()
            .unwrap()
            .values()
            .map(|(v, _)| v.clone())
            .collect())
    }

    async fn read_file(&self, file_id: &str, max: u64) -> Result<(FileView, Vec<u8>), ToolError> {
        let (v, p) = self
            .files
            .lock()
            .unwrap()
            .get(file_id)
            .cloned()
            .ok_or_else(|| ToolError::NotFound { id: file_id.into() })?;
        if v.size > max {
            return Ok((v, Vec::new()));
        }
        Ok((v, dogubako_mcp::read_capped(&p, max).await?))
    }
}

pub async fn serve(engine: Engine, m: &ArgMatches) -> i32 {
    let out = Out {
        json: false,
        quiet: false,
    };
    let allow: Vec<String> = m
        .get_many::<String>("allow")
        .map(|v| v.cloned().collect())
        .unwrap_or_else(|| vec!["*".into()]);
    let deny: Vec<String> = m
        .get_many::<String>("deny")
        .map(|v| v.cloned().collect())
        .unwrap_or_default();
    let permissions = match m.get_one::<String>("permissions") {
        None => PermissionSet::all(),
        Some(s) => {
            let mut set = vec![];
            for p in s
                .split(',')
                .map(|x| x.trim())
                .filter(|x| !x.is_empty() && *x != "none")
            {
                match Permission::parse(p) {
                    Some(p) => set.push(p),
                    None => return out.error(&format!("unknown permission '{p}'"), 2),
                }
            }
            PermissionSet::from_iter(set)
        }
    };
    let fs = match m.get_many::<String>("fs-root") {
        Some(r) => FsPolicy::roots(r.map(PathBuf::from).collect()),
        None => FsPolicy::unrestricted(),
    };
    let output_dir = m
        .get_one::<String>("output-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dogubako_core::paths::AppDirs::default_local()
                .data
                .join("mcp-output")
        });
    if let Err(e) = std::fs::create_dir_all(&output_dir) {
        return out.error(&format!("cannot create output dir: {e}"), 1);
    }
    let mode = DiscoveryMode::parse(
        m.get_one::<String>("discovery")
            .map(|s| s.as_str())
            .unwrap_or("full"),
    )
    .unwrap_or(DiscoveryMode::Full);
    let engine = Arc::new(engine);
    let backend = Arc::new(LocalBackend {
        engine: engine.clone(),
        allow,
        deny,
        dev: m.get_flag("dev"),
        permissions,
        fs,
        output_dir,
        jobs: Mutex::new(HashMap::new()),
        files: Arc::new(Mutex::new(HashMap::new())),
    });
    let server = Arc::new(McpServer::new(backend, mode, "Dogubako (local)"));
    let stdout = Arc::new(tokio::sync::Mutex::new(tokio::io::stdout()));
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut inflight = tokio::task::JoinSet::new();
    watch_extensions(
        engine.clone(),
        dogubako_core::paths::AppDirs::default_local().extensions,
    );
    {
        let mut changes = engine.subscribe();
        let stdout = stdout.clone();
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                write_line(&stdout, &McpServer::tools_list_changed()).await;
            }
        });
    }
    tracing::info!("dogubako MCP stdio server ready");
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let err = serde_json::json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}});
                write_line(&stdout, &err).await;
                continue;
            }
        };
        let server = server.clone();
        let stdout = stdout.clone();
        inflight.spawn(async move {
            let so = stdout.clone();
            let rt = tokio::runtime::Handle::current();
            let notifier: dogubako_mcp::Notifier = Arc::new(move |v: Value| {
                let so = so.clone();
                rt.spawn(async move { write_line(&so, &v).await });
            });
            if let Some(resp) = server.handle(msg, Some(notifier)).await {
                write_line(&stdout, &resp).await;
            }
        });
    }
    // Client closed stdin: finish answering in-flight requests before exiting.
    while inflight.join_next().await.is_some() {}
    0
}

/// Reload the registry when the extensions folder changes, so installed or
/// removed tools show up without restarting the MCP client.
fn watch_extensions(engine: Arc<Engine>, dir: PathBuf) {
    tokio::spawn(async move {
        let mut last = dogubako_tools::extensions_stamp(&dir);
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(2));
        loop {
            tick.tick().await;
            let stamp = dogubako_tools::extensions_stamp(&dir);
            if stamp == last {
                continue;
            }
            last = stamp;
            let engine = engine.clone();
            if let Ok(r) = tokio::task::spawn_blocking(move || engine.reload()).await {
                if r.tool_set_changed() {
                    tracing::info!(added = ?r.added, removed = ?r.removed, changed = ?r.changed, "reloaded tools");
                }
            }
        }
    });
}

async fn write_line(out: &Arc<tokio::sync::Mutex<tokio::io::Stdout>>, v: &Value) {
    let mut s = serde_json::to_string(v).unwrap_or_default();
    s.push('\n');
    let mut o = out.lock().await;
    let _ = o.write_all(s.as_bytes()).await;
    let _ = o.flush().await;
}

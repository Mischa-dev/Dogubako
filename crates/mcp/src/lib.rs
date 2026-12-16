//! # dogubako-mcp
//!
//! Model Context Protocol server logic, independent of transport. The stdio
//! transport (CLI) and the Streamable HTTP transport (server) both feed
//! JSON-RPC messages into [`McpServer::handle`].
//!
//! Discovery is designed for large catalogs: in `full` mode every permitted
//! tool is listed (paginated); in `compact` mode only a handful of meta-tools
//! are listed (`dogubako_search_tools`, `dogubako_describe_tool`,
//! `dogubako_run_tool`, ...) so agents can search instead of loading hundreds
//! of schemas. Authorization is enforced on every invocation by the backend
//! and the engine, independently of what was listed.

pub mod types;

use base64::Engine as _;
use dogubako_core::engine::ToolInfo;
use dogubako_core::error::ToolError;
use dogubako_core::extensions::{ExtensionReport, TestStatus};
use dogubako_core::schema;
use dogubako_core::spec::{Category, OutputKind, Permission};
use dogubako_core::store::Pin;
use dogubako_core::tool::ProgressFn;
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::Duration;
pub use types::*;

pub const SUPPORTED_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
pub const LATEST_VERSION: &str = "2025-11-25";
const PAGE_SIZE: usize = 200;
const MAX_INLINE_RESOURCE: u64 = 16 * 1024 * 1024;

/// Read at most `max` bytes of `path`, so an oversized file is detected
/// without loading it (and stays bounded if it grows meanwhile).
pub async fn read_capped(path: impl AsRef<std::path::Path>, max: u64) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let f = tokio::fs::File::open(path.as_ref()).await?;
    let mut buf = Vec::new();
    f.take(max).read_to_end(&mut buf).await?;
    Ok(buf)
}

pub fn author_denied() -> ToolError {
    ToolError::denied("authoring tools need the extensions_author permission")
}

/// One extension as `dogubako_extension_status` reports it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ExtensionView {
    pub id: Option<String>,
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp_name: Option<String>,
    pub loaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// In the dev slot: untrusted, only its author sees it.
    pub dev: bool,
    pub trusted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub availability: Option<dogubako_core::engine::Availability>,
}

/// The engine's extensions that `visible` lets through, optionally only `id`.
/// `visible` gets the load status and the loaded tool's spec, if any.
pub fn extension_views(
    engine: &dogubako_core::engine::Engine,
    id: Option<&str>,
    visible: impl Fn(
        &dogubako_core::manifest::ExtensionStatus,
        Option<&dogubako_core::spec::ToolSpec>,
    ) -> bool,
) -> Vec<ExtensionView> {
    let reg = engine.registry();
    engine
        .extensions()
        .iter()
        .filter(|st| id.is_none_or(|id| st.id.as_deref() == Some(id)))
        .filter_map(|st| {
            let spec = st
                .id
                .as_deref()
                .and_then(|i| reg.get(i))
                .map(|t| t.spec())
                .filter(|s| st.loaded && s.dev == st.dev);
            visible(st, spec).then(|| ExtensionView {
                id: st.id.clone(),
                file: st.file.clone(),
                mcp_name: spec.map(|s| s.mcp_name()),
                loaded: st.loaded,
                error: st.error.clone(),
                dev: st.dev,
                trusted: !st.dev && st.loaded,
                availability: spec.map(|s| engine.availability(s)),
            })
        })
        .collect()
}

fn report_text(action: &str, r: &ExtensionReport) -> String {
    let count = |st: TestStatus| r.tests.iter().filter(|t| t.status == st).count();
    let mut out = format!(
        "{action} {} {} as MCP tool '{}'{}. Tests: {} passed, {} failed, {} skipped.",
        r.id,
        r.version,
        r.mcp_name,
        if r.dev {
            " in the dev slot (untrusted, only you can see and run it)"
        } else if r.trusted {
            " (trusted)"
        } else {
            ""
        },
        count(TestStatus::Passed),
        count(TestStatus::Failed),
        count(TestStatus::Skipped),
    );
    for t in r.tests.iter().filter(|t| t.status != TestStatus::Passed) {
        out.push_str(&format!(
            "\n- {} {:?}: {}",
            t.name,
            t.status,
            t.error.as_deref().unwrap_or("")
        ));
    }
    if let Some(e) = &r.error {
        out.push_str(&format!("\nError: {e}"));
    }
    if !r.missing.is_empty() {
        out.push_str(&format!("\nMissing programs: {}", r.missing.join(", ")));
    }
    if !r.unset_settings.is_empty() {
        out.push_str(&format!(
            "\nUnset settings: {}",
            r.unset_settings.join(", ")
        ));
    }
    if r.passed && r.loaded {
        out.push_str(&format!(
            "\nCall it as '{}' (or via dogubako_run_tool).",
            r.mcp_name
        ));
    }
    out
}

fn report_result(action: &str, r: &ExtensionReport) -> Result<Value, ToolError> {
    let mut structured = serde_json::to_value(r)?;
    structured["installed"] = json!(r.loaded || r.file.is_some());
    Ok(json!({
        "content": [{"type": "text", "text": report_text(action, r)}],
        "structuredContent": structured,
        "isError": !r.passed,
    }))
}

/// A failed install as a result: the error, plus `parse_error` when the
/// manifest itself was rejected.
fn install_error(e: &ToolError) -> Value {
    let mut v = error_result(e);
    v["structuredContent"]["installed"] = json!(false);
    if let ToolError::InvalidInput {
        param: Some(p),
        message,
    } = e
    {
        if p == "manifest" {
            v["structuredContent"]["parse_error"] = json!(message);
        }
    }
    v
}

const AUTHOR_TOOLS: &[&str] = &[
    "dogubako_extension_install",
    "dogubako_extension_test",
    "dogubako_extension_status",
    "dogubako_store_install",
];

/// How tools are exposed in `tools/list`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryMode {
    /// Meta-tools plus every permitted tool.
    Full,
    /// Meta-tools only (search-oriented discovery).
    Compact,
}

impl DiscoveryMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "full" => Some(DiscoveryMode::Full),
            "compact" | "search" => Some(DiscoveryMode::Compact),
            _ => None,
        }
    }
}

/// Default largest file accepted by the `upload_file` meta-tool.
pub const DEFAULT_MAX_UPLOAD: u64 = 50 * 1024 * 1024;

/// What the MCP layer needs from its host (local CLI or hosted server).
#[async_trait::async_trait]
pub trait McpBackend: Send + Sync {
    /// Tools visible to this caller (already filtered by authorization).
    fn tools(&self) -> Vec<ToolInfo>;
    /// "path" (local paths) or "id" (stored file ids).
    fn file_mode(&self) -> &'static str;
    /// Start a tool run; wait up to `wait` for completion.
    async fn run_tool(
        &self,
        tool_id: &str,
        args: Map<String, Value>,
        progress: Option<ProgressFn>,
        wait: Duration,
    ) -> Result<JobView, ToolError>;
    async fn job(&self, job_id: &str, wait: Duration) -> Result<JobView, ToolError>;
    async fn cancel_job(&self, job_id: &str) -> Result<JobView, ToolError>;
    async fn upload(&self, name: &str, bytes: Vec<u8>) -> Result<FileView, ToolError>;
    async fn list_files(&self) -> Result<Vec<FileView>, ToolError>;
    /// A stored file's metadata and at most `max` bytes of its contents
    /// (see [`read_capped`]); callers compare the length with `max` to
    /// detect a file that is too large without loading all of it.
    async fn read_file(&self, file_id: &str, max: u64) -> Result<(FileView, Vec<u8>), ToolError>;
    /// The error for a known tool that is hidden because its pack is off.
    fn not_installed(&self, _name: &str) -> Option<ToolError> {
        None
    }
    /// Tools this caller could install but has not: turned-off packs and
    /// store tools (fetching the store index when none is cached).
    async fn available_tools(&self) -> Vec<dogubako_core::store::AvailableTool> {
        vec![]
    }
    /// Maximum accepted upload size through MCP (bytes).
    fn max_upload(&self) -> u64 {
        DEFAULT_MAX_UPLOAD
    }
    /// Whether this caller holds `extensions_author`: offers the authoring
    /// tools (dev-slot install/test/status, official store install). There is
    /// deliberately no way to promote a tool to trusted over MCP.
    fn can_author(&self) -> bool {
        false
    }
    /// Install manifest text into the caller's dev slot and run its tests.
    async fn extension_install(
        &self,
        _manifest: &str,
        _replace: bool,
    ) -> Result<ExtensionReport, ToolError> {
        Err(author_denied())
    }
    /// Run the tests of an extension the caller can see.
    async fn extension_test(&self, _id: &str) -> Result<ExtensionReport, ToolError> {
        Err(author_denied())
    }
    /// Load status of the extensions the caller can see (one, or all).
    async fn extension_status(&self, _id: Option<&str>) -> Result<Vec<ExtensionView>, ToolError> {
        Err(author_denied())
    }
    /// Install a tool from the configured tool store, SHA-256 checked and
    /// refused when the entry no longer matches `pin`.
    async fn store_install(&self, _id: &str, _pin: &Pin) -> Result<ExtensionReport, ToolError> {
        Err(author_denied())
    }
    /// Default time a direct tool call waits before returning a job handle.
    fn default_wait(&self) -> Duration {
        Duration::from_secs(120)
    }
}

pub struct McpServer {
    backend: Arc<dyn McpBackend>,
    mode: DiscoveryMode,
    instance_name: String,
}

/// Notification sink (progress, logging) for the current request.
pub type Notifier = Arc<dyn Fn(Value) + Send + Sync>;

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

#[allow(dead_code)]
const META_TOOLS: &[&str] = &[
    "dogubako_search_tools",
    "dogubako_describe_tool",
    "dogubako_run_tool",
    "dogubako_job_status",
    "dogubako_job_cancel",
    "dogubako_list_categories",
    "dogubako_upload_file",
    "dogubako_list_files",
];

/// Not-installed tools matching every term, best first, as search results
/// (at most `limit`), with the number that matched.
fn search_available(
    tools: Vec<dogubako_core::store::AvailableTool>,
    terms: &[&str],
    cat: Option<&str>,
    limit: usize,
) -> (Vec<Value>, usize) {
    let mut scored: Vec<(usize, dogubako_core::store::AvailableTool)> = tools
        .into_iter()
        .filter(|t| cat.is_none_or(|c| t.category == c))
        .filter_map(|t| {
            let hay = format!(
                "{} {} {} {} {}",
                t.id,
                t.name,
                t.description,
                t.keywords.join(" "),
                Category::ALL
                    .iter()
                    .find(|c| c.id() == t.category)
                    .map_or(t.category.as_str(), |c| c.label())
            )
            .to_lowercase();
            if !terms.iter().all(|term| hay.contains(term)) {
                return None;
            }
            let name_l = t.name.to_lowercase();
            let score = terms
                .iter()
                .map(|term| {
                    if name_l.contains(term) || t.id.contains(term) {
                        3
                    } else {
                        1
                    }
                })
                .sum();
            Some((score, t))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
    let matched = scored.len();
    let results = scored
        .into_iter()
        .take(limit)
        .map(|(_, t)| {
            let install = match &t.pack {
                Some(pack) => format!("Turn on the '{pack}' pack to install it."),
                None => format!(
                    "Install it from the tool store ('{}'; dogubako_store_install if you have it).",
                    t.id
                ),
            };
            json!({
                "id": t.id, "name": t.name, "category": t.category,
                "description": t.description, "installed": false, "source": t.source,
                "pack": t.pack, "version": t.version, "sha256": t.sha256, "permissions": t.permissions,
                "requires": t.requires, "install": install,
            })
        })
        .collect();
    (results, matched)
}

fn author_tools() -> Vec<Value> {
    let id = json!({"type": "string", "description": "Tool id, e.g. 'text.wip_echo'"});
    vec![
        json!({
            "name": "dogubako_extension_install",
            "title": "Install a tool manifest (dev slot)",
            "description": "Install a Dogubako tool manifest (TOML text) into your dev slot: it is validated, loaded untrusted, visible only to you, and its [[tests]] run. Returns parse errors, test results and the new tool's MCP name; the tool is callable right away (tools/list_changed is sent). It cannot make a tool trusted: a human admin promotes it in the app.",
            "inputSchema": {"type": "object", "properties": {
                "manifest": {"type": "string", "description": "The manifest TOML text"},
                "replace": {"type": "boolean", "default": false, "description": "Replace your earlier dev copy of the same id"}
            }, "required": ["manifest"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}
        }),
        json!({
            "name": "dogubako_extension_test",
            "title": "Test an installed tool",
            "description": "Run an installed extension's [[tests]] again (your dev tools, or trusted extensions you can use) without reinstalling it.",
            "inputSchema": {"type": "object", "properties": {"id": id}, "required": ["id"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true}
        }),
        json!({
            "name": "dogubako_extension_status",
            "title": "Extension status",
            "description": "Load status of your dev-slot tools and the trusted extensions you can use: loaded or the load error, dev or trusted, MCP name, and availability (missing programs, unset settings).",
            "inputSchema": {"type": "object", "properties": {"id": {"type": "string", "description": "Only this tool id; omit for all"}}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }),
        json!({
            "name": "dogubako_store_install",
            "title": "Install a tool from the store",
            "description": "Install a tool from the Dogubako tool store by id (find ids with dogubako_search_tools include_available=true). Only entries of the store index are accepted and their manifest must match the index's SHA-256; store tools are reviewed and install as trusted. Pass the version and/or sha256 you reviewed to refuse the install if the store entry has changed since.",
            "inputSchema": {"type": "object", "properties": {
                "id": id,
                "version": {"type": "string", "minLength": 1, "description": "Install only if the store entry is still this version"},
                "sha256": {"type": "string", "minLength": 1, "description": "Install only if the store entry's manifest SHA-256 is still this"}
            }, "required": ["id"], "additionalProperties": false},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true}
        }),
    ]
}

impl McpServer {
    pub fn new(
        backend: Arc<dyn McpBackend>,
        mode: DiscoveryMode,
        instance_name: impl Into<String>,
    ) -> Self {
        McpServer {
            backend,
            mode,
            instance_name: instance_name.into(),
        }
    }

    /// Handle one parsed JSON-RPC message (request, notification or batch).
    /// Returns the response (None for notifications).
    pub async fn handle(&self, msg: Value, notify: Option<Notifier>) -> Option<Value> {
        if let Value::Array(items) = msg {
            let mut out = vec![];
            for m in items {
                if let Some(r) = Box::pin(self.handle(m, notify.clone())).await {
                    out.push(r);
                }
            }
            return if out.is_empty() {
                None
            } else {
                Some(Value::Array(out))
            };
        }
        let id = msg.get("id").cloned();
        let method = msg
            .get("method")
            .and_then(|m| m.as_str())
            .map(|s| s.to_string());
        let Some(method) = method else {
            // A response from the client (we never send requests) – ignore.
            return id.map(|id| rpc_error(&id, -32600, "invalid request: missing method"));
        };
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let Some(id) = id else {
            // Notification: initialized, cancelled, ... nothing to return.
            tracing::debug!(%method, "mcp notification");
            return None;
        };
        let res = match method.as_str() {
            "initialize" => Ok(self.initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => self.tools_list(&params),
            "tools/call" => Ok(self.tools_call(&params, notify).await),
            "resources/list" => self.resources_list().await,
            "resources/templates/list" => Ok(json!({"resourceTemplates": [{
                "uriTemplate": "dogubako://files/{file_id}",
                "name": "Dogubako file",
                "description": "A stored input file or tool output artifact",
            }]})),
            "resources/read" => self.resources_read(&params).await,
            "prompts/list" => Ok(json!({"prompts": []})),
            "logging/setLevel" => Ok(json!({})),
            "completion/complete" => Ok(json!({"completion": {"values": [], "hasMore": false}})),
            _ => Err((-32601, format!("method not found: {method}"))),
        };
        Some(match res {
            Ok(r) => rpc_result(&id, r),
            Err((code, m)) => rpc_error(&id, code, m),
        })
    }

    /// Sent to connected clients when the tool set changes.
    pub fn tools_list_changed() -> Value {
        json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})
    }

    fn initialize(&self, params: &Value) -> Value {
        let requested = params
            .get("protocolVersion")
            .and_then(|v| v.as_str())
            .unwrap_or(LATEST_VERSION);
        let version = if SUPPORTED_VERSIONS.contains(&requested) {
            requested
        } else {
            LATEST_VERSION
        };
        let n = self.backend.tools().len();
        let mode_hint = match self.mode {
            DiscoveryMode::Full => "All permitted tools are listed directly; meta-tools are also available.",
            DiscoveryMode::Compact => "Only meta-tools are listed. Use dogubako_search_tools to find tools, dogubako_describe_tool for a schema, and dogubako_run_tool to invoke.",
        };
        let files = if self.backend.file_mode() == "path" {
            "File parameters take absolute local paths; outputs are written to the server's output directory and returned as paths and dogubako:// resources."
        } else {
            "File parameters take file ids: upload with dogubako_upload_file (base64) or the HTTP API (POST /api/v1/files), or reuse artifact ids from previous results. Outputs are returned as dogubako://files/<id> resource links (readable via resources/read) plus HTTP download URLs."
        };
        json!({
            "protocolVersion": version,
            "capabilities": {
                "tools": {"listChanged": true},
                "resources": {"subscribe": false, "listChanged": false},
                "logging": {}
            },
            "serverInfo": {"name": "dogubako", "title": self.instance_name, "version": env!("CARGO_PKG_VERSION")},
            "instructions": format!(
                "Dogubako is a local-first utility toolbox ({n} tools available to you: images, video, audio, speech, PDF, files, text, developer, data, network, design, system). {mode_hint} {files} Long-running calls return a job_id when they exceed the wait time; poll with dogubako_job_status."
            )
        })
    }

    fn tool_entry(&self, info: &ToolInfo) -> Value {
        let s = &info.spec;
        let mut desc = s.description.clone();
        if !info.availability.available {
            desc = format!(
                "{desc} [UNAVAILABLE on this host: {}]",
                info.availability.reason.clone().unwrap_or_default()
            );
        }
        if s.output.kind == OutputKind::Files {
            desc.push_str(" Returns output files as resource links.");
        }
        let read_only =
            s.permissions.iter().all(|p| *p != Permission::HostFsWrite) && !s.destructive;
        json!({
            "name": s.mcp_name(),
            "title": s.name,
            "description": desc,
            "inputSchema": schema::input_schema(s, self.backend.file_mode()),
            "outputSchema": schema::output_schema(s),
            "annotations": {
                "title": s.name,
                "readOnlyHint": read_only,
                "destructiveHint": s.destructive,
                "idempotentHint": read_only,
                "openWorldHint": s.permissions.contains(&Permission::Network),
            },
            "_meta": {"dogubako/id": s.id, "dogubako/category": s.category.id(), "dogubako/available": info.availability.available, "dogubako/dev": s.dev}
        })
    }

    fn meta_tools(&self) -> Vec<Value> {
        let file_mode = self.backend.file_mode();
        let mut v = vec![
            json!({
                "name": "dogubako_search_tools",
                "title": "Search Dogubako tools",
                "description": "Search the tools you are permitted to use by keyword, capability or category. Returns ids, descriptions and availability. Use before dogubako_describe_tool / dogubako_run_tool.",
                "inputSchema": {"type": "object", "properties": {
                    "query": {"type": "string", "description": "Keywords, e.g. 'compress video' or 'pdf merge'. Empty lists everything."},
                    "category": {"type": "string", "enum": Category::ALL.iter().map(|c| c.id()).collect::<Vec<_>>()},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 500, "default": 25},
                    "include_available": {"type": "boolean", "default": false, "description": "Also return matching tools that are not installed (turned-off packs, store tools) with installed: false, so you can suggest installing them. The first such search may fetch the store index."}
                }, "additionalProperties": false},
                "annotations": {"readOnlyHint": true, "openWorldHint": true}
            }),
            json!({
                "name": "dogubako_describe_tool",
                "title": "Describe a Dogubako tool",
                "description": "Full description of one tool: input JSON schema, output kind, dependencies, availability on this host and required permissions.",
                "inputSchema": {"type": "object", "properties": {
                    "tool": {"type": "string", "description": "Tool id (e.g. 'video.compress') or MCP name ('video_compress')"}
                }, "required": ["tool"], "additionalProperties": false},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}
            }),
            json!({
                "name": "dogubako_run_tool",
                "title": "Run a Dogubako tool",
                "description": "Invoke any permitted tool by id with arguments matching its input schema. Waits up to wait_seconds; if the job is still running, returns its job_id for polling with dogubako_job_status.",
                "inputSchema": {"type": "object", "properties": {
                    "tool": {"type": "string"},
                    "arguments": {"type": "object", "description": "Tool arguments (see dogubako_describe_tool)"},
                    "wait_seconds": {"type": "integer", "minimum": 0, "maximum": 600, "default": 60}
                }, "required": ["tool"], "additionalProperties": false},
                "annotations": {"readOnlyHint": false, "openWorldHint": true}
            }),
            json!({
                "name": "dogubako_job_status",
                "title": "Get job status / result",
                "description": "Status, progress and (when finished) the result of a job started earlier. Optionally waits for completion.",
                "inputSchema": {"type": "object", "properties": {
                    "job_id": {"type": "string"},
                    "wait_seconds": {"type": "integer", "minimum": 0, "maximum": 600, "default": 0}
                }, "required": ["job_id"], "additionalProperties": false},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}
            }),
            json!({
                "name": "dogubako_job_cancel",
                "title": "Cancel a job",
                "description": "Cancel a running job.",
                "inputSchema": {"type": "object", "properties": {"job_id": {"type": "string"}}, "required": ["job_id"], "additionalProperties": false},
                "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
            }),
            json!({
                "name": "dogubako_list_categories",
                "title": "List tool categories",
                "description": "Categories with the number of tools you may use in each.",
                "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}
            }),
        ];
        if file_mode == "id" {
            v.push(json!({
                "name": "dogubako_upload_file",
                "title": "Upload a file",
                "description": format!("Upload a file (base64, max {} MB) to use as a tool input. Returns a file_id. For large files prefer the HTTP upload endpoint.", self.backend.max_upload() / (1024 * 1024)),
                "inputSchema": {"type": "object", "properties": {
                    "name": {"type": "string", "description": "File name including extension"},
                    "content_base64": {"type": "string"}
                }, "required": ["name", "content_base64"], "additionalProperties": false},
                "annotations": {"readOnlyHint": false, "openWorldHint": false}
            }));
        }
        v.push(json!({
            "name": "dogubako_list_files",
            "title": "List my files",
            "description": "Files and output artifacts you can use as inputs.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }));
        if self.backend.can_author() {
            v.extend(author_tools());
        }
        v
    }

    fn tools_list(&self, params: &Value) -> Result<Value, (i64, String)> {
        let mut all = self.meta_tools();
        if self.mode == DiscoveryMode::Full {
            let mut infos = self.backend.tools();
            infos.sort_by(|a, b| a.spec.id.cmp(&b.spec.id));
            all.extend(infos.iter().map(|i| self.tool_entry(i)));
        }
        let start = match params.get("cursor").and_then(|c| c.as_str()) {
            Some(c) => c
                .parse::<usize>()
                .map_err(|_| (-32602, "invalid cursor".to_string()))?,
            None => 0,
        };
        let end = (start + PAGE_SIZE).min(all.len());
        let page: Vec<Value> = all.get(start..end).map(|s| s.to_vec()).unwrap_or_default();
        let mut res = json!({"tools": page});
        if end < all.len() {
            res["nextCursor"] = json!(end.to_string());
        }
        Ok(res)
    }

    async fn tools_call(&self, params: &Value, notify: Option<Notifier>) -> Value {
        let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let args = params
            .get("arguments")
            .and_then(|a| a.as_object())
            .cloned()
            .unwrap_or_default();
        let progress_token = params
            .get("_meta")
            .and_then(|m| m.get("progressToken"))
            .cloned();
        let progress: Option<ProgressFn> = match (progress_token, notify) {
            (Some(tok), Some(n)) => {
                let last = std::sync::Mutex::new(None::<f64>);
                Some(Arc::new(move |ev: dogubako_core::tool::ProgressEvent| {
                    let progress =
                        next_progress(&mut last.lock().unwrap(), ev.fraction.map(f64::from));
                    let mut p = json!({"progressToken": tok, "progress": progress, "total": 100.0});
                    if let Some(m) = ev.message {
                        p["message"] = json!(m);
                    }
                    n(json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": p}));
                }))
            }
            _ => None,
        };
        match self.call_inner(name, args, progress).await {
            Ok(v) => v,
            Err(e) => error_result(&e),
        }
    }

    async fn author_call(&self, name: &str, args: &Map<String, Value>) -> Result<Value, ToolError> {
        if !self.backend.can_author() {
            return Err(author_denied());
        }
        let str_arg = |k: &str| {
            args.get(k)
                .and_then(|v| v.as_str())
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| ToolError::invalid(k, format!("'{k}' is required")))
        };
        match name {
            "dogubako_extension_install" => {
                let replace = args
                    .get("replace")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                match self
                    .backend
                    .extension_install(str_arg("manifest")?, replace)
                    .await
                {
                    Ok(r) => report_result("Installed", &r),
                    Err(e) => Ok(install_error(&e)),
                }
            }
            "dogubako_extension_test" => {
                let r = self.backend.extension_test(str_arg("id")?).await?;
                report_result("Tested", &r)
            }
            "dogubako_extension_status" => {
                let id = args.get("id").and_then(|v| v.as_str());
                let exts = self.backend.extension_status(id).await?;
                if let (Some(id), true) = (id, exts.is_empty()) {
                    return Err(ToolError::NotFound {
                        id: format!("{id} (no extension you can see)"),
                    });
                }
                let text = if exts.is_empty() {
                    "No extensions.".into()
                } else {
                    exts.iter()
                        .map(|e| {
                            let state = match (&e.error, e.loaded) {
                                (Some(err), _) => format!("failed: {err}"),
                                (None, true) => "loaded".into(),
                                (None, false) => "not loaded".into(),
                            };
                            format!(
                                "- {} [{}] {}{}",
                                e.id.as_deref().unwrap_or(&e.file),
                                if e.dev { "dev" } else { "trusted" },
                                state,
                                e.mcp_name
                                    .as_deref()
                                    .map(|n| format!(" (MCP '{n}')"))
                                    .unwrap_or_default()
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                Ok(ok_result(text, json!({"extensions": exts})))
            }
            "dogubako_store_install" => {
                let pin_arg = |k: &str| match args.get(k) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => v
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| Some(s.to_string()))
                        .ok_or_else(|| {
                            ToolError::invalid(k, format!("'{k}' must be a non-empty string"))
                        }),
                };
                let pin = Pin {
                    version: pin_arg("version")?,
                    sha256: pin_arg("sha256")?,
                };
                match self.backend.store_install(str_arg("id")?, &pin).await {
                    Ok(r) => report_result("Installed", &r),
                    Err(e) => Ok(install_error(&e)),
                }
            }
            _ => Err(ToolError::NotFound { id: name.into() }),
        }
    }

    async fn call_inner(
        &self,
        name: &str,
        args: Map<String, Value>,
        progress: Option<ProgressFn>,
    ) -> Result<Value, ToolError> {
        let wait_arg = |a: &Map<String, Value>, d: u64| {
            Duration::from_secs(
                a.get("wait_seconds")
                    .and_then(|w| w.as_u64())
                    .unwrap_or(d)
                    .min(600),
            )
        };
        match name {
            "dogubako_search_tools" => {
                let q = args
                    .get("query")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                let cat = args.get("category").and_then(|v| v.as_str());
                let limit = args
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(25)
                    .clamp(1, 500) as usize;
                let tools = self.backend.tools();
                let mut scored: Vec<(usize, &ToolInfo)> = vec![];
                let terms: Vec<&str> = q.split_whitespace().collect();
                for t in &tools {
                    if let Some(c) = cat {
                        if t.spec.category.id() != c {
                            continue;
                        }
                    }
                    let hay = format!(
                        "{} {} {} {} {}",
                        t.spec.id,
                        t.spec.name,
                        t.spec.description,
                        t.spec.keywords.join(" "),
                        t.spec.category.label()
                    )
                    .to_lowercase();
                    if terms.iter().all(|term| hay.contains(term)) {
                        let name_l = t.spec.name.to_lowercase();
                        let score = terms
                            .iter()
                            .map(|term| {
                                if name_l.contains(term) || t.spec.id.contains(term) {
                                    3
                                } else {
                                    1
                                }
                            })
                            .sum::<usize>();
                        scored.push((score, t));
                    }
                }
                scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.spec.id.cmp(&b.1.spec.id)));
                let mut results: Vec<Value> = scored
                    .iter()
                    .take(limit)
                    .map(|(_, t)| {
                        json!({
                            "id": t.spec.id, "mcp_name": t.spec.mcp_name(), "name": t.spec.name,
                            "category": t.spec.category.id(), "description": t.spec.description,
                            "installed": true,
                            "available": t.availability.available,
                            "unavailable_reason": t.availability.reason,
                        })
                    })
                    .collect();
                let mut total = scored.len();
                if args.get("include_available").and_then(|v| v.as_bool()) == Some(true) {
                    let room = limit.saturating_sub(results.len());
                    let (more, matched) =
                        search_available(self.backend.available_tools().await, &terms, cat, room);
                    results.extend(more);
                    total += matched;
                }
                let text = if results.is_empty() {
                    "No matching tools.".to_string()
                } else {
                    results
                        .iter()
                        .map(|r| {
                            format!(
                                "- {} — {}{}",
                                r["id"].as_str().unwrap_or(""),
                                r["description"].as_str().unwrap_or(""),
                                if r["installed"] == json!(false) {
                                    format!(
                                        " (not installed: {})",
                                        r["install"].as_str().unwrap_or("")
                                    )
                                } else if r["available"] == json!(false) {
                                    " (unavailable)".into()
                                } else {
                                    String::new()
                                }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                Ok(ok_result(text, json!({"tools": results, "total": total})))
            }
            "dogubako_describe_tool" => {
                let id = args.get("tool").and_then(|v| v.as_str()).unwrap_or("");
                let info = self.find(id)?;
                let s = &info.spec;
                let v = json!({
                    "id": s.id, "mcp_name": s.mcp_name(), "name": s.name, "description": s.description,
                    "category": s.category.id(), "version": s.version,
                    "input_schema": schema::input_schema(s, self.backend.file_mode()),
                    "output": s.output, "requires": s.requires, "requires_model": s.requires_model,
                    "permissions": s.permissions, "timeout_secs": s.timeout_secs, "destructive": s.destructive,
                    "platforms": s.platforms, "availability": info.availability, "permitted": true,
                });
                Ok(ok_result(
                    serde_json::to_string_pretty(&v).unwrap_or_default(),
                    v,
                ))
            }
            "dogubako_run_tool" => {
                let id = args
                    .get("tool")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let tool_args = args
                    .get("arguments")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();
                let run_id = self.run_id(&id)?;
                let mut tool_args = tool_args;
                dogubako_core::aliases::apply(&id, &mut tool_args);
                let job = self
                    .backend
                    .run_tool(&run_id, tool_args, progress, wait_arg(&args, 60))
                    .await?;
                Ok(job_result(&job))
            }
            "dogubako_job_status" => {
                let jid = args.get("job_id").and_then(|v| v.as_str()).unwrap_or("");
                let job = self.backend.job(jid, wait_arg(&args, 0)).await?;
                Ok(job_result(&job))
            }
            "dogubako_job_cancel" => {
                let jid = args.get("job_id").and_then(|v| v.as_str()).unwrap_or("");
                let job = self.backend.cancel_job(jid).await?;
                Ok(job_result(&job))
            }
            "dogubako_list_categories" => {
                let tools = self.backend.tools();
                let cats: Vec<Value> = Category::ALL
                    .iter()
                    .map(|c| {
                        let n = tools.iter().filter(|t| t.spec.category == *c).count();
                        json!({"id": c.id(), "label": c.label(), "description": c.description(), "tools": n})
                    })
                    .filter(|v| v["tools"].as_u64().unwrap_or(0) > 0)
                    .collect();
                let text = cats
                    .iter()
                    .map(|c| {
                        format!(
                            "- {} ({} tools): {}",
                            c["id"].as_str().unwrap_or(""),
                            c["tools"],
                            c["description"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok(ok_result(text, json!({"categories": cats})))
            }
            "dogubako_upload_file" => {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("upload.bin");
                let b64 = args
                    .get("content_base64")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if (b64.len() as u64) * 3 / 4 > self.backend.max_upload() {
                    return Err(ToolError::limit(
                        "file exceeds the MCP upload limit; use the HTTP upload endpoint",
                    ));
                }
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64.trim())
                    .map_err(|e| {
                        ToolError::invalid("content_base64", format!("invalid base64: {e}"))
                    })?;
                let f = self.backend.upload(name, bytes).await?;
                Ok(ok_result(
                    format!(
                        "Uploaded '{}' as {} ({} bytes). Use this id for file parameters.",
                        f.name, f.id, f.size
                    ),
                    serde_json::to_value(&f)?,
                ))
            }
            "dogubako_list_files" => {
                let files = self.backend.list_files().await?;
                let text = if files.is_empty() {
                    "No files.".into()
                } else {
                    files
                        .iter()
                        .map(|f| format!("- {} {} ({} bytes, {})", f.id, f.name, f.size, f.mime))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                Ok(ok_result(text, json!({"files": files})))
            }
            n if AUTHOR_TOOLS.contains(&n) && self.backend.can_author() => {
                self.author_call(n, &args).await
            }
            n if AUTHOR_TOOLS.contains(&n) => Err(author_denied()),
            other => {
                // Direct invocation by MCP name. Works in compact mode too:
                // listing is about context size, not authorization.
                let run_id = self.run_id(other)?;
                let mut args = args;
                dogubako_core::aliases::apply(other, &mut args);
                let job = self
                    .backend
                    .run_tool(&run_id, args, progress, self.backend.default_wait())
                    .await?;
                Ok(job_result(&job))
            }
        }
    }

    /// The tool id to run for a name a client called. A retired id travels
    /// on, so the backend can honour a grant for it alone: a narrower retired
    /// id (system.cpu) may be granted while its replacement is not listed.
    fn run_id(&self, name: &str) -> Result<String, ToolError> {
        let alias = dogubako_core::aliases::lookup(name);
        match self.find(name) {
            Ok(info) => Ok(alias.map_or(info.spec.id, |a| a.old.to_string())),
            Err(e) => match alias {
                Some(a) if dogubako_core::aliases::narrows(a.old) => Ok(a.old.to_string()),
                _ => Err(e),
            },
        }
    }

    fn find(&self, name: &str) -> Result<ToolInfo, ToolError> {
        let name = dogubako_core::aliases::resolve(name);
        self.backend
            .tools()
            .into_iter()
            .find(|t| t.spec.id == name || t.spec.mcp_name() == name)
            .ok_or_else(|| {
                self.backend
                    .not_installed(name)
                    .unwrap_or_else(|| ToolError::NotFound {
                        id: format!("{name} (unknown or not permitted)"),
                    })
            })
    }

    async fn resources_list(&self) -> Result<Value, (i64, String)> {
        let files = self
            .backend
            .list_files()
            .await
            .map_err(|e| (-32603, e.to_string()))?;
        let res: Vec<Value> = files
            .iter()
            .take(500)
            .map(|f| json!({"uri": f.uri(), "name": f.name, "mimeType": f.mime, "size": f.size}))
            .collect();
        Ok(json!({"resources": res}))
    }

    async fn resources_read(&self, params: &Value) -> Result<Value, (i64, String)> {
        let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("");
        let id = uri
            .strip_prefix("dogubako://files/")
            .ok_or((-32602, format!("unknown resource uri: {uri}")))?;
        let (f, bytes) = self
            .backend
            .read_file(id, MAX_INLINE_RESOURCE + 1)
            .await
            .map_err(|e| (-32002, e.to_string()))?;
        if f.size > MAX_INLINE_RESOURCE || bytes.len() as u64 > MAX_INLINE_RESOURCE {
            return Err((
                -32603,
                format!(
                    "resource too large for inline transfer ({} bytes); download it from {}",
                    f.size.max(bytes.len() as u64),
                    f.url.clone().unwrap_or_default()
                ),
            ));
        }
        let is_text = f.mime.starts_with("text/")
            || matches!(
                f.mime.as_str(),
                "application/json" | "application/xml" | "image/svg+xml" | "application/x-subrip"
            );
        let content = if is_text {
            json!({"uri": uri, "mimeType": f.mime, "text": String::from_utf8_lossy(&bytes)})
        } else {
            json!({"uri": uri, "mimeType": f.mime, "blob": base64::engine::general_purpose::STANDARD.encode(&bytes)})
        };
        Ok(json!({"contents": [content]}))
    }
}

/// MCP requires each progress notification to report a higher value than the
/// last. Message-only events (no fraction) and late, lower fractions nudge the
/// previous value up by the smallest step so their messages still go out.
fn next_progress(last: &mut Option<f64>, fraction: Option<f64>) -> f64 {
    let wanted = fraction
        .filter(|f| f.is_finite())
        .map(|f| (f * 100.0).clamp(0.0, 100.0));
    let v = match (*last, wanted) {
        (None, w) => w.unwrap_or(0.0),
        (Some(l), Some(w)) if w > l => w,
        (Some(l), _) => l.next_up(),
    };
    *last = Some(v);
    v
}

fn ok_result(text: String, structured: Value) -> Value {
    json!({"content": [{"type": "text", "text": text}], "structuredContent": structured, "isError": false})
}

fn error_result(e: &ToolError) -> Value {
    json!({
        "content": [{"type": "text", "text": format!("Error ({}): {e}", e.code())}],
        "structuredContent": {"error": e},
        "isError": true
    })
}

/// Convert a job into an MCP tool result.
pub fn job_result(job: &JobView) -> Value {
    match job.status {
        JobStatus::Succeeded => {
            let r = job.result.clone().unwrap_or_default();
            let mut content = vec![];
            let mut summary = String::new();
            if let Some(t) = &r.text {
                let shown: String = if t.len() > 200_000 {
                    format!(
                        "{}… [truncated, {} bytes total]",
                        &t[..t
                            .char_indices()
                            .nth(200_000)
                            .map(|(i, _)| i)
                            .unwrap_or(t.len())],
                        t.len()
                    )
                } else {
                    t.clone()
                };
                summary.push_str(&shown);
            } else if !r.data.is_null() && r.data != json!({}) {
                summary.push_str(&serde_json::to_string_pretty(&r.data).unwrap_or_default());
            }
            if !r.artifacts.is_empty() {
                if !summary.is_empty() {
                    summary.push_str("\n\n");
                }
                summary.push_str("Output files:\n");
                for a in &r.artifacts {
                    summary.push_str(&format!(
                        "- {} ({}, {} bytes){}{}\n",
                        a.name,
                        a.mime,
                        a.size,
                        a.id.as_ref()
                            .map(|i| format!(" id={i}"))
                            .unwrap_or_default(),
                        a.path
                            .as_ref()
                            .map(|p| format!(" path={p}"))
                            .or_else(|| a.url.as_ref().map(|u| format!(" url={u}")))
                            .unwrap_or_default()
                    ));
                }
            }
            for w in &r.warnings {
                summary.push_str(&format!("\nWarning: {w}"));
            }
            if summary.is_empty() {
                summary = "Done.".into();
            }
            content.push(json!({"type": "text", "text": summary}));
            for a in &r.artifacts {
                if let Some(id) = &a.id {
                    content.push(json!({"type": "resource_link", "uri": format!("dogubako://files/{id}"), "name": a.name, "mimeType": a.mime, "size": a.size}));
                }
            }
            json!({"content": content, "structuredContent": r, "isError": false})
        }
        JobStatus::Failed | JobStatus::Cancelled => {
            let e = job.error.clone().unwrap_or(ToolError::Cancelled);
            let mut v = error_result(&e);
            v["structuredContent"]["job_id"] = json!(job.id);
            v
        }
        JobStatus::Queued | JobStatus::Running => {
            let pct = job
                .progress
                .map(|p| format!(" ({:.0}%)", p * 100.0))
                .unwrap_or_default();
            json!({
                "content": [{"type": "text", "text": format!("Job {} is {}{pct}. Call dogubako_job_status with job_id=\"{}\" (optionally wait_seconds) to get the result.", job.id, job.status.as_str(), job.id)}],
                "structuredContent": {"job_id": job.id, "status": job.status.as_str(), "progress": job.progress, "message": job.message},
                "isError": false
            })
        }
    }
}

#[cfg(test)]
mod progress_tests {
    use super::{next_progress, read_capped};

    #[tokio::test]
    async fn read_capped_stops_at_the_limit() {
        let dir = std::env::temp_dir().join(format!("dogubako-mcp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.bin");
        std::fs::write(&path, vec![7u8; 1000]).unwrap();
        assert_eq!(read_capped(&path, 101).await.unwrap().len(), 101);
        assert_eq!(read_capped(&path, 5000).await.unwrap().len(), 1000);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn progress_strictly_increases() {
        let mut last = None;
        let seq = [
            Some(0.5),
            None,
            Some(0.2),
            Some(0.8),
            None,
            Some(f64::NAN),
            Some(1.0),
        ];
        let mut prev = f64::NEG_INFINITY;
        for f in seq {
            let v = next_progress(&mut last, f);
            assert!(v > prev, "{v} after {prev}");
            prev = v;
        }
        assert_eq!(prev, 100.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dogubako_core::spec::RESERVED_MCP_PREFIX;

    #[test]
    fn meta_tool_names_use_the_reserved_prefix() {
        // Manifests may not take these names: see RESERVED_MCP_PREFIX.
        let author: Vec<String> = author_tools()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(author, AUTHOR_TOOLS);
        for name in META_TOOLS
            .iter()
            .copied()
            .chain(AUTHOR_TOOLS.iter().copied())
        {
            assert!(name.starts_with(RESERVED_MCP_PREFIX), "{name}");
        }
    }
}

#[cfg(test)]
mod store_install_tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Pins(Mutex<Vec<Pin>>);

    #[async_trait::async_trait]
    impl McpBackend for Pins {
        fn tools(&self) -> Vec<ToolInfo> {
            vec![]
        }
        fn file_mode(&self) -> &'static str {
            "id"
        }
        async fn run_tool(
            &self,
            _: &str,
            _: Map<String, Value>,
            _: Option<ProgressFn>,
            _: Duration,
        ) -> Result<JobView, ToolError> {
            unimplemented!()
        }
        async fn job(&self, _: &str, _: Duration) -> Result<JobView, ToolError> {
            unimplemented!()
        }
        async fn cancel_job(&self, _: &str) -> Result<JobView, ToolError> {
            unimplemented!()
        }
        async fn upload(&self, _: &str, _: Vec<u8>) -> Result<FileView, ToolError> {
            unimplemented!()
        }
        async fn list_files(&self) -> Result<Vec<FileView>, ToolError> {
            unimplemented!()
        }
        async fn read_file(&self, _: &str, _: u64) -> Result<(FileView, Vec<u8>), ToolError> {
            unimplemented!()
        }
        fn can_author(&self) -> bool {
            true
        }
        async fn store_install(&self, _: &str, pin: &Pin) -> Result<ExtensionReport, ToolError> {
            self.0.lock().unwrap().push(pin.clone());
            Err(ToolError::invalid("id", "stop here"))
        }
    }

    #[tokio::test]
    async fn store_install_passes_pins_and_rejects_malformed_ones() {
        let backend = Arc::new(Pins::default());
        let server = McpServer::new(backend.clone(), DiscoveryMode::Full, "t");
        let call = |args: Value| {
            let server = &server;
            async move {
                server
                    .author_call("dogubako_store_install", args.as_object().unwrap())
                    .await
            }
        };
        for bad in [
            json!({"id": "a.b", "version": 1}),
            json!({"id": "a.b", "sha256": " "}),
        ] {
            let err = call(bad).await.unwrap_err();
            assert_eq!(err.code(), "invalid_input");
        }
        assert!(backend.0.lock().unwrap().is_empty());
        call(json!({"id": "a.b", "version": "1.0.0", "sha256": null}))
            .await
            .unwrap();
        call(json!({"id": "a.b"})).await.unwrap();
        assert_eq!(
            *backend.0.lock().unwrap(),
            vec![
                Pin {
                    version: Some("1.0.0".into()),
                    sha256: None
                },
                Pin::default()
            ]
        );
    }
}

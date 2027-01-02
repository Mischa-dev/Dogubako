//! Versioned HTTP API (`/api/v1`).

use crate::auth::{self, Admin, ClientIp, LOCAL_USER_ID};
use crate::authz::{Policy, Principal, Role};
use crate::config::AuthMode;
use crate::db::{now, UserRow};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, DownloadState};
use crate::storage::QuotaError;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use dogubako_core::engine::ToolInfo;
use dogubako_core::error::ToolError;
use dogubako_core::manifest::{ExtensionSettings, ExtensionStatus};
use dogubako_core::spec::{Category, Permission};
use dogubako_mcp::FileView;
use dogubako_mcp::{JobView, ResultView};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub fn router(state: AppState) -> Router<AppState> {
    let upload_limit = (state.cfg.max_upload_mb as usize)
        .saturating_mul(1024 * 1024)
        .saturating_add(1024 * 1024);
    Router::new()
        .route("/status", get(status))
        .route("/setup", post(setup))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/me", get(me))
        .route("/auth/password", post(change_password))
        .route("/tools", get(list_tools))
        .route("/tools/available", get(available_tools))
        .route("/tools/{id}", get(get_tool))
        .route("/tools/{id}/run", post(run_tool))
        .route("/tools/{id}/check", post(check_tool))
        .route("/categories", get(categories))
        .route("/packs", get(packs))
        .route("/jobs", get(list_jobs))
        .route("/jobs/{id}", get(get_job).delete(delete_job))
        .route("/jobs/{id}/events", get(job_events))
        .route("/jobs/{id}/cancel", post(cancel_job))
        .route("/jobs/{id}/artifacts.zip", get(job_zip))
        .route(
            "/files",
            get(list_files)
                .post(upload_multipart)
                .layer(DefaultBodyLimit::max(upload_limit)),
        )
        .route(
            "/files/raw",
            put(upload_raw).layer(DefaultBodyLimit::max(upload_limit)),
        )
        .route("/files/{id}", get(get_file).delete(delete_file))
        .route("/files/{id}/content", get(file_content))
        .route("/tokens", get(my_tokens).post(create_my_token))
        .route("/tokens/{id}", delete(revoke_token))
        .route("/deps", get(deps))
        .route("/deps/refresh", post(deps_refresh))
        .route("/models", get(models))
        .route("/models/{id}/download", post(model_download))
        .route("/models/{id}", delete(model_delete))
        .route("/extensions", get(extensions))
        .route("/admin/reload", post(admin_reload))
        .route("/tools/events", get(tools_events))
        .route("/extensions/settings", get(extension_settings_list))
        .route("/extensions/{id}/settings", put(extension_configure))
        .route("/extensions/install", post(extension_install))
        .route("/extensions/{id}", delete(extension_uninstall))
        .route("/extensions/{id}/test", post(extension_test))
        .route("/extensions/{id}/promote", post(extension_promote))
        .route("/store", get(store_search))
        .route("/store/installed", get(store_installed))
        .route("/store/install", post(store_install))
        .route("/store/update", post(store_update))
        .route("/admin/users", get(admin_users).post(admin_create_user))
        .route(
            "/admin/users/{id}",
            axum::routing::patch(admin_update_user).delete(admin_delete_user),
        )
        .route("/admin/users/{id}/password", post(admin_set_password))
        .route("/admin/tokens", get(admin_tokens).post(admin_create_token))
        .route("/admin/audit", get(admin_audit))
        .route("/admin/config", get(admin_config))
        .route("/admin/packs", get(admin_packs))
        .route("/admin/packs/cleanup", post(admin_packs_cleanup))
        .route("/admin/packs/{id}", put(admin_set_pack))
        .route("/openapi.json", get(openapi))
        .merge(crate::assistant::router())
}

// ---------------------------------------------------------------- status & auth

async fn status(State(s): State<AppState>) -> Json<Value> {
    Json(json!({
        "name": "dogubako",
        "instance_name": s.cfg.instance_name,
        "version": env!("CARGO_PKG_VERSION"),
        "auth": if s.cfg.auth == AuthMode::None { "none" } else { "required" },
        "setup_required": s.setup_required(),
        "mcp_enabled": s.cfg.mcp_enabled,
        "tools": s.engine.registry().len(),
        "mode": "server",
        "max_upload_mb": s.cfg.max_upload_mb,
        "assistant": s.cfg.assistant_enabled,
    }))
}

#[derive(Deserialize)]
struct SetupReq {
    setup_token: String,
    username: String,
    password: String,
}

async fn setup(
    State(s): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(r): Json<SetupReq>,
) -> ApiResult<Response> {
    if !s.login_limiter.check(&format!("setup:{ip}")) {
        return Err(ApiError::too_many("too many attempts; try again later"));
    }
    // Hold the lock until the owner exists, so two concurrent requests with
    // the token cannot both create an owner account.
    let mut token = s.setup_token.lock().unwrap();
    let expected = token
        .clone()
        .ok_or_else(|| ApiError::conflict("setup already completed"))?;
    if !auth::constant_time_eq(r.setup_token.trim(), &expected) {
        s.db.audit(&r.username, "setup", "", "denied", &ip, "bad setup token");
        return Err(ApiError::forbidden(
            "invalid setup token (see the server log)",
        ));
    }
    auth::validate_username(&r.username)?;
    auth::validate_password(&r.password)?;
    let hash = auth::hash_password(&r.password).map_err(ApiError::internal)?;
    let id = format!("u_{}", auth::random_token(8));
    s.db.create_user(
        &id,
        &r.username,
        Some(&hash),
        Role::Owner,
        &Policy::for_role(Role::Owner),
        "Instance owner",
    )?;
    *token = None;
    drop(token);
    s.db.audit(
        &r.username,
        "setup",
        &id,
        "ok",
        &ip,
        "owner account created",
    );
    start_session(&s, &id, &ip, "")
}

fn start_session(s: &AppState, user_id: &str, ip: &str, ua: &str) -> ApiResult<Response> {
    let sid = auth::random_token(32);
    let csrf = auth::random_token(16);
    let ttl = (s.cfg.session_hours as i64) * 3600;
    s.db.create_session(&auth::sha256_hex(&sid), user_id, &csrf, ttl, ip, ua)?;
    let user =
        s.db.user(user_id)
            .ok_or_else(|| ApiError::internal("user vanished"))?;
    let mut resp =
        Json(json!({"ok": true, "csrf_token": csrf, "user": user_json(&user)})).into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&auth::session_cookie(&sid, ttl, s.cfg.secure_cookies)).unwrap(),
    );
    Ok(resp)
}

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
}

async fn login(
    State(s): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(r): Json<LoginReq>,
) -> ApiResult<Response> {
    if s.cfg.auth == AuthMode::None {
        return Err(ApiError::bad_request(
            "authentication is disabled on this instance",
        ));
    }
    let ukey = format!("user:{}", r.username.to_lowercase());
    if !s.login_limiter.check(&format!("ip:{ip}")) || !s.login_limiter.check(&ukey) {
        s.db.audit(&r.username, "login", "", "rate_limited", &ip, "");
        return Err(ApiError::too_many(
            "too many login attempts; try again in a few minutes",
        ));
    }
    let user = s.db.user_by_name(&r.username);
    let ok = match &user {
        Some(u) if !u.disabled && u.role != Role::Agent => u
            .password_hash
            .as_deref()
            .map(|h| auth::verify_password(&r.password, h))
            .unwrap_or(false),
        _ => {
            auth::dummy_verify();
            false
        }
    };
    if !ok {
        s.db.audit(&r.username, "login", "", "denied", &ip, "");
        return Err(ApiError::unauthorized("invalid username or password"));
    }
    let user = user.unwrap();
    s.login_limiter.reset(&ukey);
    s.db.touch_user(&user.id);
    s.db.audit(&user.username, "login", &user.id, "ok", &ip, "");
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect::<String>();
    start_session(&s, &user.id, &ip, &ua)
}

async fn logout(
    State(s): State<AppState>,
    headers: HeaderMap,
    p: Principal,
) -> ApiResult<Response> {
    if let Some(c) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        for kv in c.split(';') {
            if let Some(v) = kv
                .trim()
                .strip_prefix(&format!("{}=", auth::SESSION_COOKIE))
            {
                s.db.delete_session(&auth::sha256_hex(v));
            }
        }
    }
    s.db.audit(&p.username, "logout", &p.user_id, "ok", "", "");
    let mut resp = Json(json!({"ok": true})).into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&auth::session_cookie("", 0, s.cfg.secure_cookies)).unwrap(),
    );
    Ok(resp)
}

fn user_json(u: &UserRow) -> Value {
    json!({
        "id": u.id, "username": u.username, "role": u.role, "policy": u.policy,
        "disabled": u.disabled, "created_at": u.created_at, "last_seen_at": u.last_seen_at,
        "description": u.description, "kind": if u.role == Role::Agent { "agent" } else { "user" },
    })
}

async fn me(State(s): State<AppState>, p: Principal) -> Json<Value> {
    let used = s.db.storage_used(&p.user_id);
    // Who a user can ask to install a program or model.
    let admins: Vec<String> =
        s.db.users()
            .into_iter()
            .filter(|u| u.role.is_admin() && !u.disabled)
            .map(|u| u.username)
            .collect();
    Json(json!({
        "user": {"id": p.user_id, "username": p.username, "role": p.role, "is_admin": p.is_admin(), "via": p.via},
        "csrf_token": p.csrf,
        "permissions": p.permissions(s.host_fs_enabled()).0,
        "policy": p.policy,
        "token_scope": p.token_scope,
        "storage": {"used": used, "quota": p.quota_bytes(s.cfg.user_quota_mb)},
        "max_upload": p.max_upload_bytes(s.cfg.max_upload_mb),
        "admins": admins,
    }))
}

#[derive(Deserialize)]
struct PwChange {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(s): State<AppState>,
    p: Principal,
    ClientIp(ip): ClientIp,
    Json(r): Json<PwChange>,
) -> ApiResult<Json<Value>> {
    let u =
        s.db.user(&p.user_id)
            .ok_or_else(|| ApiError::not_found("user"))?;
    if p.via != "session"
        || !u
            .password_hash
            .as_deref()
            .map(|h| auth::verify_password(&r.current_password, h))
            .unwrap_or(false)
    {
        return Err(ApiError::forbidden("current password is incorrect"));
    }
    auth::validate_password(&r.new_password)?;
    s.db.set_password(
        &u.id,
        &auth::hash_password(&r.new_password).map_err(ApiError::internal)?,
    )?;
    s.db.audit(&p.username, "password.change", &u.id, "ok", &ip, "");
    Ok(Json(json!({"ok": true, "relogin": true})))
}

// ---------------------------------------------------------------- tools

#[derive(Deserialize)]
struct ToolQuery {
    q: Option<String>,
    category: Option<String>,
    #[serde(default)]
    all: bool,
}

fn tool_json(s: &AppState, p: &Principal, info: &ToolInfo) -> Value {
    let mut v = serde_json::to_value(info).unwrap_or_default();
    let perms = p.permissions(s.host_fs_enabled());
    let missing: Vec<&str> = perms
        .missing(&info.spec.permissions)
        .iter()
        .map(|x| x.id())
        .collect();
    v["permitted"] = json!(p.can_use(&info.spec) && missing.is_empty());
    if !missing.is_empty() {
        v["missing_permissions"] = json!(missing);
    }
    v["input_schema"] = dogubako_core::schema::input_schema(&info.spec, "id");
    v
}

async fn list_tools(
    State(s): State<AppState>,
    p: Principal,
    Query(q): Query<ToolQuery>,
) -> Json<Value> {
    let specs: Vec<_> = match q.q.as_deref().filter(|x| !x.trim().is_empty()) {
        Some(query) => s
            .engine
            .registry()
            .search(query)
            .into_iter()
            .cloned()
            .collect(),
        None => s.engine.registry().specs().cloned().collect(),
    };
    let tools: Vec<Value> = specs
        .iter()
        .filter(|spec| {
            q.category
                .as_deref()
                .map(|c| spec.category.id() == c)
                .unwrap_or(true)
        })
        .filter(|spec| q.all && p.is_admin() && !spec.dev || p.can_use(spec))
        .map(|spec| tool_json(&s, &p, &s.engine.info(spec)))
        .collect();
    Json(json!({"tools": tools, "count": tools.len()}))
}

/// Refresh the cached store index in the background once it is this old.
const STORE_REFRESH_SECS: u64 = 3600;

/// Tools the caller could add: built-ins of turned-off packs they may use,
/// and store tools from the cached index (refreshed in the background when stale).
/// `can_install` says whether this caller may install each one.
async fn available_tools(State(s): State<AppState>, p: Principal) -> Json<Value> {
    use dogubako_core::store;
    let ext = s.cfg.extensions_dir();
    // Scoped tokens never see store metadata; people do, so they can ask.
    let url = s.cfg.store_url().filter(|_| p.token_scope.is_none());
    let index = url.as_deref().and_then(|u| store::cached_index(u, &ext));
    if let Some(url) = url.filter(|u| store::cache_is_stale(u, &ext, STORE_REFRESH_SECS)) {
        store::refresh_in_background(&url, &ext, &s.engine.config.net);
    }
    let perms = p.permissions(s.host_fs_enabled());
    let store_ok = p.is_admin() && s.cfg.allow_extension_install;
    let tools: Vec<Value> = store::available(&s.engine, index.as_ref(), |spec| {
        p.can_use(spec) && perms.missing(&spec.permissions).is_empty()
    })
    .into_iter()
    .map(|t| {
        let can = if t.source == "store" {
            store_ok
        } else {
            p.is_admin()
        };
        let mut v = serde_json::to_value(&t).unwrap_or_default();
        v["can_install"] = json!(can);
        v
    })
    .collect();
    Json(json!({ "tools": tools }))
}

async fn get_tool(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let tools = s.engine.snapshot();
    let visible = tools
        .catalog
        .find(&id)
        .is_some_and(|t| p.is_admin() && !t.spec().dev || p.can_use(t.spec()));
    if !visible {
        return Err(ApiError::not_found("unknown tool"));
    }
    let t = tools.find(&id).map_err(|e| match e {
        ToolError::NotInstalled { .. } => ApiError::from(e),
        _ => ApiError::not_found("unknown tool"),
    })?;
    Ok(Json(tool_json(&s, &p, &s.engine.info(t.spec()))))
}

/// Built-in tool packs: tool count, on/off, and the engines and models used.
async fn packs(State(s): State<AppState>, _p: Principal) -> Json<Value> {
    Json(json!({"packs": s.engine.packs()}))
}

fn packs_view(s: &AppState) -> Value {
    let unused = s.engine.unused_downloads();
    let unused_bytes: u64 = unused.iter().map(|u| u.bytes).sum();
    json!({"packs": s.engine.packs(), "unused": unused, "unused_bytes": unused_bytes})
}

/// Packs with what turning one off can free (admins only).
async fn admin_packs(State(s): State<AppState>, Admin(_): Admin) -> Json<Value> {
    Json(packs_view(&s))
}

#[derive(Deserialize)]
struct SetPack {
    enabled: bool,
}

/// Turn a pack on or off for everyone, now and after restarts.
async fn admin_set_pack(
    State(s): State<AppState>,
    Admin(p): Admin,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
    Json(body): Json<SetPack>,
) -> ApiResult<Json<Value>> {
    if dogubako_core::packs::builtin_pack(&id).is_none() {
        return Err(ApiError::not_found(format!("unknown pack '{id}'")));
    }
    let (engine, file, pack) = (s.engine.clone(), s.cfg.packs_file(), id.clone());
    let report = tokio::task::spawn_blocking(move || {
        engine.edit_pack(&pack, body.enabled, |next| next.save(&file))
    })
    .await
    .map_err(|e| ApiError::internal(format!("pack change failed: {e}")))?
    .map_err(|e| ApiError::internal(format!("could not save packs: {e}")))?;
    s.db.audit(
        &p.username,
        if body.enabled {
            "packs.enable"
        } else {
            "packs.disable"
        },
        &id,
        "ok",
        &ip,
        &format!("{} tools", report.tools),
    );
    let mut v = packs_view(&s);
    v["reload"] = json!(report);
    Ok(Json(v))
}

#[derive(Deserialize)]
struct Cleanup {
    #[serde(default)]
    ids: Option<Vec<String>>,
}

/// Delete engines and models that no turned-on pack uses.
async fn admin_packs_cleanup(
    State(s): State<AppState>,
    Admin(p): Admin,
    ClientIp(ip): ClientIp,
    Json(body): Json<Cleanup>,
) -> ApiResult<Json<Value>> {
    if s.jobs.running_count() > 0 {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "jobs_running",
            "Jobs are queued or running; delete unused downloads once they finish",
        ));
    }
    let ids = body.ids;
    let removed = s
        .engine
        .remove_unused(ids.as_deref())
        .map_err(ApiError::from)?;
    let freed: u64 = removed.iter().map(|u| u.bytes).sum();
    s.db.audit(
        &p.username,
        "packs.cleanup",
        "downloads",
        "ok",
        &ip,
        &format!("removed {} ({freed} bytes)", removed.len()),
    );
    let mut v = packs_view(&s);
    v["removed"] = json!(removed);
    v["freed_bytes"] = json!(freed);
    Ok(Json(v))
}

async fn categories(State(s): State<AppState>, p: Principal) -> Json<Value> {
    let cats: Vec<Value> = Category::ALL
        .iter()
        .map(|c| {
            let n = s
                .engine
                .registry()
                .by_category(*c)
                .filter(|t| p.can_use(t))
                .count();
            json!({"id": c.id(), "label": c.label(), "description": c.description(), "count": n})
        })
        .collect();
    Json(json!({"categories": cats}))
}

#[derive(Deserialize)]
struct RunReq {
    #[serde(default)]
    params: Map<String, Value>,
    /// Seconds to wait for completion before returning (default 30, max 600).
    wait_seconds: Option<u64>,
    /// Live/auto-refresh runs: still executed, authorized and audited, but hidden from job history.
    #[serde(default)]
    ephemeral: bool,
}

fn job_out(s: &AppState, mut j: JobView) -> Value {
    if let Some(r) = j.result.as_mut() {
        for a in &mut r.artifacts {
            if let Some(u) = &a.url {
                a.url = Some(s.absolute(u));
            }
        }
    }
    serde_json::to_value(j).unwrap_or_default()
}

#[derive(Deserialize)]
struct CheckReq {
    #[serde(default)]
    params: Map<String, Value>,
}

/// Pre-run check of a tool's inputs: `{"ok": true}` or `{"ok": false, "error": ...}`.
async fn check_tool(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    Json(r): Json<CheckReq>,
) -> Json<Value> {
    Json(match s.jobs.check(&p, &id, r.params).await {
        Ok(()) => json!({"ok": true}),
        Err(e) => json!({"ok": false, "error": e}),
    })
}

async fn run_tool(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    Json(r): Json<RunReq>,
) -> ApiResult<Response> {
    let job = s.jobs.submit(
        &p,
        &id,
        r.params,
        if r.ephemeral {
            "ephemeral"
        } else if p.via == "token" {
            "api"
        } else {
            "web"
        },
        s.cfg.user_quota_mb,
    )?;
    let wait = Duration::from_secs(r.wait_seconds.unwrap_or(30).min(600));
    let job = s.jobs.wait(&p.user_id, &job.id, wait).await.unwrap_or(job);
    let code = if job.status.is_terminal() {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Ok((code, Json(job_out(&s, job))).into_response())
}

// ---------------------------------------------------------------- jobs

#[derive(Deserialize)]
struct JobsQuery {
    limit: Option<i64>,
    #[serde(default)]
    all: bool,
}

async fn list_jobs(
    State(s): State<AppState>,
    p: Principal,
    Query(q): Query<JobsQuery>,
) -> Json<Value> {
    let owner = if q.all && p.is_admin() {
        None
    } else {
        Some(p.user_id.as_str())
    };
    let jobs: Vec<Value> =
        s.db.jobs(owner, q.limit.unwrap_or(50).clamp(1, 500))
            .into_iter()
            .map(|j| {
                let live = j
                    .owner
                    .as_deref()
                    .and_then(|o| s.jobs.get(o, &j.id))
                    .unwrap_or(j);
                job_out(&s, live)
            })
            .collect();
    Json(json!({"jobs": jobs}))
}

#[derive(Deserialize)]
struct WaitQuery {
    wait_seconds: Option<u64>,
}

async fn get_job(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    Query(q): Query<WaitQuery>,
) -> ApiResult<Json<Value>> {
    let wait = Duration::from_secs(q.wait_seconds.unwrap_or(0).min(600));
    let j = s
        .jobs
        .wait(&p.user_id, &id, wait)
        .await
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    Ok(Json(job_out(&s, j)))
}

async fn cancel_job(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    s.jobs
        .cancel(&p.user_id, &id)
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    let j = s
        .jobs
        .wait(&p.user_id, &id, Duration::from_secs(5))
        .await
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    Ok(Json(job_out(&s, j)))
}

async fn delete_job(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let j = s
        .jobs
        .get(&p.user_id, &id)
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    if !j.status.is_terminal() {
        return Err(ApiError::conflict("job is still running; cancel it first"));
    }
    for f in s.db.files_for_job(&id) {
        if f.owner_id == p.user_id {
            s.storage.delete(&f)?;
        }
    }
    s.db.delete_job(&id)?;
    Ok(Json(json!({"ok": true})))
}

async fn job_events(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let initial = s
        .jobs
        .get(&p.user_id, &id)
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    let rx = s.jobs.subscribe(&p.user_id, &id);
    let state = s.clone();
    let stream = async_stream_job(state, initial, rx);
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}

fn async_stream_job(
    s: AppState,
    initial: JobView,
    rx: Option<tokio::sync::watch::Receiver<JobView>>,
) -> impl futures::Stream<Item = Result<Event, std::convert::Infallible>> {
    let first = futures::stream::once({
        let s = s.clone();
        let v = initial.clone();
        async move {
            Ok(Event::default()
                .event("job")
                .data(job_out(&s, v).to_string()))
        }
    });
    let rest = match rx {
        Some(rx) if !initial.status.is_terminal() => {
            tokio_stream::wrappers::WatchStream::from_changes(rx)
                .scan(false, |done, v: JobView| {
                    if *done {
                        return futures::future::ready(None);
                    }
                    *done = v.status.is_terminal();
                    futures::future::ready(Some(v))
                })
                .map(move |v| {
                    Ok(Event::default()
                        .event("job")
                        .data(job_out(&s, v).to_string()))
                })
                .boxed()
        }
        _ => futures::stream::empty().boxed(),
    };
    first.chain(rest)
}

async fn job_zip(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let job = s
        .jobs
        .get(&p.user_id, &id)
        .ok_or_else(|| ApiError::not_found("job not found"))?;
    let folders: std::collections::HashMap<String, String> = job
        .result
        .iter()
        .flat_map(|r| &r.artifacts)
        .filter_map(|a| {
            let rel = dogubako_core::util::plain_rel_path(a.rel_path.as_deref()?)?;
            let rel = rel
                .iter()
                .map(|c| c.to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            Some((a.id.clone()?, rel))
        })
        .collect();
    let files: Vec<_> =
        s.db.files_for_job(&id)
            .into_iter()
            .filter(|f| f.owner_id == p.user_id)
            .collect();
    if files.is_empty() {
        return Err(ApiError::not_found("job has no output files"));
    }
    let tmp = tempfile::NamedTempFile::new_in(s.cfg.tmp_dir())?;
    let path = tmp.path().to_path_buf();
    let files2 = files.clone();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let f = std::fs::File::create(&path)?;
        let mut z = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut used = std::collections::HashSet::new();
        for file in &files2 {
            let base = folders
                .get(&file.view.id)
                .cloned()
                .unwrap_or_else(|| file.view.name.clone());
            let mut name = base.clone();
            let mut i = 2;
            while !used.insert(name.clone()) {
                name = match base.rsplit_once('/') {
                    Some((dir, leaf)) => {
                        format!(
                            "{dir}/{}",
                            dogubako_core::util::suffixed(leaf, &i.to_string(), None)
                        )
                    }
                    None => dogubako_core::util::suffixed(&base, &i.to_string(), None),
                };
                i += 1;
            }
            z.start_file(name, opts).map_err(std::io::Error::other)?;
            let mut src = std::fs::File::open(&file.path)?;
            std::io::copy(&mut src, &mut z)?;
        }
        z.finish().map_err(std::io::Error::other)?;
        Ok(())
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    let file = tokio::fs::File::open(tmp.path()).await?;
    let len = file.metadata().await?.len();
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(file));
    // tmp is deleted when dropped; the open handle keeps data readable on Unix.
    #[cfg(unix)]
    drop(tmp);
    #[cfg(not(unix))]
    std::mem::forget(tmp);
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_LENGTH, len)
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"dogubako-{id}.zip\""),
        )
        .body(body)
        .unwrap())
}

// ---------------------------------------------------------------- files

async fn list_files(State(s): State<AppState>, p: Principal) -> Json<Value> {
    let used = s.db.storage_used(&p.user_id);
    Json(
        json!({"files": s.storage.list(&p.user_id), "used": used, "quota": p.quota_bytes(s.cfg.user_quota_mb)}),
    )
}

/// Early rejection before reading an upload when the account is already full.
/// The binding check happens atomically in [`store_upload`].
async fn check_quota(s: &AppState, p: &Principal, incoming: u64) -> ApiResult<()> {
    let used = s.db.storage_used(&p.user_id);
    if used + incoming > p.quota_bytes(s.cfg.user_quota_mb) {
        return Err(ApiError::too_large("storage quota exceeded"));
    }
    Ok(())
}

/// Store an uploaded temp file if it fits the quota (checked atomically with
/// all other writers); the temp file is removed when it does not.
fn store_upload(
    s: &AppState,
    p: &Principal,
    name: &str,
    path: &std::path::Path,
    size: u64,
) -> ApiResult<FileView> {
    let quota = p.quota_bytes(s.cfg.user_quota_mb);
    match s.storage.with_quota(&p.user_id, quota, size, || {
        s.storage.store(&p.user_id, name, path, "upload", None)
    }) {
        Ok(v) => Ok(v),
        Err(e) => {
            let _ = std::fs::remove_file(path);
            Err(match e {
                QuotaError::Exceeded { .. } => ApiError::too_large(e.to_string()),
                QuotaError::Io(io) => io.into(),
            })
        }
    }
}

async fn upload_multipart(
    State(s): State<AppState>,
    p: Principal,
    mut mp: Multipart,
) -> ApiResult<Json<Value>> {
    let max = p.max_upload_bytes(s.cfg.max_upload_mb);
    let mut out = vec![];
    while let Some(mut field) = mp
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("invalid multipart body: {e}")))?
    {
        let Some(name) = field.file_name().map(|n| n.to_string()) else {
            continue;
        };
        check_quota(&s, &p, 0).await?;
        let tmp = tempfile::NamedTempFile::new_in(s.cfg.tmp_dir())?;
        let (std_file, tmp_path) = tmp.into_parts();
        let mut f = tokio::fs::File::from_std(std_file);
        let mut written: u64 = 0;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| ApiError::bad_request(format!("upload interrupted: {e}")))?
        {
            written += chunk.len() as u64;
            if written > max {
                return Err(ApiError::too_large(format!(
                    "file exceeds the upload limit of {} MB",
                    max / 1024 / 1024
                )));
            }
            f.write_all(&chunk).await?;
        }
        f.flush().await?;
        drop(f);
        check_quota(&s, &p, written).await?;
        let path = tmp_path
            .keep()
            .map_err(|e| ApiError::internal(e.to_string()))?;
        out.push(store_upload(&s, &p, &name, &path, written)?);
    }
    if out.is_empty() {
        return Err(ApiError::bad_request("no file fields in upload"));
    }
    s.db.audit(
        &p.username,
        "file.upload",
        &out.iter()
            .map(|f| f.id.clone())
            .collect::<Vec<_>>()
            .join(","),
        "ok",
        "",
        "",
    );
    Ok(Json(json!({"files": out})))
}

#[derive(Deserialize)]
struct RawQuery {
    name: String,
}

async fn upload_raw(
    State(s): State<AppState>,
    p: Principal,
    Query(q): Query<RawQuery>,
    body: Body,
) -> ApiResult<Json<Value>> {
    let max = p.max_upload_bytes(s.cfg.max_upload_mb);
    check_quota(&s, &p, 0).await?;
    let tmp = tempfile::NamedTempFile::new_in(s.cfg.tmp_dir())?;
    let (std_file, tmp_path) = tmp.into_parts();
    let mut f = tokio::fs::File::from_std(std_file);
    let mut stream = body.into_data_stream();
    let mut written = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| ApiError::bad_request(format!("upload interrupted: {e}")))?;
        written += chunk.len() as u64;
        if written > max {
            return Err(ApiError::too_large("file exceeds the upload limit"));
        }
        f.write_all(&chunk).await?;
    }
    f.flush().await?;
    drop(f);
    check_quota(&s, &p, written).await?;
    let path = tmp_path
        .keep()
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let view = store_upload(&s, &p, &q.name, &path, written)?;
    s.db.audit(&p.username, "file.upload", &view.id, "ok", "", "raw");
    Ok(Json(serde_json::to_value(view).unwrap()))
}

async fn get_file(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let f = s
        .storage
        .get(&p.user_id, &id)
        .ok_or_else(|| ApiError::not_found("file not found"))?;
    Ok(Json(serde_json::to_value(f.view).unwrap()))
}

async fn delete_file(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let f = s
        .storage
        .get(&p.user_id, &id)
        .ok_or_else(|| ApiError::not_found("file not found"))?;
    s.storage.delete(&f)?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct ContentQuery {
    /// `1`/`true` → inline preview for safe types.
    #[serde(default)]
    inline: Option<String>,
}

/// MIME types safe to render inline in the browser (no active content).
fn inline_safe(mime: &str) -> bool {
    (mime.starts_with("image/") && mime != "image/svg+xml")
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
        || matches!(
            mime,
            "application/pdf"
                | "text/plain"
                | "image/svg+xml"
                | "application/json"
                | "text/csv"
                | "text/vtt"
        )
}

async fn file_content(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    Query(q): Query<ContentQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let f = s
        .storage
        .get(&p.user_id, &id)
        .ok_or_else(|| ApiError::not_found("file not found"))?;
    let file = tokio::fs::File::open(&f.path)
        .await
        .map_err(|_| ApiError::not_found("file content missing"))?;
    let len = file.metadata().await?.len();
    let inline =
        matches!(q.inline.as_deref(), Some("1" | "true" | "yes")) && inline_safe(&f.view.mime);
    // Text-like types are served as text/plain when inline to avoid script execution.
    let ctype = if inline
        && matches!(
            f.view.mime.as_str(),
            "application/json" | "text/csv" | "text/vtt"
        ) {
        "text/plain; charset=utf-8".to_string()
    } else {
        f.view.mime.clone()
    };
    let disp = format!(
        "{}; filename=\"{}\"; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        f.view.name.replace(['"', '\\', '\r', '\n'], "_"),
        percent_encode(&f.view.name)
    );
    let mut builder = Response::builder()
        .header(header::CONTENT_TYPE, ctype)
        .header(header::CONTENT_DISPOSITION, disp)
        .header("x-content-type-options", "nosniff")
        .header(
            "content-security-policy",
            // The browser's PDF viewer cannot run in a sandboxed document;
            // everything else is fully sandboxed.
            if inline && f.view.mime == "application/pdf" {
                "default-src 'none'; object-src 'self'; plugin-types application/pdf"
            } else {
                "default-src 'none'; img-src 'self' data:; media-src 'self'; style-src 'unsafe-inline'; sandbox"
            },
        )
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "private, max-age=3600");
    // Simple single-range support for media seeking.
    if let Some(range) = headers
        .get(header::RANGE)
        .and_then(|r| r.to_str().ok())
        .and_then(|r| parse_range(r, len))
    {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let (start, end) = range;
        let mut file = file;
        file.seek(std::io::SeekFrom::Start(start)).await?;
        let take = file.take(end - start + 1);
        builder = builder
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
            .header(header::CONTENT_LENGTH, end - start + 1);
        return Ok(builder
            .body(Body::from_stream(tokio_util::io::ReaderStream::new(take)))
            .unwrap());
    }
    Ok(builder
        .header(header::CONTENT_LENGTH, len)
        .body(Body::from_stream(tokio_util::io::ReaderStream::new(file)))
        .unwrap())
}

fn parse_range(h: &str, len: u64) -> Option<(u64, u64)> {
    let r = h.strip_prefix("bytes=")?;
    if r.contains(',') || len == 0 {
        return None;
    }
    let (a, b) = r.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len - 1)
    } else {
        let start: u64 = a.parse().ok()?;
        let end: u64 = if b.is_empty() {
            len - 1
        } else {
            b.parse::<u64>().ok()?.min(len - 1)
        };
        (start, end)
    };
    (start <= end && start < len).then_some((start, end))
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

// ---------------------------------------------------------------- tokens

#[derive(Deserialize)]
struct TokenReq {
    name: String,
    /// Owner of the token (admin only; defaults to the caller).
    user_id: Option<String>,
    expires_days: Option<i64>,
    scope: Option<Policy>,
}

fn create_token_for(
    s: &AppState,
    actor: &Principal,
    target: &UserRow,
    r: &TokenReq,
) -> ApiResult<Value> {
    if r.name.trim().is_empty() || r.name.len() > 100 {
        return Err(ApiError::bad_request("token name must be 1-100 characters"));
    }
    if let Some(sc) = &r.scope {
        sc.validate().map_err(ApiError::bad_request)?;
    }
    let (plain, hash, prefix) = auth::new_api_token();
    let id = format!("t_{}", auth::random_token(8));
    let expires = r.expires_days.filter(|d| *d > 0).map(|d| now() + d * 86400);
    s.db.create_token(
        &id,
        &target.id,
        r.name.trim(),
        &hash,
        &prefix,
        r.scope.as_ref(),
        expires,
    )?;
    s.db.audit(
        &actor.username,
        "token.create",
        &format!("{id} for {}", target.username),
        "ok",
        "",
        &r.name,
    );
    Ok(
        json!({"id": id, "token": plain, "prefix": prefix, "expires_at": expires, "note": "Store this token now; it cannot be shown again."}),
    )
}

async fn my_tokens(State(s): State<AppState>, p: Principal) -> Json<Value> {
    Json(json!({"tokens": s.db.tokens(Some(&p.user_id))}))
}

async fn create_my_token(
    State(s): State<AppState>,
    p: Principal,
    Json(r): Json<TokenReq>,
) -> ApiResult<Json<Value>> {
    if p.via == "token" {
        return Err(ApiError::forbidden("tokens cannot mint other tokens"));
    }
    if r.user_id.as_deref().is_some_and(|u| u != p.user_id) {
        return Err(ApiError::forbidden(
            "use the admin endpoint to create tokens for others",
        ));
    }
    let u =
        s.db.user(&p.user_id)
            .ok_or_else(|| ApiError::not_found("user"))?;
    Ok(Json(create_token_for(&s, &p, &u, &r)?))
}

async fn revoke_token(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let owner =
        s.db.token_owner(&id)
            .ok_or_else(|| ApiError::not_found("token not found"))?;
    if owner != p.user_id && !p.is_admin() {
        return Err(ApiError::not_found("token not found"));
    }
    s.db.revoke_token(&id)?;
    s.db.audit(&p.username, "token.revoke", &id, "ok", "", "");
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- deps, models, extensions

async fn deps(State(s): State<AppState>, _p: Principal) -> Json<Value> {
    let deps = s.engine.deps.all();
    let mut used_by: std::collections::HashMap<String, Vec<String>> = Default::default();
    for spec in s.engine.registry().specs() {
        for d in &spec.requires {
            used_by.entry(d.clone()).or_default().push(spec.id.clone());
        }
    }
    let list: Vec<Value> = deps
        .into_iter()
        .map(|d| {
            let mut v = serde_json::to_value(&d).unwrap();
            v["path"] = Value::Null; // don't disclose host paths
            v["used_by"] = json!(used_by.get(&d.id).cloned().unwrap_or_default());
            v
        })
        .collect();
    Json(json!({
        "dependencies": list,
        "platform": dogubako_core::spec::Platform::current(),
        "docker_image": dogubako_core::deps::in_docker_image(),
    }))
}

async fn deps_refresh(State(s): State<AppState>, Admin(_): Admin) -> Json<Value> {
    s.engine.deps.refresh();
    Json(json!({"ok": true}))
}

async fn models(State(s): State<AppState>, _p: Principal) -> Json<Value> {
    let downloads: Vec<DownloadState> = s.downloads.lock().unwrap().values().cloned().collect();
    let models: Vec<Value> = s
        .engine
        .models
        .list()
        .into_iter()
        .map(|m| {
            let mut v = serde_json::to_value(&m).unwrap();
            v["path"] = Value::Null;
            v
        })
        .collect();
    Json(json!({"models": models, "downloads": downloads}))
}

async fn model_download(
    State(s): State<AppState>,
    Admin(p): Admin,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    if dogubako_core::models::model_spec(&id).is_none() {
        return Err(ApiError::not_found("unknown model"));
    }
    {
        let mut d = s.downloads.lock().unwrap();
        if d.get(&id)
            .map(|x| x.status == "downloading")
            .unwrap_or(false)
        {
            return Err(ApiError::conflict("already downloading"));
        }
        d.insert(
            id.clone(),
            DownloadState {
                model: id.clone(),
                done: 0,
                total: 0,
                status: "downloading".into(),
                error: None,
            },
        );
    }
    s.db.audit(&p.username, "model.download", &id, "started", "", "");
    let st = s.clone();
    tokio::spawn(async move {
        let st2 = st.clone();
        let mid = id.clone();
        let res = st
            .engine
            .models
            .download(
                &id,
                move |done, total| {
                    if let Some(x) = st2.downloads.lock().unwrap().get_mut(&mid) {
                        x.done = done;
                        x.total = total;
                    }
                },
                Default::default(),
            )
            .await;
        let mut d = st.downloads.lock().unwrap();
        if let Some(x) = d.get_mut(&id) {
            match res {
                Ok(_) => x.status = "done".into(),
                Err(e) => {
                    x.status = "failed".into();
                    x.error = Some(e.to_string());
                }
            }
        }
    });
    Ok(Json(json!({"ok": true})))
}

async fn model_delete(
    State(s): State<AppState>,
    Admin(p): Admin,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    s.engine.models.remove(&id)?;
    s.db.audit(&p.username, "model.delete", &id, "ok", "", "");
    Ok(Json(json!({"ok": true})))
}

/// Extension settings this principal may see: installed extensions' for
/// admins, a dev tool's only for its author (admin or not).
fn visible_settings(p: &Principal, dir: &std::path::Path) -> Vec<ExtensionSettings> {
    dogubako_core::manifest::extension_settings(dir)
        .into_iter()
        .filter(|e| {
            if e.dev {
                p.is_author_key(e.author.as_deref())
            } else {
                p.is_admin()
            }
        })
        .collect()
}

async fn extensions(State(s): State<AppState>, Admin(p): Admin) -> Json<Value> {
    let dir = s.cfg.extensions_dir();
    let settings = visible_settings(&p, &dir);
    Json(json!({"extensions": *s.engine.extensions(), "dir": dir, "settings": settings}))
}

/// Settings for any signed-in user: dev tool authors who are not admins
/// configure their own drafts here.
async fn extension_settings_list(State(s): State<AppState>, p: Principal) -> Json<Value> {
    Json(json!({"settings": visible_settings(&p, &s.cfg.extensions_dir())}))
}

/// Store an extension's settings. Secret values are accepted but never returned.
/// Installed extensions need an admin; a dev tool only its author, and it
/// stays hidden from everyone else.
async fn extension_configure(
    State(s): State<AppState>,
    p: Principal,
    Path(id): Path<String>,
    Json(changes): Json<Map<String, Value>>,
) -> ApiResult<Json<Value>> {
    let dir = s.cfg.extensions_dir();
    let ext = dogubako_core::extensions::configure_as(
        &dir,
        &id,
        &changes,
        &s.engine.config.fs,
        |e| -> Result<(), ApiError> {
            if e.dev && !p.is_author_key(e.author.as_deref()) {
                Err(ToolError::NotFound { id: id.clone() }.into())
            } else if !e.dev && !p.is_admin() {
                Err(ApiError::forbidden("administrator privileges required"))
            } else {
                Ok(())
            }
        },
    )?;
    let keys: Vec<&str> = changes.keys().map(String::as_str).collect();
    s.db.audit(
        &p.username,
        "extension.configure",
        &id,
        "ok",
        &keys.join(","),
        "",
    );
    Ok(Json(json!(ext)))
}

#[derive(Deserialize)]
struct InstallBody {
    /// Manifest text.
    #[serde(default)]
    manifest: Option<String>,
    /// http(s) URL of a manifest, fetched through the network policy.
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    replace: bool,
    /// Install into the dev slot instead: untrusted, usable only by the
    /// caller (this token, or this user), reloaded when edited.
    #[serde(default)]
    dev: bool,
    /// With `dev`: hold the tool to the sandbox for its recorded tests too
    /// (Make a tool sends this; nobody has reviewed the tool yet).
    #[serde(default)]
    sandboxed: bool,
}

/// Install a manifest in one step: validate, copy, pin its SHA-256, reload
/// and run its tests. Id collisions and invalid manifests change nothing.
async fn extension_install(
    State(s): State<AppState>,
    p: Principal,
    ClientIp(ip): ClientIp,
    Json(body): Json<InstallBody>,
) -> ApiResult<Json<Value>> {
    use dogubako_core::extensions as ext;
    // Trusted installs need an unscoped admin; a dev install also accepts an
    // owner's or admin's scoped token (an agent building a tool with it).
    let allowed = if body.dev {
        p.role.is_admin()
    } else {
        p.is_admin()
    };
    if !allowed {
        return Err(ApiError::forbidden("administrator privileges required"));
    }
    if !s.cfg.allow_extension_install {
        return Err(ApiError::forbidden(
            "installing extensions over HTTP is off; set allow_extension_install \
             (DOGUBAKO_ALLOW_EXTENSION_INSTALL=true), or on the host run \
             `dogubako extensions --dir <server extensions folder> install` and restart the server",
        ));
    }
    let text = match (body.manifest, body.url) {
        (Some(m), None) => m,
        (None, Some(u)) if u.starts_with("http://") || u.starts_with("https://") => {
            ext::fetch_manifest(&u, &s.engine.config.net).await?
        }
        (None, Some(_)) => return Err(ApiError::bad_request("url must be http(s)")),
        _ => return Err(ApiError::bad_request("give exactly one of manifest or url")),
    };
    let opts = ext::InstallOptions {
        replace: body.replace,
        sandboxed: body.dev && body.sandboxed,
    };
    let dir = s.cfg.extensions_dir();
    if body.dev {
        // Its tests run with every permission: a scoped token may only
        // install a tool it could run itself.
        // A manifest that doesn't parse gets install_dev's size and parse
        // errors.
        if let Ok(tool) = dogubako_core::manifest::parse_manifest(&text, "dev") {
            let mut spec = dogubako_core::tool::Tool::spec(&tool).clone();
            spec.dev = true;
            spec.author = Some(p.author_key());
            let perms = p.permissions(s.host_fs_enabled());
            if !p.can_use(&spec) || !perms.missing(&spec.permissions).is_empty() {
                return Err(ApiError::forbidden(
                    "this token's scope does not cover that tool or its permissions",
                ));
            }
        }
    }
    let r = if body.dev {
        ext::install_dev(&s.engine, &dir, &text, &p.author_key(), opts).await
    } else {
        ext::install(&s.engine, &dir, &text, opts).await
    };
    let (id, outcome) = match &r {
        Ok(r) if r.passed => (r.id.clone(), "ok"),
        Ok(r) => (r.id.clone(), "tests_failed"),
        Err(_) => (String::new(), "error"),
    };
    let detail = if body.dev { "dev" } else { "" };
    s.db.audit(&p.username, "extension.install", &id, outcome, &ip, detail);
    Ok(Json(json!(r?)))
}

/// Promote a dev tool to trusted: move it out of the dev slot, pin its
/// SHA-256, reload and run its tests. Only a human owner or admin, never a
/// token.
async fn extension_promote(
    State(s): State<AppState>,
    p: Principal,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    if !p.is_human_admin() {
        return Err(ApiError::forbidden(
            "promoting a dev tool needs an owner or admin signed in, not a token",
        ));
    }
    let r = dogubako_core::extensions::promote(&s.engine, &s.cfg.extensions_dir(), &id).await;
    let outcome = match &r {
        Ok(r) if r.passed => "ok",
        Ok(_) => "tests_failed",
        Err(_) => "error",
    };
    s.db.audit(&p.username, "extension.promote", &id, outcome, &ip, "");
    Ok(Json(json!(r?)))
}

#[derive(Deserialize)]
struct UninstallQuery {
    #[serde(default)]
    purge: bool,
}

/// Remove an extension and its trust entry and reload; `?purge=true` also
/// deletes its settings.
async fn extension_uninstall(
    State(s): State<AppState>,
    Admin(p): Admin,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
    Query(q): Query<UninstallQuery>,
) -> ApiResult<Json<Value>> {
    let r = dogubako_core::extensions::uninstall(&s.engine, &s.cfg.extensions_dir(), &id, q.purge)?;
    s.db.audit(
        &p.username,
        "extension.uninstall",
        &id,
        "ok",
        &ip,
        if q.purge { "purge" } else { "" },
    );
    Ok(Json(json!(r)))
}

/// Run an installed extension's tests without reinstalling it.
async fn extension_test(
    State(s): State<AppState>,
    Admin(p): Admin,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    // Tests run the tool's command: a dev tool only for its author.
    let dir = s.cfg.extensions_dir();
    let hidden = match s.engine.registry().get(&id) {
        Some(t) => t.spec().dev && !p.is_author(t.spec()),
        None => {
            let sts = s.engine.extensions();
            let same = |st: &&ExtensionStatus| st.id.as_deref() == Some(id.as_str());
            !sts.iter().filter(same).any(|st| !st.dev)
                && sts
                    .iter()
                    .filter(same)
                    .any(|st| st.dev && !p.is_author_key(st.author.as_deref()))
        }
    };
    if hidden {
        return Err(ApiError::not_found(format!("no extension '{id}'")));
    }
    let r = dogubako_core::extensions::test(&s.engine, &dir, &id).await?;
    Ok(Json(json!(r)))
}

fn install_allowed(s: &AppState) -> ApiResult<()> {
    if s.cfg.allow_extension_install {
        return Ok(());
    }
    Err(ApiError::forbidden(
        "installing extensions over HTTP is off; set allow_extension_install \
         (DOGUBAKO_ALLOW_EXTENSION_INSTALL=true), or on the host run \
         `dogubako store --dir <server extensions folder> install <id>`",
    ))
}

async fn store_index(s: &AppState) -> ApiResult<dogubako_core::store::LoadedIndex> {
    let url = s
        .cfg
        .store_url()
        .ok_or_else(dogubako_core::store::disabled_error)?;
    Ok(
        dogubako_core::store::load_index(&url, &s.cfg.extensions_dir(), &s.engine.config.net)
            .await?,
    )
}

#[derive(Deserialize)]
struct StoreQuery {
    #[serde(default)]
    q: String,
}

/// Search the tool store; uses the cached index when it can't be fetched
/// (`index.offline`).
async fn store_search(
    State(s): State<AppState>,
    Admin(_): Admin,
    Query(q): Query<StoreQuery>,
) -> ApiResult<Json<Value>> {
    use dogubako_core::store;
    let index = store_index(&s).await?;
    let tools = store::search(
        store::annotate(&index.index, &s.engine, &s.cfg.extensions_dir()),
        &q.q,
    );
    Ok(Json(json!({ "index": index, "tools": tools })))
}

/// Tools installed from the store, with their version and available updates.
async fn store_installed(State(s): State<AppState>, Admin(_): Admin) -> ApiResult<Json<Value>> {
    use dogubako_core::store;
    let index = store_index(&s).await?;
    let tools: Vec<_> = store::annotate(&index.index, &s.engine, &s.cfg.extensions_dir())
        .into_iter()
        .filter(|t| t.installed)
        .collect();
    Ok(Json(json!({ "index": index, "tools": tools })))
}

#[derive(Deserialize)]
struct StoreInstallBody {
    id: String,
    /// The version / SHA-256 the admin reviewed; refused once the index differs.
    #[serde(flatten)]
    pin: dogubako_core::store::Pin,
}

/// Install a store tool after checking its SHA-256 against the index (and
/// the version / SHA-256 the admin reviewed, when sent).
async fn store_install(
    State(s): State<AppState>,
    Admin(p): Admin,
    ClientIp(ip): ClientIp,
    Json(body): Json<StoreInstallBody>,
) -> ApiResult<Json<Value>> {
    install_allowed(&s)?;
    let index = store_index(&s).await?;
    let r = dogubako_core::store::install_pinned(
        &s.engine,
        &s.cfg.extensions_dir(),
        &index,
        &body.id,
        false,
        &body.pin,
    )
    .await;
    let outcome = match &r {
        Ok(r) if r.passed => "ok",
        Ok(_) => "tests_failed",
        Err(_) => "error",
    };
    s.db.audit(&p.username, "store.install", &body.id, outcome, &ip, "");
    Ok(Json(json!(r?)))
}

#[derive(Deserialize)]
struct StoreUpdateBody {
    #[serde(default)]
    id: Option<String>,
}

/// Update store tools with a newer version in the index (one, or all).
async fn store_update(
    State(s): State<AppState>,
    Admin(p): Admin,
    ClientIp(ip): ClientIp,
    Json(body): Json<StoreUpdateBody>,
) -> ApiResult<Json<Value>> {
    install_allowed(&s)?;
    let index = store_index(&s).await?;
    let r = dogubako_core::store::update(
        &s.engine,
        &s.cfg.extensions_dir(),
        &index,
        body.id.as_deref(),
    )
    .await;
    let target = body.id.clone().unwrap_or_else(|| "*".into());
    let failed: Vec<&str> = r
        .as_ref()
        .map(|reports| {
            reports
                .iter()
                .filter(|x| !x.passed)
                .map(|x| x.id.as_str())
                .collect()
        })
        .unwrap_or_default();
    let outcome = if r.is_err() || !failed.is_empty() {
        "error"
    } else {
        "ok"
    };
    let detail = failed.join(",");
    s.db.audit(&p.username, "store.update", &target, outcome, &ip, &detail);
    // Per-tool results: a tool that failed carries its error; the rest updated.
    Ok(Json(json!({ "updated": r? })))
}

/// Rebuild the tool registry (builtins, trusted extensions, enabled packs)
/// without restarting. Running jobs finish with the tool they started with.
async fn admin_reload(
    State(s): State<AppState>,
    Admin(p): Admin,
    ClientIp(ip): ClientIp,
) -> ApiResult<Json<Value>> {
    let engine = s.engine.clone();
    let report = tokio::task::spawn_blocking(move || engine.reload())
        .await
        .map_err(|e| ApiError::internal(format!("reload failed: {e}")))?;
    s.db.audit(
        &p.username,
        "tools.reload",
        "registry",
        "ok",
        &ip,
        &format!(
            "{} tools; added {:?}, removed {:?}, changed {:?}",
            report.tools, report.added, report.removed, report.changed
        ),
    );
    Ok(Json(json!({
        "reload": report,
        "extensions": *s.engine.extensions(),
    })))
}

/// Server-sent `tools` events whenever a reload changes the tool set, so
/// open catalogs refresh without a page reload.
async fn tools_events(State(s): State<AppState>, _p: Principal) -> Response {
    let rx = s.engine.subscribe();
    let stream = tokio_stream::wrappers::WatchStream::from_changes(rx)
        .take_until(s.shutdown.clone().cancelled_owned())
        .map(|generation| {
            Ok::<_, std::convert::Infallible>(
                Event::default()
                    .event("tools")
                    .data(json!({ "generation": generation }).to_string()),
            )
        });
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

// ---------------------------------------------------------------- admin

#[derive(Deserialize)]
struct CreateUser {
    username: String,
    /// Required for human users; must be absent for agents.
    password: Option<String>,
    role: Role,
    policy: Option<Policy>,
    #[serde(default)]
    description: String,
}

async fn admin_users(State(s): State<AppState>, Admin(_): Admin) -> Json<Value> {
    let users: Vec<Value> =
        s.db.users()
            .iter()
            .filter(|u| u.id != LOCAL_USER_ID || s.cfg.auth == AuthMode::None)
            .map(|u| {
                let mut v = user_json(u);
                v["storage_used"] = json!(s.db.storage_used(&u.id));
                v
            })
            .collect();
    Json(json!({"users": users}))
}

async fn admin_create_user(
    State(s): State<AppState>,
    Admin(a): Admin,
    Json(r): Json<CreateUser>,
) -> ApiResult<Json<Value>> {
    auth::validate_username(&r.username)?;
    if r.role == Role::Owner && a.role != Role::Owner {
        return Err(ApiError::forbidden("only the owner can create owners"));
    }
    let hash = match (r.role, &r.password) {
        (Role::Agent, Some(_)) => {
            return Err(ApiError::bad_request(
                "agents authenticate with API tokens, not passwords",
            ))
        }
        (Role::Agent, None) => None,
        (_, Some(pw)) => {
            auth::validate_password(pw)?;
            Some(auth::hash_password(pw).map_err(ApiError::internal)?)
        }
        (_, None) => return Err(ApiError::bad_request("password is required")),
    };
    let policy = r.policy.unwrap_or_else(|| Policy::for_role(r.role));
    policy.validate().map_err(ApiError::bad_request)?;
    let prefix = if r.role == Role::Agent { "a" } else { "u" };
    let id = format!("{prefix}_{}", auth::random_token(8));
    s.db.create_user(
        &id,
        &r.username,
        hash.as_deref(),
        r.role,
        &policy,
        &r.description,
    )?;
    s.db.audit(
        &a.username,
        "user.create",
        &format!("{} ({})", r.username, r.role.as_str()),
        "ok",
        "",
        &serde_json::to_string(&policy).unwrap_or_default(),
    );
    Ok(Json(user_json(&s.db.user(&id).unwrap())))
}

#[derive(Deserialize)]
struct UpdateUser {
    role: Option<Role>,
    policy: Option<Policy>,
    disabled: Option<bool>,
    description: Option<String>,
}

async fn admin_update_user(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<String>,
    Json(r): Json<UpdateUser>,
) -> ApiResult<Json<Value>> {
    let mut u =
        s.db.user(&id)
            .ok_or_else(|| ApiError::not_found("user not found"))?;
    if (u.role == Role::Owner || r.role == Some(Role::Owner)) && a.role != Role::Owner {
        return Err(ApiError::forbidden("only the owner can modify owners"));
    }
    if id == a.user_id && (r.disabled == Some(true) || r.role.is_some_and(|x| x != u.role)) {
        return Err(ApiError::bad_request(
            "you cannot disable yourself or change your own role",
        ));
    }
    if let Some(role) = r.role {
        if (role == Role::Agent) != (u.role == Role::Agent) {
            return Err(ApiError::bad_request(
                "cannot convert between agents and human users",
            ));
        }
        u.role = role;
    }
    if let Some(pol) = r.policy {
        pol.validate().map_err(ApiError::bad_request)?;
        u.policy = pol;
    }
    if let Some(d) = r.disabled {
        u.disabled = d;
    }
    if let Some(d) = r.description {
        u.description = d.chars().take(500).collect();
    }
    s.db.update_user(&u)?;
    s.db.audit(
        &a.username,
        "user.update",
        &u.username,
        "ok",
        "",
        &serde_json::to_string(&u.policy).unwrap_or_default(),
    );
    Ok(Json(user_json(&u)))
}

async fn admin_delete_user(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let u =
        s.db.user(&id)
            .ok_or_else(|| ApiError::not_found("user not found"))?;
    if id == a.user_id || u.role == Role::Owner && a.role != Role::Owner {
        return Err(ApiError::forbidden("cannot delete this account"));
    }
    for f in s.db.files_of_owner(&id) {
        let _ = s.storage.delete(&f);
    }
    s.db.delete_user(&id)?;
    s.db.audit(&a.username, "user.delete", &u.username, "ok", "", "");
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct SetPw {
    password: String,
}

async fn admin_set_password(
    State(s): State<AppState>,
    Admin(a): Admin,
    Path(id): Path<String>,
    Json(r): Json<SetPw>,
) -> ApiResult<Json<Value>> {
    let u =
        s.db.user(&id)
            .ok_or_else(|| ApiError::not_found("user not found"))?;
    if u.role == Role::Agent {
        return Err(ApiError::bad_request("agents use API tokens"));
    }
    if u.role == Role::Owner && a.role != Role::Owner {
        return Err(ApiError::forbidden(
            "only the owner can reset an owner's password",
        ));
    }
    auth::validate_password(&r.password)?;
    s.db.set_password(
        &id,
        &auth::hash_password(&r.password).map_err(ApiError::internal)?,
    )?;
    s.db.audit(
        &a.username,
        "user.password_reset",
        &u.username,
        "ok",
        "",
        "",
    );
    Ok(Json(json!({"ok": true})))
}

async fn admin_tokens(State(s): State<AppState>, Admin(_): Admin) -> Json<Value> {
    Json(json!({"tokens": s.db.tokens(None)}))
}

async fn admin_create_token(
    State(s): State<AppState>,
    Admin(a): Admin,
    Json(r): Json<TokenReq>,
) -> ApiResult<Json<Value>> {
    let uid = r.user_id.clone().unwrap_or_else(|| a.user_id.clone());
    let u =
        s.db.user(&uid)
            .ok_or_else(|| ApiError::not_found("user not found"))?;
    if u.role == Role::Owner && a.role != Role::Owner {
        return Err(ApiError::forbidden(
            "only the owner can mint tokens for owners",
        ));
    }
    Ok(Json(create_token_for(&s, &a, &u, &r)?))
}

#[derive(Deserialize)]
struct AuditQuery {
    limit: Option<i64>,
    before: Option<i64>,
}

async fn admin_audit(
    State(s): State<AppState>,
    Admin(_): Admin,
    Query(q): Query<AuditQuery>,
) -> Json<Value> {
    Json(json!({"entries": s.db.audit_log(q.limit.unwrap_or(200).clamp(1, 1000), q.before)}))
}

async fn admin_config(State(s): State<AppState>, Admin(_): Admin) -> Json<Value> {
    let mut c = serde_json::to_value(&*s.cfg).unwrap();
    c["setup_token"] = Value::Null;
    Json(json!({
        "config": c,
        "running_jobs": s.jobs.running_count(),
        "uptime_secs": s.started.elapsed().as_secs(),
        "permissions": Permission::POLICY.iter().map(|p| json!({"id": p.id(), "description": p.describe()})).collect::<Vec<_>>(),
    }))
}

async fn openapi(State(s): State<AppState>) -> Json<Value> {
    Json(crate::openapi::spec(&s.engine))
}

#[allow(dead_code)]
fn _unused(_: ResultView) {}

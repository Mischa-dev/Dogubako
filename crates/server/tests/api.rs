//! End-to-end tests of the HTTP API, authentication, per-agent authorization,
//! file isolation and the MCP endpoint, using small test tools.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use dogubako_core::prelude::*;
use dogubako_core::registry::Registry;
use dogubako_server::config::{AuthMode, ServerConfig};
use dogubako_server::{app, AppState};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

fn test_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        checked_tool(
            ToolSpec::new("text.checked", "Checked", Category::Text)
                .describe("Rejects 'bad' before Run")
                .param(ParamSpec::text("text").required())
                .text_output("text/plain"),
            |_c, p| async move {
                if p.text("text") == "bad" {
                    return Err(ToolError::invalid("text", "bad is not allowed"));
                }
                Ok(())
            },
            |_c, p| async move { Ok(ToolOutput::text(p.text("text"))) },
        ),
        sync_tool(
            ToolSpec::new("text.upper", "Upper", Category::Text)
                .describe("Uppercase text")
                .param(ParamSpec::textarea("text").required())
                .text_output("text/plain"),
            |_c, p| Ok(ToolOutput::text(p.text("text").to_uppercase())),
        ),
        sync_tool(
            ToolSpec::new("image.copy", "Copy file", Category::Image)
                .describe("Copies the input file to an output artifact")
                .param(ParamSpec::file("input").required())
                .output(OutputKind::Files),
            |c, p| {
                let f = p.file("input")?;
                let out = c.output_path(&suffixed(&f.name, "copy", None));
                std::fs::copy(&f.path, &out)?;
                Ok(ToolOutput::files(vec![c.artifact(&out)?]))
            },
        ),
        sync_tool(
            ToolSpec::new("data.fill", "Fill", Category::Data)
                .describe("Writes an output file of the requested size")
                .param(ParamSpec::integer("kib").default_int(1))
                .output(OutputKind::Files),
            |c, p| {
                let out = c.output_path("fill.bin");
                std::fs::write(&out, vec![0u8; p.int_or("kib", 1) as usize * 1024])?;
                Ok(ToolOutput::files(vec![c.artifact(&out)?]))
            },
        ),
        sync_tool(
            ToolSpec::new("data.nested", "Nested", Category::Data)
                .describe("Writes the same file name in two folders")
                .output(OutputKind::Files),
            |c, _p| {
                let mut arts = vec![];
                for (dir, body) in [("one", "first"), ("two", "second")] {
                    let out = c.output_path("same.txt");
                    std::fs::write(&out, body)?;
                    let mut a = c.artifact(&out)?;
                    a.rel_path = Some(format!("{dir}/same.txt"));
                    arts.push(a);
                }
                let out = c.output_path("top.txt");
                std::fs::write(&out, "top")?;
                arts.push(c.artifact(&out)?);
                Ok(ToolOutput::files(arts))
            },
        ),
        sync_tool(
            ToolSpec::new("system.secret_info", "Secret info", Category::System)
                .describe("Needs system_info")
                .permission(Permission::SystemInfo),
            |_c, _p| Ok(ToolOutput::data(json!({"host": "x"}))),
        ),
        async_tool(
            ToolSpec::new("dev.sleep", "Sleep", Category::Dev)
                .describe("Sleeps")
                .param(ParamSpec::number("seconds").default_num(5.0))
                .progress(),
            |c, p| async move {
                let secs = p.num_or("seconds", 5.0);
                let steps = (secs * 10.0) as u32;
                for i in 0..steps {
                    c.check_cancelled()?;
                    c.progress(i as f32 / steps as f32, "sleeping");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                Ok(ToolOutput::text("awake"))
            },
        ),
    ]
}

#[allow(dead_code)]
struct T {
    app: axum::Router,
    state: AppState,
    _dir: tempfile::TempDir,
}

fn setup(auth: AuthMode) -> T {
    setup_with(auth, |_| {})
}

fn setup_with(auth: AuthMode, edit: impl FnOnce(&mut ServerConfig)) -> T {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = ServerConfig {
        data_dir: dir.path().to_path_buf(),
        auth,
        setup_token: Some("setup-secret".into()),
        ..Default::default()
    };
    edit(&mut cfg);
    let mut reg = Registry::new();
    reg.register_all(test_tools());
    let state = AppState::build_with(cfg, reg, vec![]).unwrap();
    T {
        app: app(state.clone()),
        state,
        _dir: dir,
    }
}

struct Resp {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Value,
    raw: Vec<u8>,
}

async fn call(
    app: &axum::Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Resp {
    let mut b = Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let req = match body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    let body = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    Resp {
        status,
        headers,
        body,
        raw,
    }
}

/// Set up the owner and return (cookie header, csrf).
async fn owner_session(t: &T) -> (String, String) {
    let r = call(&t.app, Method::POST, "/api/v1/setup", &[], Some(json!({"setup_token": "setup-secret", "username": "owner", "password": "a-strong-password"}))).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let cookie = r
        .headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    (cookie, r.body["csrf_token"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn setup_login_and_csrf() {
    let t = setup(AuthMode::Required);
    let s = call(&t.app, Method::GET, "/api/v1/status", &[], None).await;
    assert_eq!(s.body["setup_required"], true);
    // Wrong setup token
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/setup",
        &[],
        Some(json!({"setup_token": "nope", "username": "x", "password": "a-strong-password"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let (cookie, csrf) = owner_session(&t).await;
    // Setup can't be repeated
    let r = call(&t.app, Method::POST, "/api/v1/setup", &[], Some(json!({"setup_token": "setup-secret", "username": "y", "password": "a-strong-password"}))).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    // Unauthenticated access rejected
    let r = call(&t.app, Method::GET, "/api/v1/tools", &[], None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // Session works for GET
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/tools",
        &[("cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["count"], 7);
    // POST without CSRF header is rejected
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/text.upper/run",
        &[("cookie", &cookie)],
        Some(json!({"params": {"text": "hi"}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/text.upper/run",
        &[("cookie", &cookie), ("x-csrf-token", &csrf)],
        Some(json!({"params": {"text": "hi"}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["result"]["text"], "HI");
    // Bad login
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/auth/login",
        &[],
        Some(json!({"username": "owner", "password": "wrong-password"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/auth/login",
        &[],
        Some(json!({"username": "owner", "password": "a-strong-password"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    // Audit log has entries
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/admin/audit",
        &[("cookie", &cookie)],
        None,
    )
    .await;
    assert!(r.body["entries"].as_array().unwrap().len() >= 3);
}

#[tokio::test]
async fn login_rate_limited() {
    let t = setup(AuthMode::Required);
    owner_session(&t).await;
    let mut last = StatusCode::OK;
    for _ in 0..15 {
        last = call(
            &t.app,
            Method::POST,
            "/api/v1/auth/login",
            &[],
            Some(json!({"username": "owner", "password": "bad-password-x"})),
        )
        .await
        .status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}

async fn create_agent_token(t: &T, cookie: &str, csrf: &str, name: &str, policy: Value) -> String {
    let h = [("cookie", cookie), ("x-csrf-token", csrf)];
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/admin/users",
        &h,
        Some(json!({"username": name, "role": "agent", "policy": policy})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let uid = r.body["id"].as_str().unwrap().to_string();
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/admin/tokens",
        &h,
        Some(json!({"user_id": uid, "name": "test"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    r.body["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn me_names_the_admins_to_ask() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let token = create_agent_token(
        &t,
        &cookie,
        &csrf,
        "bot",
        json!({"allow": ["*"], "permissions": []}),
    )
    .await;
    let bearer = format!("Bearer {token}");
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/auth/me",
        &[("authorization", bearer.as_str())],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["user"]["is_admin"], false);
    assert_eq!(r.body["admins"], json!(["owner"]));
}

#[tokio::test]
async fn agent_permissions_enforced() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let img_token = create_agent_token(
        &t,
        &cookie,
        &csrf,
        "imgbot",
        json!({"allow": ["image.*"], "permissions": []}),
    )
    .await;
    let bearer = format!("Bearer {img_token}");
    let auth = [("authorization", bearer.as_str())];

    // Discovery only shows permitted tools
    let r = call(&t.app, Method::GET, "/api/v1/tools", &auth, None).await;
    let ids: Vec<&str> = r.body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["image.copy"]);
    // The scheme name is case-insensitive.
    let upper = format!("BEARER {img_token}");
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/tools",
        &[("authorization", upper.as_str())],
        None,
    )
    .await;
    assert_eq!(r.body["tools"].as_array().unwrap().len(), 1, "{}", r.body);
    // Invocation of a non-permitted tool is refused even though the agent knows its id
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/text.upper/run",
        &auth,
        Some(json!({"params": {"text": "x"}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // Agent can't access admin endpoints
    let r = call(&t.app, Method::GET, "/api/v1/admin/users", &auth, None).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // Agent can't mint tokens with its token
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tokens",
        &auth,
        Some(json!({"name": "x"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // Agent allowed the system tool by pattern but without the system_info capability: denied by the engine
    let sys_token = create_agent_token(
        &t,
        &cookie,
        &csrf,
        "sysbot",
        json!({"allow": ["system.*"], "permissions": []}),
    )
    .await;
    let b2 = format!("Bearer {sys_token}");
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/system.secret_info/run",
        &[("authorization", &b2)],
        Some(json!({"params": {}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["status"], "failed");
    assert_eq!(r.body["error"]["code"], "permission_denied");

    // Revoked token stops working
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/admin/tokens",
        &[("cookie", &cookie)],
        None,
    )
    .await;
    let tid = r.body["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["username"] == "imgbot")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = call(
        &t.app,
        Method::DELETE,
        &format!("/api/v1/tokens/{tid}"),
        &[("cookie", &cookie), ("x-csrf-token", &csrf)],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = call(&t.app, Method::GET, "/api/v1/tools", &auth, None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    // Invalid token
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/tools",
        &[("authorization", "Bearer dgb_0000")],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

async fn upload(t: &T, auth: &[(&str, &str)], name: &str, data: &[u8]) -> Value {
    let mut b = Request::builder()
        .method(Method::PUT)
        .uri(format!("/api/v1/files/raw?name={name}"));
    for (k, v) in auth {
        b = b.header(*k, *v);
    }
    let resp = t
        .app
        .clone()
        .oneshot(b.body(Body::from(data.to_vec())).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

#[tokio::test]
async fn files_isolated_between_principals() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let a = create_agent_token(&t, &cookie, &csrf, "agent-a", json!({"allow": ["image.*"]})).await;
    let b = create_agent_token(&t, &cookie, &csrf, "agent-b", json!({"allow": ["image.*"]})).await;
    let ba = format!("Bearer {a}");
    let bb = format!("Bearer {b}");
    let f = upload(&t, &[("authorization", &ba)], "secret.txt", b"top secret").await;
    let fid = f["id"].as_str().unwrap();
    assert!(fid.starts_with("f_"));

    // A can run a tool on its file and download the artifact
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/image.copy/run",
        &[("authorization", &ba)],
        Some(json!({"params": {"input": fid}})),
    )
    .await;
    assert_eq!(r.body["status"], "succeeded", "{:?}", r.body);
    let art = r.body["result"]["artifacts"][0].clone();
    assert_eq!(art["name"], "secret-copy.txt");
    let url = art["url"].as_str().unwrap();
    let d = call(&t.app, Method::GET, url, &[("authorization", &ba)], None).await;
    assert_eq!(d.raw, b"top secret");
    assert!(d.headers[header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap()
        .starts_with("attachment"));
    let d = call(
        &t.app,
        Method::GET,
        &format!("{url}?inline=1"),
        &[("authorization", &ba)],
        None,
    )
    .await;
    assert!(d.headers[header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap()
        .starts_with("inline"));
    assert!(d.headers["content-security-policy"]
        .to_str()
        .unwrap()
        .contains("sandbox"));

    // B cannot read A's file, its artifacts, or use it as tool input
    assert_eq!(
        call(
            &t.app,
            Method::GET,
            &format!("/api/v1/files/{fid}/content"),
            &[("authorization", &bb)],
            None
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&t.app, Method::GET, url, &[("authorization", &bb)], None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/image.copy/run",
        &[("authorization", &bb)],
        Some(json!({"params": {"input": fid}})),
    )
    .await;
    assert_eq!(r.body["status"], "failed");
    assert_eq!(r.body["error"]["code"], "invalid_input");
    // Host paths are never accepted as file inputs on the server
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/image.copy/run",
        &[("authorization", &bb)],
        Some(json!({"params": {"input": "/etc/passwd"}})),
    )
    .await;
    assert_eq!(r.body["error"]["code"], "invalid_input");
    // B can't see A's job
    let jid = call(
        &t.app,
        Method::GET,
        "/api/v1/jobs",
        &[("authorization", &ba)],
        None,
    )
    .await
    .body["jobs"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        call(
            &t.app,
            Method::GET,
            &format!("/api/v1/jobs/{jid}"),
            &[("authorization", &bb)],
            None
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    // Path traversal in upload names is neutralized
    let f2 = upload(&t, &[("authorization", &ba)], "..%2F..%2Fevil.sh", b"x").await;
    assert_eq!(f2["name"], "evil.sh");
}

#[tokio::test]
async fn precheck_reports_problems_before_run() {
    let t = setup(AuthMode::None);
    let tools = call(&t.app, Method::GET, "/api/v1/tools", &[], None).await;
    let find = |id: &str| {
        tools.body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(find("text.checked")["prechecks"], true);
    assert!(find("text.upper").get("prechecks").is_none());
    let check = |id: &str, params: Value| {
        let uri = format!("/api/v1/tools/{id}/check");
        let app = t.app.clone();
        async move {
            call(
                &app,
                Method::POST,
                &uri,
                &[],
                Some(json!({ "params": params })),
            )
            .await
        }
    };
    let r = check("text.checked", json!({"text": "bad"})).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["ok"], false);
    assert_eq!(r.body["error"]["code"], "invalid_input");
    assert_eq!(r.body["error"]["param"], "text");
    let r = check("text.checked", json!({"text": "fine"})).await;
    assert_eq!(r.body, json!({"ok": true}));
    // Spec validation runs too, and tools without a check pass.
    let r = check("text.checked", json!({})).await;
    assert_eq!(r.body["error"]["code"], "invalid_input");
    let r = check("text.upper", json!({"text": "x"})).await;
    assert_eq!(r.body["ok"], true);
    // Nothing ran.
    let jobs = call(&t.app, Method::GET, "/api/v1/jobs", &[], None).await;
    assert_eq!(jobs.body["jobs"], json!([]));
}

#[tokio::test]
async fn precheck_waits_for_concurrency_permits() {
    let t = setup_with(AuthMode::None, |c| c.max_concurrent_jobs = 1);
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/dev.sleep/run",
        &[],
        Some(json!({"params": {"seconds": 30}, "wait_seconds": 0})),
    )
    .await;
    let id = r.body["id"].as_str().unwrap().to_string();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let check = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/text.checked/check",
        &[],
        Some(json!({"params": {"text": "fine"}})),
    );
    tokio::pin!(check);
    // The running job holds the only permit, so the check waits for it.
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(500), &mut check)
            .await
            .is_err()
    );
    call(
        &t.app,
        Method::POST,
        &format!("/api/v1/jobs/{id}/cancel"),
        &[],
        None,
    )
    .await;
    let r = tokio::time::timeout(std::time::Duration::from_secs(5), check)
        .await
        .unwrap();
    assert_eq!(r.body, json!({"ok": true}));
}

#[tokio::test]
async fn validation_errors_and_cancellation() {
    let t = setup(AuthMode::None);
    // Unknown parameter
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/text.upper/run",
        &[],
        Some(json!({"params": {"txt": "x"}})),
    )
    .await;
    assert_eq!(r.body["error"]["code"], "invalid_input");
    // Missing required
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/text.upper/run",
        &[],
        Some(json!({"params": {}})),
    )
    .await;
    assert_eq!(r.body["error"]["code"], "invalid_input");
    // Ephemeral (live) runs execute but stay out of job history
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/text.upper/run",
        &[],
        Some(json!({"params": {"text": "live"}, "ephemeral": true})),
    )
    .await;
    assert_eq!(r.body["result"]["text"], "LIVE");
    let jobs = call(&t.app, Method::GET, "/api/v1/jobs", &[], None).await;
    assert!(jobs.body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .all(|j| j["params"]["text"] != "live"));
    // Unknown tool
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/nope.nope/run",
        &[],
        Some(json!({"params": {}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    // Long job: returns 202, then cancel
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/dev.sleep/run",
        &[],
        Some(json!({"params": {"seconds": 30}, "wait_seconds": 0})),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let id = r.body["id"].as_str().unwrap().to_string();
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let r = call(
        &t.app,
        Method::GET,
        &format!("/api/v1/jobs/{id}"),
        &[],
        None,
    )
    .await;
    assert_eq!(r.body["status"], "running");
    let r = call(
        &t.app,
        Method::POST,
        &format!("/api/v1/jobs/{id}/cancel"),
        &[],
        None,
    )
    .await;
    assert_eq!(r.body["status"], "cancelled", "{:?}", r.body);
}

#[tokio::test]
async fn no_auth_mode_refuses_public_bind() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ServerConfig {
        data_dir: dir.path().to_path_buf(),
        auth: AuthMode::None,
        bind: "0.0.0.0:8420".parse().unwrap(),
        ..Default::default()
    };
    assert!(AppState::build_with(cfg, Registry::new(), vec![]).is_err());
}

#[tokio::test]
async fn mcp_endpoint() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let token = create_agent_token(
        &t,
        &cookie,
        &csrf,
        "mcpbot",
        json!({"allow": ["text.*", "image.*"]}),
    )
    .await;
    let bearer = format!("Bearer {token}");
    // No auth
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &[],
        Some(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let h = [
        ("authorization", bearer.as_str()),
        ("accept", "application/json, text/event-stream"),
    ];
    let r = call(&t.app, Method::POST, "/mcp", &h, Some(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["result"]["protocolVersion"], "2025-06-18");
    let sid = r
        .headers
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let hs = [
        ("authorization", bearer.as_str()),
        ("mcp-session-id", sid.as_str()),
    ];
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &hs,
        Some(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    // A 3 MiB upload (4 MiB as base64) exceeds axum's default 2 MiB body
    // limit; /mcp is sized for the advertised upload allowance.
    let b64 = "AAAA".repeat(1024 * 1024);
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &hs,
        Some(json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "dogubako_upload_file", "arguments": {"name": "zeros.bin", "content_base64": b64}}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_ne!(r.body["result"]["isError"], true, "{:?}", r.body);
    // tools/list shows only permitted tools (plus meta tools)
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &hs,
        Some(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})),
    )
    .await;
    let names: Vec<String> = r.body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"text_upper".to_string()));
    assert!(names.contains(&"dogubako_search_tools".to_string()));
    assert!(!names.contains(&"system_secret_info".to_string()));
    assert!(!names.contains(&"dev_sleep".to_string()));
    // Calling a permitted tool
    let r = call(&t.app, Method::POST, "/mcp", &hs, Some(json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "text_upper", "arguments": {"text": "mcp"}}}))).await;
    assert_eq!(r.body["result"]["isError"], false, "{:?}", r.body);
    assert_eq!(r.body["result"]["structuredContent"]["text"], "MCP");
    // Calling a hidden tool directly is refused
    let r = call(&t.app, Method::POST, "/mcp", &hs, Some(json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "system_secret_info", "arguments": {}}}))).await;
    assert_eq!(r.body["result"]["isError"], true);
    // ... also through the generic runner
    let r = call(&t.app, Method::POST, "/mcp", &hs, Some(json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "dogubako_run_tool", "arguments": {"tool": "dev.sleep", "arguments": {}}}}))).await;
    assert_eq!(r.body["result"]["isError"], true);
    // Upload via MCP + run + resource read
    let r = call(&t.app, Method::POST, "/mcp", &hs, Some(json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "dogubako_upload_file", "arguments": {"name": "a.txt", "content_base64": "aGVsbG8="}}}))).await;
    let fid = r.body["result"]["structuredContent"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = call(&t.app, Method::POST, "/mcp", &hs, Some(json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "image_copy", "arguments": {"input": fid}}}))).await;
    let link = r.body["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "resource_link")
        .unwrap()["uri"]
        .as_str()
        .unwrap()
        .to_string();
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &hs,
        Some(
            json!({"jsonrpc": "2.0", "id": 8, "method": "resources/read", "params": {"uri": link}}),
        ),
    )
    .await;
    assert_eq!(r.body["result"]["contents"][0]["text"], "hello");
    // Files over the inline limit are refused without being read into memory.
    let big = upload(
        &t,
        &[("authorization", &bearer)],
        "big.txt",
        &vec![b'x'; (16 << 20) + 1],
    )
    .await;
    let big_id = big["id"].as_str().unwrap();
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &hs,
        Some(json!({"jsonrpc": "2.0", "id": 81, "method": "resources/read", "params": {"uri": format!("dogubako://files/{big_id}")}})),
    )
    .await;
    assert_eq!(r.body["error"]["code"], -32603, "{:?}", r.body);
    assert!(r.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("too large"));
    // Search meta-tool respects permissions
    let r = call(&t.app, Method::POST, "/mcp", &hs, Some(json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "dogubako_search_tools", "arguments": {"query": "secret"}}}))).await;
    assert_eq!(r.body["result"]["structuredContent"]["total"], 0);
    // Compact discovery
    let r = call(
        &t.app,
        Method::POST,
        "/mcp?discovery=compact",
        &hs,
        Some(json!({"jsonrpc": "2.0", "id": 10, "method": "tools/list"})),
    )
    .await;
    assert!(r.body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["name"].as_str().unwrap().starts_with("dogubako_")));
    // Session of another principal is rejected
    let other = create_agent_token(&t, &cookie, &csrf, "other", json!({"allow": ["*"]})).await;
    let bo = format!("Bearer {other}");
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &[("authorization", &bo), ("mcp-session-id", &sid)],
        Some(json!({"jsonrpc": "2.0", "id": 11, "method": "tools/list"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    // Foreign Origin rejected (DNS rebinding protection)
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &[
            ("authorization", &bearer),
            ("origin", "http://evil.example"),
            ("host", "localhost:8420"),
        ],
        Some(json!({"jsonrpc": "2.0", "id": 12, "method": "ping"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn job_outputs_count_against_quota() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let token = create_agent_token(
        &t,
        &cookie,
        &csrf,
        "fillbot",
        json!({"allow": ["data.*"], "permissions": [], "quota_mb": 1}),
    )
    .await;
    let bearer = format!("Bearer {token}");
    let auth = [("authorization", bearer.as_str())];
    let run = |kib: i64| {
        call(
            &t.app,
            Method::POST,
            "/api/v1/tools/data.fill/run",
            &auth,
            Some(json!({"params": {"kib": kib}, "wait_seconds": 10})),
        )
    };
    // Fits: stored.
    let r = run(600).await;
    assert_eq!(r.body["status"], "succeeded", "{:?}", r.body);
    // Would exceed the 1 MiB quota (600 + 600 KiB): refused, nothing stored.
    let r = run(600).await;
    assert_eq!(r.body["status"], "failed", "{:?}", r.body);
    assert!(
        r.body["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("quota"),
        "{:?}",
        r.body
    );
    let r = call(&t.app, Method::GET, "/api/v1/files", &auth, None).await;
    assert_eq!(r.body["files"].as_array().unwrap().len(), 1, "{:?}", r.body);
    assert_eq!(r.body["used"], 600 * 1024);
    // Uploads go through the same quota check: 600 KiB more does not fit.
    let resp = t
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/files/raw?name=big.bin")
                .header("authorization", bearer.as_str())
                .body(Body::from(vec![0u8; 600 * 1024]))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let r = call(&t.app, Method::GET, "/api/v1/files", &auth, None).await;
    assert_eq!(r.body["used"], 600 * 1024);
}

#[tokio::test]
async fn scoped_tokens_never_carry_admin_rights() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let mint = |scope: Option<Value>| {
        let mut body = json!({"name": "t"});
        if let Some(s) = scope {
            body["scope"] = s;
        }
        call(&t.app, Method::POST, "/api/v1/tokens", &h, Some(body))
    };
    // Even a wildcard scope with a deny list is a restriction, not admin.
    let r = mint(Some(json!({"allow": ["*"], "deny": ["system.*"]}))).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let scoped = format!("Bearer {}", r.body["token"].as_str().unwrap());
    let a = [("authorization", scoped.as_str())];
    for uri in ["/api/v1/admin/users", "/api/v1/admin/tokens"] {
        let r = call(&t.app, Method::GET, uri, &a, None).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{uri}");
    }
    // An unscoped owner token keeps the owner's admin rights.
    let r = mint(None).await;
    let full = format!("Bearer {}", r.body["token"].as_str().unwrap());
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/admin/users",
        &[("authorization", full.as_str())],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn enabling_auth_after_no_auth_offers_setup() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = |auth| ServerConfig {
        data_dir: dir.path().to_path_buf(),
        auth,
        setup_token: Some("setup-secret".into()),
        ..Default::default()
    };
    // First run without authentication creates the implicit `local` owner.
    let s = AppState::build_with(cfg(AuthMode::None), Registry::new(), vec![]).unwrap();
    assert!(!s.setup_required());
    drop(s);
    // Restarted with authentication on the same data dir: setup is offered.
    let s = AppState::build_with(cfg(AuthMode::Required), Registry::new(), vec![]).unwrap();
    assert!(s.setup_required());
    let a = app(s);
    let r = call(
        &a,
        Method::POST,
        "/api/v1/setup",
        &[],
        Some(json!({"setup_token": "setup-secret", "username": "owner", "password": "a-strong-password"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
}

#[tokio::test]
async fn job_zip_keeps_folders() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let token = create_agent_token(
        &t,
        &cookie,
        &csrf,
        "zipbot",
        json!({"allow": ["data.*"], "permissions": []}),
    )
    .await;
    let bearer = format!("Bearer {token}");
    let auth = [("authorization", bearer.as_str())];
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/data.nested/run",
        &auth,
        Some(json!({"params": {}, "wait_seconds": 10})),
    )
    .await;
    assert_eq!(r.body["status"], "succeeded", "{:?}", r.body);
    let arts = r.body["result"]["artifacts"].as_array().unwrap();
    assert_eq!(arts[0]["rel_path"], "one/same.txt");
    assert!(arts[2].get("rel_path").is_none());
    let id = r.body["id"].as_str().unwrap();
    let r = call(
        &t.app,
        Method::GET,
        &format!("/api/v1/jobs/{id}/artifacts.zip"),
        &auth,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(r.raw)).unwrap();
    let mut entries: Vec<(String, String)> = (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut s = String::new();
            std::io::Read::read_to_string(&mut f, &mut s).unwrap();
            (f.name().unwrap().to_string(), s)
        })
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        vec![
            ("one/same.txt".into(), "first".into()),
            ("top.txt".into(), "top".into()),
            ("two/same.txt".into(), "second".into()),
        ]
    );
}

async fn next_sse_frame(body: &mut Body) -> String {
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), body.frame())
        .await
        .expect("no event within 5s")
        .expect("stream ended")
        .unwrap();
    String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap()
}

#[tokio::test]
async fn admin_reload_swaps_tools_and_notifies_clients() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let ext = t.state.cfg.extensions_dir();
    let dir = ext.clone();
    t.state.engine.set_loader(Arc::new(move || {
        let mut reg = Registry::new();
        reg.register_all(test_tools());
        let (tools, st) = dogubako_core::manifest::load_extensions(&dir, true);
        reg.register_all(tools);
        (reg, st)
    }));

    // Agents can't reload.
    let token = create_agent_token(&t, &cookie, &csrf, "bot", json!({"allow": ["*"]})).await;
    let bearer = format!("Bearer {token}");
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/admin/reload",
        &[("authorization", bearer.as_str())],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // A connected MCP client opens the server-initiated stream.
    let mcp = [
        ("authorization", bearer.as_str()),
        ("accept", "application/json, text/event-stream"),
    ];
    let r = call(&t.app, Method::POST, "/mcp", &mcp, Some(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}))).await;
    assert_eq!(
        r.body["result"]["capabilities"]["tools"]["listChanged"],
        true
    );
    let sid = r.headers["mcp-session-id"].to_str().unwrap().to_string();
    let stream_req = |uri: &str, sid: Option<&str>| {
        let mut b = Request::builder()
            .method(Method::GET)
            .uri(uri)
            .header("authorization", bearer.as_str())
            .header("accept", "text/event-stream");
        if let Some(sid) = sid {
            b = b.header("mcp-session-id", sid);
        }
        b.body(Body::empty()).unwrap()
    };
    let resp = t
        .app
        .clone()
        .oneshot(stream_req("/mcp", Some(&sid)))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut mcp_events = resp.into_body();
    let r = t
        .app
        .clone()
        .oneshot(stream_req("/mcp", Some("nope")))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let resp = t
        .app
        .clone()
        .oneshot(stream_req("/api/v1/tools/events", None))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut ui_events = resp.into_body();

    let manifest = |desc: &str| {
        format!("[tool]\nid = \"text.ext_echo\"\nname = \"Echo\"\ncategory = \"text\"\ndescription = \"{desc}\"\n[command]\nprogram = \"echo\"\nargs = [\"hi\"]\n[output]\nstdout = \"text/plain\"\n")
    };
    let reload = || call(&t.app, Method::POST, "/api/v1/admin/reload", &h, None);
    let tool_ids = || async {
        let r = call(&t.app, Method::GET, "/api/v1/tools", &h, None).await;
        r.body["tools"]
            .as_array()
            .or(r.body.as_array())
            .unwrap()
            .iter()
            .map(|x| x["id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };

    // Add
    std::fs::write(ext.join("echo.toml"), manifest("first")).unwrap();
    let r = reload().await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["reload"]["added"], json!(["text.ext_echo"]));
    assert_eq!(r.body["extensions"].as_array().unwrap().len(), 1);
    assert!(tool_ids().await.contains(&"text.ext_echo".to_string()));
    let ev = next_sse_frame(&mut mcp_events).await;
    assert!(ev.contains("notifications/tools/list_changed"), "{ev}");
    let ev = next_sse_frame(&mut ui_events).await;
    assert!(ev.contains("event: tools"), "{ev}");

    // Unchanged: nothing to report
    let r = reload().await;
    assert_eq!(r.body["reload"]["added"], json!([]));
    assert_eq!(r.body["reload"]["changed"], json!([]));
    let quiet = std::time::Duration::from_millis(300);
    assert!(tokio::time::timeout(quiet, mcp_events.frame())
        .await
        .is_err());
    assert!(tokio::time::timeout(quiet, ui_events.frame())
        .await
        .is_err());

    // Changed hash
    std::fs::write(ext.join("echo.toml"), manifest("second")).unwrap();
    let r = reload().await;
    assert_eq!(r.body["reload"]["changed"], json!(["text.ext_echo"]));
    let ev = next_sse_frame(&mut mcp_events).await;
    assert!(ev.contains("notifications/tools/list_changed"), "{ev}");

    // Remove
    std::fs::remove_file(ext.join("echo.toml")).unwrap();
    let r = reload().await;
    assert_eq!(r.body["reload"]["removed"], json!(["text.ext_echo"]));
    assert!(!tool_ids().await.contains(&"text.ext_echo".to_string()));
    let ev = next_sse_frame(&mut mcp_events).await;
    assert!(ev.contains("notifications/tools/list_changed"), "{ev}");

    // Ending the MCP session closes its stream; shutdown closes the rest.
    let r = call(
        &t.app,
        Method::DELETE,
        "/mcp",
        &[
            ("authorization", bearer.as_str()),
            ("mcp-session-id", sid.as_str()),
        ],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let end = tokio::time::timeout(std::time::Duration::from_secs(5), mcp_events.frame()).await;
    assert!(matches!(end, Ok(None)), "MCP stream still open");
    t.state.shutdown.cancel();
    let drained = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while ui_events.frame().await.is_some() {}
    })
    .await;
    assert!(drained.is_ok(), "tools stream still open");
}

#[cfg(unix)]
#[tokio::test]
async fn extension_settings_are_set_over_http_and_secrets_never_echo() {
    let dir = tempfile::tempdir().unwrap();
    let ext = dir.path().join("extensions");
    std::fs::create_dir_all(&ext).unwrap();
    let manifest = r#"
[tool]
id = "text.ext_say"
name = "Say"
category = "text"
[command]
program = "echo"
args = ["{settings.queue}"]
[output]
stdout = "text/plain"
[[settings]]
name = "queue"
type = "text"
required = true
[[settings]]
name = "token"
type = "text"
secret = true
"#;
    std::fs::write(ext.join("say.toml"), manifest).unwrap();
    let mut trust = dogubako_core::manifest::TrustStore::default();
    trust.trusted.insert(
        "text.ext_say".into(),
        dogubako_core::manifest::sha256_hex(manifest.as_bytes()),
    );
    trust.save(&ext.join("trusted.toml")).unwrap();
    let (tools, status) = dogubako_core::manifest::load_extensions(&ext, false);
    let mut reg = Registry::new();
    reg.register_all(tools);
    let cfg = ServerConfig {
        data_dir: dir.path().to_path_buf(),
        auth: AuthMode::Required,
        setup_token: Some("setup-secret".into()),
        ..Default::default()
    };
    let state = AppState::build_with(cfg, reg, status).unwrap();
    let t = T {
        app: app(state.clone()),
        state,
        _dir: dir,
    };
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let tool = call(&t.app, Method::GET, "/api/v1/tools/text.ext_say", &h, None).await;
    assert_eq!(
        tool.body["availability"]["available"], false,
        "{:?}",
        tool.body
    );
    assert_eq!(
        tool.body["availability"]["reason"],
        "Set up Say in Settings"
    );
    let run = |app| {
        call(
            app,
            Method::POST,
            "/api/v1/tools/text.ext_say/run",
            &h,
            Some(json!({"params": {}, "wait_seconds": 10})),
        )
    };
    let r = run(&t.app).await;
    assert_eq!(r.body["error"]["code"], "not_configured", "{:?}", r.body);

    let uri = "/api/v1/extensions/text.ext_say/settings";
    let r = call(
        &t.app,
        Method::PUT,
        uri,
        &h,
        Some(json!({"queue": "office", "token": "s3cret"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(!String::from_utf8_lossy(&r.raw).contains("s3cret"));
    let r = call(&t.app, Method::GET, "/api/v1/extensions", &h, None).await;
    assert!(!String::from_utf8_lossy(&r.raw).contains("s3cret"));
    assert_eq!(r.body["settings"][0]["settings"][0]["value"], "office");
    assert_eq!(r.body["settings"][0]["settings"][1]["set"], true);
    let r = call(&t.app, Method::PUT, uri, &h, Some(json!({"nope": 1}))).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);

    let r = run(&t.app).await;
    assert_eq!(r.body["status"], "succeeded", "{:?}", r.body);
    assert_eq!(r.body["result"]["text"], "office\n");
}

#[tokio::test]
async fn packs_list_engines_and_models_tools_use_only_sometimes() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ServerConfig {
        data_dir: dir.path().to_path_buf(),
        auth: AuthMode::None,
        ..Default::default()
    };
    let (reg, _) = dogubako_tools::build_registry(None);
    let state = AppState::build_with(cfg, reg, vec![]).unwrap();
    let r = call(&app(state), Method::GET, "/api/v1/packs", &[], None).await;
    assert_eq!(r.status, StatusCode::OK);
    let pack = |id: &str| {
        r.body["packs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .cloned()
            .unwrap()
    };
    let design = pack("design");
    assert!(
        design["engines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == "imagemagick"),
        "{design}"
    );
    let speech = pack("speech");
    assert!(
        speech["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m == "whisper-vad"),
        "{speech}"
    );
    let image = pack("image");
    assert!(
        image["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m == "rembg"),
        "{image}"
    );
}

#[tokio::test]
async fn turned_off_packs_hide_tools_everywhere() {
    let t = setup_with(AuthMode::None, |c| {
        c.packs = dogubako_core::packs::PackSelection::parse("image")
    });
    let r = call(&t.app, Method::GET, "/api/v1/tools", &[], None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(!r.raw.windows(10).any(|w| w == b"text.upper"));
    let r = call(&t.app, Method::GET, "/api/v1/tools?q=upper", &[], None).await;
    assert!(!r.raw.windows(10).any(|w| w == b"text.upper"));

    let r = call(&t.app, Method::GET, "/api/v1/tools/text.upper", &[], None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.body["error"]["code"], "not_installed");
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/text.upper/run",
        &[],
        Some(json!({"params": {"text": "a"}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.body["error"]["code"], "not_installed");
    assert!(r.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Text pack"));

    let r = call(&t.app, Method::GET, "/api/v1/packs", &[], None).await;
    assert_eq!(r.status, StatusCode::OK);
    let packs = r.body["packs"].as_array().unwrap();
    let text = packs.iter().find(|p| p["id"] == "text").unwrap();
    assert_eq!(text["enabled"], false);
    assert!(text["tools"].as_u64().unwrap() >= 2);
    assert!(text["engines"].is_array() && text["models"].is_array());
    assert_eq!(
        packs.iter().find(|p| p["id"] == "image").unwrap()["enabled"],
        true
    );

    // MCP: hidden from tools/list and search; direct call says not_installed.
    let mcp = |id: u64, method: &str, params: Value| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    let accept = [("accept", "application/json, text/event-stream")];
    let r = call(&t.app, Method::POST, "/mcp", &accept, Some(mcp(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})))).await;
    let sid = r
        .headers
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let h = [
        ("accept", "application/json, text/event-stream"),
        ("mcp-session-id", sid.as_str()),
    ];
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &h,
        Some(mcp(2, "tools/list", json!({}))),
    )
    .await;
    assert!(r.body["result"]["tools"].is_array(), "{:?}", r.body);
    assert!(!r.raw.windows(10).any(|w| w == b"text_upper"));
    assert!(!r.raw.windows(10).any(|w| w == b"text.upper"));
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &h,
        Some(mcp(
            3,
            "tools/call",
            json!({"name": "dogubako_search_tools", "arguments": {"query": "upper"}}),
        )),
    )
    .await;
    assert!(
        !r.raw.windows(10).any(|w| w == b"text.upper"),
        "{:?}",
        r.body
    );
    let r = call(&t.app, Method::POST, "/mcp", &h, Some(mcp(4, "tools/call", json!({"name": "dogubako_run_tool", "arguments": {"tool": "text.upper", "arguments": {"text": "a"}}})))).await;
    let text = r.body.to_string();
    assert!(
        text.contains("not_installed") || text.contains("not installed"),
        "{text}"
    );
}

#[tokio::test]
async fn turned_off_tools_stay_unknown_to_restricted_callers() {
    let t = setup_with(AuthMode::Required, |c| {
        c.packs = dogubako_core::packs::PackSelection::parse("image")
    });
    let (cookie, csrf) = owner_session(&t).await;
    let token =
        create_agent_token(&t, &cookie, &csrf, "imgbot", json!({"allow": ["image.*"]})).await;
    let bearer = format!("Bearer {token}");
    let auth = [("authorization", bearer.as_str())];
    let r = call(&t.app, Method::GET, "/api/v1/tools/text.upper", &auth, None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_ne!(r.body["error"]["code"], "not_installed");
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tools/text.upper/run",
        &auth,
        Some(json!({"params": {"text": "a"}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{:?}", r.body);
}

#[tokio::test]
async fn not_installed_tools_are_listed_with_who_may_install() {
    let t = setup_with(AuthMode::Required, |c| {
        c.packs = dogubako_core::packs::PackSelection::parse("image");
        c.store_url = String::new();
    });
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let r = call(&t.app, Method::GET, "/api/v1/tools/available", &h, None).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let tools = r.body["tools"].as_array().unwrap();
    let upper = tools.iter().find(|x| x["id"] == "text.upper").unwrap();
    assert_eq!(upper["source"], "pack");
    assert_eq!(upper["pack"], "text");
    assert_eq!(upper["can_install"], true);
    assert!(!tools
        .iter()
        .any(|x| x["id"].as_str().unwrap().starts_with("image.")));

    // Non-admins see what they could use, without the right to install it.
    let token = create_agent_token(&t, &cookie, &csrf, "bot", json!({"allow": ["text.*"]})).await;
    let bearer = format!("Bearer {token}");
    let auth = [("authorization", bearer.as_str())];
    let r = call(&t.app, Method::GET, "/api/v1/tools/available", &auth, None).await;
    let upper = r.body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "text.upper")
        .unwrap()
        .clone();
    assert_eq!(upper["can_install"], false);
    let token =
        create_agent_token(&t, &cookie, &csrf, "imgbot", json!({"allow": ["image.*"]})).await;
    let bearer = format!("Bearer {token}");
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/tools/available",
        &[("authorization", bearer.as_str())],
        None,
    )
    .await;
    assert!(!r.raw.windows(10).any(|w| w == b"text.upper"));

    // MCP search lists them only when asked, with installed: false.
    let mcp = |id: u64, method: &str, params: Value| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    let token = create_agent_token(&t, &cookie, &csrf, "bot2", json!({"allow": ["*"]})).await;
    let bearer = format!("Bearer {token}");
    let accept = [
        ("accept", "application/json, text/event-stream"),
        ("authorization", bearer.as_str()),
    ];
    let r = call(&t.app, Method::POST, "/mcp", &accept, Some(mcp(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})))).await;
    let sid = r
        .headers
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let h = [
        ("accept", "application/json, text/event-stream"),
        ("authorization", bearer.as_str()),
        ("mcp-session-id", sid.as_str()),
    ];
    let search = |args: Value| {
        mcp(
            2,
            "tools/call",
            json!({"name": "dogubako_search_tools", "arguments": args}),
        )
    };
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &h,
        Some(search(json!({"query": "upper"}))),
    )
    .await;
    assert!(
        !r.raw.windows(10).any(|w| w == b"text.upper"),
        "{:?}",
        r.body
    );
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &h,
        Some(search(json!({"query": "upper", "include_available": true}))),
    )
    .await;
    let s = r.body.to_string();
    assert!(
        s.contains("text.upper")
            && (s.contains("\"installed\":false") || s.contains("\\\"installed\\\":false")),
        "{:?}",
        r.body
    );
}

#[tokio::test]
async fn mcp_search_fetches_the_store_index_when_none_is_cached() {
    let src = tempfile::tempdir().unwrap();
    let d = src.path().join("store/text.ext_shout");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("manifest.toml"),
        "[tool]\nid = \"text.ext_shout\"\nname = \"Shout\"\ncategory = \"text\"\n\
         description = \"Upper-case words\"\nversion = \"1.0.0\"\nkeywords = [\"caps\"]\n\
         [http]\nurl = \"https://example.com/s?q={w}\"\n[[params]]\nname = \"w\"\ntype = \"text\"\n",
    )
    .unwrap();
    dogubako_core::store::build_index(&src.path().join("store"))
        .unwrap()
        .write(&src.path().join("public"))
        .unwrap();
    let url = format!("file://{}", src.path().join("public/index.json").display());
    let u = url.clone();
    let t = setup_with(AuthMode::Required, move |c| c.store_url = u);
    let ext = t.state.cfg.extensions_dir();
    assert!(dogubako_core::store::cached_index(&url, &ext).is_none());
    let (cookie, csrf) = owner_session(&t).await;
    let token = create_agent_token(&t, &cookie, &csrf, "bot", json!({"allow": ["*"]})).await;
    let bearer = format!("Bearer {token}");
    let mcp = |id: u64, method: &str, params: Value| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    let accept = [
        ("accept", "application/json, text/event-stream"),
        ("authorization", bearer.as_str()),
    ];
    let r = call(&t.app, Method::POST, "/mcp", &accept, Some(mcp(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})))).await;
    let sid = r.headers["mcp-session-id"].to_str().unwrap().to_string();
    let h = [
        ("accept", "application/json, text/event-stream"),
        ("authorization", bearer.as_str()),
        ("mcp-session-id", sid.as_str()),
    ];
    let args = json!({"query": "shout", "include_available": true});
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &h,
        Some(mcp(
            2,
            "tools/call",
            json!({"name": "dogubako_search_tools", "arguments": args}),
        )),
    )
    .await;
    let sc = &r.body["result"]["structuredContent"];
    assert_eq!(sc["tools"][0]["id"], "text.ext_shout", "{:?}", r.body);
    assert_eq!(sc["tools"][0]["source"], "store");
    assert_eq!(sc["total"], 1);
    assert!(dogubako_core::store::cached_index(&url, &ext).is_some());

    // Scoped tokens never see store metadata, as in REST discovery.
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let body = json!({"name": "scoped", "scope": {"allow": ["*"]}});
    let r = call(&t.app, Method::POST, "/api/v1/tokens", &h, Some(body)).await;
    let scoped = format!("Bearer {}", r.body["token"].as_str().unwrap());
    let accept = [
        ("accept", "application/json, text/event-stream"),
        ("authorization", scoped.as_str()),
    ];
    let r = call(&t.app, Method::POST, "/mcp", &accept, Some(mcp(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})))).await;
    let sid = r.headers["mcp-session-id"].to_str().unwrap().to_string();
    let h = [
        ("accept", "application/json, text/event-stream"),
        ("authorization", scoped.as_str()),
        ("mcp-session-id", sid.as_str()),
    ];
    let call_search = json!({"name": "dogubako_search_tools", "arguments": args});
    let r = call(
        &t.app,
        Method::POST,
        "/mcp",
        &h,
        Some(mcp(2, "tools/call", call_search)),
    )
    .await;
    let sc = &r.body["result"]["structuredContent"];
    assert_eq!(sc["total"], 0, "{:?}", r.body);
}

#[tokio::test]
async fn packs_default_to_all() {
    let t = setup(AuthMode::None);
    let r = call(&t.app, Method::GET, "/api/v1/packs", &[], None).await;
    assert!(r.body["packs"]
        .as_array()
        .unwrap()
        .iter()
        .all(|p| p["enabled"] == true));
    let r = call(&t.app, Method::GET, "/api/v1/tools/text.upper", &[], None).await;
    assert_eq!(r.status, StatusCode::OK);
}

#[cfg(unix)]
#[tokio::test]
async fn extensions_install_test_and_uninstall_over_http() {
    let off = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&off).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let r = call(
        &off.app,
        Method::POST,
        "/api/v1/extensions/install",
        &h,
        Some(json!({ "manifest": "x" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    let t = setup_with(AuthMode::Required, |c| c.allow_extension_install = true);
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let dir = t.state.cfg.extensions_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.clone();
    t.state.engine.set_loader(Arc::new(move || {
        let mut reg = Registry::new();
        reg.register_all(test_tools());
        let (tools, st) = dogubako_core::manifest::load_extensions(&d, false);
        reg.register_all(tools);
        (reg, st)
    }));
    let manifest = r#"
[tool]
id = "text.ext_echo"
name = "Echo"
category = "text"
version = "1.0.0"
[command]
program = "echo"
args = ["{word}"]
[output]
stdout = "text/plain"
[[params]]
name = "word"
type = "text"
[[tests]]
params = { word = "hi" }
expect = { text = "hi" }
"#;
    let install = |body: Value| {
        call(
            &t.app,
            Method::POST,
            "/api/v1/extensions/install",
            &h,
            Some(body),
        )
    };
    let r = install(json!({"manifest": manifest})).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["id"], "text.ext_echo");
    assert_eq!(r.body["trusted"], true);
    assert_eq!(r.body["loaded"], true);
    assert_eq!(r.body["passed"], true);
    assert_eq!(r.body["tests"][0]["status"], "passed");
    let r = call(&t.app, Method::GET, "/api/v1/tools/text.ext_echo", &h, None).await;
    assert_eq!(r.status, StatusCode::OK);

    let r = install(json!({"manifest": manifest})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);
    assert!(r.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("already installed"));
    let r = install(json!({"manifest": manifest.replace("text.ext_echo", "text.upper")})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);
    assert!(r.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("built-in"));
    let r = install(json!({"url": "/etc/passwd"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/extensions/text.ext_echo/test",
        &h,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["passed"], true);

    let r = call(
        &t.app,
        Method::DELETE,
        "/api/v1/extensions/text.ext_echo?purge=true",
        &h,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["purged"], true);
    let r = call(&t.app, Method::GET, "/api/v1/tools/text.ext_echo", &h, None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(!dir.join("text.ext_echo.toml").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn dev_slot_tools_are_private_until_a_human_promotes_them() {
    let t = setup_with(AuthMode::Required, |c| c.allow_extension_install = true);
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let dir = t.state.cfg.extensions_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.clone();
    t.state.engine.set_loader(Arc::new(move || {
        let mut reg = Registry::new();
        reg.register_all(test_tools());
        let st = dogubako_core::extensions::load_into(&mut reg, &d);
        (reg, st)
    }));
    let agent = create_agent_token(&t, &cookie, &csrf, "bot", json!({"allow": ["*"]})).await;
    let agent = format!("Bearer {agent}");
    let agent = [("authorization", agent.as_str())];
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tokens",
        &h,
        Some(json!({"name": "builder", "scope": {"allow": ["*"]}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let mine = format!("Bearer {}", r.body["token"].as_str().unwrap());
    let mine = [("authorization", mine.as_str())];
    let manifest = r#"
[tool]
id = "text.wip_echo"
name = "Echo (wip)"
category = "text"
[command]
program = "echo"
args = ["{word}"]
[output]
stdout = "text/plain"
[[params]]
name = "word"
type = "text"
[[tests]]
params = { word = "hi" }
expect = { text = "hi" }
"#;
    let install = |hdr: &'static str, body: Value| {
        let hs: Vec<(&str, &str)> = match hdr {
            "session" => h.to_vec(),
            "mine" => mine.to_vec(),
            _ => agent.to_vec(),
        };
        let app = t.app.clone();
        async move {
            call(
                &app,
                Method::POST,
                "/api/v1/extensions/install",
                &hs,
                Some(body),
            )
            .await
        }
    };
    // Agent-role tokens cannot install, not even into the dev slot.
    let r = install("agent", json!({"manifest": manifest, "dev": true})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{:?}", r.body);
    // An owner's scoped token can only use the dev slot.
    let r = install("mine", json!({"manifest": manifest})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{:?}", r.body);
    // A token scoped away from the tool can't run its tests by installing it.
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tokens",
        &h,
        Some(json!({"name": "images", "scope": {"allow": ["image.*"]}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let narrow = format!("Bearer {}", r.body["token"].as_str().unwrap());
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/extensions/install",
        &[("authorization", narrow.as_str())],
        Some(json!({"manifest": manifest, "dev": true})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{:?}", r.body);
    assert!(!dir.join("dev/text.wip_echo.toml").exists());
    let r = install("mine", json!({"manifest": manifest, "dev": true})).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["dev"], true);
    assert_eq!(r.body["trusted"], false);
    assert_eq!(r.body["passed"], true);
    assert!(dir.join("dev/text.wip_echo.toml").exists());
    assert!(
        !dir.join("trusted.toml").exists()
            || !std::fs::read_to_string(dir.join("trusted.toml"))
                .unwrap()
                .contains("wip_echo")
    );

    // Only the installing token sees it, with a dev badge.
    let ids = |r: &Resp| -> Vec<String> {
        r.body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };
    let r = call(&t.app, Method::GET, "/api/v1/tools", &mine, None).await;
    let tool = r.body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "text.wip_echo")
        .cloned()
        .expect("author sees it");
    assert_eq!(tool["dev"], true);
    for hs in [&h[..], &agent[..]] {
        let r = call(&t.app, Method::GET, "/api/v1/tools?all=true", hs, None).await;
        assert!(!ids(&r).contains(&"text.wip_echo".to_string()));
        let r = call(&t.app, Method::GET, "/api/v1/tools/text.wip_echo", hs, None).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND);
    }
    let mcp_list = |hs: Vec<(&'static str, String)>| {
        let app = t.app.clone();
        async move {
            let mut hs: Vec<(&str, &str)> = hs.iter().map(|(k, v)| (*k, v.as_str())).collect();
            hs.push(("accept", "application/json, text/event-stream"));
            call(
                &app,
                Method::POST,
                "/mcp",
                &hs,
                Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})),
            )
            .await
        }
    };
    let names = |r: &Resp| r.raw.windows(b"wip_echo".len()).any(|w| w == b"wip_echo");
    assert!(
        !names(&mcp_list(vec![("authorization", agent[0].1.to_string())]).await),
        "other MCP agents never see it"
    );
    assert!(
        names(&mcp_list(vec![("authorization", mine[0].1.to_string())]).await),
        "its author's MCP sees it"
    );

    // Its tests run its command: not for anyone else either.
    for hs in [&h[..], &agent[..]] {
        let r = call(
            &t.app,
            Method::POST,
            "/api/v1/extensions/text.wip_echo/test",
            hs,
            None,
        )
        .await;
        assert_ne!(r.status, StatusCode::OK, "{:?}", r.body);
    }
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/extensions/text.wip_echo/test",
        &h,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{:?}", r.body);

    // A dev tool cannot shadow a built-in.
    let r = install(
        "mine",
        json!({"manifest": manifest.replace("text.wip_echo", "text.upper"), "dev": true}),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);
    assert!(r.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("cannot shadow"));

    // Promotion: never through a token, always by a human admin.
    for hs in [&mine[..], &agent[..]] {
        let r = call(
            &t.app,
            Method::POST,
            "/api/v1/extensions/text.wip_echo/promote",
            hs,
            None,
        )
        .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{:?}", r.body);
    }
    let r = call(&t.app, Method::GET, "/api/v1/extensions", &h, None).await;
    let st = r.body["extensions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == "text.wip_echo")
        .cloned()
        .unwrap();
    assert_eq!(st["dev"], true);
    assert_eq!(st["file"], "dev/text.wip_echo.toml");
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/extensions/text.wip_echo/promote",
        &h,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["trusted"], true);
    assert_eq!(r.body["passed"], true);
    assert!(dir.join("text.wip_echo.toml").exists());
    assert!(!dir.join("dev/text.wip_echo.toml").exists());
    assert!(std::fs::read_to_string(dir.join("trusted.toml"))
        .unwrap()
        .contains("text.wip_echo"));
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/tools/text.wip_echo",
        &agent,
        None,
    )
    .await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "trusted now: visible to everyone allowed"
    );
    assert!(r.body.get("dev").is_none());

    // ...and a new dev copy may not shadow the trusted one.
    let r = install("mine", json!({"manifest": manifest, "dev": true})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);
    assert!(r.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("cannot shadow"));
}

#[tokio::test]
async fn admins_turn_packs_on_and_off() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let token = create_agent_token(&t, &cookie, &csrf, "bot", json!({"allow": ["*"]})).await;
    let bearer = format!("Bearer {token}");
    let agent = [("authorization", bearer.as_str())];

    // Non-admins can read packs but not change them.
    let r = call(&t.app, Method::GET, "/api/v1/packs", &agent, None).await;
    assert_eq!(r.status, StatusCode::OK);
    for (m, p, b) in [
        (Method::GET, "/api/v1/admin/packs", None),
        (
            Method::PUT,
            "/api/v1/admin/packs/text",
            Some(json!({"enabled": false})),
        ),
        (Method::POST, "/api/v1/admin/packs/cleanup", Some(json!({}))),
    ] {
        let r = call(&t.app, m, p, &agent, b).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{p}");
    }

    let r = call(&t.app, Method::GET, "/api/v1/admin/packs", &h, None).await;
    assert_eq!(r.status, StatusCode::OK);
    let text = |b: &Value| {
        b["packs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "text")
            .cloned()
            .unwrap()
    };
    assert_eq!(text(&r.body)["enabled"], true);
    assert!(text(&r.body)["download_bytes"].is_u64());

    let r = call(
        &t.app,
        Method::PUT,
        "/api/v1/admin/packs/nope",
        &h,
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Turning Text off hides its tools right away and is saved.
    let r = call(
        &t.app,
        Method::PUT,
        "/api/v1/admin/packs/text",
        &h,
        Some(json!({"enabled": false})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(text(&r.body)["enabled"], false);
    assert!(r.body["reload"]["removed"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x == "text.upper"));
    assert!(r.body["unused"].is_array());
    let r = call(&t.app, Method::GET, "/api/v1/tools/text.upper", &h, None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let saved = dogubako_core::packs::PackSelection::load(&t.state.cfg.packs_file());
    assert!(!saved.is_on("text") && saved.is_on("image"));
    assert_eq!(t.state.cfg.saved_packs(), saved);

    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/admin/packs/cleanup",
        &h,
        Some(json!({})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["freed_bytes"], 0);

    let r = call(
        &t.app,
        Method::PUT,
        "/api/v1/admin/packs/text",
        &h,
        Some(json!({"enabled": true})),
    )
    .await;
    assert_eq!(text(&r.body)["enabled"], true);
    assert!(dogubako_core::packs::PackSelection::load(&t.state.cfg.packs_file()).is_all());
}

#[tokio::test]
async fn store_search_install_and_update_over_http() {
    let src = tempfile::tempdir().unwrap();
    let manifest = |v: &str| {
        format!(
            "[tool]\nid = \"text.ext_shout\"\nname = \"Shout\"\ncategory = \"text\"\n\
             description = \"Upper-case words\"\nversion = \"{v}\"\nkeywords = [\"caps\"]\n\
             [http]\nurl = \"https://example.com/s?q={{w}}\"\n[[params]]\nname = \"w\"\ntype = \"text\"\n\
             [[tests]]\nparams = {{ w = \"a\" }}\nhttp = {{ body = \"A\" }}\nexpect = {{ text = \"A\" }}\n"
        )
    };
    let publish = |v: &str| {
        let d = src.path().join("store/text.ext_shout");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("manifest.toml"), manifest(v)).unwrap();
        dogubako_core::store::build_index(&src.path().join("store"))
            .unwrap()
            .write(&src.path().join("public"))
            .unwrap();
    };
    publish("1.0.0");
    let url = format!("file://{}", src.path().join("public/index.json").display());

    // Off: the store is turned off; installs need allow_extension_install.
    let u = url.clone();
    let t = setup_with(AuthMode::Required, move |c| c.store_url = u);
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/store/install",
        &h,
        Some(json!({"id": "text.ext_shout"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let t = setup_with(AuthMode::Required, |c| c.store_url = String::new());
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let r = call(&t.app, Method::GET, "/api/v1/store", &h, None).await;
    assert_eq!(r.status, StatusCode::NOT_IMPLEMENTED, "{:?}", r.body);

    let u = url.clone();
    let t = setup_with(AuthMode::Required, move |c| {
        c.allow_extension_install = true;
        c.store_url = u;
    });
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let dir = t.state.cfg.extensions_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.clone();
    t.state.engine.set_loader(Arc::new(move || {
        let mut reg = Registry::new();
        reg.register_all(test_tools());
        let (tools, st) = dogubako_core::manifest::load_extensions(&d, false);
        reg.register_all(tools);
        (reg, st)
    }));

    let r = call(&t.app, Method::GET, "/api/v1/store?q=caps", &h, None).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["index"]["offline"], false);
    assert_eq!(r.body["tools"][0]["id"], "text.ext_shout");
    assert_eq!(r.body["tools"][0]["installed"], false);
    let sha = r.body["tools"][0]["sha256"].as_str().unwrap().to_string();

    // The admin reviewed another version than the index has now: refused.
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/store/install",
        &h,
        Some(json!({"id": "text.ext_shout", "version": "0.9.0", "sha256": sha})),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);
    assert!(r.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("changed in the tool store"));
    let r = call(&t.app, Method::GET, "/api/v1/store/installed", &h, None).await;
    assert_eq!(r.body["tools"], json!([]));

    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/store/install",
        &h,
        Some(json!({"id": "text.ext_shout", "version": "1.0.0", "sha256": sha})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["passed"], true);
    let r = call(
        &t.app,
        Method::GET,
        "/api/v1/tools/text.ext_shout",
        &h,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);

    publish("1.2.0");
    let r = call(&t.app, Method::GET, "/api/v1/store/installed", &h, None).await;
    assert_eq!(r.body["tools"][0]["installed_version"], "1.0.0");
    assert_eq!(r.body["tools"][0]["update_available"], true);
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/store/update",
        &h,
        Some(json!({})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["updated"][0]["version"], "1.2.0");
    let r = call(&t.app, Method::GET, "/api/v1/store/installed", &h, None).await;
    assert_eq!(r.body["tools"][0]["installed_version"], "1.2.0");
    assert_eq!(r.body["tools"][0]["update_available"], false);

    // A manifest that no longer matches the index is refused.
    std::fs::write(
        src.path().join("public/text.ext_shout/manifest.toml"),
        manifest("9.9.9"),
    )
    .unwrap();
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/store/update",
        &h,
        Some(json!({"id": "text.ext_shout"})),
    )
    .await;
    assert_eq!(r.body["updated"], json!([]));
    let r = call(
        &t.app,
        Method::DELETE,
        "/api/v1/extensions/text.ext_shout",
        &h,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/store/install",
        &h,
        Some(json!({"id": "text.ext_shout"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);
    assert!(r.body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("refusing to install"));
}

#[tokio::test]
async fn mcp_authoring_tools_need_extensions_author_and_never_promote() {
    let src = tempfile::tempdir().unwrap();
    let d = src.path().join("store/text.ext_shout");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("manifest.toml"),
        "[tool]\nid = \"text.ext_shout\"\nname = \"Shout\"\ncategory = \"text\"\n\
         description = \"Upper-case words\"\nversion = \"1.0.0\"\n\
         [http]\nurl = \"https://example.com/s?q={w}\"\n[[params]]\nname = \"w\"\ntype = \"text\"\n\
         [[tests]]\nparams = { w = \"a\" }\nhttp = { body = \"A\" }\nexpect = { text = \"A\" }\n",
    )
    .unwrap();
    dogubako_core::store::build_index(&src.path().join("store"))
        .unwrap()
        .write(&src.path().join("public"))
        .unwrap();
    let url = format!("file://{}", src.path().join("public/index.json").display());
    let t = setup_with(AuthMode::Required, move |c| {
        c.allow_extension_install = true;
        c.store_url = url;
    });
    let (cookie, csrf) = owner_session(&t).await;
    let dir = t.state.cfg.extensions_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let ld = dir.clone();
    t.state.engine.set_loader(Arc::new(move || {
        let mut reg = Registry::new();
        reg.register_all(test_tools());
        let st = dogubako_core::extensions::load_into(&mut reg, &ld);
        (reg, st)
    }));
    let plain = create_agent_token(&t, &cookie, &csrf, "plain", json!({"allow": ["*"]})).await;
    let author = create_agent_token(
        &t,
        &cookie,
        &csrf,
        "author",
        json!({"allow": ["*"], "permissions": ["extensions_author", "network"]}),
    )
    .await;
    let narrow = create_agent_token(
        &t,
        &cookie,
        &csrf,
        "narrow",
        json!({"allow": ["image.*"], "permissions": ["extensions_author", "network"]}),
    )
    .await;
    let app = t.app.clone();
    let session = |token: String| {
        let app = app.clone();
        async move {
            let bearer = format!("Bearer {token}");
            let h = [
                ("authorization", bearer.as_str()),
                ("accept", "application/json, text/event-stream"),
            ];
            let r = call(&app, Method::POST, "/mcp", &h, Some(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}))).await;
            assert_eq!(r.status, StatusCode::OK);
            let sid = r.headers["mcp-session-id"].to_str().unwrap().to_string();
            (bearer, sid)
        }
    };
    let rpc = |s: &(String, String), method: &str, params: Value| {
        let app = app.clone();
        let (bearer, sid) = s.clone();
        let method = method.to_string();
        async move {
            let h = [
                ("authorization", bearer.as_str()),
                ("mcp-session-id", sid.as_str()),
            ];
            let r = call(
                &app,
                Method::POST,
                "/mcp",
                &h,
                Some(json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params})),
            )
            .await;
            assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
            r.body["result"].clone()
        }
    };
    let names = |r: &Value| -> Vec<String> {
        r["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    };
    let authoring = [
        "dogubako_extension_install",
        "dogubako_extension_test",
        "dogubako_extension_status",
        "dogubako_store_install",
    ];
    let manifest = "[tool]\nid = \"text.wip_echo\"\nname = \"Echo (wip)\"\ncategory = \"text\"\n\
                    [command]\nprogram = \"echo\"\nargs = [\"{word}\"]\n[output]\nstdout = \"text/plain\"\n\
                    [[params]]\nname = \"word\"\ntype = \"text\"\n\
                    [[tests]]\nparams = { word = \"hi\" }\nexpect = { text = \"hi\" }\n";

    // Without the permission: the tool list is unchanged and calls are refused.
    let p = session(plain).await;
    let before = names(&rpc(&p, "tools/list", json!({})).await);
    assert!(authoring.iter().all(|a| !before.contains(&a.to_string())));
    let r = rpc(
        &p,
        "tools/call",
        json!({"name": "dogubako_extension_install", "arguments": {"manifest": manifest}}),
    )
    .await;
    assert_eq!(r["isError"], true);
    assert_eq!(r["structuredContent"]["error"]["code"], "permission_denied");
    assert!(!dir.join("dev/text.wip_echo.toml").exists());

    let a = session(author).await;
    let listed = names(&rpc(&a, "tools/list", json!({})).await);
    assert!(authoring.iter().all(|n| listed.contains(&n.to_string())));
    assert!(!listed.iter().any(|n| n.contains("promote")));

    // Parse errors come back structured.
    let r = rpc(
        &a,
        "tools/call",
        json!({"name": "dogubako_extension_install", "arguments": {"manifest": "[tool]\nid = 3"}}),
    )
    .await;
    assert_eq!(r["isError"], true);
    assert_eq!(r["structuredContent"]["installed"], false);
    assert!(r["structuredContent"]["parse_error"].is_string(), "{r}");

    // Install into the dev slot: tests run, the MCP name comes back.
    let r = rpc(
        &a,
        "tools/call",
        json!({"name": "dogubako_extension_install", "arguments": {"manifest": manifest}}),
    )
    .await;
    assert_eq!(r["isError"], false, "{r}");
    let sc = &r["structuredContent"];
    assert_eq!(sc["mcp_name"], "text_wip_echo");
    assert_eq!(sc["dev"], true);
    assert_eq!(sc["trusted"], false);
    assert_eq!(sc["passed"], true);
    assert_eq!(sc["tests"][0]["status"], "passed");
    assert!(dir.join("dev/text.wip_echo.toml").exists());

    // Callable in the same session; invisible to everyone else.
    assert!(names(&rpc(&a, "tools/list", json!({})).await).contains(&"text_wip_echo".to_string()));
    let r = rpc(
        &a,
        "tools/call",
        json!({"name": "text_wip_echo", "arguments": {"word": "hello"}}),
    )
    .await;
    // An agent's unreviewed program runs only inside the sandbox; where there
    // is none (macOS, Windows) the run is refused, while its tests still ran.
    if sandbox_here() {
        assert_eq!(r["isError"], false, "{r}");
    } else {
        assert_eq!(r["isError"], true, "{r}");
        assert!(r.to_string().contains("only inside a sandbox"), "{r}");
    }
    assert!(!names(&rpc(&p, "tools/list", json!({})).await).contains(&"text_wip_echo".to_string()));

    let r = rpc(
        &a,
        "tools/call",
        json!({"name": "dogubako_extension_status", "arguments": {"id": "text.wip_echo"}}),
    )
    .await;
    let ext = &r["structuredContent"]["extensions"][0];
    assert_eq!(ext["dev"], true);
    assert_eq!(ext["trusted"], false);
    assert_eq!(ext["loaded"], true);
    assert_eq!(ext["mcp_name"], "text_wip_echo");
    let r = rpc(
        &a,
        "tools/call",
        json!({"name": "dogubako_extension_test", "arguments": {"id": "text.wip_echo"}}),
    )
    .await;
    assert_eq!(r["structuredContent"]["passed"], true, "{r}");

    // No promotion: not over MCP, not over HTTP with the agent's token.
    let r = rpc(
        &a,
        "tools/call",
        json!({"name": "dogubako_extension_promote", "arguments": {"id": "text.wip_echo"}}),
    )
    .await;
    assert_eq!(r["isError"], true);
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/extensions/text.wip_echo/promote",
        &[("authorization", a.0.as_str())],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{:?}", r.body);
    assert!(dir.join("dev/text.wip_echo.toml").exists());
    assert!(!dir.join("text.wip_echo.toml").exists());

    // Store installs: only index entries, only tools the caller may run.
    let r = rpc(
        &a,
        "tools/call",
        json!({"name": "dogubako_store_install", "arguments": {"id": "text.not_there"}}),
    )
    .await;
    assert_eq!(r["isError"], true);
    assert_eq!(r["structuredContent"]["error"]["code"], "not_found");
    let n = session(narrow).await;
    let r = rpc(
        &n,
        "tools/call",
        json!({"name": "dogubako_store_install", "arguments": {"id": "text.ext_shout"}}),
    )
    .await;
    assert_eq!(
        r["structuredContent"]["error"]["code"], "permission_denied",
        "{r}"
    );
    let r = rpc(
        &a,
        "tools/call",
        json!({"name": "dogubako_store_install", "arguments": {"id": "text.ext_shout"}}),
    )
    .await;
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(r["structuredContent"]["mcp_name"], "text_ext_shout");
    assert_eq!(r["structuredContent"]["trusted"], true);
    assert!(names(&rpc(&a, "tools/list", json!({})).await).contains(&"text_ext_shout".to_string()));
}

#[tokio::test]
async fn mcp_authoring_respects_allow_extension_install() {
    let t = setup(AuthMode::Required);
    let (cookie, csrf) = owner_session(&t).await;
    let author = create_agent_token(
        &t,
        &cookie,
        &csrf,
        "author",
        json!({"allow": ["*"], "permissions": ["extensions_author"]}),
    )
    .await;
    let bearer = format!("Bearer {author}");
    let h = [
        ("authorization", bearer.as_str()),
        ("accept", "application/json, text/event-stream"),
    ];
    let r = call(&t.app, Method::POST, "/mcp", &h, Some(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}))).await;
    let sid = r.headers["mcp-session-id"].to_str().unwrap().to_string();
    let hs = [
        ("authorization", bearer.as_str()),
        ("mcp-session-id", sid.as_str()),
    ];
    let r = call(&t.app, Method::POST, "/mcp", &hs, Some(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "dogubako_extension_install", "arguments": {"manifest": "[tool]"}}}))).await;
    let res = &r.body["result"];
    assert_eq!(res["isError"], true);
    assert!(
        res["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("allow_extension_install"),
        "{res}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn dev_tool_settings_are_for_its_author_and_survive_promotion() {
    let t = setup_with(AuthMode::Required, |c| c.allow_extension_install = true);
    let (cookie, csrf) = owner_session(&t).await;
    let h = [("cookie", cookie.as_str()), ("x-csrf-token", csrf.as_str())];
    let dir = t.state.cfg.extensions_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.clone();
    t.state.engine.set_loader(Arc::new(move || {
        let mut reg = Registry::new();
        reg.register_all(test_tools());
        let st = dogubako_core::extensions::load_into(&mut reg, &d);
        (reg, st)
    }));
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/tokens",
        &h,
        Some(json!({"name": "builder", "scope": {"allow": ["*"]}})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let mine = format!("Bearer {}", r.body["token"].as_str().unwrap());
    let mine = [("authorization", mine.as_str())];
    let manifest = r#"
[tool]
id = "text.wip_say"
name = "Say (wip)"
category = "text"
[command]
program = "echo"
args = ["{settings.queue}"]
[output]
stdout = "text/plain"
[[settings]]
name = "queue"
type = "text"
required = true
[[tests]]
settings = { queue = "t" }
expect = { text = "t" }
"#;
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/extensions/install",
        &mine,
        Some(json!({"manifest": manifest, "dev": true})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let listed = |r: &Resp| {
        r.body["settings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == "text.wip_say")
            .cloned()
    };
    let list = |hs: Vec<(&'static str, String)>| {
        let app = t.app.clone();
        async move {
            let hs: Vec<(&str, &str)> = hs.iter().map(|(k, v)| (*k, v.as_str())).collect();
            call(&app, Method::GET, "/api/v1/extensions/settings", &hs, None).await
        }
    };
    let as_mine = || vec![("authorization", mine[0].1.to_string())];
    let as_owner = || {
        vec![
            ("cookie", cookie.to_string()),
            ("x-csrf-token", csrf.to_string()),
        ]
    };

    // Only the author sees and configures it; even the owner sees nothing.
    let r = list(as_mine()).await;
    let e = listed(&r).expect("author sees the dev tool's settings");
    assert_eq!(e["dev"], true);
    assert_eq!(e["settings"][0]["set"], false);
    assert!(listed(&list(as_owner()).await).is_none());
    let r = call(&t.app, Method::GET, "/api/v1/extensions", &h, None).await;
    assert!(listed(&r).is_none());
    let uri = "/api/v1/extensions/text.wip_say/settings";
    let r = call(&t.app, Method::PUT, uri, &h, Some(json!({"queue": "x"}))).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{:?}", r.body);
    let run = |hs: Vec<(&'static str, String)>| {
        let app = t.app.clone();
        async move {
            let hs: Vec<(&str, &str)> = hs.iter().map(|(k, v)| (*k, v.as_str())).collect();
            call(
                &app,
                Method::POST,
                "/api/v1/tools/text.wip_say/run",
                &hs,
                Some(json!({"params": {}, "wait_seconds": 10})),
            )
            .await
        }
    };
    let r = run(as_mine()).await;
    assert_eq!(r.body["error"]["code"], "not_configured", "{:?}", r.body);
    let r = call(
        &t.app,
        Method::PUT,
        uri,
        &mine,
        Some(json!({"queue": "lab"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["settings"][0]["value"], "lab");
    let r = run(as_mine()).await;
    if !sandbox_here() {
        // No sandbox here (macOS, Windows): an unreviewed program can't run.
        assert_eq!(r.body["error"]["code"], "permission_denied", "{:?}", r.body);
        return;
    }
    assert_eq!(r.body["status"], "succeeded", "{:?}", r.body);
    assert_eq!(r.body["result"]["text"], "lab\n");

    // Promoted: the saved value carries over; now it is the admins' to manage.
    let r = call(
        &t.app,
        Method::POST,
        "/api/v1/extensions/text.wip_say/promote",
        &h,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let e = listed(&list(as_owner()).await).expect("admins see promoted tools");
    assert_eq!(e["dev"], false);
    assert_eq!(e["settings"][0]["value"], "lab");
    assert!(listed(&list(as_mine()).await).is_none());
    let r = call(&t.app, Method::PUT, uri, &mine, Some(json!({"queue": "y"}))).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{:?}", r.body);
    let r = run(as_owner()).await;
    assert_eq!(r.body["result"]["text"], "lab\n", "{:?}", r.body);
}

/// Whether this system has the sandbox that agent-written program tools
/// must run in (bubblewrap on Linux).
fn sandbox_here() -> bool {
    cfg!(target_os = "linux") && dogubako_core::deps::DepRegistry::new(vec![]).available("bwrap")
}

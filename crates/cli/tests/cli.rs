//! CLI integration tests (run the real binary).

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::Value;

fn cmd(home: &tempfile::TempDir) -> Command {
    let mut c = Command::cargo_bin("dogubako").unwrap();
    c.env("DOGUBAKO_HOME", home.path());
    c
}

#[test]
fn lists_and_searches_tools() {
    let h = tempfile::tempdir().unwrap();
    let out = cmd(&h).args(["tools", "list", "--json"]).output().unwrap();
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let tools = v.as_array().unwrap();
    assert!(
        tools.len() > 100,
        "expected a large catalog, got {}",
        tools.len()
    );
    cmd(&h)
        .args(["tools", "search", "case"])
        .assert()
        .success()
        .stdout(predicate::str::contains("text.case"));
    cmd(&h)
        .args(["tools", "info", "text.case"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Parameters"));
    cmd(&h)
        .args(["tools", "info", "nope.nope"])
        .assert()
        .code(2);
}

#[test]
fn runs_generated_command_with_stdin() {
    let h = tempfile::tempdir().unwrap();
    cmd(&h)
        .args(["text", "case", "--case", "upper"])
        .write_stdin("hello cli")
        .assert()
        .success()
        .stdout("HELLO CLI\n");
    cmd(&h)
        .args(["text", "case", "hi there", "--case", "snake"])
        .assert()
        .success()
        .stdout("hi_there\n");
}

#[test]
fn retired_hash_command_still_hashes_text() {
    let h = tempfile::tempdir().unwrap();
    let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n";
    cmd(&h)
        .args(["dev", "hash", "abc", "--algorithms", "sha256"])
        .assert()
        .success()
        .stdout(sha);
    cmd(&h)
        .args(["dev", "hash", "--algorithms", "sha256"])
        .write_stdin("abc")
        .assert()
        .success()
        .stdout(sha);
    // A file replaces the text: stdin is left alone, even if it is not UTF-8.
    let f = h.path().join("abc.txt");
    std::fs::write(&f, "abc").unwrap();
    cmd(&h)
        .args(["dev", "hash", "--file", f.to_str().unwrap()])
        .args(["--algorithms", "sha256"])
        .write_stdin(vec![0xff, 0xfe, 0x00])
        .assert()
        .success()
        .stdout(predicates::str::contains(sha.trim()));
}

#[test]
fn retired_regex_command_still_reads_stdin() {
    let h = tempfile::tempdir().unwrap();
    cmd(&h)
        .args([
            "text",
            "regex-replace",
            "--pattern",
            r"\d",
            "--replacement",
            "X",
        ])
        .write_stdin("a1b2")
        .assert()
        .success()
        .stdout("aXbX\n");
}

#[test]
fn json_mode_and_exit_codes() {
    let h = tempfile::tempdir().unwrap();
    let out = cmd(&h)
        .args([
            "--json",
            "run",
            "text.case",
            "--set",
            "text=abc",
            "--set",
            "case=upper",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["text"], "ABC");
    // Invalid enum value is caught by clap for generated commands (usage error = 2)
    cmd(&h)
        .args(["text", "case", "x", "--case", "nonsense"])
        .assert()
        .code(2);
    // Engine validation error through the generic runner
    let out = cmd(&h)
        .args(["--json", "run", "text.case", "--set", "bogus=1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["error"]["code"], "invalid_input");
    cmd(&h)
        .args(["run", "no.such_tool"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("unknown tool"));
}

#[test]
fn writes_output_files() {
    let h = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let input = work.path().join("a.txt");
    std::fs::write(&input, "hello").unwrap();
    let dest = work.path().join("out.gz");
    cmd(&h)
        .current_dir(work.path())
        .args(["files", "compress"])
        .arg(&input)
        .arg("-o")
        .arg(&dest)
        .assert()
        .success();
    assert!(dest.is_file());
    // Never overwrite without --force
    cmd(&h)
        .current_dir(work.path())
        .args(["files", "compress"])
        .arg(&input)
        .arg("-o")
        .arg(&dest)
        .assert()
        .success();
    assert!(work.path().join("out (1).gz").is_file());
}

#[test]
fn matrix_and_openapi() {
    let h = tempfile::tempdir().unwrap();
    cmd(&h)
        .args(["tools", "matrix"])
        .assert()
        .success()
        .stdout(predicate::str::contains("| Category |"));
    let out = cmd(&h).args(["api", "openapi"]).output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["openapi"], "3.1.0");
    assert!(v["paths"]["/api/v1/tools/text.case/run"].is_object());
}

#[test]
fn mcp_stdio_roundtrip() {
    let h = tempfile::tempdir().unwrap();
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"text_case","arguments":{"text":"mcp","case":"upper"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"network_dns_lookup","arguments":{"name":"example.com"}}}"#,
        "\n",
    );
    let out = cmd(&h)
        .args(["mcp", "serve", "--allow", "text.*", "--output-dir"])
        .arg(h.path().join("out"))
        .write_stdin(input)
        .timeout(std::time::Duration::from_secs(30))
        .output()
        .unwrap();
    let lines: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let by_id = |id: i64| {
        lines
            .iter()
            .find(|l| l["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("no response {id}: {lines:?}"))
    };
    assert_eq!(by_id(1)["result"]["serverInfo"]["name"], "dogubako");
    let names: Vec<String> = by_id(2)["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"text_case".to_string()));
    assert!(!names.iter().any(|n| n.starts_with("network_")));
    assert_eq!(by_id(3)["result"]["structuredContent"]["text"], "MCP");
    assert_eq!(by_id(4)["result"]["isError"], true);
}

#[test]
fn mcp_search_fetches_the_store_index_on_a_fresh_install() {
    let h = tempfile::tempdir().unwrap();
    let index = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .join("site/public/store/index.json");
    let url = format!(
        "file://{}{}",
        if cfg!(windows) { "/" } else { "" },
        index.display().to_string().replace('\\', "/")
    );
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"dogubako_search_tools","arguments":{"query":"weather","include_available":true}}}"#,
        "\n",
    );
    let out = cmd(&h)
        .env("DOGUBAKO_STORE_URL", url)
        .args(["mcp", "serve"])
        .write_stdin(input)
        .timeout(std::time::Duration::from_secs(30))
        .output()
        .unwrap();
    let res = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|l| l["id"] == 2)
        .unwrap();
    let sc = &res["result"]["structuredContent"];
    let weather = sc["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "data.weather")
        .unwrap_or_else(|| panic!("no data.weather: {res}"));
    assert_eq!(weather["installed"], false);
    assert_eq!(weather["source"], "store");
    assert!(sc["total"].as_u64().unwrap() >= 1, "{res}");
}

#[test]
fn jq_runs_in_a_worker_process() {
    let h = tempfile::tempdir().unwrap();
    // Through the CLI (which sets itself as the worker executable).
    let out = cmd(&h)
        .args([
            "--json",
            "run",
            "dev.jq",
            "--set",
            "filter=.a",
            "--set",
            r#"text={"a":42}"#,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["text"].as_str().unwrap().trim(), "42");
    // The worker protocol itself.
    let out = cmd(&h)
        .args(["__dogubako-worker", "jq"])
        .write_stdin(r#"{"filter":"[.[]|.*2]","input":[1,2],"max":10}"#)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["results"], serde_json::json!([[2, 4]]));
}

/// A jq filter that loops without yielding cannot be stopped in-process;
/// in a worker process the timeout kills it and the run ends promptly.
#[tokio::test]
async fn runaway_jq_is_stopped_by_timeout() {
    use dogubako_core::engine::{Engine, EngineConfig, RunRequest};
    use dogubako_core::tool::Environment;
    let (registry, _) = dogubako_tools::build_registry(None);
    let mut cfg = EngineConfig::local(Environment::Cli);
    cfg.worker_exe = Some(env!("CARGO_BIN_EXE_dogubako").into());
    let engine = Engine::new(registry, cfg, vec![]);
    let out = tempfile::tempdir().unwrap();
    let resolver = dogubako_core::params::LocalFileResolver::unrestricted();
    let mut params = serde_json::Map::new();
    params.insert(
        "filter".into(),
        "range(0; 1000000000000) | select(false)".into(),
    );
    params.insert("text".into(), "null".into());
    let t = std::time::Instant::now();
    let r = engine
        .run(RunRequest {
            tool_id: "dev.jq",
            params,
            resolver: &resolver,
            out_dir: out.path().to_path_buf(),
            permissions: dogubako_core::policy::PermissionSet::all(),
            authorize: None,
            progress: None,
            cancel: Default::default(),
            timeout: Some(std::time::Duration::from_secs(2)),
            fs: None,
        })
        .await;
    assert_eq!(r.unwrap_err().code(), "timeout");
    assert!(t.elapsed().as_secs() < 10, "took {:?}", t.elapsed());
}

#[test]
fn artifact_on_stdout_keeps_stdout_clean() {
    let h = tempfile::tempdir().unwrap();
    let csv = h.path().join("sales.csv");
    std::fs::write(&csv, "name,amount\na,1\nb,2\nc,3\n").unwrap();
    let out = cmd(&h)
        .args(["data", "csv-to-json"])
        .arg(&csv)
        .args(["-o", "-"])
        .output()
        .unwrap();
    assert!(out.status.success());
    // stdout is exactly the artifact; the summary went to stderr.
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 3);
    assert!(String::from_utf8_lossy(&out.stderr).contains("records"));
    // -q: nothing but the artifact at all.
    let out = cmd(&h)
        .args(["data", "csv-to-json", "-q"])
        .arg(&csv)
        .args(["-o", "-"])
        .output()
        .unwrap();
    serde_json::from_slice::<Value>(&out.stdout).unwrap();
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // --json: the report goes to stderr too.
    let out = cmd(&h)
        .args(["data", "csv-to-json", "--json"])
        .arg(&csv)
        .args(["-o", "-"])
        .output()
        .unwrap();
    serde_json::from_slice::<Value>(&out.stdout).unwrap();
    let report: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(report["ok"], true);
}

#[test]
fn turned_off_packs_hide_tools() {
    let h = tempfile::tempdir().unwrap();
    let count = |c: &mut Command| {
        let out = c.args(["tools", "list", "--json"]).output().unwrap();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .map(|t| {
                t["spec"]["id"]
                    .as_str()
                    .or(t["id"].as_str())
                    .unwrap()
                    .to_string()
            })
            .collect::<Vec<_>>()
    };
    let all = count(&mut cmd(&h));
    assert!(all.iter().any(|i| i == "text.case"));

    // DOGUBAKO_PACKS turns packs off for this run.
    let mut c = cmd(&h);
    c.env("DOGUBAKO_PACKS", "image");
    let some = count(&mut c);
    assert!(!some.is_empty() && some.len() < all.len());
    assert!(some.iter().all(|i| i.starts_with("image.")), "{some:?}");
    let out = cmd(&h)
        .env("DOGUBAKO_PACKS", "image")
        .args([
            "--json",
            "run",
            "text.case",
            "--set",
            "text=a",
            "--set",
            "case=upper",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["error"]["code"], "not_installed");
    assert!(v["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Text pack"));

    // The saved selection persists across runs.
    std::fs::create_dir_all(h.path().join("config")).unwrap();
    std::fs::write(
        h.path().join("config/packs.json"),
        r#"{"enabled": ["image", "pdf"]}"#,
    )
    .unwrap();
    let saved = count(&mut cmd(&h));
    assert!(!saved.iter().any(|i| i == "text.case"));
    cmd(&h)
        .args(["text", "case", "x", "--case", "upper"])
        .assert()
        .failure();
}

#[test]
fn packs_command_turns_packs_on_and_off() {
    let h = tempfile::tempdir().unwrap();
    let json = |args: &[&str]| {
        let out = cmd(&h).args(args).arg("--json").output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let list = json(&["packs", "list"]);
    let text = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "text")
            .cloned()
            .unwrap()
    };
    assert_eq!(text(&list)["enabled"], true);
    assert!(text(&list)["tools"].as_u64().unwrap() > 0);
    assert!(text(&list)["download_bytes"].is_u64());

    let v = json(&["packs", "disable", "text"]);
    assert_eq!(v["ok"], true);
    assert_eq!(v["enabled"], false);
    assert!(v["unused"].is_array() && v["freed_bytes"] == 0);
    assert_eq!(text(&json(&["packs", "list"]))["enabled"], false);
    let out = cmd(&h)
        .args([
            "--json",
            "run",
            "text.case",
            "--set",
            "text=a",
            "--set",
            "case=upper",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));

    let out = cmd(&h).args(["packs", "list"]).output().unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(
        s.lines().any(|l| l.contains(" text ") && !l.contains('✓')),
        "{s}"
    );

    let v = json(&["packs", "enable", "text"]);
    assert_eq!(v["enabled"], true);
    assert_eq!(text(&json(&["packs", "list"]))["enabled"], true);

    cmd(&h)
        .args(["packs", "disable", "nope"])
        .assert()
        .failure();
}

#[test]
fn packs_remove_unused_cleans_desktop_downloaded_engines() {
    let h = tempfile::tempdir().unwrap();
    let dir = h.path().join("engines/whisper/1.8.2");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("engine.json"),
        r#"{"id":"whisper","deps":["whisper"],"version":"1.8.2","binaries":["whisper-cli"],"license":"MIT"}"#,
    )
    .unwrap();
    std::fs::write(dir.join("whisper-cli"), vec![0u8; 4096]).unwrap();

    let out = cmd(&h)
        .args(["packs", "disable", "speech", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let unused = v["unused"].as_array().unwrap();
    assert!(
        unused
            .iter()
            .any(|u| u["kind"] == "engine" && u["id"] == "whisper"),
        "{v}"
    );
    assert!(dir.exists(), "listed, not removed, without --remove-unused");

    let out = cmd(&h)
        .args(["packs", "disable", "speech", "--remove-unused", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["removed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["kind"] == "engine" && u["id"] == "whisper"),
        "{v}"
    );
    assert!(v["freed_bytes"].as_u64().unwrap() >= 4096);
    assert!(!h.path().join("engines/whisper").exists());
}

/// The agent skill names only commands and MCP tools this build has, and its
/// worked examples install and pass their tests.
#[test]
fn agent_skill_matches_this_build() {
    let h = tempfile::tempdir().unwrap();
    let skill = String::from_utf8(cmd(&h).arg("skill").output().unwrap().stdout).unwrap();
    assert!(
        skill.starts_with("---\nname: add-a-dogubako-tool\n"),
        "{skill}"
    );

    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n",
    );
    let out = cmd(&h)
        .args(["mcp", "serve", "--permissions", "network,extensions_author"])
        .write_stdin(input)
        .timeout(std::time::Duration::from_secs(30))
        .output()
        .unwrap();
    let list: Value = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|l| l["id"] == 2)
        .unwrap();
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| w.starts_with("dogubako_"))
            .map(String::from)
            .collect()
    };
    for tool in words(&skill) {
        assert!(
            names.contains(&tool.as_str()),
            "skill names missing MCP tool {tool}"
        );
    }

    let mut commands = Vec::new();
    for (i, part) in skill.split('`').enumerate() {
        if i % 2 == 1 && part.starts_with("dogubako ") {
            commands.push(part.to_string());
        }
    }
    assert!(commands.len() >= 8, "{commands:?}");
    for c in commands {
        let sub: Vec<&str> = c
            .split_whitespace()
            .skip(1)
            .take_while(|w| w.chars().all(|ch| ch.is_ascii_lowercase()))
            .collect();
        assert!(!sub.is_empty(), "{c}");
        cmd(&h)
            .args(&sub)
            .arg("--help")
            .assert()
            .success()
            .stdout(predicate::str::contains("Usage"));
    }

    let examples: Vec<&str> = skill
        .split("```toml\n")
        .skip(1)
        .map(|b| b.split("```").next().unwrap())
        .collect();
    assert_eq!(examples.len(), 3);
    for (i, manifest) in examples.iter().enumerate() {
        let file = h.path().join(format!("example{i}.toml"));
        std::fs::write(&file, manifest).unwrap();
        let out = cmd(&h)
            .args(["--json", "extensions", "install", "--dev"])
            .arg(&file)
            .output()
            .unwrap();
        let report: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        assert_eq!(report["passed"], true, "example {i}: {report}");
        // Recorded output stands in for a missing program, not an unsupported platform.
        let runs_here = !cfg!(windows) || !manifest.contains(r#"platforms = ["linux", "macos"]"#);
        let want = if runs_here { "passed" } else { "skipped" };
        let tests = report["tests"].as_array().unwrap();
        assert!(
            !tests.is_empty() && tests.iter().all(|t| t["status"] == want),
            "{report}"
        );
    }
}

/// A `[preset]` manifest runs Batch Rename with a fixed template: "rename my
/// scans by date and shop" as a tool someone can make, test and add.
#[test]
fn preset_manifest_renames_scans_by_date_and_shop() {
    let h = tempfile::tempdir().unwrap();
    let manifest = r#"
[tool]
id = "files.rename_scans_made"
name = "Rename Scans"
category = "files"
description = "Rename receipts in a folder to date_shop, from what each one says"
version = "1.0.0"
permissions = ["host_fs_read", "host_fs_write"]
destructive = true

[preset]
tool = "files.batch_rename"
set = { template = "{doc_date}_{first_line}{ext}" }

[[params]]
name = "path"
type = "path"
kind = "dir"
label = "Folder of scans"
required = true
primary = true

[[params]]
name = "apply"
type = "boolean"
label = "Rename now"

[[tests]]
params = { path = "scans" }
dirs = { path = { "a.txt" = "SAFEWAY\n12/30/2026\n", "b.txt" = "King Soopers\nDec 31, 2026\n" } }
expect = { json = { "$.changes" = 2, "$.applied" = false, "$.table.rows[0][1]" = "2026-12-30_SAFEWAY.txt" } }
"#;
    let file = h.path().join("rename.toml");
    std::fs::write(&file, manifest).unwrap();
    let out = cmd(&h)
        .args(["--json", "extensions", "install", "--dev"])
        .arg(&file)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(report["passed"], true, "{report}");
    assert_eq!(report["tests"][0]["status"], "passed", "{report}");
    assert_eq!(
        report["access"]["preset_of"], "files.batch_rename",
        "{report}"
    );
    assert_eq!(report["access"]["folders"][0], "path", "{report}");
    assert_eq!(report["access"]["destructive"], true, "{report}");

    // A real folder: preview, then rename.
    let scans = h.path().join("my-scans");
    std::fs::create_dir_all(&scans).unwrap();
    std::fs::write(scans.join("scan1.txt"), "Trader Joe's\n2026-12-28\n").unwrap();
    let preview = cmd(&h)
        .args(["--json", "run", "files.rename_scans_made", "-s"])
        .arg(format!("path={}", scans.display()))
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&preview.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&preview.stderr)));
    let text = v.to_string();
    assert!(text.contains("2026-12-28_Trader Joe's.txt"), "{text}");
    assert!(scans.join("scan1.txt").exists());

    // Without the permissions it needs, it doesn't load, and says why.
    let weak = manifest
        .replace("files.rename_scans_made", "files.rename_weak_made")
        .replace("permissions = [\"host_fs_read\", \"host_fs_write\"]\n", "");
    std::fs::write(&file, weak).unwrap();
    let out = cmd(&h)
        .args(["--json", "extensions", "install", "--dev"])
        .arg(&file)
        .output()
        .unwrap();
    let all =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(all.contains("host_fs_write"), "{all}");
}

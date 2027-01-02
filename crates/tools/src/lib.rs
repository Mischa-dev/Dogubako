//! Aggregates all builtin tool crates (feature-gated) and trusted extensions
//! into a single registry.

use dogubako_core::manifest::ExtensionStatus;
use dogubako_core::registry::Registry;
use dogubako_core::tool::Tool;
use std::path::Path;
use std::sync::Arc;

/// All builtin tools enabled at compile time.
pub fn builtin_tools() -> Vec<Arc<dyn Tool>> {
    // Tools that share an engine become tasks of one tool.
    dogubako_core::merged::merge(member_tools())
}

/// Every tool the crates define, before [`dogubako_core::merged::merge`].
fn member_tools() -> Vec<Arc<dyn Tool>> {
    #[allow(unused_mut)]
    let mut v: Vec<Arc<dyn Tool>> = Vec::new();
    #[cfg(feature = "image")]
    v.extend(dogubako_tools_image::tools());
    #[cfg(feature = "media")]
    v.extend(dogubako_tools_media::tools());
    #[cfg(feature = "docs")]
    v.extend(dogubako_tools_docs::tools());
    #[cfg(feature = "files")]
    v.extend(dogubako_tools_files::tools());
    #[cfg(feature = "text")]
    v.extend(dogubako_tools_text::tools());
    #[cfg(feature = "net")]
    v.extend(dogubako_tools_net::tools());
    #[cfg(feature = "system")]
    v.extend(dogubako_tools_system::tools());
    v
}

/// Host binaries call this first: when started as a tool worker
/// (`<exe> __dogubako-worker <name>`), it runs the worker and returns its
/// exit code; otherwise `None` and the host continues normally.
pub fn worker_main_from_args() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(dogubako_core::tool::WORKER_ARG) {
        return None;
    }
    let name = args.next().unwrap_or_default();
    #[cfg(feature = "text")]
    if let Some(code) = dogubako_tools_text::run_worker(&name) {
        return Some(code);
    }
    eprintln!("unknown worker '{name}'");
    Some(2)
}

/// Registry with builtins plus trusted extensions from `extensions_dir`.
/// Changes whenever a file in the extensions folder (manifests, the trust
/// file) is added, removed or rewritten; polled to reload installed tools.
pub fn extensions_stamp(dir: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    fn walk(
        dir: &Path,
        depth: u32,
        out: &mut Vec<(std::path::PathBuf, u64, Option<std::time::SystemTime>)>,
    ) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                if depth > 0 {
                    walk(&e.path(), depth - 1, out);
                }
            } else {
                out.push((e.path(), md.len(), md.modified().ok()));
            }
        }
    }
    let mut files = vec![];
    walk(dir, 2, &mut files);
    files.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut h);
    h.finish()
}

pub fn build_registry(extensions_dir: Option<&Path>) -> (Registry, Vec<ExtensionStatus>) {
    let mut reg = Registry::new();
    reg.register_all(builtin_tools());
    let statuses = extensions_dir
        .map(|dir| dogubako_core::extensions::load_into(&mut reg, dir))
        .unwrap_or_default();
    (reg, statuses)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_builtin_tool_is_in_one_builtin_pack() {
        let packs: Vec<&str> = dogubako_core::packs::builtin_packs()
            .iter()
            .map(|p| p.id)
            .collect();
        for t in builtin_tools() {
            let s = t.spec();
            assert!(
                packs.contains(&s.pack.as_str()),
                "{} has no built-in pack (pack '{}')",
                s.id,
                s.pack
            );
        }
    }

    /// A merged tool only keeps every ability when its members need the
    /// same engines, models and permissions, run on the same platforms and
    /// are equally destructive (a difference there would lock a task out or
    /// let it through unchecked).
    #[test]
    fn merged_members_share_what_they_need() {
        let tools = member_tools();
        let find = |id: &str| tools.iter().find(|t| t.spec().id == id).map(|t| t.spec());
        for g in dogubako_core::merged::GROUPS {
            let first = find(g.id).unwrap_or_else(|| panic!("{} is not a tool", g.id));
            for m in &g.modes[1..] {
                let s = find(m.tool).unwrap_or_else(|| panic!("{} is not a tool", m.tool));
                assert_eq!(s.requires, first.requires, "{} requires", s.id);
                assert_eq!(s.requires_model, first.requires_model, "{} model", s.id);
                assert_eq!(s.permissions, first.permissions, "{} permissions", s.id);
                assert_eq!(s.destructive, first.destructive, "{} destructive", s.id);
                assert_eq!(s.platforms, first.platforms, "{} platforms", s.id);
                assert_eq!(s.execution, first.execution, "{} execution", s.id);
            }
        }
    }

    #[test]
    fn retired_tasks_keep_their_spec_and_resolve() {
        let (reg, _) = build_registry(None);
        for g in dogubako_core::merged::GROUPS {
            let t = reg.get(g.id).unwrap();
            for m in &g.modes[1..] {
                assert!(
                    reg.get(m.tool).is_some_and(|x| x.spec().id == g.id),
                    "{}",
                    m.tool
                );
                assert_eq!(t.retired_spec(m.tool).map(|s| s.id.as_str()), Some(m.tool));
                assert!(
                    reg.specs().all(|s| s.id != m.tool),
                    "{} is still listed",
                    m.tool
                );
            }
        }
    }

    fn harnesses() -> (
        dogubako_core::testing::TestHarness,
        dogubako_core::testing::TestHarness,
    ) {
        use dogubako_core::testing::TestHarness;
        (
            TestHarness::new(builtin_tools()),
            TestHarness::new(member_tools()),
        )
    }

    /// A retired id gives what the retired tool gave, and so does the merged
    /// tool with the task and the renamed parameters.
    #[tokio::test]
    async fn retired_ids_and_tasks_run_like_the_old_tools() {
        use serde_json::json;
        let (merged, members) = harnesses();
        let cases = [
            (
                "dev.yaml",
                json!({"text": "b:   2\na: [1,2]\n", "sort_keys": true}),
                "dev.json",
                json!({"task": "yaml", "text": "b:   2\na: [1,2]\n", "sort_keys": true}),
            ),
            (
                "dev.hex",
                json!({"text": "hi", "output": "text", "uppercase": true}),
                "dev.base64",
                json!({"task": "hex", "text": "hi", "hex_output": "text", "uppercase": true}),
            ),
            (
                "dev.binary_text",
                json!({"text": "A", "format": "bin", "separator": "-"}),
                "dev.base64",
                json!({"task": "binary", "text": "A", "format": "bin", "binary_separator": "-"}),
            ),
            (
                "dev.url_encode",
                json!({"text": "a b&c", "mode": "encode"}),
                "text.escape",
                json!({"task": "url", "text": "a b&c", "direction": "encode"}),
            ),
            (
                "text.slugify",
                json!({"text": "Crème Brûlée!"}),
                "text.case",
                json!({"task": "slug", "text": "Crème Brûlée!"}),
            ),
            (
                "text.number_lines",
                json!({"text": "a\n\nb"}),
                "text.prefix_suffix",
                json!({"task": "number", "text": "a\n\nb"}),
            ),
            (
                "text.dedupe_lines",
                json!({"text": "b\na\nb"}),
                "text.sort_lines",
                json!({"task": "dedupe", "text": "b\na\nb"}),
            ),
            (
                "data.delimiter",
                json!({"text": "a,b\n1,2\n"}),
                "data.convert",
                json!({"task": "delimiter", "text": "a,b\n1,2\n"}),
            ),
            (
                "dev.timestamp",
                json!({"value": "0"}),
                "dev.datetime",
                json!({"task": "timestamp", "value": "0"}),
            ),
            (
                "network.ip_info",
                json!({"ip": "10.1.2.3"}),
                "network.cidr",
                json!({"task": "address", "ip": "10.1.2.3"}),
            ),
        ];
        for (old, old_params, new, new_params) in cases {
            let want = members.run(old, old_params.clone()).await.unwrap();
            for (id, params) in [(old, old_params), (new, new_params)] {
                let got = merged
                    .run(id, params)
                    .await
                    .unwrap_or_else(|e| panic!("{id}: {e}"));
                assert_eq!(got.text, want.text, "{id} as {old}");
                assert_eq!(got.data, want.data, "{id} as {old}");
                assert_eq!(got.text_mime, want.text_mime, "{id} as {old}");
            }
        }
        // The first task keeps its id and parameters: no task means JSON.
        let json = merged
            .run("dev.json", json!({"text": "{\"b\":1}", "mode": "minify"}))
            .await
            .unwrap();
        assert_eq!(json.text.as_deref(), Some("{\"b\":1}"));
    }

    /// The engine authorizes a merged tool as the task the call runs, with
    /// that task's own spec, whether the call names the merged tool or the
    /// retired id.
    #[tokio::test]
    async fn runs_are_authorized_as_the_chosen_task() {
        use dogubako_core::spec::ToolSpec;
        use serde_json::json;
        use std::sync::Mutex;
        let (h, _) = harnesses();
        let resolver = dogubako_core::params::LocalFileResolver::unrestricted();
        let seen = Mutex::new(vec![]);
        let record = |s: &ToolSpec| {
            seen.lock().unwrap().push((s.id.clone(), s.category.id()));
            true
        };
        for (id, params) in [
            ("dev.base64", json!({"text": "hi"})),
            ("dev.base64", json!({"task": "hexdump", "text": "hi"})),
            ("files.hexdump", json!({"text": "hi"})),
            ("text.escape", json!({"task": "url", "text": "a b"})),
        ] {
            // Authorization comes before parameter checks: the outcome of
            // the run does not matter here.
            let _ = h
                .engine
                .run(dogubako_core::engine::RunRequest {
                    tool_id: id,
                    params: params.as_object().cloned().unwrap(),
                    resolver: &resolver,
                    out_dir: h.path("o"),
                    permissions: dogubako_core::policy::PermissionSet::all(),
                    authorize: Some(&record),
                    progress: None,
                    cancel: Default::default(),
                    timeout: None,
                    fs: None,
                })
                .await;
        }
        let got: Vec<(String, &str)> = seen.into_inner().unwrap();
        let want = [
            ("dev.base64", "dev"),
            ("files.hexdump", "files"),
            ("files.hexdump", "files"),
            ("dev.url_encode", "dev"),
        ];
        assert_eq!(
            got.iter()
                .map(|(a, b)| (a.as_str(), *b))
                .collect::<Vec<_>>(),
            want
        );
    }

    /// Whether a form shows `p` under `values`, as the web form decides it
    /// (web/src/lib/schema.ts `isVisible`): its condition holds and every
    /// field the condition reads is shown itself.
    fn shown(
        spec: &dogubako_core::spec::ToolSpec,
        p: &dogubako_core::spec::ParamSpec,
        values: &serde_json::Map<String, serde_json::Value>,
    ) -> bool {
        fn under(
            spec: &dogubako_core::spec::ToolSpec,
            c: &dogubako_core::spec::ShowIf,
            values: &serde_json::Map<String, serde_json::Value>,
            depth: usize,
        ) -> bool {
            let one = dogubako_core::spec::ShowIf::new(&c.param, c.values.clone());
            let parent = spec.param_spec(&c.param).filter(|_| depth < 5);
            let base = one.holds(&|n| values.get(n))
                && parent.is_none_or(|q| {
                    q.show_if
                        .as_ref()
                        .is_none_or(|pc| under(spec, pc, values, depth + 1))
                })
                && c.also.iter().all(|a| under(spec, a, values, depth));
            base || c.or.iter().any(|o| under(spec, o, values, depth))
        }
        p.show_if.as_ref().is_none_or(|c| under(spec, c, values, 0))
    }

    /// For every retired tool and every combination of the choices its
    /// fields depend on, the merged tool on that task shows the same fields,
    /// required and single-file as they were, and nothing else.
    #[test]
    fn every_task_shows_the_fields_its_old_tool_showed() {
        use dogubako_core::merged;
        use dogubako_core::spec::{ParamKind, ToolSpec};
        use serde_json::{Map, Value};
        let tools = builtin_tools();
        let members = member_tools();
        let defaults = |spec: &ToolSpec| -> Map<String, Value> {
            spec.params
                .iter()
                .filter_map(|p| p.default.clone().map(|d| (p.name.clone(), d)))
                .collect()
        };
        let mut problems = Vec::new();
        let mut settings = 0;
        for g in merged::GROUPS {
            let tool = tools.iter().find(|t| t.spec().id == g.id).unwrap();
            let ms = tool.spec();
            for m in g.modes {
                let own = members
                    .iter()
                    .find(|t| t.spec().id == m.tool)
                    .unwrap()
                    .spec();
                // The choices fields depend on, with every value they take.
                let mut controls: Vec<(String, Vec<Value>)> = Vec::new();
                for p in &own.params {
                    let Some(c) = &p.show_if else { continue };
                    if controls.iter().any(|(n, _)| *n == c.param) {
                        continue;
                    }
                    let Some(q) = own.param_spec(&c.param) else {
                        continue;
                    };
                    let mut vals: Vec<Value> = match &q.kind {
                        ParamKind::Enum { options, .. } => options
                            .iter()
                            .map(|o| Value::from(o.value.clone()))
                            .collect(),
                        ParamKind::Boolean => vec![Value::Bool(false), Value::Bool(true)],
                        _ => c.values.clone(),
                    };
                    vals.push(Value::Null);
                    controls.push((c.param.clone(), vals));
                }
                let mut combos: Vec<Vec<Value>> = vec![vec![]];
                for (_, vals) in &controls {
                    combos = combos
                        .into_iter()
                        .flat_map(|c| {
                            vals.iter().map(move |v| {
                                let mut c = c.clone();
                                c.push(v.clone());
                                c
                            })
                        })
                        .collect();
                }
                for combo in combos {
                    settings += 1;
                    let mut old = defaults(own);
                    let mut new = defaults(ms);
                    new.insert(merged::TASK.into(), Value::from(m.value));
                    for ((name, _), v) in controls.iter().zip(&combo) {
                        let to = merged::merged_name(m, name).to_string();
                        if v.is_null() {
                            old.remove(name);
                            new.remove(&to);
                        } else {
                            old.insert(name.clone(), v.clone());
                            new.insert(to, v.clone());
                        }
                    }
                    let describe =
                        |p: &dogubako_core::spec::ParamSpec, values: &Map<String, Value>| {
                            let required = p.required
                                || p.required_if
                                    .as_ref()
                                    .is_some_and(|c| c.holds(&|n| values.get(n)));
                            let multiple = match p.kind {
                                ParamKind::File { multiple, .. } => {
                                    multiple
                                        && !p
                                            .single_if
                                            .as_ref()
                                            .is_some_and(|c| c.holds(&|n| values.get(n)))
                                }
                                _ => false,
                            };
                            (required, multiple)
                        };
                    let mut want: Vec<(String, (bool, bool))> = own
                        .params
                        .iter()
                        .filter(|p| shown(own, p, &old))
                        .map(|p| {
                            (
                                merged::merged_name(m, &p.name).to_string(),
                                describe(p, &old),
                            )
                        })
                        .collect();
                    let mut got: Vec<(String, (bool, bool))> = ms
                        .params
                        .iter()
                        .filter(|p| p.name != merged::TASK && shown(ms, p, &new))
                        .map(|p| (p.name.clone(), describe(p, &new)))
                        .collect();
                    // Fields from several tasks may sit in another order.
                    want.sort();
                    got.sort();
                    if want != got {
                        problems.push(format!(
                            "{} as {} {:?}:\n  old {:?}\n  now {:?}",
                            m.tool, g.id, combo, want, got
                        ));
                    }
                }
            }
        }
        assert!(settings > 99, "{settings}");
        assert!(
            problems.is_empty(),
            "{} of {settings} settings differ:\n{}",
            problems.len(),
            problems.join("\n")
        );
    }

    /// Every task of every merged tool: its spec is the member's own, its id
    /// starts with its category (permission listings rely on it, see
    /// `merged::task_views`), and each of the member's options reaches the
    /// merged tool under its merged name when called by the retired id.
    #[test]
    fn every_task_keeps_its_spec_and_options() {
        use dogubako_core::{aliases, merged};
        use serde_json::{Map, Value};
        let tools = builtin_tools();
        let members = member_tools();
        for g in merged::GROUPS {
            let tool = tools.iter().find(|t| t.spec().id == g.id).unwrap();
            assert_eq!(tool.spec_for(&Map::new()).id, g.modes[0].tool);
            for (i, m) in g.modes.iter().enumerate() {
                let own = members.iter().find(|t| t.spec().id == m.tool).unwrap();
                let own = own.spec();
                assert_eq!(
                    own.id.split('.').next(),
                    Some(own.category.id()),
                    "{}",
                    m.tool
                );
                let mut task = Map::new();
                task.insert(merged::TASK.into(), Value::from(m.value));
                assert_eq!(tool.spec_for(&task).id, m.tool);
                if i == 0 {
                    continue;
                }
                let mut p = Map::new();
                for param in &own.params {
                    p.insert(
                        param.name.clone(),
                        Value::from(format!("\u{0}{}", param.name)),
                    );
                }
                assert_eq!(
                    merged::old_name(m.tool),
                    Some(own.name.as_str()),
                    "{}",
                    m.tool
                );
                assert_eq!(aliases::apply(m.tool, &mut p), Some(g.id));
                assert_eq!(tool.spec_for(&p).id, m.tool, "{}", m.tool);
                for param in &own.params {
                    let to = merged::merged_name(m, &param.name);
                    assert_eq!(
                        p.get(to).and_then(Value::as_str),
                        Some(format!("\u{0}{}", param.name).as_str()),
                        "{}: {} -> {to}",
                        m.tool,
                        param.name
                    );
                    assert!(tool.spec().param_spec(to).is_some(), "{}: {to}", m.tool);
                }
            }
        }
    }

    #[tokio::test]
    async fn each_task_checks_its_own_parameters() {
        use serde_json::json;
        let (merged, _) = harnesses();
        // YAML has no minify: the choice exists only for JSON and XML.
        let e = merged
            .run(
                "dev.json",
                json!({"task": "yaml", "text": "a: 1", "mode": "minify"}),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("'mode'") && e.contains("yaml"), "{e}");
        // A parameter only one task requires is required for that task.
        let e = merged
            .run(
                "data.validate",
                json!({"task": "json_schema", "text": "{}"}),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("'json_schema'") && e.contains("required"), "{e}");
        let e = merged
            .run("dev.json", json!({"task": "nope", "text": "{}"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("'task'"), "{e}");
        // A retired id runs its own task whatever task it is given.
        let out = merged
            .run("dev.toml", json!({"task": "json", "text": "a = 1"}))
            .await
            .unwrap();
        assert!(out.text.unwrap().contains("a = 1"));
    }

    #[test]
    fn registry_builds_without_conflicts() {
        let (reg, _) = build_registry(None);
        let mut names = std::collections::HashMap::new();
        for spec in reg.specs() {
            if let Some(other) = names.insert(spec.name.to_lowercase(), spec.id.clone()) {
                panic!("{} and {} share the name '{}'", other, spec.id, spec.name);
            }
        }
        for spec in reg.specs() {
            assert!(
                !spec.description.is_empty(),
                "{} has no description",
                spec.id
            );
            assert!(
                spec.id.starts_with(spec.category.id()) || spec.id.contains('.'),
                "{}",
                spec.id
            );
            // Every show_if must reference an existing parameter, and a
            // boolean condition must test a boolean parameter (the web form
            // compares values loosely, so `""` never equals `false`).
            for p in &spec.params {
                for cap in &p.max_if {
                    for q in std::iter::once(&cap.param).chain(&cap.unless_set) {
                        assert!(
                            spec.params.iter().any(|x| &x.name == q),
                            "{}.{}: max_if on unknown '{}'",
                            spec.id,
                            p.name,
                            q
                        );
                    }
                }
                let conds = [&p.show_if, &p.required_if, &p.single_if];
                let mut stack: Vec<&dogubako_core::spec::ShowIf> =
                    conds.iter().filter_map(|c| c.as_ref()).collect();
                while let Some(cond) = stack.pop() {
                    stack.extend(cond.also.iter().chain(&cond.or));
                    let target = spec
                        .params
                        .iter()
                        .find(|q| q.name == cond.param)
                        .unwrap_or_else(|| {
                            panic!(
                                "{}.{}: show_if on unknown '{}'",
                                spec.id, p.name, cond.param
                            )
                        });
                    if cond.values.iter().any(|v| v.is_boolean()) {
                        assert!(
                            matches!(target.kind, dogubako_core::spec::ParamKind::Boolean),
                            "{}.{}: boolean show_if on non-boolean '{}'",
                            spec.id,
                            p.name,
                            cond.param
                        );
                    }
                }
            }
        }
    }
}

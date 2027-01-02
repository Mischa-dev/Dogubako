//! Retired tool ids that still work.
//!
//! When two tools are merged, the id that goes away stays usable: every
//! interface resolves it to the tool that replaced it, and its parameters are
//! rewritten to the new tool's names and values, so favorites, saved
//! policies, agent calls, CLI scripts and MCP clients keep working. Retired
//! ids are never listed or searched.

use crate::merged;
use serde_json::{Map, Value};
use std::sync::LazyLock;

/// A retired id and the tool that replaced it.
pub struct Alias {
    /// The retired id (`audio.extract_from_video`).
    pub old: &'static str,
    /// The tool that does its job now (`video.extract_audio`).
    pub new: &'static str,
    /// Turns the retired tool's parameters into the new tool's: renames,
    /// changed values and the old tool's defaults where they differ.
    rewrite: fn(&mut Map<String, Value>),
    /// A tool that became a task of a merged tool (see [`crate::merged`]).
    task: Option<&'static merged::Mode>,
}

impl Alias {
    /// Whether the retired tool became a task of a merged tool, which keeps
    /// its spec ([`crate::tool::Tool::retired_spec`]).
    pub fn is_task(&self) -> bool {
        self.task.is_some()
    }

    /// Turn the retired tool's parameters into the new tool's.
    pub fn rewrite(&self, p: &mut Map<String, Value>) {
        (self.rewrite)(p);
        if let Some(mode) = self.task {
            for (from, to) in mode.renames {
                rename(p, from, to);
            }
            // The retired id always runs its own task.
            force(p, merged::TASK, mode.value);
        }
    }
}

fn keep(_: &mut Map<String, Value>) {}

/// Move `from` to `to` unless the caller already uses the new name.
pub fn rename(p: &mut Map<String, Value>, from: &str, to: &str) {
    if let Some(v) = p.remove(from) {
        p.entry(to.to_string()).or_insert(v);
    }
}

/// Set `key` unless the caller gave it.
pub fn preset(p: &mut Map<String, Value>, key: &str, value: Value) {
    p.entry(key.to_string()).or_insert(value);
}

/// Every retired id, oldest merge first.
pub static ALIASES: &[Alias] = &[
    // 2026-12: duplicates and strict supersets merged.
    Alias {
        old: "audio.extract_from_video",
        new: "video.extract_audio",
        rewrite: keep,
        task: None,
    },
    Alias {
        old: "dev.qr_read",
        new: "dev.barcode_read",
        rewrite: keep,
        task: None,
    },
    Alias {
        old: "design.qr_style",
        new: "dev.qr_generate",
        rewrite: |p| {
            preset(p, "module_style", "rounded".into());
            preset(p, "eye_style", "rounded".into());
        },
        task: None,
    },
    Alias {
        old: "text.markdown_preview",
        new: "text.markdown_to_html",
        rewrite: keep,
        task: None,
    },
    Alias {
        old: "text.regex_replace",
        new: "text.replace",
        rewrite: |p| {
            rename(p, "pattern", "find");
            rename(p, "replacement", "replace");
            preset(p, "regex", true.into());
        },
        task: None,
    },
    Alias {
        old: "image.dominant_colors",
        new: "design.palette_extract",
        rewrite: |p| preset(p, "count", 5.into()),
        task: None,
    },
    Alias {
        old: "design.image_dimensions",
        new: "image.info",
        rewrite: |p| preset(p, "fast", true.into()),
        task: None,
    },
    Alias {
        old: "dev.hash",
        new: "files.hash",
        rewrite: dev_hash,
        task: None,
    },
    Alias {
        old: "files.checksum_verify",
        new: "files.hash",
        // Verify required a list: a blank one must still fail ("no
        // checksums recognized") rather than fall back to plain hashing.
        rewrite: |p| {
            let blank = p
                .get("checksums")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty());
            if blank {
                p.insert("checksums".into(), NO_CHECKSUMS.into());
            }
        },
        task: None,
    },
    Alias {
        old: "text.word_frequency",
        new: "text.count",
        rewrite: |p| {
            // Word frequency listed every word for 0 and up to 50 by default.
            // The CLI passes numbers as strings ("0").
            let top = p.get("top").and_then(|v| {
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
            });
            match top {
                Some(0) => {
                    p.insert("top".into(), 1_000_000.into());
                }
                None => preset(p, "top", 50.into()),
                _ => {}
            }
            preset(p, "ignore_stopwords", false.into());
            // Word Frequency returned the list as CSV.
            preset(p, "output", "csv".into());
        },
        task: None,
    },
    Alias {
        old: "dev.string_inspect",
        new: "text.unicode_inspect",
        rewrite: keep,
        task: None,
    },
    Alias {
        old: "network.reverse_dns",
        new: "network.dns_lookup",
        rewrite: |p| {
            rename(p, "ips", "name");
            preset(p, "reverse", true.into());
        },
        task: None,
    },
    Alias {
        old: "image.thumbnail",
        new: "image.resize",
        rewrite: |p| {
            let size = p.remove("size").unwrap_or_else(|| 256.into());
            preset(p, "width", size.clone());
            preset(p, "height", size);
            // Read as any boolean option was (`1`, `"yes"`, `"on"`).
            let square = p
                .remove("square")
                .and_then(|v| crate::params::coerce_bool(&v))
                .unwrap_or(false);
            preset(p, "fit", if square { "cover" } else { "contain" }.into());
            preset(p, "no_upscale", true.into());
            preset(p, "filter", "bilinear".into());
            preset(p, "format", "jpg".into());
            preset(p, "quality", 80.into());
        },
        task: None,
    },
    Alias {
        old: "files.archive_list",
        new: "files.archive_extract",
        rewrite: |p| force(p, "list_only", true),
        task: None,
    },
    Alias {
        old: "files.decompress",
        new: "files.archive_extract",
        // Decompress removed only the compression layer (.tar.gz -> .tar).
        rewrite: |p| preset(p, "decompress_only", true.into()),
        task: None,
    },
    Alias {
        old: "files.compress",
        new: "files.archive_create",
        rewrite: |p| preset(p, "format", "gzip".into()),
        task: None,
    },
    Alias {
        old: "system.cpu",
        new: "system.overview",
        rewrite: |p| force(p, "section", "cpu"),
        task: None,
    },
    Alias {
        old: "system.memory",
        new: "system.overview",
        rewrite: |p| force(p, "section", "memory"),
        task: None,
    },
    Alias {
        old: "system.disks",
        new: "system.overview",
        rewrite: |p| force(p, "section", "disks"),
        task: None,
    },
    Alias {
        old: "system.hardware",
        new: "system.overview",
        rewrite: |p| force(p, "section", "hardware"),
        task: None,
    },
    Alias {
        old: "system.os",
        new: "system.overview",
        rewrite: |p| force(p, "section", "os"),
        task: None,
    },
    Alias {
        old: "system.network_interfaces",
        new: "system.overview",
        rewrite: |p| force(p, "section", "network_interfaces"),
        task: None,
    },
    Alias {
        old: "system.uptime",
        new: "system.overview",
        rewrite: |p| force(p, "section", "uptime"),
        task: None,
    },
    Alias {
        old: "system.temperatures",
        new: "system.overview",
        rewrite: |p| force(p, "section", "temperatures"),
        task: None,
    },
    Alias {
        old: "system.battery",
        new: "system.overview",
        rewrite: |p| force(p, "section", "battery"),
        task: None,
    },
];

/// Every retired id: [`ALIASES`] and the tools that became tasks of a
/// merged tool ([`crate::merged::GROUPS`]).
pub fn all() -> &'static [Alias] {
    static ALL: LazyLock<Vec<Alias>> = LazyLock::new(|| {
        ALIASES
            .iter()
            .map(|a| Alias {
                old: a.old,
                new: a.new,
                rewrite: a.rewrite,
                task: a.task,
            })
            .chain(merged::GROUPS.iter().flat_map(|g| {
                g.modes[1..].iter().map(move |m| Alias {
                    old: m.tool,
                    new: g.id,
                    rewrite: keep,
                    task: Some(m),
                })
            }))
            .collect()
    });
    &ALL
}

/// `dev.hash`: one `file`, `sha3_256`-style names, `HEX` encoding, and four
/// algorithms by default.
fn dev_hash(p: &mut Map<String, Value>) {
    if let Some(f) = p
        .remove("file")
        .filter(|f| !f.is_null() && f != "" && f != &Value::Array(vec![]))
    {
        // dev.hash used the file in preference to the text.
        p.remove("text");
        let files = if f.is_array() {
            f
        } else {
            Value::Array(vec![f])
        };
        p.entry("input".to_string()).or_insert(files);
    }
    let sha3 = |s: &str| {
        let s = s.trim();
        if s.starts_with("sha3_") {
            s.replace('_', "-")
        } else {
            s.to_string()
        }
    };
    match p.get_mut("algorithms") {
        Some(Value::Array(a)) => {
            for v in a.iter_mut() {
                if let Some(s) = v.as_str() {
                    *v = sha3(s).into();
                }
            }
        }
        // A comma-separated string ("sha256,sha3_256").
        Some(Value::String(s)) => {
            *s = s.split(',').map(sha3).collect::<Vec<_>>().join(",");
        }
        _ => preset(
            p,
            "algorithms",
            serde_json::json!(["md5", "sha1", "sha256", "sha512"]),
        ),
    }
    if p.get("encoding").and_then(Value::as_str) == Some("HEX") {
        p.insert("encoding".into(), "hex".into());
        p.insert("uppercase".into(), true.into());
    }
}

/// Parameter names of a retired tool that its replacement does not have
/// (the CLI keeps accepting them as options of the retired command).
pub fn old_params(old: &str) -> &'static [&'static str] {
    match old {
        "dev.hash" => &["file"],
        "text.regex_replace" => &["pattern", "replacement"],
        "network.reverse_dns" => &["ips"],
        "image.thumbnail" => &["size", "square"],
        _ => &[],
    }
}

/// A retired option that, when given, replaced the retired tool's primary
/// input: `dev hash --file x` hashed the file and never read stdin.
pub fn supersedes_primary(old: &str, name: &str) -> bool {
    matches!((old, name), ("dev.hash", "file"))
}

/// The parameter a retired tool took as its positional argument (and from
/// stdin) on the command line, where the new tool's primary one differs:
/// `dogubako dev hash abc` hashes the text "abc", not a file named abc.
pub fn old_primary(old: &str) -> Option<&'static str> {
    match old {
        "dev.hash" => Some("text"),
        _ => None,
    }
}

/// Set an option whatever the caller sent: a narrower retired id (one
/// system view, archive listing) always runs only that operation, so a grant
/// for it can be honoured without opening the whole new tool.
fn force(p: &mut Map<String, Value>, key: &str, value: impl Into<Value>) {
    p.insert(key.into(), value.into());
}

/// The retired id when `requested` names a narrower view of `new_id`: a
/// permission rule may grant that id alone, and the call then runs only the
/// forced operation.
pub fn narrow_grant(requested: &str, new_id: &str) -> Option<&'static str> {
    lookup(requested)
        .filter(|a| a.new == new_id && narrows(a.old))
        .map(|a| a.old)
}

/// Whether a retired id named a narrower view of its replacement, so an
/// allow rule for it must not grant the whole new tool: a grant for
/// `system.cpu` does not open System Info's network interfaces, and one for
/// `files.archive_list` does not open extraction.
pub fn narrows(old: &str) -> bool {
    old.starts_with("system.") || old == "files.archive_list" || merged::retired(old).is_some()
}

/// A tool id as an MCP tool name (`dev.hash` -> `dev_hash`).
pub fn mcp_name(id: &str) -> String {
    id.replace(['.', '-'], "_")
}

/// The alias for a retired id or its MCP name (`audio_extract_from_video`).
pub fn lookup(name: &str) -> Option<&'static Alias> {
    all()
        .iter()
        .find(|a| a.old == name || mcp_name(a.old) == name)
}

/// The current id for `name`: the replacing tool's id for a retired id,
/// otherwise `name` unchanged.
pub fn resolve(name: &str) -> &str {
    lookup(name).map_or(name, |a| a.new)
}

/// Rewrite `params` given for `name` into the replacing tool's parameters.
/// Returns the replacing tool's id when `name` is retired. Safe to call
/// more than once.
pub fn apply(name: &str, params: &mut Map<String, Value>) -> Option<&'static str> {
    let a = lookup(name)?;
    a.rewrite(params);
    Some(a.new)
}

/// The retired ids that `id` replaced.
pub fn retired_for(id: &str) -> impl Iterator<Item = &'static str> + '_ {
    all().iter().filter(move |a| a.new == id).map(|a| a.old)
}

/// Retired id → replacing id, for interfaces that only need the mapping
/// (the web app migrates favorites and old links with it).
/// The new name of a retired tool's option, where the rewrite only renames
/// it (found by passing a marker through): `pattern` -> `find`. A value spread
/// over several options, like a thumbnail's size, has none.
pub fn renamed_to(old: &str, name: &str) -> Option<String> {
    let a = lookup(old)?;
    let marker = Value::String(format!("\u{0}{name}"));
    let mut p = Map::new();
    p.insert(name.to_string(), marker.clone());
    a.rewrite(&mut p);
    let to: Vec<&String> = p
        .iter()
        .filter(|(k, v)| {
            *k != name
                && (**v == marker
                    || v.as_array()
                        .is_some_and(|a| a == std::slice::from_ref(&marker)))
        })
        .map(|(k, _)| k)
        .collect();
    match to[..] {
        [to] => Some(to.clone()),
        _ => None,
    }
}

/// What a blank checksum list for the retired verifier becomes: a comment
/// line, which Hash & Verify rejects as "no checksums recognized".
const NO_CHECKSUMS: &str = "# no checksums given";

/// Every retired id with its new id and the settings it stands for (the
/// rewrite applied to no parameters), as the web app's copy holds them: an
/// old link to `system.cpu` opens System Info on its CPU section.
pub fn mapping() -> Map<String, Value> {
    all()
        .iter()
        .map(|a| {
            let mut preset = Map::new();
            a.rewrite(&mut preset);
            // Not a setting: an empty form must stay empty.
            preset.retain(|_, v| v != NO_CHECKSUMS);
            // Old option names the new tool calls differently, found by
            // passing a marker through the rewrite (saved runs reopen with
            // their values).
            let task_renames = a
                .task
                .into_iter()
                .flat_map(|m| m.renames.iter().map(|r| &r.0));
            let rename: Map<String, Value> = old_params(a.old)
                .iter()
                .chain(task_renames)
                .filter_map(|n| renamed_to(a.old, n).map(|to| (n.to_string(), Value::String(to))))
                .collect();
            let mut entry = serde_json::json!({"id": a.new, "preset": preset, "rename": rename});
            // A task of a merged tool keeps its old name, so pins, recents
            // and search can still show it and open that task.
            if let Some(name) = a.task.and_then(|_| merged::old_name(a.old)) {
                entry["name"] = Value::String(name.to_string());
            }
            (a.old.to_string(), entry)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn thumbnail_square_reads_any_boolean() {
        for (v, fit) in [
            (json!(1), "cover"),
            (json!("yes"), "cover"),
            (json!("off"), "contain"),
        ] {
            let mut p = Map::new();
            p.insert("square".into(), v);
            apply("image.thumbnail", &mut p);
            assert_eq!(p["fit"], fit);
        }
    }

    #[test]
    fn aliases_are_unique_and_never_chain() {
        let mut seen = std::collections::HashSet::new();
        for a in all() {
            assert!(seen.insert(a.old), "{} retired twice", a.old);
            assert!(
                lookup(a.new).is_none(),
                "{} -> {} is itself retired",
                a.old,
                a.new
            );
            assert_ne!(a.old, a.new);
        }
    }

    #[test]
    fn dev_hash_normalizes_sha3_names_in_lists_and_strings() {
        let mut p = Map::new();
        p.insert("algorithms".into(), json!("sha256, sha3_256"));
        apply("dev.hash", &mut p);
        assert_eq!(p["algorithms"], json!("sha256,sha3-256"));
        let mut p = Map::new();
        p.insert("algorithms".into(), json!(["sha3_512"]));
        apply("dev.hash", &mut p);
        assert_eq!(p["algorithms"], json!(["sha3-512"]));
    }

    #[test]
    fn merged_tasks_run_their_own_task_with_renamed_options() {
        let mut p = json!({"task": "combine", "columns": 3, "labels": true})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(apply("image.contact_sheet", &mut p), Some("image.combine"));
        assert_eq!(
            p,
            *json!({"task": "contact_sheet", "sheet_columns": 3, "labels": true})
                .as_object()
                .unwrap()
        );
        assert_eq!(
            apply("image_contact_sheet", &mut Map::new()),
            Some("image.combine")
        );
        assert_eq!(
            renamed_to("image.contact_sheet", "columns").as_deref(),
            Some("sheet_columns")
        );
        // A grant for the retired id covers only its task.
        assert!(narrows("image.contact_sheet"));
        assert_eq!(
            narrow_grant("image.contact_sheet", "image.combine"),
            Some("image.contact_sheet")
        );
        assert!(retired_for("image.combine").any(|old| old == "image.contact_sheet"));
        assert_eq!(resolve("dev.yaml"), "dev.json");
    }

    #[test]
    fn decompress_only_removes_the_compression_layer() {
        let mut p = Map::new();
        apply("files.decompress", &mut p);
        assert_eq!(p["decompress_only"], json!(true));
    }

    #[test]
    fn word_frequency_top_zero_lists_every_word_as_number_or_string() {
        for top in [json!(0), json!("0")] {
            let mut p = Map::new();
            p.insert("top".into(), top);
            apply("text.word_frequency", &mut p);
            assert_eq!(p["top"], json!(1_000_000));
        }
    }

    #[test]
    fn rename_and_preset_keep_what_the_caller_set() {
        let mut p = json!({"find": "a", "pattern": "b"})
            .as_object()
            .unwrap()
            .clone();
        rename(&mut p, "find", "pattern");
        preset(&mut p, "pattern", json!("c"));
        assert_eq!(p, *json!({"pattern": "b"}).as_object().unwrap());
        let _ = keep;
    }

    /// The web app keeps a copy of the mapping (it has no Rust at hand in
    /// every edition); it must match.
    #[test]
    fn web_copy_matches() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../web/src/lib/tool-aliases.json"
        );
        let Ok(text) = std::fs::read_to_string(path) else {
            return; // the web app is not part of this checkout (crate-only builds)
        };
        let web: Map<String, Value> = serde_json::from_str(&text).unwrap();
        assert_eq!(
            web,
            mapping(),
            "web/src/lib/tool-aliases.json is stale; run `cargo run -p dogubako-cli -- tools aliases > web/src/lib/tool-aliases.json`"
        );
    }
}

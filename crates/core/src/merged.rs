//! Tools that became modes of one tool.
//!
//! Some tools share their engine, permissions and browser support and differ
//! only in what they do: JSON, YAML, TOML and XML formatting, or adding,
//! removing, burning in and extracting subtitles. Each such group is listed
//! in [`GROUPS`] and shown as one tool whose `task` option picks what it does.
//! The tool crates keep defining every member as before; [`merge`] combines
//! them where the catalog is assembled (the native registry and the browser
//! engine), so the members' code, tests and fixes stay where they were.
//!
//! The first member keeps its id and its parameters, so existing calls to it
//! run unchanged. The other members' ids are retired: [`crate::aliases`]
//! turns a call to one into a call to the merged tool with its `task` set
//! and any renamed parameters renamed. Each task shows only its own options.

use crate::error::{ToolError, ToolResult};
use crate::params::Params;
use crate::spec::{EnumOption, ParamKind, ParamSpec, ShowIf, ToolSpec};
use crate::tool::{Tool, ToolContext, ToolOutput};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// The option that picks the task of a merged tool.
pub const TASK: &str = "task";

/// One task of a merged tool: the member tool that does it.
pub struct Mode {
    /// Value of the `task` option (`yaml`).
    pub value: &'static str,
    /// The member tool's id (`dev.yaml`).
    pub tool: &'static str,
    /// Label of the choice in forms.
    pub label: &'static str,
    /// The member's parameters that are called differently in the merged
    /// tool (member name, merged name), where another task already uses the
    /// name for something else.
    pub renames: &'static [(&'static str, &'static str)],
}

/// A merged tool.
pub struct Group {
    /// The first task's tool id, which the merged tool keeps.
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Label of the `task` option.
    pub label: &'static str,
    pub modes: &'static [Mode],
}

macro_rules! m {
    ($value:literal, $tool:literal, $label:literal $(, [$(($from:literal, $to:literal)),* $(,)?])?) => {
        Mode {
            value: $value,
            tool: $tool,
            label: $label,
            renames: &[$($(($from, $to)),*)?],
        }
    };
}

/// Every merged tool. A new entry retires the ids of all but the first task.
pub static GROUPS: &[Group] = &[
    // Developer and data
    Group {
        id: "dev.json",
        name: "Format & Validate",
        description: "Format, minify, validate and sort the keys of JSON, YAML, TOML or XML, with the precise error line and column",
        label: "Language",
        modes: &[
            m!("json", "dev.json", "JSON"),
            m!("yaml", "dev.yaml", "YAML"),
            m!("toml", "dev.toml", "TOML"),
            m!("xml", "dev.xml", "XML"),
        ],
    },
    Group {
        id: "dev.base64",
        name: "Encode Bytes",
        description: "Encode or decode text and files as Base64, hex, or binary, octal and decimal bytes, or view any part of a file as a hex dump",
        label: "Encoding",
        modes: &[
            m!("base64", "dev.base64", "Base64"),
            m!("hex", "dev.hex", "Hex", [("output", "hex_output")]),
            m!("binary", "dev.binary_text", "Binary, octal or decimal", [("separator", "binary_separator")]),
            m!("hexdump", "files.hexdump", "Hex dump of a file"),
        ],
    },
    Group {
        id: "text.escape",
        name: "Escape / Encode Text",
        description: "Escape or unescape text for JSON, HTML, URLs, CSV, shell, regex and code string literals, percent-encode URLs, or encode HTML entities",
        label: "Encoding",
        modes: &[
            m!("escape", "text.escape", "String escaping"),
            m!("url", "dev.url_encode", "URL percent-encoding", [("mode", "direction")]),
            m!("html_entities", "dev.html_entities", "HTML entities", [("mode", "direction")]),
        ],
    },
    Group {
        id: "data.convert",
        name: "Convert Table Data",
        description: "Convert tables between CSV, TSV, JSON, NDJSON, YAML, XLSX, Markdown, HTML and SQL, turn CSV into JSON and JSON into CSV, or change the delimiter and quoting",
        label: "Conversion",
        modes: &[
            m!("convert", "data.convert", "Any table format"),
            m!("csv_to_json", "data.csv_to_json", "CSV to JSON"),
            m!("json_to_csv", "data.json_to_csv", "JSON to CSV"),
            m!("delimiter", "data.delimiter", "Change the delimiter", [("output_delimiter", "new_delimiter")]),
        ],
    },
    Group {
        id: "dev.jq",
        name: "Query JSON",
        description: "Query and transform JSON (or YAML/TOML) with jq filters or RFC 9535 JSONPath expressions",
        label: "Language",
        modes: &[
            m!("jq", "dev.jq", "jq"),
            m!("jsonpath", "dev.jsonpath", "JSONPath"),
        ],
    },
    Group {
        id: "data.validate",
        name: "Validate Data",
        description: "Check CSV rows against rules (required columns, types, unique, regex, ranges) or JSON, YAML and TOML against a JSON Schema, and list every error",
        label: "Check",
        modes: &[
            m!("table", "data.validate", "Table rules or schema"),
            m!("json_schema", "dev.json_schema_validate", "JSON Schema", [("schema", "json_schema")]),
        ],
    },
    Group {
        id: "dev.datetime",
        name: "Date & Time",
        description: "Parse and format dates, add durations and compute differences, convert Unix timestamps, and convert between time zones",
        label: "Task",
        modes: &[
            m!("datetime", "dev.datetime", "Dates and durations"),
            m!("timestamp", "dev.timestamp", "Unix timestamp"),
            m!("timezone", "dev.timezone", "Time zones"),
        ],
    },
    // Text
    Group {
        id: "text.case",
        name: "Change Case",
        description: "Convert text to UPPER, lower, Title, Sentence, camelCase, snake_case, kebab-case and more, or into URL-friendly slugs",
        label: "Task",
        modes: &[
            m!("case", "text.case", "Change case"),
            m!("slug", "text.slugify", "URL slug"),
        ],
    },
    Group {
        id: "text.cleanup",
        name: "Clean Up Text",
        description: "Straighten smart quotes, remove invisible characters, normalize Unicode, fix mojibake, or trim spaces and remove empty lines",
        label: "Task",
        modes: &[
            m!("cleanup", "text.cleanup", "Clean up characters"),
            m!("trim", "text.trim", "Trim whitespace"),
        ],
    },
    Group {
        id: "text.sort_lines",
        name: "Sort & Dedupe Lines",
        description: "Sort lines alphabetically, naturally, numerically or by length, shuffle them, or remove duplicate lines while keeping their order",
        label: "Task",
        modes: &[
            m!("sort", "text.sort_lines", "Sort lines"),
            m!("dedupe", "text.dedupe_lines", "Remove duplicates, keep order"),
        ],
    },
    Group {
        id: "text.prefix_suffix",
        name: "Number / Prefix Lines",
        description: "Add text to the start and end of every line, or number the lines",
        label: "Task",
        modes: &[
            m!("prefix", "text.prefix_suffix", "Prefix and suffix"),
            m!("number", "text.number_lines", "Line numbers", [("skip_empty", "skip_empty_lines")]),
        ],
    },
    Group {
        id: "text.html_to_markdown",
        name: "Convert HTML",
        description: "Convert HTML into clean Markdown or readable plain text",
        label: "Output",
        modes: &[
            m!("markdown", "text.html_to_markdown", "Markdown"),
            m!("text", "text.html_to_text", "Plain text"),
        ],
    },
    // Network
    Group {
        id: "network.url_parse",
        name: "URL Tools",
        description: "Break a URL into its parts, canonicalize URLs and strip tracking parameters, or set and remove query parameters",
        label: "Task",
        modes: &[
            m!("parse", "network.url_parse", "Parse"),
            m!("normalize", "network.url_normalize", "Normalize"),
            m!("query", "network.query_params", "Edit query parameters"),
        ],
    },
    Group {
        id: "network.rdap",
        name: "Registration Lookup",
        description: "Registration data for domains, IP networks and ASNs via RDAP, or classic WHOIS following referrals",
        label: "Protocol",
        modes: &[
            m!("rdap", "network.rdap", "RDAP"),
            m!("whois", "network.whois", "WHOIS"),
        ],
    },
    Group {
        id: "network.connectivity",
        name: "Reachability",
        description: "Test TCP and HTTP(S) reachability with latency, or check which ports are open on a host",
        label: "Check",
        modes: &[
            m!("targets", "network.connectivity", "Targets"),
            m!("ports", "network.port_check", "Ports on a host", [("timeout_ms", "port_timeout_ms")]),
        ],
    },
    Group {
        id: "network.cidr",
        name: "IP & Subnet Calculator",
        description: "Subnet calculator for IPv4/IPv6 (network, range, contains, split, aggregate), address classification, and VLSM subnet planning",
        label: "Task",
        modes: &[
            m!("cidr", "network.cidr", "CIDR calculator"),
            m!("address", "network.ip_info", "Address info"),
            m!("plan", "network.subnet_plan", "Subnet plan (VLSM)"),
        ],
    },
    Group {
        id: "network.cert_decode",
        name: "Certificates & Keys",
        description: "Decode X.509 certificates, chains and CSRs, or identify public and private keys and their fingerprints",
        label: "Input",
        modes: &[
            m!("certificate", "network.cert_decode", "Certificate"),
            m!("key", "network.key_inspect", "Key"),
        ],
    },
    // Files
    Group {
        id: "files.type_detect",
        name: "File Type",
        description: "Identify files by their content and warn when the extension does not match, or look up MIME types and extensions",
        label: "Task",
        modes: &[
            m!("detect", "files.type_detect", "Detect a file's type"),
            m!("lookup", "files.mime_types", "Look up an extension or MIME type"),
        ],
    },
    Group {
        id: "files.dir_size",
        name: "Folder Size",
        description: "Measure a folder's size and what takes the most space, or list the biggest files above a minimum size",
        label: "Task",
        modes: &[
            m!("size", "files.dir_size", "Folder size"),
            m!("largest", "files.large_files", "Largest files"),
        ],
    },
    Group {
        id: "files.manifest",
        name: "Folder Manifest",
        description: "Create a CSV or JSON inventory of a folder, or a SHA256SUMS-style checksum manifest for later verification",
        label: "Output",
        modes: &[
            m!("inventory", "files.manifest", "Inventory (CSV or JSON)"),
            m!("checksums", "files.checksum_manifest", "Checksum manifest"),
        ],
    },
    // Images and design
    Group {
        id: "image.favicon",
        name: "Icons & Favicons",
        description: "Create a complete favicon package for a website, or square PNG icons in many sizes plus a multi-resolution .ico",
        label: "Output",
        modes: &[
            m!("favicon", "image.favicon", "Favicon package"),
            m!("icons", "image.icons", "Icon set"),
        ],
    },
    Group {
        id: "image.combine",
        name: "Combine Images",
        description: "Stitch images side by side, top to bottom or into a grid, or lay them out as a labeled contact sheet",
        label: "Layout",
        modes: &[
            m!("combine", "image.combine", "Row, column or grid"),
            m!("contact_sheet", "image.contact_sheet", "Contact sheet", [("columns", "sheet_columns"), ("spacing", "sheet_spacing"), ("format", "sheet_format")]),
        ],
    },
    Group {
        id: "image.watermark",
        name: "Overlay & Watermark",
        description: "Add a text or image watermark to many images, or place one image on another with scale, opacity and blend modes",
        label: "Task",
        modes: &[
            m!("watermark", "image.watermark", "Watermark"),
            m!("overlay", "design.compose", "Overlay an image", [("position", "overlay_position"), ("scale", "overlay_scale"), ("opacity", "overlay_opacity"), ("margin", "overlay_margin"), ("format", "overlay_format")]),
        ],
    },
    Group {
        id: "image.metadata",
        name: "Image Metadata",
        description: "View EXIF, GPS, XMP and IPTC metadata, or remove it from photos without re-encoding",
        label: "Task",
        modes: &[
            m!("view", "image.metadata", "View"),
            m!("remove", "image.strip_metadata", "Remove"),
        ],
    },
    // Video
    Group {
        id: "video.trim",
        name: "Trim & Cut Video",
        description: "Keep part of a video, remove a section, or split it at timestamps or every N seconds",
        label: "Task",
        modes: &[
            m!("trim", "video.trim", "Keep a range"),
            m!("cut", "video.cut", "Remove a range or split"),
        ],
    },
    Group {
        id: "video.extract_frames",
        name: "Extract Frames",
        description: "Export frames as images at intervals, timestamps or scene changes, or grab one thumbnail frame",
        label: "Task",
        modes: &[
            m!("frames", "video.extract_frames", "Several frames"),
            m!("thumbnail", "video.thumbnail", "One thumbnail", [("mode", "thumbnail_mode"), ("format", "thumbnail_format")]),
        ],
    },
    Group {
        id: "video.replace_audio",
        name: "Video Soundtrack",
        description: "Put a new soundtrack on videos or mix it with the original, or strip all audio without re-encoding the picture",
        label: "Task",
        modes: &[
            m!("replace", "video.replace_audio", "Replace or mix"),
            m!("remove", "video.remove_audio", "Remove"),
        ],
    },
    Group {
        id: "video.subtitles_add",
        name: "Video Subtitles",
        description: "Add soft subtitle tracks, remove them, burn subtitles into the picture, or list and extract a video's subtitle tracks",
        label: "Task",
        modes: &[
            m!("add", "video.subtitles_add", "Add"),
            m!("remove", "video.subtitles_remove", "Remove"),
            m!("burn", "video.subtitles_burn", "Burn in"),
            m!("extract", "video.subtitles_extract", "Extract or list", [("format", "subtitle_format")]),
        ],
    },
    Group {
        id: "video.to_gif",
        name: "Video to/from GIF",
        description: "Turn video clips into animated GIF, WebP or APNG, or convert animations back into small MP4 or WebM videos",
        label: "Direction",
        modes: &[
            m!("to_gif", "video.to_gif", "Video to animation"),
            m!("from_gif", "video.from_gif", "Animation to video", [("format", "video_format")]),
        ],
    },
    Group {
        id: "video.info",
        name: "Media Info",
        description: "Inspect video and audio files with ffprobe (streams, codecs, chapters, tags), optionally measuring audio loudness",
        label: "Report",
        modes: &[
            m!("video", "video.info", "Full stream report"),
            m!("audio", "audio.info", "Audio summary and loudness"),
        ],
    },
    // Audio and speech
    Group {
        id: "audio.convert",
        name: "Convert Audio",
        description: "Convert audio to MP3, AAC, Ogg, Opus, FLAC, WAV and more, resample it, or make it smaller with compression presets",
        label: "Task",
        modes: &[
            m!("convert", "audio.convert", "Convert"),
            m!("sample_rate", "audio.sample_rate", "Change sample rate"),
            m!("compress", "audio.compress", "Compress", [("format", "compress_format")]),
        ],
    },
    Group {
        id: "audio.trim",
        name: "Trim & Split Audio",
        description: "Cut audio to a range, split it into parts at times or silences, or fade it in and out",
        label: "Task",
        modes: &[
            m!("trim", "audio.trim", "Keep a range"),
            m!("split", "audio.split", "Split"),
            m!("fade", "audio.fade", "Fade in and out", [("fade_in", "fade_in_duration"), ("fade_out", "fade_out_duration")]),
        ],
    },
    Group {
        id: "audio.normalize",
        name: "Volume & Loudness",
        description: "Normalize loudness to a LUFS target or peak level, or make audio louder or quieter by a fixed amount",
        label: "Task",
        modes: &[
            m!("normalize", "audio.normalize", "Normalize"),
            m!("volume", "audio.volume", "Fixed gain"),
        ],
    },
    Group {
        id: "audio.remove_silence",
        name: "Silence",
        description: "Trim silence from the edges or shorten every pause, or list the silent intervals",
        label: "Task",
        modes: &[
            m!("remove", "audio.remove_silence", "Remove silence"),
            m!("detect", "audio.detect_silence", "List silences"),
        ],
    },
    Group {
        id: "speech.vad",
        name: "Voice Activity",
        description: "Find where people speak in audio or video, save the speech segments as files, or split long recordings at pauses",
        label: "Task",
        modes: &[
            m!("list", "speech.vad", "List speech segments"),
            m!("extract", "speech.extract_segments", "Extract speech"),
            m!("split", "speech.split_by_speech", "Split at pauses", [("format", "split_format")]),
        ],
    },
    Group {
        id: "speech.transcript_convert",
        name: "Subtitle Files",
        description: "Convert transcripts and subtitles between SRT, WebVTT, JSON, text and Markdown, or shift and stretch their timing",
        label: "Task",
        modes: &[
            m!("convert", "speech.transcript_convert", "Convert"),
            m!("shift", "speech.subtitle_shift", "Fix the timing", [("output_format", "shifted_format")]),
        ],
    },
    Group {
        id: "speech.transcribe",
        name: "Transcribe",
        description: "Offline speech-to-text with whisper.cpp: transcripts in several formats, subtitles added to or burned into the video, or just the spoken language",
        label: "Output",
        modes: &[
            m!("transcript", "speech.transcribe", "Transcript"),
            m!("subtitles", "speech.subtitles", "Subtitles"),
            m!("language", "speech.detect_language", "Spoken language"),
        ],
    },
    // PDF
    Group {
        id: "pdf.reorder",
        name: "Organize Pages",
        description: "Rearrange or reverse the pages of a PDF, keep only selected pages, or delete pages",
        label: "Task",
        modes: &[
            m!("reorder", "pdf.reorder", "Reorder"),
            m!("keep", "pdf.extract_pages", "Keep pages"),
            m!("delete", "pdf.delete_pages", "Delete pages"),
        ],
    },
    Group {
        id: "pdf.protect",
        name: "PDF Password",
        description: "Encrypt PDFs with AES-256 and restrict printing or copying, or remove a password you know",
        label: "Task",
        modes: &[
            m!("add", "pdf.protect", "Add a password"),
            m!("remove", "pdf.unlock", "Remove a password"),
        ],
    },
    Group {
        id: "pdf.repair",
        name: "Repair & Optimize",
        description: "Rebuild damaged PDFs into clean, valid files, or linearize them for fast web view",
        label: "Task",
        modes: &[
            m!("repair", "pdf.repair", "Repair"),
            m!("linearize", "pdf.linearize", "Fast web view"),
        ],
    },
    Group {
        id: "pdf.watermark",
        name: "Stamp PDF",
        description: "Stamp a text or image watermark on PDF pages, or number the pages with a custom format",
        label: "Stamp",
        modes: &[
            m!("watermark", "pdf.watermark", "Watermark"),
            m!("page_numbers", "pdf.page_numbers", "Page numbers", [("position", "number_position"), ("font_size", "number_font_size"), ("color", "number_color")]),
        ],
    },
];

/// The group and task a retired member id now runs as.
pub fn retired(id: &str) -> Option<(&'static Group, &'static Mode)> {
    GROUPS
        .iter()
        .find_map(|g| g.modes[1..].iter().find(|m| m.tool == id).map(|m| (g, m)))
}

/// The names the retired tools had, so pins, recents and search can still
/// show them (a test checks them against the members' own specs).
pub const OLD_NAMES: &[(&str, &str)] = &[
    ("dev.yaml", "YAML Formatter & Validator"),
    ("dev.toml", "TOML Formatter & Validator"),
    ("dev.xml", "XML Formatter & Validator"),
    ("dev.hex", "Hex Encode / Decode"),
    ("dev.binary_text", "Text ↔ Binary"),
    ("files.hexdump", "Hex Viewer"),
    ("dev.url_encode", "URL Encode / Decode"),
    ("dev.html_entities", "HTML Entities Encode / Decode"),
    ("data.csv_to_json", "CSV to JSON"),
    ("data.json_to_csv", "JSON to CSV"),
    ("data.delimiter", "Change CSV Delimiter"),
    ("dev.jsonpath", "JSONPath Query"),
    ("dev.json_schema_validate", "JSON Schema Validator"),
    ("dev.timestamp", "Unix Timestamp Converter"),
    ("dev.timezone", "Time Zone Converter"),
    ("text.slugify", "Slugify"),
    ("text.trim", "Trim & Remove Whitespace"),
    ("text.dedupe_lines", "Remove Duplicate Lines"),
    ("text.number_lines", "Number Lines"),
    ("text.html_to_text", "HTML to Plain Text"),
    ("network.url_normalize", "URL Normalizer"),
    ("network.query_params", "Query Parameter Editor"),
    ("network.whois", "WHOIS Lookup"),
    ("network.port_check", "Port Checker"),
    ("network.ip_info", "IP Address Info"),
    ("network.subnet_plan", "Subnet Planner (VLSM)"),
    ("network.key_inspect", "Key Inspector"),
    ("files.mime_types", "MIME Type Lookup"),
    ("files.large_files", "Find Large Files"),
    ("files.checksum_manifest", "Checksum Manifest"),
    ("image.icons", "Generate Icons"),
    ("image.contact_sheet", "Contact Sheet"),
    ("design.compose", "Overlay Images"),
    ("image.strip_metadata", "Remove Image Metadata"),
    ("video.cut", "Cut / Split Video"),
    ("video.thumbnail", "Video Thumbnail"),
    ("video.remove_audio", "Remove Audio"),
    ("video.subtitles_remove", "Remove Subtitles"),
    ("video.subtitles_burn", "Burn In Subtitles"),
    ("video.subtitles_extract", "Extract Subtitles"),
    ("video.from_gif", "GIF to Video"),
    ("audio.info", "Audio Info"),
    ("audio.sample_rate", "Change Sample Rate"),
    ("audio.compress", "Compress Audio"),
    ("audio.split", "Split Audio"),
    ("audio.fade", "Fade In / Out"),
    ("audio.volume", "Change Volume"),
    ("audio.detect_silence", "Detect Silence"),
    ("speech.extract_segments", "Extract Speech Segments"),
    ("speech.split_by_speech", "Split at Pauses"),
    ("speech.subtitle_shift", "Shift Subtitle Timing"),
    ("speech.subtitles", "Generate Subtitles"),
    ("speech.detect_language", "Detect Spoken Language"),
    ("pdf.extract_pages", "Extract Pages"),
    ("pdf.delete_pages", "Delete Pages"),
    ("pdf.unlock", "Remove PDF Password"),
    ("pdf.linearize", "Optimize for Web"),
    ("pdf.page_numbers", "Add Page Numbers"),
];

/// The name retired task id `id` had.
pub fn old_name(id: &str) -> Option<&'static str> {
    OLD_NAMES.iter().find(|(i, _)| *i == id).map(|(_, n)| *n)
}

/// The merged tool with id `id`, if it is one.
pub fn group(id: &str) -> Option<&'static Group> {
    GROUPS.iter().find(|g| g.id == id)
}

/// The merged tool's id when `id` is the own id of one of its later tasks
/// (`files.hexdump` -> `dev.base64`).
pub fn merged_into(id: &str) -> Option<&'static str> {
    retired(id).map(|(g, _)| g.id)
}

/// Whether a deny rule names the whole merged tool that task `id` belongs
/// to by its exact id (or MCP name): such a rule blocks every task. Wildcard
/// and category rules see each task as its own tool, as before the merge.
pub fn denies_whole(pattern: &str, id: &str) -> bool {
    let p = pattern.trim();
    merged_into(id).is_some_and(|g| p == g || crate::aliases::mcp_name(g) == p)
}

/// Merged tool `spec` as permission rules see each later task, for
/// listings: the task's own id and that id's category (every member's id
/// starts with its category; a test checks it). Empty for other tools.
/// Runs are authorized with the task's real spec ([`Tool::spec_for`]).
pub fn task_views(spec: &ToolSpec) -> Vec<ToolSpec> {
    let Some(g) = group(&spec.id) else {
        return vec![];
    };
    g.modes[1..]
        .iter()
        .map(|m| {
            let mut v = spec.clone();
            v.id = m.tool.to_string();
            if let Some(c) = m
                .tool
                .split('.')
                .next()
                .and_then(crate::spec::Category::parse)
            {
                v.category = c;
            }
            v
        })
        .collect()
}

/// A member parameter's name in the merged tool.
pub fn merged_name<'a>(mode: &'a Mode, name: &'a str) -> &'a str {
    mode.renames
        .iter()
        .find(|(from, _)| *from == name)
        .map_or(name, |(_, to)| to)
}

/// Replace the members of every group in `tools` with their merged tool.
/// A group whose first member is missing (a build without that crate)
/// leaves its other members as they are; other missing members are
/// skipped.
pub fn merge(tools: Vec<Arc<dyn Tool>>) -> Vec<Arc<dyn Tool>> {
    let mut by_id: HashMap<String, Arc<dyn Tool>> = tools
        .iter()
        .map(|t| (t.spec().id.clone(), t.clone()))
        .collect();
    let mut merged: HashMap<&'static str, Arc<dyn Tool>> = HashMap::new();
    for g in GROUPS {
        if !by_id.contains_key(g.id) {
            continue;
        }
        let members: Vec<(&'static Mode, Arc<dyn Tool>)> = g
            .modes
            .iter()
            .filter_map(|m| by_id.remove(m.tool).map(|t| (m, t)))
            .collect();
        match MergedTool::new(g, members) {
            Ok(t) => {
                merged.insert(g.id, Arc::new(t));
            }
            Err(e) => panic!("cannot merge {}: {e}", g.id),
        }
    }
    tools
        .into_iter()
        .filter_map(|t| {
            let id = t.spec().id.as_str();
            if let Some(m) = merged.remove(id) {
                return Some(m);
            }
            // Members already folded into their group.
            (by_id.contains_key(id)).then_some(t)
        })
        .collect()
}

/// A task of a merged tool: the member and how its parameters are named.
struct Task {
    value: &'static str,
    tool: Arc<dyn Tool>,
    /// (merged name, member name) of each member parameter.
    params: Vec<(String, String)>,
}

/// One tool whose `task` option runs one of its members.
pub struct MergedTool {
    spec: ToolSpec,
    tasks: Vec<Task>,
}

/// Whether two parameters of different tasks can be one field: the same
/// type, limits and default. Labels, descriptions, placement, editor hints,
/// accepted file types, how many files and which choices may differ: the
/// field takes the union, and each task still checks its own (see
/// [`MergedTool::member_params`]).
fn compatible(a: &ParamSpec, b: &ParamSpec) -> bool {
    let strip = |p: &ParamSpec| {
        let mut p = p.clone();
        p.label.clear();
        p.description.clear();
        p.required = false;
        p.advanced = false;
        p.primary = false;
        p.show_if = None;
        match &mut p.kind {
            ParamKind::File { accept, multiple } => {
                accept.clear();
                *multiple = false;
            }
            ParamKind::Text {
                syntax,
                placeholder,
                ..
            } => {
                *syntax = None;
                *placeholder = None;
            }
            ParamKind::Enum { options, .. } => options.clear(),
            _ => {}
        }
        p
    };
    strip(a) == strip(b)
}

/// Join `q` (a later task's parameter) into the field `x` that earlier
/// tasks (`users`) share, for `task`.
fn join(x: &mut ParamSpec, q: &ParamSpec, users: &[&'static str], task: &'static str) {
    match (&mut x.kind, &q.kind) {
        (
            ParamKind::File {
                accept: a,
                multiple: ma,
            },
            ParamKind::File {
                accept: b,
                multiple: mb,
            },
        ) => {
            // An empty list accepts everything.
            if a.is_empty() || b.is_empty() {
                a.clear();
            } else {
                for e in b {
                    if !a.contains(e) {
                        a.push(e.clone());
                    }
                }
            }
            *ma |= *mb;
        }
        (
            ParamKind::Text {
                syntax: sa,
                placeholder: pa,
                ..
            },
            ParamKind::Text {
                syntax: sb,
                placeholder: pb,
                ..
            },
        ) => {
            if sa != sb {
                *sa = None;
            }
            if pa.is_none() {
                pa.clone_from(pb);
            }
        }
        (ParamKind::Enum { options: a, .. }, ParamKind::Enum { options: b, .. }) => {
            // A choice only some tasks have is offered only for them.
            for o in a.iter_mut() {
                if !b.iter().any(|x| x.value == o.value) && o.only_if.is_none() {
                    o.only_if = Some(task_cond(users));
                }
            }
            for o in b {
                if !a.iter().any(|x| x.value == o.value) {
                    let mut o = o.clone();
                    if o.only_if.is_none() {
                        o.only_if = Some(task_cond(&[task]));
                    }
                    a.push(o);
                }
            }
            // Choices earlier tasks lack but this one has widen their condition.
            for o in a.iter_mut() {
                if let Some(c) = &mut o.only_if {
                    if c.param == TASK && b.iter().any(|x| x.value == o.value) {
                        let v = Value::String(task.to_string());
                        if !c.values.contains(&v) {
                            c.values.push(v);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    x.advanced &= q.advanced;
    // "JSON" over a field that also takes YAML: say what it is in general.
    if x.label != q.label {
        x.label = ParamSpec::text(&x.name).label;
    }
    if x.description != q.description {
        x.description.clear();
    }
}

fn task_cond(tasks: &[&str]) -> ShowIf {
    ShowIf::new(
        TASK,
        tasks.iter().map(|v| Value::String(v.to_string())).collect(),
    )
}

/// The condition under which a merged field shows: for each task that uses
/// it, the task plus the field's own condition in that task. `None` when
/// every task uses it under the same condition (or none).
fn field_cond(uses: &[(&'static str, ParamSpec)], all: usize) -> Option<ShowIf> {
    let first = &uses[0].1.show_if;
    if uses.len() == all && uses.iter().all(|(_, q)| &q.show_if == first) {
        return first.clone();
    }
    // Tasks that show the field always, then one alternative per distinct
    // condition of its own.
    let plain: Vec<&str> = uses
        .iter()
        .filter(|(_, q)| q.show_if.is_none())
        .map(|(t, _)| *t)
        .collect();
    let mut alts: Vec<(ShowIf, Vec<&str>)> = Vec::new();
    for (t, q) in uses {
        let Some(c) = &q.show_if else { continue };
        match alts.iter_mut().find(|(x, _)| x == c) {
            Some((_, ts)) => ts.push(t),
            None => alts.push((c.clone(), vec![t])),
        }
    }
    let mut alts: Vec<ShowIf> = alts
        .into_iter()
        .map(|(c, ts)| {
            let mut t = task_cond(&ts);
            t.also.push(c);
            t
        })
        .collect();
    let mut top = if plain.is_empty() {
        alts.remove(0)
    } else {
        task_cond(&plain)
    };
    top.or.extend(alts);
    Some(top)
}

/// Rename references to renamed parameters inside a member's parameter
/// (show_if, max_if, option conditions).
fn rename_refs(p: &mut ParamSpec, renames: &[(&str, &str)]) {
    let to = |name: &mut String| {
        if let Some((_, new)) = renames.iter().find(|(old, _)| old == name) {
            *name = new.to_string();
        }
    };
    if let Some(s) = &mut p.show_if {
        to(&mut s.param);
    }
    for cap in &mut p.max_if {
        to(&mut cap.param);
        cap.unless_set.iter_mut().for_each(to);
    }
    if let ParamKind::Enum { options, .. } = &mut p.kind {
        for o in options {
            if let Some(s) = &mut o.only_if {
                to(&mut s.param);
            }
        }
    }
}

impl MergedTool {
    fn new(
        group: &'static Group,
        members: Vec<(&'static Mode, Arc<dyn Tool>)>,
    ) -> Result<Self, String> {
        let (first_mode, first) = members.first().ok_or("no members")?;
        if first_mode.tool != group.id {
            return Err(format!("{} must be the first task", group.id));
        }
        let base = first.spec();
        let mut spec = base.clone();
        spec.name = group.name.to_string();
        spec.description = group.description.to_string();
        spec.params = Vec::new();

        // Which tasks use each merged parameter, in first-use order.
        let mut used_by: Vec<(ParamSpec, Vec<(&'static str, ParamSpec)>)> = Vec::new();
        let mut tasks = Vec::new();
        for (i, (mode, tool)) in members.iter().enumerate() {
            let s = tool.spec();
            let mut names = Vec::new();
            for p in &s.params {
                if p.name == TASK {
                    return Err(format!("{} already has a '{TASK}' parameter", s.id));
                }
                let name = merged_name(mode, &p.name).to_string();
                let mut q = p.clone();
                q.name = name.clone();
                rename_refs(&mut q, mode.renames);
                // Only the first task's positional argument stays
                // positional; the CLI of a retired id restores its own.
                if i > 0 {
                    q.primary = false;
                }
                match used_by.iter_mut().find(|(x, _)| x.name == name) {
                    Some((x, users)) => {
                        if !compatible(x, &q) {
                            return Err(format!(
                                "'{name}' of {} differs from another task's; add a rename",
                                s.id
                            ));
                        }
                        let names: Vec<&str> = users.iter().map(|(t, _)| *t).collect();
                        join(x, &q, &names, mode.value);
                        users.push((mode.value, q));
                    }
                    None => used_by.push((q.clone(), vec![(mode.value, q)])),
                }
                names.push((name, p.name.clone()));
            }
            for (from, _) in mode.renames {
                if s.param_spec(from).is_none() {
                    return Err(format!("{} has no parameter '{from}' to rename", s.id));
                }
            }
            tasks.push(Task {
                value: mode.value,
                tool: tool.clone(),
                params: names,
            });

            // What the merged tool needs is what any task needs: the members
            // share engines and permissions (checked by test), and the rest
            // is joined.
            if i > 0 {
                for d in &s.optional_requires {
                    if !spec.optional_requires.contains(d) && !spec.requires.contains(d) {
                        spec.optional_requires.push(d.clone());
                    }
                }
                for m in &s.optional_models {
                    if !spec.optional_models.contains(m) {
                        spec.optional_models.push(m.clone());
                    }
                }
                for k in std::iter::once(&s.name.to_lowercase()).chain(&s.keywords) {
                    if !spec.keywords.contains(k) {
                        spec.keywords.push(k.clone());
                    }
                }
                spec.timeout_secs = spec.timeout_secs.max(s.timeout_secs);
                spec.reports_progress |= s.reports_progress;
                spec.prechecks |= s.prechecks;
                if spec.ui != s.ui {
                    spec.ui = None;
                }
                if spec.output.text_mime != s.output.text_mime {
                    spec.output.text_mime = None;
                }
                if spec.output.data_schema != s.output.data_schema {
                    spec.output.data_schema = None;
                }
                if spec.output.description != s.output.description {
                    spec.output.description.clear();
                }
            }
        }
        // The first task's name stays findable too.
        let first_name = base.name.to_lowercase();
        if first_name != spec.name.to_lowercase() && !spec.keywords.contains(&first_name) {
            spec.keywords.push(first_name);
        }

        let all: Vec<&str> = members.iter().map(|(m, _)| m.value).collect();
        // "live" reruns as you type: per task when the tasks differ.
        let live: Vec<&str> = members
            .iter()
            .filter(|(_, t)| t.spec().ui.as_deref() == Some("live"))
            .map(|(m, _)| m.value)
            .collect();
        if !live.is_empty() && live.len() < all.len() {
            spec.live_if = Some(task_cond(&live));
        }
        let options = members
            .iter()
            .map(|(m, _)| EnumOption {
                value: m.value.to_string(),
                label: m.label.to_string(),
                requires: None,
                only_if: None,
                unavailable: None,
            })
            .collect();
        let mut task = ParamSpec::choice(TASK, &[]).label(group.label);
        if let ParamKind::Enum { options: o, .. } = &mut task.kind {
            *o = options;
        }
        spec.params.push(task.default_str(first_mode.value));
        for (mut p, uses) in used_by {
            // Shown for each task that uses it, under that task's own
            // condition for it.
            p.show_if = field_cond(&uses, all.len());
            // Required, and single-file, as each task has it.
            let requiring: Vec<&str> = uses
                .iter()
                .filter(|(_, q)| q.required)
                .map(|(t, _)| *t)
                .collect();
            p.required = uses.len() == all.len() && requiring.len() == uses.len();
            p.required_if = (!p.required && !requiring.is_empty()).then(|| task_cond(&requiring));
            if let ParamKind::File { multiple: true, .. } = p.kind {
                let single: Vec<&str> = uses
                    .iter()
                    .filter(|(_, q)| {
                        matches!(
                            q.kind,
                            ParamKind::File {
                                multiple: false,
                                ..
                            }
                        )
                    })
                    .map(|(t, _)| *t)
                    .collect();
                p.single_if = (!single.is_empty()).then(|| task_cond(&single));
            }
            spec.params.push(p);
        }
        Ok(MergedTool { spec, tasks })
    }
}

impl MergedTool {
    fn task(&self, params: &Params) -> ToolResult<&Task> {
        let value = params
            .get(TASK)
            .and_then(Value::as_str)
            .unwrap_or(self.tasks[0].value);
        self.tasks
            .iter()
            .find(|t| t.value == value)
            .ok_or_else(|| ToolError::invalid(TASK, format!("unknown task '{value}'")))
    }

    /// The member's own parameters, checked as the member checks them.
    fn member_params(&self, task: &Task, params: &Params) -> ToolResult<Params> {
        let spec = task.tool.spec();
        let sub = params.remap(task.params.iter().map(|(a, b)| (a.as_str(), b.as_str())));
        for (merged, own) in &task.params {
            let Some(p) = spec.param_spec(own) else {
                continue;
            };
            if p.required && !sub.has(own) {
                return Err(ToolError::invalid(merged, "is required"));
            }
            match &p.kind {
                ParamKind::File {
                    multiple: false, ..
                } if sub.files(own).len() > 1 => {
                    return Err(ToolError::invalid(merged, "only one file is accepted"));
                }
                ParamKind::Enum { options, .. } => {
                    let values = match sub.get(own) {
                        Some(Value::Array(a)) => a.iter().collect(),
                        Some(v) => vec![v],
                        None => vec![],
                    };
                    for v in values {
                        if !options.iter().any(|o| Some(o.value.as_str()) == v.as_str()) {
                            return Err(ToolError::invalid(
                                merged,
                                format!("{v} is not available for the {} task", task.value),
                            ));
                        }
                    }
                }
                _ => {}
            }
            for f in sub.files(own) {
                crate::params::check_accept(p, f).map_err(|e| match e {
                    ToolError::InvalidInput { message, .. } => ToolError::invalid(merged, message),
                    e => e,
                })?;
            }
        }
        Ok(sub)
    }

    /// The tools this one is made of, with their task values.
    pub fn members(&self) -> impl Iterator<Item = (&'static str, &dyn Tool)> {
        self.tasks.iter().map(|t| (t.value, t.tool.as_ref()))
    }
}

#[async_trait::async_trait]
impl Tool for MergedTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, ctx: ToolContext, params: Params) -> ToolResult<ToolOutput> {
        let task = self.task(&params)?;
        let sub = self.member_params(task, &params)?;
        let mut out = task.tool.run(ctx, sub).await?;
        if out.text.is_some() && out.text_mime.is_none() {
            out.text_mime = task.tool.spec().output.text_mime.clone();
        }
        Ok(out)
    }

    async fn check(&self, ctx: ToolContext, params: Params) -> ToolResult<()> {
        let task = self.task(&params)?;
        if !task.tool.spec().prechecks {
            return Ok(());
        }
        let sub = self.member_params(task, &params)?;
        task.tool.check(ctx, sub).await
    }

    fn runs_programs(&self) -> bool {
        self.tasks.iter().any(|t| t.tool.runs_programs())
    }

    fn spec_for(&self, params: &serde_json::Map<String, Value>) -> &ToolSpec {
        let value = params.get(TASK).and_then(Value::as_str);
        let task = match value {
            None => self.tasks.first(),
            Some(v) => self.tasks.iter().find(|t| t.value == v),
        };
        // An unknown task is refused by validation; until then the merged
        // spec stands in.
        task.map_or(&self.spec, |t| t.tool.spec())
    }

    fn task_specs(&self) -> Vec<&ToolSpec> {
        self.tasks.iter().map(|t| t.tool.spec()).collect()
    }

    fn retired_spec(&self, id: &str) -> Option<&ToolSpec> {
        self.tasks[1..]
            .iter()
            .map(|t| t.tool.spec())
            .find(|s| s.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_are_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for g in GROUPS {
            assert_eq!(g.modes[0].tool, g.id, "{}: first task keeps the id", g.id);
            assert!(g.modes.len() >= 2, "{}", g.id);
            let mut values = std::collections::HashSet::new();
            for m in g.modes {
                assert!(seen.insert(m.tool), "{} is in two groups", m.tool);
                assert!(values.insert(m.value), "{}: task '{}' twice", g.id, m.value);
            }
            assert!(
                g.modes[0].renames.is_empty(),
                "{}: the first task keeps its names",
                g.id
            );
        }
    }
}

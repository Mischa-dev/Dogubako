//! `text.*` tools: transform, compare and clean up text.

use crate::escape::{self, Lang};
use crate::util::*;
use dogubako_core::prelude::*;
use std::collections::{HashMap, HashSet};
use unicode_segmentation::UnicodeSegmentation;

mod extract;
pub(crate) mod more;

pub fn tools() -> Vec<Arc<dyn Tool>> {
    let mut v = vec![
        change_case(),
        count(),
        sort_lines(),
        dedupe_lines(),
        trim(),
        line_endings(),
        replace(),
        diff(),
        escape_tool(),
    ];
    v.extend(more::tools());
    v.push(extract::tool());
    v
}

fn text_param() -> ParamSpec {
    ParamSpec::textarea("text")
        .label("Text")
        .required()
        .primary()
}

// ---------------------------------------------------------------------------
// text.case

fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at_word_start = true;
    for c in s.chars() {
        if c.is_alphanumeric() || c == '\'' || c == '’' {
            if at_word_start {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            at_word_start = false;
        } else {
            out.push(c);
            at_word_start = c.is_whitespace() || matches!(c, '-' | '/' | '(' | '[' | '"' | '“');
        }
    }
    out
}

fn sentence_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut capitalize = true;
    let mut prev_end = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            if capitalize {
                out.extend(c.to_uppercase());
                capitalize = false;
            } else {
                out.extend(c.to_lowercase());
            }
            prev_end = false;
        } else {
            out.push(c);
            if matches!(c, '.' | '!' | '?' | '…') {
                prev_end = true;
            } else if c.is_whitespace() {
                if prev_end || c == '\n' {
                    capitalize = true;
                }
            } else if c.is_numeric() {
                capitalize = false;
                prev_end = false;
            }
        }
    }
    // Standalone pronoun "i".
    let words: Vec<&str> = out.split_word_bounds().collect();
    words
        .iter()
        .map(|w| if *w == "i" { "I" } else { w })
        .collect()
}

pub(crate) fn convert_case(text: &str, case: &str) -> ToolResult<String> {
    use heck::*;
    let per_line = |f: &dyn Fn(&str) -> String| -> String {
        text.split('\n')
            .map(|l| {
                let (body, cr) = match l.strip_suffix('\r') {
                    Some(b) => (b, "\r"),
                    None => (l, ""),
                };
                let lead = &body[..body.len() - body.trim_start().len()];
                let trail = &body[body.trim_end().len()..];
                let core = body.trim();
                if core.is_empty() {
                    l.to_string()
                } else {
                    format!("{lead}{}{trail}{cr}", f(core))
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    Ok(match case {
        "upper" => text.to_uppercase(),
        "lower" => text.to_lowercase(),
        "title" => title_case(text),
        "sentence" => sentence_case(text),
        "invert" => text
            .chars()
            .map(|c| {
                if c.is_uppercase() {
                    c.to_lowercase().collect::<String>()
                } else {
                    c.to_uppercase().collect()
                }
            })
            .collect(),
        "alternating" => {
            let mut upper = false;
            text.chars()
                .map(|c| {
                    if c.is_alphabetic() {
                        upper = !upper;
                        if upper {
                            c.to_lowercase().collect::<String>()
                        } else {
                            c.to_uppercase().collect()
                        }
                    } else {
                        c.to_string()
                    }
                })
                .collect()
        }
        "camel" => per_line(&|s| s.to_lower_camel_case()),
        "pascal" => per_line(&|s| s.to_upper_camel_case()),
        "snake" => per_line(&|s| s.to_snake_case()),
        "kebab" => per_line(&|s| s.to_kebab_case()),
        "constant" => per_line(&|s| s.to_shouty_snake_case()),
        "train" => per_line(&|s| s.to_train_case()),
        "cobol" => per_line(&|s| s.to_shouty_kebab_case()),
        "dot" => per_line(&|s| s.to_snake_case().replace('_', ".")),
        "path" => per_line(&|s| s.to_snake_case().replace('_', "/")),
        "words" => per_line(&|s| s.to_title_case().to_lowercase()),
        other => {
            return Err(ToolError::invalid(
                "case",
                format!("unknown case '{other}'"),
            ))
        }
    })
}

fn change_case() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("text.case", "Change Case", Category::Text)
        .describe("Convert text to UPPER, lower, Title, Sentence, camelCase, snake_case, kebab-case and more")
        .keywords(&["uppercase", "lowercase", "title case", "camel", "snake", "kebab", "pascal", "constant", "capitalize"])
        .param(text_param())
        .param(
            ParamSpec::choice(
                "case",
                &[
                    ("upper", "UPPER CASE"),
                    ("lower", "lower case"),
                    ("title", "Title Case"),
                    ("sentence", "Sentence case"),
                    ("camel", "camelCase"),
                    ("pascal", "PascalCase"),
                    ("snake", "snake_case"),
                    ("kebab", "kebab-case"),
                    ("constant", "CONSTANT_CASE"),
                    ("train", "Train-Case"),
                    ("cobol", "COBOL-CASE"),
                    ("dot", "dot.case"),
                    ("path", "path/case"),
                    ("words", "space separated words"),
                    ("invert", "iNVERT cASE"),
                    ("alternating", "aLtErNaTiNg"),
                ],
            )
            .default_str("upper"),
        )
        .text_output("text/plain")
        .ui("live");
    sync_tool(spec, |_ctx, p| {
        Ok(ToolOutput::text(convert_case(
            p.text("text"),
            p.str("case")?,
        )?))
    })
}

// ---------------------------------------------------------------------------
// text.count

pub(crate) fn word_frequencies(text: &str, min_len: usize, stop: bool) -> Vec<(String, usize)> {
    let stopwords: HashSet<&str> = if stop {
        STOPWORDS.iter().copied().collect()
    } else {
        HashSet::new()
    };
    let mut freq: HashMap<String, usize> = HashMap::new();
    for w in text.unicode_words() {
        let w = w.to_lowercase();
        if w.chars().count() < min_len
            || stopwords.contains(w.as_str())
            || w.chars().all(|c| c.is_numeric())
        {
            continue;
        }
        *freq.entry(w).or_default() += 1;
    }
    let mut v: Vec<_> = freq.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v
}

const STOPWORDS: &[&str] = &[
    "a",
    "about",
    "above",
    "after",
    "again",
    "against",
    "all",
    "am",
    "an",
    "and",
    "any",
    "are",
    "as",
    "at",
    "be",
    "because",
    "been",
    "before",
    "being",
    "below",
    "between",
    "both",
    "but",
    "by",
    "can",
    "could",
    "did",
    "do",
    "does",
    "doing",
    "down",
    "during",
    "each",
    "few",
    "for",
    "from",
    "further",
    "had",
    "has",
    "have",
    "having",
    "he",
    "her",
    "here",
    "hers",
    "herself",
    "him",
    "himself",
    "his",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "itself",
    "just",
    "me",
    "more",
    "most",
    "my",
    "myself",
    "no",
    "nor",
    "not",
    "now",
    "of",
    "off",
    "on",
    "once",
    "only",
    "or",
    "other",
    "our",
    "ours",
    "ourselves",
    "out",
    "over",
    "own",
    "same",
    "she",
    "should",
    "so",
    "some",
    "such",
    "than",
    "that",
    "the",
    "their",
    "theirs",
    "them",
    "themselves",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "through",
    "to",
    "too",
    "under",
    "until",
    "up",
    "very",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "whom",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
    "yours",
    "yourself",
    "yourselves",
    "s",
    "t",
    "don",
    "doesn",
    "didn",
    "isn",
    "aren",
    "wasn",
    "weren",
    "won",
    "ll",
    "re",
    "ve",
    "d",
    "m",
];

fn fmt_duration(minutes: f64) -> String {
    let secs = (minutes * 60.0).round() as u64;
    if secs < 60 {
        format!("{secs} sec")
    } else if secs < 3600 {
        format!("{} min {} sec", secs / 60, secs % 60)
    } else {
        format!("{} h {} min", secs / 3600, (secs % 3600) / 60)
    }
}

fn count() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("text.count", "Word & Character Count", Category::Text)
        .describe("Count characters, words, lines, sentences, paragraphs and bytes; estimate reading and speaking time; list how often each word appears")
        .keywords(&["word count", "character count", "letters", "reading time", "statistics", "length", "word frequency", "keyword density", "top words", "concordance", "count words"])
        .param(ParamSpec::textarea("text").label("Text").primary())
        .param(ParamSpec::file("file").label("Or upload a text file"))
        .param(ParamSpec::integer("reading_wpm").label("Reading speed (words/min)").default_int(238).range(50.0, 1000.0).advanced())
        .param(ParamSpec::integer("speaking_wpm").label("Speaking speed (words/min)").default_int(150).range(50.0, 500.0).advanced())
        .param(ParamSpec::integer("top").label("Top words (0 = none)").default_int(10).min(0.0).advanced())
        .param(ParamSpec::integer("min_length").label("Minimum word length (top words)").default_int(1).range(1.0, 100.0).advanced())
        .param(ParamSpec::boolean("ignore_stopwords").label("Ignore common English words in top words").default_bool(true).advanced())
        .param(ParamSpec::choice("output", &[("report", "Counts"), ("csv", "Word list as CSV")]).label("Output").describe("Word list as CSV returns only the top words as word,count CSV").default_str("report").advanced())
        .output(OutputKind::Data)
        .ui("live");
    sync_tool(spec, |_ctx, p| {
        let owned = crate::util::text_or_file_opt(p, "text", "file")?;
        let t = owned.as_str();
        let words = t.unicode_words().count();
        let chars = t.chars().count();
        let graphemes = t.graphemes(true).count();
        let no_ws = t.chars().filter(|c| !c.is_whitespace()).count();
        let lines = if t.is_empty() {
            0
        } else {
            split_lines(t).0.len()
        };
        let sentences = t
            .unicode_sentences()
            .filter(|s| s.chars().any(|c| c.is_alphanumeric()))
            .count();
        let paragraphs = t
            .replace("\r\n", "\n")
            .split("\n\n")
            .filter(|p| !p.trim().is_empty())
            .count();
        let rw = p.int_or("reading_wpm", 238).max(1) as f64;
        let sw = p.int_or("speaking_wpm", 150).max(1) as f64;
        let freq = word_frequencies(
            t,
            p.int_or("min_length", 1).max(1) as usize,
            p.bool("ignore_stopwords"),
        );
        let total: usize = freq.iter().map(|f| f.1).sum();
        let take = (p.int_or("top", 10).max(0) as usize).min(freq.len());
        let rows: Vec<Vec<Value>> = freq
            .iter()
            .take(take)
            .map(|(w, c)| {
                vec![
                    json!(w),
                    json!(c),
                    json!(format!("{:.2}%", *c as f64 * 100.0 / total.max(1) as f64)),
                ]
            })
            .collect();
        let csv: String = std::iter::once("word,count".to_string())
            .chain(
                freq.iter()
                    .take(take)
                    .map(|(w, c)| format!("{},{c}", crate::escape::csv_escape(w, ','))),
            )
            .collect::<Vec<_>>()
            .join("\n");
        if p.str_or("output", "report") == "csv" {
            let ranked: Vec<Vec<Value>> = rows
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    std::iter::once(json!(i + 1))
                        .chain(r.iter().cloned())
                        .collect()
                })
                .collect();
            return Ok(ToolOutput::text_as(csv, "text/csv").with_data(json!({
                "total_words": total,
                "distinct_words": freq.len(),
                "table": table(&["rank", "word", "count", "share"], ranked),
            })));
        }
        let avg_word = if words > 0 {
            t.unicode_words().map(|w| w.chars().count()).sum::<usize>() as f64 / words as f64
        } else {
            0.0
        };
        Ok(ToolOutput::data(json!({
            "characters": chars,
            "characters_no_spaces": no_ws,
            "graphemes": graphemes,
            "words": words,
            "lines": lines,
            "sentences": sentences,
            "paragraphs": paragraphs,
            "bytes_utf8": t.len(),
            "average_word_length": (avg_word * 10.0).round() / 10.0,
            "reading_time": fmt_duration(words as f64 / rw),
            "speaking_time": fmt_duration(words as f64 / sw),
            "total_words": total,
            "distinct_words": freq.len(),
            "table": table(&["word", "count", "share"], rows),
            "csv": csv,
        })))
    })
}

// ---------------------------------------------------------------------------
// text.sort_lines

fn leading_number(s: &str) -> Option<f64> {
    let t = s.trim_start();
    // Numeric prefix: digits, '.', 'e'/'E', and a sign at the start or right
    // after the exponent marker (`1e-3`, `2E+3`). All ASCII, so byte indices.
    let b = t.as_bytes();
    let mut end = 0;
    while end < b.len() {
        let c = b[end];
        let sign_ok = (c == b'-' || c == b'+') && (end == 0 || matches!(b[end - 1], b'e' | b'E'));
        if c.is_ascii_digit() || c == b'.' || c == b'e' || c == b'E' || sign_ok {
            end += 1;
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    // shrink until it parses (handles "1.2.3", "3e" ...)
    let mut e = end;
    while e > 0 {
        if let Ok(v) = t[..e].parse::<f64>() {
            return Some(v);
        }
        e -= 1;
    }
    None
}

fn sort_lines() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("text.sort_lines", "Sort Lines", Category::Text)
        .describe("Sort lines alphabetically, naturally, numerically, by length or shuffle them; optionally reverse and remove duplicates")
        .keywords(&["sort", "order", "alphabetize", "shuffle", "randomize", "natural sort", "lines"])
        .param(text_param())
        .param(
            ParamSpec::choice(
                "mode",
                &[("alpha", "Alphabetical"), ("natural", "Natural (file2 < file10)"), ("numeric", "Numeric"), ("length", "By length"), ("random", "Shuffle (random)")],
            )
            .default_str("natural"),
        )
        .param(ParamSpec::boolean("reverse").label("Reverse order"))
        .param(ParamSpec::boolean("case_insensitive").label("Ignore case").default_bool(true))
        .param(ParamSpec::boolean("unique").label("Remove duplicates"))
        .param(ParamSpec::boolean("remove_empty").label("Remove empty lines"))
        .text_output("text/plain")
        .ui("live");
    sync_tool(spec, |_ctx, p| {
        let (lines, trailing) = split_lines(p.text("text"));
        let ci = p.bool("case_insensitive");
        let key = |s: &str| if ci { s.to_lowercase() } else { s.to_string() };
        let mut lines: Vec<&str> = lines;
        if p.bool("remove_empty") {
            lines.retain(|l| !l.trim().is_empty());
        }
        if p.bool("unique") {
            let mut seen = HashSet::new();
            lines.retain(|l| seen.insert(key(l)));
        }
        match p.str("mode")? {
            "alpha" => lines.sort_by_cached_key(|l| key(l)),
            "natural" => lines.sort_by(|a, b| natural_cmp(&key(a), &key(b)).then_with(|| a.cmp(b))),
            "numeric" => lines.sort_by(|a, b| match (leading_number(a), leading_number(b)) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => natural_cmp(&key(a), &key(b)),
            }),
            "length" => lines.sort_by(|a, b| {
                a.chars()
                    .count()
                    .cmp(&b.chars().count())
                    .then_with(|| natural_cmp(&key(a), &key(b)))
            }),
            "random" => {
                use rand::seq::SliceRandom;
                lines.shuffle(&mut rand::rng());
            }
            other => return Err(ToolError::invalid("mode", format!("unknown mode {other}"))),
        }
        if p.bool("reverse") {
            lines.reverse();
        }
        Ok(ToolOutput::text(join_lines(&lines, trailing)))
    })
}

// ---------------------------------------------------------------------------
// text.dedupe_lines

fn dedupe_lines() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("text.dedupe_lines", "Remove Duplicate Lines", Category::Text)
        .describe("Remove duplicate lines while keeping the original order, keeping the first or last occurrence")
        .keywords(&["duplicates", "unique", "dedupe", "distinct", "uniq"])
        .param(text_param())
        .param(ParamSpec::choice("keep", &[("first", "Keep first occurrence"), ("last", "Keep last occurrence")]).default_str("first"))
        .param(ParamSpec::boolean("ignore_case").label("Ignore case"))
        .param(ParamSpec::boolean("ignore_whitespace").label("Ignore leading/trailing and repeated whitespace"))
        .param(ParamSpec::boolean("keep_empty").label("Keep all empty lines").default_bool(true).advanced())
        .text_output("text/plain")
        .ui("live");
    sync_tool(spec, |_ctx, p| {
        let (lines, trailing) = split_lines(p.text("text"));
        let (ic, iw, ke) = (
            p.bool("ignore_case"),
            p.bool("ignore_whitespace"),
            p.bool("keep_empty"),
        );
        let key = |s: &str| {
            let mut k = if iw {
                s.split_whitespace().collect::<Vec<_>>().join(" ")
            } else {
                s.to_string()
            };
            if ic {
                k = k.to_lowercase();
            }
            k
        };
        let last = p.str("keep")? == "last";
        let mut seen = HashSet::new();
        let mut keep = vec![false; lines.len()];
        let order: Box<dyn Iterator<Item = usize>> = if last {
            Box::new((0..lines.len()).rev())
        } else {
            Box::new(0..lines.len())
        };
        for i in order {
            if ke && lines[i].trim().is_empty() {
                keep[i] = true;
                continue;
            }
            keep[i] = seen.insert(key(lines[i]));
        }
        let out: Vec<&str> = lines
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(l, _)| *l)
            .collect();
        let removed = lines.len() - out.len();
        Ok(ToolOutput::text(join_lines(&out, trailing))
            .with_data(json!({"removed": removed, "kept": out.len(), "total": lines.len()})))
    })
}

// ---------------------------------------------------------------------------
// text.trim

fn trim() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("text.trim", "Trim & Remove Whitespace", Category::Text)
        .describe("Trim leading/trailing spaces on every line, collapse repeated spaces and remove empty lines")
        .keywords(&["trim", "whitespace", "spaces", "strip", "empty lines", "blank lines", "tabs"])
        .param(text_param())
        .param(
            ParamSpec::choice("lines", &[("both", "Trim both ends"), ("leading", "Trim leading"), ("trailing", "Trim trailing"), ("none", "Don't trim lines")])
                .label("Trim each line")
                .default_str("both"),
        )
        .param(ParamSpec::boolean("collapse_spaces").label("Collapse repeated spaces/tabs into one space").default_bool(true))
        .param(
            ParamSpec::choice("empty_lines", &[("keep", "Keep"), ("collapse", "Collapse runs into one"), ("remove", "Remove all")])
                .label("Empty lines")
                .default_str("collapse"),
        )
        .param(ParamSpec::boolean("tabs_to_spaces").label("Convert tabs to spaces").advanced())
        .text_output("text/plain")
        .ui("live");
    sync_tool(spec, |_ctx, p| {
        let text = p.text("text");
        let (lines, _) = split_lines(text);
        let mode = p.str("lines")?;
        let collapse = p.bool("collapse_spaces");
        let tabs = p.bool("tabs_to_spaces");
        let mut out: Vec<String> = Vec::with_capacity(lines.len());
        for l in lines {
            let mut s = if tabs {
                l.replace('\t', "    ")
            } else {
                l.to_string()
            };
            s = match mode {
                "both" => s.trim().to_string(),
                "leading" => s.trim_start().to_string(),
                "trailing" => s.trim_end().to_string(),
                _ => s,
            };
            if collapse {
                let lead_len = s.len() - s.trim_start_matches([' ', '\t']).len();
                let lead = if mode == "none" || mode == "trailing" {
                    s[..lead_len].to_string()
                } else {
                    String::new()
                };
                let mut c = String::with_capacity(s.len());
                let mut prev_space = false;
                for ch in s[lead_len..].chars() {
                    if ch == ' ' || ch == '\t' {
                        if !prev_space {
                            c.push(' ');
                        }
                        prev_space = true;
                    } else {
                        c.push(ch);
                        prev_space = false;
                    }
                }
                s = lead + &c;
            }
            out.push(s);
        }
        match p.str("empty_lines")? {
            "remove" => out.retain(|l| !l.trim().is_empty()),
            "collapse" => {
                out.dedup_by(|a, b| a.trim().is_empty() && b.trim().is_empty());
                while out.first().is_some_and(|l| l.trim().is_empty()) {
                    out.remove(0);
                }
                while out.last().is_some_and(|l| l.trim().is_empty()) {
                    out.pop();
                }
            }
            _ => {}
        }
        Ok(ToolOutput::text(out.join("\n")))
    })
}

// ---------------------------------------------------------------------------
// text.line_endings

fn line_endings() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("text.line_endings", "Line Endings", Category::Text)
        .describe("Detect and convert line endings between LF (Unix), CRLF (Windows) and CR (classic Mac)")
        .keywords(&["crlf", "lf", "newline", "eol", "dos2unix", "unix2dos", "carriage return"])
        .param(ParamSpec::textarea("text").label("Text").primary())
        .param(ParamSpec::file("file").label("Or upload a file").describe("When a file is given, a converted file is produced"))
        .param(ParamSpec::choice("to", &[("detect", "Only detect"), ("lf", "LF (Unix, macOS)"), ("crlf", "CRLF (Windows)"), ("cr", "CR (classic Mac)")]).default_str("lf"))
        .text_output("text/plain")
        .ui("live");
    sync_tool(spec, |ctx, p| {
        let file_bytes = match p.opt_file("file") {
            Some(f) => Some(read_file(f)?),
            None => None,
        };
        let bytes: &[u8] = match &file_bytes {
            Some(b) => b,
            None => p.text("text").as_bytes(),
        };
        let (mut crlf, mut lf, mut cr) = (0usize, 0usize, 0usize);
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                    crlf += 1;
                    i += 1;
                }
                b'\r' => cr += 1,
                b'\n' => lf += 1,
                _ => {}
            }
            i += 1;
        }
        let kinds = [(crlf > 0, "CRLF"), (lf > 0, "LF"), (cr > 0, "CR")];
        let present: Vec<&str> = kinds.iter().filter(|k| k.0).map(|k| k.1).collect();
        let detected = match present.len() {
            0 => "none",
            1 => present[0],
            _ => "mixed",
        };
        let data = json!({"detected": detected, "crlf": crlf, "lf": lf, "cr": cr});
        let to = p.str("to")?;
        if to == "detect" {
            return Ok(ToolOutput::data(data));
        }
        let nl: &[u8] = match to {
            "crlf" => b"\r\n",
            "cr" => b"\r",
            _ => b"\n",
        };
        let mut out = Vec::with_capacity(bytes.len() + crlf + lf);
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        i += 1;
                    }
                    out.extend_from_slice(nl);
                }
                b'\n' => out.extend_from_slice(nl),
                b => out.push(b),
            }
            i += 1;
        }
        if let Some(f) = p.opt_file("file") {
            let a = ctx.write_output(&suffixed(&f.name, to, None), &out)?;
            return Ok(ToolOutput::files(vec![a]).with_data(data));
        }
        Ok(ToolOutput::text(String::from_utf8_lossy(&out).into_owned()).with_data(data))
    })
}

// ---------------------------------------------------------------------------
// text.replace

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn replace() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("text.replace", "Find & Replace", Category::Text)
        .describe("Find and replace text, optionally case-insensitive or whole words only, or with a regular expression ($1 or ${name} insert capture groups)")
        .keywords(&["find", "replace", "substitute", "search", "regex", "regular expression", "sed", "capture groups"])
        .param(text_param())
        .param(ParamSpec::text("find").label("Find").required())
        .param(
            ParamSpec::text("replace")
                .label("Replace with")
                .default_str(""),
        )
        .param(ParamSpec::boolean("regex").label("Regular expression"))
        .param(
            ParamSpec::boolean("case_sensitive")
                .label("Case sensitive")
                .default_bool(true),
        )
        .param(ParamSpec::boolean("whole_word").label("Whole words only"))
        .param(flag_param().show_if_bool("regex", true))
        .param(ParamSpec::integer("limit").label("Max replacements (0 = all)").default_int(0).min(0.0).advanced())
        .param(ParamSpec::boolean("literal").label("Treat replacement literally (no $ expansion)").show_if_bool("regex", true).advanced())
        .text_output("text/plain")
        .ui("live");
    sync_tool(spec, |_ctx, p| {
        let text = p.text("text");
        let find = p.text("find");
        if find.is_empty() {
            return Err(ToolError::invalid("find", "search text must not be empty"));
        }
        let regex = p.bool("regex");
        let mut flags = if regex { p.list("flags") } else { vec![] };
        if !p.bool("case_sensitive") {
            flags.push("i".into());
        }
        let pattern = if regex {
            find.to_string()
        } else {
            regex::escape(find)
        };
        let re = build_regex(&pattern, &flags)
            .map_err(|e| ToolError::invalid("find", e.to_string().replace("pattern: ", "")))?;
        let whole = p.bool("whole_word");
        let keep = |m: regex::Match| {
            if !whole || m.as_str().is_empty() {
                return !whole;
            }
            let before = text[..m.start()].chars().next_back();
            let after = text[m.end()..].chars().next();
            let first = m.as_str().chars().next().unwrap();
            let lastc = m.as_str().chars().next_back().unwrap();
            !((is_word_char(first) && before.is_some_and(is_word_char))
                || (is_word_char(lastc) && after.is_some_and(is_word_char)))
        };
        let total = re.find_iter(text).filter(|m| keep(*m)).count();
        let (out, n) = crate::util::replace_matching(
            &re,
            text,
            p.text("replace"),
            regex && !p.bool("literal"),
            p.int_or("limit", 0).max(0) as usize,
            &mut crate::util::OutputBudget::default(),
            keep,
        )?;
        Ok(ToolOutput::text(out).with_data(json!({"matches": total, "replacements": n})))
    })
}

// ---------------------------------------------------------------------------
// text.regex_replace

pub(crate) fn build_regex(pattern: &str, flags: &[String]) -> ToolResult<regex::Regex> {
    let has = |f: &str| flags.iter().any(|x| x == f);
    regex::RegexBuilder::new(pattern)
        .case_insensitive(has("i"))
        .multi_line(has("m"))
        .dot_matches_new_line(has("s"))
        .ignore_whitespace(has("x"))
        .unicode(!has("ascii"))
        .size_limit(64 << 20)
        .build()
        .map_err(|e| ToolError::invalid("pattern", e.to_string()))
}

pub(crate) fn flag_param() -> ParamSpec {
    ParamSpec::multi_choice(
        "flags",
        &[
            ("i", "i – ignore case"),
            ("m", "m – ^/$ match at line breaks"),
            ("s", "s – . matches newline"),
            ("x", "x – verbose (ignore whitespace, # comments)"),
        ],
    )
    .label("Flags")
    .default_value(json!([]))
}

// ---------------------------------------------------------------------------
// text.diff

fn diff() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("text.diff", "Compare Text (Diff)", Category::Text)
        .describe("Compare two texts and highlight insertions and deletions by line, word or character; also produces a unified diff")
        .keywords(&["diff", "compare", "difference", "changes", "patch", "unified diff"])
        .param(ParamSpec::textarea("original").label("Original").required().primary())
        .param(ParamSpec::textarea("changed").label("Changed").required())
        .param(ParamSpec::choice("granularity", &[("line", "Lines"), ("word", "Words"), ("char", "Characters")]).default_str("word"))
        .param(
            ParamSpec::choice("whitespace", &[("exact", "Compare exactly"), ("changes", "Ignore whitespace changes"), ("all", "Ignore all whitespace")])
                .default_str("exact")
                .advanced(),
        )
        .param(ParamSpec::integer("context").label("Unified diff context lines").default_int(3).range(0.0, 1000.0).advanced())
        .text_output("text/x-diff")
        .ui("diff");
    sync_tool(spec, |ctx, p| {
        use similar::{ChangeTag, TextDiffConfig, WhitespaceMode};
        let a = p.text("original");
        let b = p.text("changed");
        let timeout = std::time::Duration::from_secs(20);
        let mut cfg = TextDiffConfig::default();
        cfg.timeout(timeout);
        let ws = match p.str("whitespace")? {
            "changes" => WhitespaceMode::IgnoreChanges,
            "all" => WhitespaceMode::IgnoreAll,
            _ => WhitespaceMode::Exact,
        };
        cfg.whitespace_mode(ws);
        ctx.check_cancelled()?;
        let granularity = p.str("granularity")?;
        // Chunks are owned strings appended in place and converted to JSON
        // once (re-cloning a chunk per token is quadratic).
        let mut chunks: Vec<(&'static str, String)> = vec![];
        let (mut ins, mut del) = (0usize, 0usize);
        let ratio;
        if granularity != "line" && ws != WhitespaceMode::Exact {
            // `similar` only honours the whitespace mode for line diffs.
            let r = diff_tokens_ignoring_ws(a, b, granularity == "char", ws, timeout);
            (chunks, ins, del, ratio) = (r.chunks, r.insertions, r.deletions, r.ratio);
        } else {
            let d = match granularity {
                "line" => cfg.diff_lines(a, b),
                "char" => cfg.diff_chars(a, b),
                _ => cfg.diff_words(a, b),
            };
            for (n, c) in d.iter_all_changes().enumerate() {
                if n % 65_536 == 0 {
                    ctx.check_cancelled()?;
                }
                let tag = match c.tag() {
                    ChangeTag::Equal => "equal",
                    ChangeTag::Insert => {
                        ins += 1;
                        "insert"
                    }
                    ChangeTag::Delete => {
                        del += 1;
                        "delete"
                    }
                };
                push_chunk(&mut chunks, tag, c.value());
            }
            ratio = d.ratio();
        }
        let chunks: Vec<Value> = chunks
            .into_iter()
            .map(|(tag, text)| json!({"tag": tag, "text": text}))
            .collect();
        let line_diff = cfg.diff_lines(a, b);
        let unified = line_diff
            .unified_diff()
            .context_radius(p.int_or("context", 3) as usize)
            .header("original", "changed")
            .to_string();
        let identical = a == b;
        Ok(ToolOutput::text_as(
            if identical { String::new() } else { unified },
            "text/x-diff",
        )
        .with_data(json!({
            "identical": identical,
            "similarity": round3(ratio),
            "insertions": ins,
            "deletions": del,
            "unit": match granularity {
                "line" => "lines",
                "char" => "characters",
                _ => "tokens",
            },
            "diff": chunks,
        })))
    })
}

/// Rounds in f64 so the JSON number is short (`0.833`, not the widened
/// f32 `0.8330000042915344`).
fn round3(ratio: f32) -> f64 {
    (f64::from(ratio) * 1000.0).round() / 1000.0
}

fn push_chunk(chunks: &mut Vec<(&'static str, String)>, tag: &'static str, text: &str) {
    if text.is_empty() {
        return;
    }
    match chunks.last_mut() {
        Some((t, s)) if *t == tag => s.push_str(text),
        _ => chunks.push((tag, text.to_string())),
    }
}

/// Splits text into whitespace runs and either words (runs of non-whitespace)
/// or single characters.
fn tokenize_for_diff(s: &str, chars: bool) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let mut prev_ws: Option<bool> = None;
    for (i, c) in s.char_indices() {
        let ws = c.is_whitespace();
        let split = match prev_ws {
            None => false,
            Some(p) => p != ws || (chars && !ws),
        };
        if split {
            out.push(&s[start..i]);
            start = i;
        }
        prev_ws = Some(ws);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// The comparison key of a token, or `None` when the token is ignored.
/// `IgnoreChanges` follows Git's `-b`: a whitespace run compares as one space,
/// line breaks are kept, and whitespace at the end of a line is ignored.
fn whitespace_key(
    tok: &str,
    last: bool,
    mode: similar::WhitespaceMode,
) -> Option<std::borrow::Cow<'_, str>> {
    use std::borrow::Cow;
    if !tok.starts_with(char::is_whitespace) {
        return Some(Cow::Borrowed(tok));
    }
    if mode == similar::WhitespaceMode::IgnoreAll {
        return None;
    }
    let breaks = tok.matches('\n').count();
    let indent = !last && tok.rsplit('\n').next().is_some_and(|t| !t.is_empty());
    match (breaks, indent) {
        (0, false) => None,
        (0, true) => Some(Cow::Borrowed(" ")),
        (n, i) => Some(Cow::Owned(format!(
            "{}{}",
            "\n".repeat(n),
            if i { " " } else { "" }
        ))),
    }
}

struct TokenDiff {
    chunks: Vec<(&'static str, String)>,
    insertions: usize,
    deletions: usize,
    ratio: f32,
}

/// Word or character diff that honours an ignore-whitespace mode. Ignored
/// whitespace is rendered from the changed side as equal text.
fn diff_tokens_ignoring_ws(
    a: &str,
    b: &str,
    chars: bool,
    mode: similar::WhitespaceMode,
    timeout: std::time::Duration,
) -> TokenDiff {
    use similar::{Algorithm, DiffTag};
    if !chars && mode == similar::WhitespaceMode::IgnoreAll {
        return diff_words_ignoring_all_ws(a, b, timeout);
    }
    let prepare = |s| {
        let toks = tokenize_for_diff(s, chars);
        let n = toks.len();
        let (idx, keys): (Vec<usize>, Vec<_>) = toks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| whitespace_key(t, i + 1 == n, mode).map(|k| (i, k)))
            .unzip();
        (toks, idx, keys)
    };
    let (old_toks, old_idx, old_keys) = prepare(a);
    let (new_toks, new_idx, new_keys) = prepare(b);
    let deadline = std::time::Instant::now() + timeout;
    let ops = similar::capture_diff_slices_deadline(
        Algorithm::Myers,
        &old_keys,
        &new_keys,
        Some(deadline),
    );
    let mut chunks = vec![];
    let (mut ins, mut del) = (0usize, 0usize);
    let mut next_new = 0;
    for op in &ops {
        let (tag, o, n) = op.as_tag_tuple();
        if matches!(tag, DiffTag::Delete | DiffTag::Replace) {
            let text = old_toks[old_idx[o.start]..=old_idx[o.end - 1]].concat();
            push_chunk(&mut chunks, "delete", &text);
            // Character counts are reported in characters, but a whitespace
            // run is a single comparison key.
            del += if chars { text.chars().count() } else { o.len() };
        }
        if n.is_empty() {
            continue;
        }
        let (start, end) = (new_idx[n.start], new_idx[n.end - 1] + 1);
        push_chunk(&mut chunks, "equal", &new_toks[next_new..start].concat());
        let tag = if tag == DiffTag::Equal {
            "equal"
        } else {
            "insert"
        };
        let text = new_toks[start..end].concat();
        if tag == "insert" {
            ins += if chars { text.chars().count() } else { n.len() };
        }
        push_chunk(&mut chunks, tag, &text);
        next_new = end;
    }
    push_chunk(&mut chunks, "equal", &new_toks[next_new..].concat());
    TokenDiff {
        chunks,
        insertions: ins,
        deletions: del,
        ratio: similar::diff_ratio(&ops, old_keys.len(), new_keys.len()),
    }
}

/// Word diff that ignores all whitespace, so "helloworld" matches
/// "hello world": the non-whitespace characters are diffed and any word
/// linked to a changed character is reported as changed as a whole on both
/// sides.
fn diff_words_ignoring_all_ws(a: &str, b: &str, timeout: std::time::Duration) -> TokenDiff {
    use similar::{Algorithm, DiffTag};
    struct Side<'a> {
        toks: Vec<&'a str>,
        // (token index, char) for every non-whitespace character.
        chars: Vec<(usize, char)>,
        changed: Vec<bool>,
        words: usize,
    }
    let prepare = |s| {
        let toks = tokenize_for_diff(s, false);
        let chars: Vec<(usize, char)> = toks
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.starts_with(char::is_whitespace))
            .flat_map(|(i, t)| t.chars().map(move |c| (i, c)))
            .collect();
        let words = toks
            .iter()
            .filter(|t| !t.starts_with(char::is_whitespace))
            .count();
        Side {
            changed: vec![false; toks.len()],
            toks,
            chars,
            words,
        }
    };
    let (mut old, mut new) = (prepare(a), prepare(b));
    let keys = |s: &Side| s.chars.iter().map(|&(_, c)| c).collect::<Vec<_>>();
    // (token index, range of its characters in `chars`) for every word.
    let words = |s: &Side| {
        let mut out: Vec<(usize, std::ops::Range<usize>)> = vec![];
        for (i, &(t, _)) in s.chars.iter().enumerate() {
            match out.last_mut() {
                Some((w, r)) if *w == t => r.end = i + 1,
                _ => out.push((t, i..i + 1)),
            }
        }
        out
    };
    let (ok, nk) = (keys(&old), keys(&new));
    let (ow, nw) = (words(&old), words(&new));
    let span = |w: &[(usize, std::ops::Range<usize>)], total: usize, r: std::ops::Range<usize>| {
        let start = w.get(r.start).map_or(total, |x| x.1.start);
        let end = if r.is_empty() {
            start
        } else {
            w[r.end - 1].1.end
        };
        start..end
    };
    let deadline = std::time::Instant::now() + timeout;
    type Ops = Vec<(DiffTag, std::ops::Range<usize>, std::ops::Range<usize>)>;
    let char_ops = |oc: std::ops::Range<usize>, nc: std::ops::Range<usize>, ops: &mut Ops| {
        for sub in similar::capture_diff_slices_deadline(
            Algorithm::Myers,
            &ok[oc.clone()],
            &nk[nc.clone()],
            Some(deadline),
        ) {
            let (t, so, sn) = sub.as_tag_tuple();
            ops.push((
                t,
                so.start + oc.start..so.end + oc.start,
                sn.start + nc.start..sn.end + nc.start,
            ));
        }
    };
    // Two alignments: one anchored on whole words (so "cat" -> "cats" does
    // not drift into neighbouring words) and a plain character alignment (so
    // "a aa" -> "aa a" stays equal); the one marking fewer words wins.
    let okeys: Vec<&str> = ow.iter().map(|w| old.toks[w.0]).collect();
    let nkeys: Vec<&str> = nw.iter().map(|w| new.toks[w.0]).collect();
    let mut anchored: Ops = vec![];
    for op in
        similar::capture_diff_slices_deadline(Algorithm::Myers, &okeys, &nkeys, Some(deadline))
    {
        let (tag, o, n) = op.as_tag_tuple();
        let (oc, nc) = (span(&ow, ok.len(), o), span(&nw, nk.len(), n));
        if tag == DiffTag::Equal {
            anchored.push((tag, oc, nc));
        } else {
            char_ops(oc, nc, &mut anchored);
        }
    }
    let mut plain: Ops = vec![];
    char_ops(0..ok.len(), 0..nk.len(), &mut plain);
    // Words linked by matching characters form one group (old words are nodes
    // 0..n, new words follow). A group with any edited character is replaced
    // as a whole on both sides, so partial in-word edits stay consistent.
    let mark = |ops: &Ops| -> (Vec<bool>, Vec<bool>) {
        fn root(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        let base = old.toks.len();
        let mut parent: Vec<usize> = (0..base + new.toks.len()).collect();
        let mut edited = vec![false; parent.len()];
        for (tag, o, n) in ops.iter().cloned() {
            if tag == DiffTag::Equal {
                for (i, j) in o.zip(n) {
                    let (x, y) = (
                        root(&mut parent, old.chars[i].0),
                        root(&mut parent, base + new.chars[j].0),
                    );
                    parent[x] = y;
                }
            } else {
                for i in o {
                    edited[old.chars[i].0] = true;
                }
                for j in n {
                    edited[base + new.chars[j].0] = true;
                }
            }
        }
        let mut group_edited = vec![false; parent.len()];
        for (x, _) in edited.iter().enumerate().filter(|(_, &e)| e) {
            group_edited[root(&mut parent, x)] = true;
        }
        let side = |parent: &mut Vec<usize>, off: usize, len: usize| {
            (0..len)
                .map(|t| group_edited[root(parent, off + t)])
                .collect::<Vec<_>>()
        };
        (
            side(&mut parent, 0, base),
            side(&mut parent, base, new.toks.len()),
        )
    };
    // Emit each word the first time the op sequence reaches one of its
    // characters; unchanged words and the whitespace around them come from
    // the new side. A deleted word follows the new side's pending whitespace
    // and keeps its own surrounding spaces so it never runs into its
    // neighbours.
    let is_ws = |t: &str| t.starts_with(char::is_whitespace);
    let render = |ops: &Ops, oc: &[bool], nc: &[bool]| {
        let mut chunks: Vec<(&'static str, String)> = vec![];
        let (mut old_seen, mut next_new) = (None::<usize>, 0usize);
        let touch_old =
            |chunks: &mut Vec<_>, seen: &mut Option<usize>, next: &mut usize, i: usize| {
                let t = old.chars[i].0;
                if *seen == Some(t) {
                    return;
                }
                *seen = Some(t);
                if !oc[t] {
                    return;
                }
                while *next < new.toks.len() && is_ws(new.toks[*next]) {
                    push_chunk(chunks, "equal", new.toks[*next]);
                    *next += 1;
                }
                let mut text = String::new();
                let ends_in_word = chunks
                    .last()
                    .is_some_and(|(_, s): &(&str, String)| !s.ends_with(char::is_whitespace));
                if ends_in_word && t > 0 && is_ws(old.toks[t - 1]) {
                    text.push_str(old.toks[t - 1]);
                }
                text.push_str(old.toks[t]);
                match old.toks.get(t + 1) {
                    Some(w) if is_ws(w) && !w.contains('\n') && *next < new.toks.len() => {
                        text.push_str(w)
                    }
                    _ => {}
                }
                push_chunk(chunks, "delete", &text);
            };
        let touch_new = |chunks: &mut Vec<_>, next: &mut usize, i: usize| {
            let t = new.chars[i].0;
            if t >= *next {
                push_chunk(chunks, "equal", &new.toks[*next..t].concat());
                push_chunk(chunks, if nc[t] { "insert" } else { "equal" }, new.toks[t]);
                *next = t + 1;
            }
        };
        for (tag, o, n) in ops.iter().cloned() {
            if tag == DiffTag::Equal {
                for (i, j) in o.zip(n) {
                    touch_old(&mut chunks, &mut old_seen, &mut next_new, i);
                    touch_new(&mut chunks, &mut next_new, j);
                }
            } else {
                for i in o {
                    touch_old(&mut chunks, &mut old_seen, &mut next_new, i);
                }
                for j in n {
                    touch_new(&mut chunks, &mut next_new, j);
                }
            }
        }
        push_chunk(&mut chunks, "equal", &new.toks[next_new..].concat());
        chunks
    };
    // A rendering is only usable if dropping its inserts rebuilds the
    // original and dropping its deletes rebuilds the changed text.
    let no_ws =
        |s: &mut dyn Iterator<Item = char>| s.filter(|c| !c.is_whitespace()).collect::<String>();
    let rebuilds = |chunks: &[(&str, String)]| {
        let side = |skip: &str| {
            no_ws(
                &mut chunks
                    .iter()
                    .filter(|(t, _)| *t != skip)
                    .flat_map(|(_, s)| s.chars()),
            )
        };
        side("insert") == no_ws(&mut a.chars()) && side("delete") == no_ws(&mut b.chars())
    };
    let changed_words = |m: &(Vec<bool>, Vec<bool>)| m.0.iter().chain(&m.1).filter(|&&c| c).count();
    let (am, pm) = (mark(&anchored), mark(&plain));
    let mut candidates = vec![(anchored, am), (plain, pm)];
    if changed_words(&candidates[1].1) < changed_words(&candidates[0].1) {
        candidates.swap(0, 1);
    }
    let picked = candidates.into_iter().find_map(|(ops, m)| {
        let chunks = render(&ops, &m.0, &m.1);
        rebuilds(&chunks).then_some((chunks, m))
    });
    let chunks = match picked {
        Some((chunks, (oc, nc))) => {
            old.changed = oc;
            new.changed = nc;
            chunks
        }
        None => {
            // No alignment renders cleanly: replace the whole text.
            old.changed = old.toks.iter().map(|t| !is_ws(t)).collect();
            new.changed = new.toks.iter().map(|t| !is_ws(t)).collect();
            let mut chunks = vec![];
            push_chunk(&mut chunks, "delete", a);
            push_chunk(&mut chunks, "insert", b);
            chunks
        }
    };
    let count = |s: &Side| s.changed.iter().filter(|&&c| c).count();
    let (deletions, insertions) = (count(&old), count(&new));
    let total = old.words + new.words;
    let ratio = if total == 0 {
        1.0
    } else {
        (total - deletions - insertions) as f32 / total as f32
    };
    TokenDiff {
        chunks,
        insertions,
        deletions,
        ratio,
    }
}

// ---------------------------------------------------------------------------
// text.escape

pub(crate) fn do_escape(format: &str, unescape: bool, s: &str) -> ToolResult<String> {
    let bad = |e: String| ToolError::invalid("text", e);
    Ok(match (format, unescape) {
        ("json", false) => escape::backslash_escape(s, Lang::Json),
        ("json", true) => {
            let t = s.trim();
            let quoted = if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
                t.to_string()
            } else {
                format!("\"{s}\"")
            };
            serde_json::from_str::<String>(&quoted)
                .map_err(|e| bad(format!("invalid JSON string: {e}")))?
        }
        ("javascript", false) => escape::backslash_escape(s, Lang::Js),
        ("c", false) => escape::backslash_escape(s, Lang::C),
        ("java", false) => escape::backslash_escape(s, Lang::Java),
        ("python", false) => escape::backslash_escape(s, Lang::Python),
        ("javascript" | "java" | "python", true) => {
            escape::backslash_unescape(s, false).map_err(bad)?
        }
        ("c", true) => escape::backslash_unescape(s, true).map_err(bad)?,
        ("html", false) => escape::html_escape(s, false),
        ("html", true) => escape::html_unescape(s),
        ("xml", false) => escape::xml_escape(s).map_err(bad)?,
        ("xml", true) => escape::xml_unescape(s).map_err(bad)?,
        ("url", false) => escape::url_encode(s, false, false),
        ("url", true) => escape::url_decode(s, true).map_err(bad)?,
        ("csv", false) => escape::csv_escape(s, ','),
        ("csv", true) => escape::csv_unescape(s).map_err(bad)?,
        ("shell", false) => escape::shell_quote(s),
        ("shell", true) => escape::shell_unquote(s).map_err(bad)?,
        ("regex", false) => regex::escape(s),
        ("regex", true) => escape::regex_unescape(s),
        ("sql", false) => s.replace('\'', "''"),
        ("sql", true) => {
            let t = s.trim();
            let inner = if t.len() >= 2 && t.starts_with('\'') && t.ends_with('\'') {
                &t[1..t.len() - 1]
            } else {
                s
            };
            inner.replace("''", "'")
        }
        (f, _) => return Err(ToolError::invalid("format", format!("unknown format {f}"))),
    })
}

fn escape_tool() -> Arc<dyn Tool> {
    let spec = ToolSpec::new("text.escape", "Escape / Unescape", Category::Text)
        .describe("Escape or unescape text for JSON, JavaScript, HTML, XML, URLs, CSV, shell, regex, C, Java, Python and SQL string literals")
        .keywords(&["escape", "unescape", "quote", "string literal", "backslash", "html entities", "sql injection", "shell quote"])
        .param(text_param())
        .param(
            ParamSpec::choice(
                "format",
                &[
                    ("json", "JSON string"),
                    ("javascript", "JavaScript string"),
                    ("html", "HTML"),
                    ("xml", "XML"),
                    ("url", "URL (percent-encoding)"),
                    ("csv", "CSV field"),
                    ("shell", "Shell (POSIX single quotes)"),
                    ("regex", "Regular expression"),
                    ("c", "C/C++ string"),
                    ("java", "Java string"),
                    ("python", "Python string"),
                    ("sql", "SQL string literal"),
                ],
            )
            .default_str("json"),
        )
        .param(ParamSpec::choice("mode", &[("escape", "Escape"), ("unescape", "Unescape")]).default_str("escape"))
        .text_output("text/plain")
        .ui("live");
    sync_tool(spec, |_ctx, p| {
        Ok(ToolOutput::text(do_escape(
            p.str("format")?,
            p.str("mode")? == "unescape",
            p.text("text"),
        )?))
    })
}

#[cfg(test)]
mod tests {
    use dogubako_core::testing::TestHarness;
    use serde_json::json;

    fn h() -> TestHarness {
        TestHarness::new(crate::tools())
    }

    async fn txt(h: &TestHarness, id: &str, p: serde_json::Value) -> String {
        h.run(id, p).await.unwrap().text.unwrap()
    }

    #[tokio::test]
    async fn cases() {
        let h = h();
        let t = |c: &'static str, s: &'static str| (c, s);
        for (case, want) in [
            t("upper", "HELLO WORLD-FOO"),
            t("lower", "hello world-foo"),
            t("title", "Hello World-Foo"),
            t("camel", "helloWorldFoo"),
            t("pascal", "HelloWorldFoo"),
            t("snake", "hello_world_foo"),
            t("kebab", "hello-world-foo"),
            t("constant", "HELLO_WORLD_FOO"),
            t("dot", "hello.world.foo"),
            t("invert", "hELLO WORLD-FOO"),
        ] {
            assert_eq!(
                txt(
                    &h,
                    "text.case",
                    json!({"text": "Hello world-foo", "case": case})
                )
                .await,
                want,
                "{case}"
            );
        }
        assert_eq!(
            txt(
                &h,
                "text.case",
                json!({"text": "HELLO. how are you? i am fine", "case": "sentence"})
            )
            .await,
            "Hello. How are you? I am fine"
        );
        let err = h
            .run("text.case", json!({"text": "x", "case": "nope"}))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "invalid_input");
        let err = h.run("text.case", json!({"bogus": 1})).await.unwrap_err();
        assert_eq!(err.code(), "invalid_input");
    }

    #[tokio::test]
    async fn count() {
        let out = h()
            .run(
                "text.count",
                json!({"text": "Hello world. Hello again!\n\nNew para."}),
            )
            .await
            .unwrap();
        assert_eq!(out.data["words"], 6);
        assert_eq!(out.data["sentences"], 3);
        assert_eq!(out.data["paragraphs"], 2);
        assert_eq!(out.data["lines"], 3);
        assert_eq!(out.data["table"]["rows"][0][0], "hello");
    }

    #[tokio::test]
    async fn sort_and_dedupe() {
        let h = h();
        // Signed exponents are part of the number.
        assert_eq!(
            txt(
                &h,
                "text.sort_lines",
                json!({"text": "1e-3\n0.5\n2e+3\n10\n-4 apples", "mode": "numeric"})
            )
            .await,
            "-4 apples\n1e-3\n0.5\n10\n2e+3"
        );
        assert_eq!(
            txt(
                &h,
                "text.sort_lines",
                json!({"text": "f10\nf2\nF1\n", "mode": "natural"})
            )
            .await,
            "F1\nf2\nf10\n"
        );
        assert_eq!(
            txt(
                &h,
                "text.sort_lines",
                json!({"text": "10\n9\nx\n-1", "mode": "numeric"})
            )
            .await,
            "-1\n9\n10\nx"
        );
        assert_eq!(
            txt(
                &h,
                "text.sort_lines",
                json!({"text": "b\na\nb", "mode": "alpha", "unique": true, "reverse": true})
            )
            .await,
            "b\na"
        );
        let shuffled = txt(
            &h,
            "text.sort_lines",
            json!({"text": "1\n2\n3", "mode": "random"}),
        )
        .await;
        let mut v: Vec<&str> = shuffled.lines().collect();
        v.sort();
        assert_eq!(v, ["1", "2", "3"]);
        let out = h
            .run(
                "text.dedupe_lines",
                json!({"text": "a\nB\nb \nA\nc", "ignore_case": true, "ignore_whitespace": true}),
            )
            .await
            .unwrap();
        assert_eq!(out.text.unwrap(), "a\nB\nc");
        assert_eq!(out.data["removed"], 2);
        let out = h
            .run(
                "text.dedupe_lines",
                json!({"text": "a\nb\na", "keep": "last"}),
            )
            .await
            .unwrap();
        assert_eq!(out.text.unwrap(), "b\na");
    }

    #[tokio::test]
    async fn trim_and_endings() {
        let h = h();
        assert_eq!(
            txt(
                &h,
                "text.trim",
                json!({"text": "  a   b \n\n\n c\t\td  \n"})
            )
            .await,
            "a b\n\nc d"
        );
        assert_eq!(
            txt(
                &h,
                "text.trim",
                json!({"text": "a\n\nb", "empty_lines": "remove"})
            )
            .await,
            "a\nb"
        );
        let out = h
            .run(
                "text.line_endings",
                json!({"text": "a\r\nb\nc", "to": "crlf"}),
            )
            .await
            .unwrap();
        assert_eq!(out.text.unwrap(), "a\r\nb\r\nc");
        assert_eq!(out.data["detected"], "mixed");
        let f = h.write("w.txt", b"x\r\ny\r\n");
        let out = h
            .run(
                "text.line_endings",
                json!({"file": f.to_str().unwrap(), "to": "lf"}),
            )
            .await
            .unwrap();
        assert_eq!(std::fs::read(&out.artifacts[0].path).unwrap(), b"x\ny\n");
        assert_eq!(out.data["detected"], "CRLF");
    }

    #[tokio::test]
    async fn replace_tools() {
        let h = h();
        let out = h.run("text.replace", json!({"text": "cat Cat concat cat.", "find": "cat", "replace": "dog", "case_sensitive": false, "whole_word": true})).await.unwrap();
        assert_eq!(out.text.unwrap(), "dog dog concat dog.");
        assert_eq!(out.data["replacements"], 3);
        assert_eq!(
            h.run("text.replace", json!({"text": "x", "find": ""}))
                .await
                .unwrap_err()
                .code(),
            "invalid_input"
        );
        let out = h.run("text.regex_replace", json!({"text": "john@example bob@test", "pattern": "(?P<u>\\w+)@(\\w+)", "replacement": "$2:${u}"})).await.unwrap();
        assert_eq!(out.text.unwrap(), "example:john test:bob");
        assert_eq!(out.data["matches"], 2);
        assert_eq!(
            txt(
                &h,
                "text.regex_replace",
                json!({"text": "A a", "pattern": "a", "replacement": "b", "flags": ["i"]})
            )
            .await,
            "b b"
        );
        assert_eq!(
            h.run(
                "text.regex_replace",
                json!({"text": "x", "pattern": "(unclosed"})
            )
            .await
            .unwrap_err()
            .code(),
            "invalid_input"
        );
    }

    #[tokio::test]
    async fn diff() {
        let h = h();
        let out = h
            .run(
                "text.diff",
                json!({"original": "the quick fox\nline2\n", "changed": "the slow fox\nline2\n"}),
            )
            .await
            .unwrap();
        let d = out.data["diff"].as_array().unwrap();
        assert!(d
            .iter()
            .any(|c| c["tag"] == "delete" && c["text"] == "quick"));
        assert!(d
            .iter()
            .any(|c| c["tag"] == "insert" && c["text"] == "slow"));
        assert!(out.text.unwrap().contains("-the quick fox"));
        let out = h
            .run(
                "text.diff",
                json!({"original": "same", "changed": "same", "granularity": "char"}),
            )
            .await
            .unwrap();
        assert_eq!(out.data["identical"], true);
    }

    #[tokio::test]
    async fn diff_similarity_is_short_and_units_are_named() {
        let h = h();
        for (g, unit) in [
            ("word", "tokens"),
            ("char", "characters"),
            ("line", "lines"),
        ] {
            let d = h
                .run(
                    "text.diff",
                    json!({"original": "abcdef", "changed": "abcxef", "granularity": g}),
                )
                .await
                .unwrap()
                .data;
            assert_eq!(d["unit"], unit);
            let sim = d["similarity"].to_string();
            assert!(sim.len() <= 5, "{g}: {sim}");
        }
        let d = h
            .run(
                "text.diff",
                json!({"original": "abcdef", "changed": "abcxef", "granularity": "char"}),
            )
            .await
            .unwrap()
            .data;
        assert_eq!(d["similarity"].to_string(), "0.833");
        // Whitespace runs are one comparison key but still count as characters.
        let d = h
            .run(
                "text.diff",
                json!({"original": "ab", "changed": "a\n\nb", "granularity": "char", "whitespace": "changes"}),
            )
            .await
            .unwrap()
            .data;
        assert_eq!(
            (d["insertions"].as_u64(), d["deletions"].as_u64()),
            (Some(2), Some(0))
        );
        for r in [0.0f32, 0.1, 0.333_333, 0.8333, 0.9995, 1.0] {
            let s = serde_json::to_string(&super::round3(r)).unwrap();
            assert!(s.len() <= 5, "{r}: {s}");
        }
    }

    #[tokio::test]
    async fn diff_whitespace_modes() {
        let h = h();
        let run = |a: &'static str, b: &'static str, g: &'static str, ws: &'static str| {
            let h = &h;
            async move {
                h.run(
                    "text.diff",
                    json!({"original": a, "changed": b, "granularity": g, "whitespace": ws}),
                )
                .await
                .unwrap()
                .data
            }
        };
        let changed_side = |d: &serde_json::Value| -> String {
            d["diff"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["tag"] != "delete")
                .map(|c| c["text"].as_str().unwrap())
                .collect()
        };
        let pairs = [
            ("hello  world", "hello world"),
            ("hello world ", "hello world"),
            ("a\tb\nc  \n", "a b\nc\n"),
        ];
        for g in ["word", "char", "line"] {
            for (a, b) in pairs {
                let exact = run(a, b, g, "exact").await;
                assert!(
                    exact["insertions"].as_u64().unwrap() + exact["deletions"].as_u64().unwrap()
                        > 0
                );
                assert!(exact["similarity"].as_f64().unwrap() < 1.0);
                for ws in ["changes", "all"] {
                    let d = run(a, b, g, ws).await;
                    assert_eq!(
                        (d["insertions"].as_u64(), d["deletions"].as_u64()),
                        (Some(0), Some(0)),
                        "{g} {ws} {a:?}"
                    );
                    assert_eq!(d["similarity"], 1.0, "{g} {ws} {a:?}");
                    assert!(d["diff"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|c| c["tag"] == "equal"));
                    assert_eq!(changed_side(&d), b);
                }
            }
        }
        // Whitespace added where there was none is a change under "changes" only.
        for g in ["word", "char"] {
            let d = run("helloworld", "hello world", g, "changes").await;
            assert!(d["insertions"].as_u64().unwrap() > 0, "{g}");
        }
        for g in ["word", "char"] {
            let d = run("helloworld", "hello world", g, "all").await;
            assert_eq!(
                (d["insertions"].as_u64(), d["deletions"].as_u64()),
                (Some(0), Some(0)),
                "{g}"
            );
            assert_eq!(d["similarity"], 1.0, "{g}");
            assert_eq!(changed_side(&d), "hello world");
        }
        let d = run("the quick  fox ", "the slow fox", "word", "all").await;
        assert_eq!(
            (d["insertions"].as_u64(), d["deletions"].as_u64()),
            (Some(1), Some(1))
        );
        assert_eq!(changed_side(&d), "the slow fox");
        // In-word insertions and deletions replace the whole word on both
        // sides, so each side of the diff still rebuilds its own text.
        let side = |d: &serde_json::Value, skip: &str| -> String {
            d["diff"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["tag"] != skip)
                .flat_map(|c| c["text"].as_str().unwrap().chars())
                .filter(|c| !c.is_whitespace())
                .collect()
        };
        let no_ws = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        for (a, b, ins, del) in [
            ("cat", "cats", 1, 1),
            ("cats", "cat", 1, 1),
            ("the cat sat", "the cats sat", 1, 1),
            ("the cats sat", "the at sat", 1, 1),
            ("foo bar", "foobaz", 1, 2),
            ("foobar", "fo obaz", 2, 1),
        ] {
            let d = run(a, b, "word", "all").await;
            assert_eq!(
                (d["insertions"].as_u64(), d["deletions"].as_u64()),
                (Some(ins), Some(del)),
                "{a:?} -> {b:?}"
            );
            assert_eq!(side(&d, "insert"), no_ws(a), "{a:?} -> {b:?}");
            assert_eq!(side(&d, "delete"), no_ws(b), "{a:?} -> {b:?}");
        }
        // Repeated words with shifted whitespace boundaries stay equal.
        for (a, b, ins, del) in [
            ("a aa", "aa a", 0, 0),
            ("ab a b", "a ba b", 0, 0),
            ("a aa x", "aa a y", 1, 1),
        ] {
            let d = run(a, b, "word", "all").await;
            assert_eq!(
                (d["insertions"].as_u64(), d["deletions"].as_u64()),
                (Some(ins), Some(del)),
                "{a:?} -> {b:?}"
            );
            assert_eq!(side(&d, "insert"), no_ws(a), "{a:?} -> {b:?}");
            assert_eq!(side(&d, "delete"), no_ws(b), "{a:?} -> {b:?}");
            if ins == 0 {
                assert_eq!(d["similarity"], 1.0, "{a:?} -> {b:?}");
                assert_eq!(changed_side(&d), b);
            }
        }
        // Each side of the diff keeps its own word order.
        for (a, b) in [("a a b", "ab b x"), ("b a a", "x b ba")] {
            let d = run(a, b, "word", "all").await;
            assert_eq!(side(&d, "insert"), no_ws(a), "{a:?} -> {b:?}");
            assert_eq!(side(&d, "delete"), no_ws(b), "{a:?} -> {b:?}");
        }
        // Deleted words keep their spacing in the rendered diff.
        let render = |d: &serde_json::Value| -> Vec<(String, String)> {
            d["diff"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    (
                        c["tag"].as_str().unwrap().to_string(),
                        c["text"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        };
        let chunks = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(t, s)| (t.to_string(), s.to_string()))
                .collect()
        };
        for (a, b, want) in [
            (
                "the cat sat",
                "the cats sat",
                &[
                    ("equal", "the "),
                    ("delete", "cat "),
                    ("insert", "cats"),
                    ("equal", " sat"),
                ][..],
            ),
            (
                "the cat sat",
                "the sat",
                &[("equal", "the "), ("delete", "cat "), ("equal", "sat")][..],
            ),
            (
                "the cat",
                "the",
                &[("equal", "the"), ("delete", " cat")][..],
            ),
        ] {
            let d = run(a, b, "word", "all").await;
            assert_eq!(render(&d), chunks(want), "{a:?} -> {b:?}");
        }
        // Real edits are still reported next to ignored whitespace.
        let d = run("the quick  fox ", "the slow fox", "word", "changes").await;
        assert_eq!(
            (d["insertions"].as_u64(), d["deletions"].as_u64()),
            (Some(1), Some(1))
        );
        let diff = d["diff"].as_array().unwrap();
        assert!(diff
            .iter()
            .any(|c| c["tag"] == "delete" && c["text"] == "quick"));
        assert!(diff
            .iter()
            .any(|c| c["tag"] == "insert" && c["text"] == "slow"));
        assert_eq!(changed_side(&d), "the slow fox");
    }

    #[tokio::test]
    async fn escapes() {
        let h = h();
        let e = |f: &'static str, m: &'static str, t: &'static str| json!({"format": f, "mode": m, "text": t});
        assert_eq!(
            txt(&h, "text.escape", e("json", "escape", "a\"b\n")).await,
            "a\\\"b\\n"
        );
        assert_eq!(
            txt(&h, "text.escape", e("json", "unescape", "a\\\"b\\n\\u00e9")).await,
            "a\"b\né"
        );
        assert_eq!(
            txt(&h, "text.escape", e("html", "escape", "<a href='x'>")).await,
            "&lt;a href=&#39;x&#39;&gt;"
        );
        assert_eq!(
            txt(
                &h,
                "text.escape",
                e("html", "unescape", "&lt;&eacute;&#x41;")
            )
            .await,
            "<éA"
        );
        assert_eq!(
            txt(&h, "text.escape", e("shell", "escape", "it's")).await,
            "'it'\\''s'"
        );
        assert_eq!(
            txt(&h, "text.escape", e("sql", "escape", "O'Brien")).await,
            "O''Brien"
        );
        assert_eq!(
            txt(&h, "text.escape", e("url", "escape", "a b&c")).await,
            "a%20b%26c"
        );
        assert_eq!(
            txt(&h, "text.escape", e("regex", "escape", "a.b*")).await,
            "a\\.b\\*"
        );
        assert_eq!(
            txt(&h, "text.escape", e("csv", "escape", "a,b")).await,
            "\"a,b\""
        );
        assert_eq!(
            h.run("text.escape", e("json", "unescape", "bad \\q"))
                .await
                .unwrap_err()
                .code(),
            "invalid_input"
        );
        assert_eq!(
            h.run("text.escape", e("xml", "unescape", "&bogus;"))
                .await
                .unwrap_err()
                .code(),
            "invalid_input"
        );
    }
}

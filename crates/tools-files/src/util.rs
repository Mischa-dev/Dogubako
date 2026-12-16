//! Shared helpers: directory walking, hashing, formatting.

use dogubako_core::prelude::*;
use std::io::Read;
use std::path::Path;
use std::time::SystemTime;

// ---------------------------------------------------------------------------
// Directory walking

pub struct WalkOpts {
    pub max_entries: u64,
    pub follow_symlinks: bool,
    pub skip_hidden: bool,
    /// When the entry cap is hit: `true` stops quietly (sets `truncated`),
    /// `false` fails with a limit error.
    pub truncate_ok: bool,
}

impl WalkOpts {
    pub fn from_params(p: &Params) -> Self {
        WalkOpts {
            max_entries: p.int_or("max_entries", 1_000_000).max(1) as u64,
            follow_symlinks: p.bool("follow_symlinks"),
            skip_hidden: p.bool("skip_hidden"),
            truncate_ok: false,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct WalkStats {
    pub entries: u64,
    pub errors: u64,
    #[cfg(not(target_os = "wasi"))]
    pub skipped_links: u64,
    pub truncated: bool,
}

impl WalkStats {
    pub fn warnings(&self) -> Vec<String> {
        let mut w = vec![];
        if self.errors > 0 {
            w.push(format!(
                "{} entries could not be read (permissions or I/O errors) and were skipped",
                self.errors
            ));
        }
        if self.truncated {
            w.push(format!(
                "stopped after {} entries (raise 'max_entries' to scan more)",
                self.entries
            ));
        }
        w
    }
}

/// Standard walker parameters for host-directory tools.
pub fn walk_params() -> Vec<ParamSpec> {
    vec![
        ParamSpec::boolean("skip_hidden")
            .label("Skip hidden files and folders")
            .advanced(),
        ParamSpec::boolean("follow_symlinks")
            .label("Follow symbolic links")
            .describe("Off by default; links leaving the allowed folders are never followed")
            .advanced(),
        ParamSpec::integer("max_entries")
            .label("Maximum entries to scan")
            .range(1.0, 100_000_000.0)
            .default_int(1_000_000)
            .advanced(),
    ]
}

fn is_hidden(e: &walkdir::DirEntry) -> bool {
    e.depth() > 0 && e.file_name().to_string_lossy().starts_with('.')
}

/// Walk `root` without following symlinks (unless asked, and then only to
/// targets the filesystem policy allows), honoring cancellation, the entry
/// cap, and reporting progress. The callback sees every entry except the
/// root itself; symlinks are reported only when not followed.
pub fn walk(
    ctx: &ToolContext,
    root: &Path,
    opts: &WalkOpts,
    mut f: impl FnMut(&walkdir::DirEntry) -> ToolResult<()>,
) -> ToolResult<WalkStats> {
    #[cfg(target_os = "wasi")]
    if opts.follow_symlinks {
        return Err(ToolError::invalid(
            "follow_symlinks",
            "The browser folder picker does not expose symbolic links",
        ));
    }
    let mut stats = WalkStats::default();
    let mut it = walkdir::WalkDir::new(root)
        .follow_links(opts.follow_symlinks)
        .into_iter();
    loop {
        let entry = match it.next() {
            None => break,
            Some(Err(_)) => {
                stats.errors += 1;
                continue;
            }
            Some(Ok(e)) => e,
        };
        if entry.depth() == 0 {
            continue;
        }
        if opts.skip_hidden && is_hidden(&entry) {
            if entry.file_type().is_dir() {
                it.skip_current_dir();
            }
            continue;
        }
        #[cfg(not(target_os = "wasi"))]
        if opts.follow_symlinks
            && entry.path_is_symlink()
            && ctx.fs_policy().check("path", entry.path()).is_err()
        {
            stats.skipped_links += 1;
            if entry.file_type().is_dir() {
                it.skip_current_dir();
            }
            continue;
        }
        stats.entries += 1;
        if stats.entries > opts.max_entries {
            if opts.truncate_ok {
                stats.entries -= 1;
                stats.truncated = true;
                break;
            }
            return Err(ToolError::limit(format!(
                "more than {} entries; raise 'max_entries' or choose a smaller folder",
                opts.max_entries
            )));
        }
        if stats.entries % 2048 == 0 {
            ctx.check_cancelled()?;
            ctx.message(format!("Scanned {} entries…", stats.entries));
        }
        f(&entry)?;
    }
    Ok(stats)
}

/// Path relative to `root`, with `/` separators.
pub fn rel(root: &Path, p: &Path) -> String {
    let r = p.strip_prefix(root).unwrap_or(p);
    r.components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn fmt_time(t: SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Local> = t.into();
    dt.format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn fmt_time_utc(t: SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Utc> = t.into();
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn table(columns: &[&str], rows: Vec<Value>) -> Value {
    json!({"columns": columns, "rows": rows})
}

// ---------------------------------------------------------------------------
// Hashing

pub const ALGOS: &[(&str, &str)] = &[
    ("md5", "MD5"),
    ("sha1", "SHA-1"),
    ("sha224", "SHA-224"),
    ("sha256", "SHA-256"),
    ("sha384", "SHA-384"),
    ("sha512", "SHA-512"),
    ("sha512_256", "SHA-512/256"),
    ("sha3-224", "SHA3-224"),
    ("sha3-256", "SHA3-256"),
    ("sha3-384", "SHA3-384"),
    ("sha3-512", "SHA3-512"),
    ("keccak256", "Keccak-256 (Ethereum)"),
    ("blake2b", "BLAKE2b-512"),
    ("blake2s", "BLAKE2s-256"),
    ("blake3", "BLAKE3"),
    ("crc32", "CRC32"),
    ("xxh3", "XXH3-64"),
];

/// A running digest; [`Hasher::finish`] gives its bytes (CRC32 and XXH3
/// big-endian, as their hex is usually written).
pub struct Hasher(Inner);

enum Inner {
    Digest(Box<dyn sha2::digest::DynDigest + Send>),
    Blake3(Box<blake3::Hasher>),
    Crc32(crc32fast::Hasher),
    Xxh3(Box<xxhash_rust::xxh3::Xxh3>),
}

impl Hasher {
    /// `algo` is an [`ALGOS`] id (`sha3_256` is accepted for `sha3-256`).
    pub fn new(algo: &str) -> Option<Hasher> {
        use sha2::Digest;
        fn d<D: sha2::digest::DynDigest + Send + 'static>(h: D) -> Inner {
            Inner::Digest(Box::new(h))
        }
        Some(Hasher(
            match algo.to_lowercase().replace(['_', '/'], "-").as_str() {
                "md5" => d(md5::Md5::new()),
                "sha1" => d(sha1::Sha1::new()),
                "sha224" => d(sha2::Sha224::new()),
                "sha256" => d(sha2::Sha256::new()),
                "sha384" => d(sha2::Sha384::new()),
                "sha512" => d(sha2::Sha512::new()),
                "sha512-256" => d(sha2::Sha512_256::new()),
                "sha3-224" => d(sha3::Sha3_224::new()),
                "sha3-256" => d(sha3::Sha3_256::new()),
                "sha3-384" => d(sha3::Sha3_384::new()),
                "sha3-512" => d(sha3::Sha3_512::new()),
                "keccak256" => d(sha3::Keccak256::new()),
                "blake2b" => d(blake2::Blake2b512::new()),
                "blake2s" => d(blake2::Blake2s256::new()),
                "blake3" => Inner::Blake3(Box::new(blake3::Hasher::new())),
                "crc32" => Inner::Crc32(crc32fast::Hasher::new()),
                "xxh3" => Inner::Xxh3(Box::new(xxhash_rust::xxh3::Xxh3::new())),
                _ => return None,
            },
        ))
    }

    pub fn update(&mut self, b: &[u8]) {
        match &mut self.0 {
            Inner::Digest(h) => h.update(b),
            Inner::Blake3(h) => {
                h.update(b);
            }
            Inner::Crc32(h) => h.update(b),
            Inner::Xxh3(h) => h.update(b),
        }
    }

    pub fn finish(self) -> Vec<u8> {
        match self.0 {
            Inner::Digest(h) => h.finalize().to_vec(),
            Inner::Blake3(h) => h.finalize().as_bytes().to_vec(),
            Inner::Crc32(h) => h.finalize().to_be_bytes().to_vec(),
            Inner::Xxh3(h) => h.digest().to_be_bytes().to_vec(),
        }
    }
}

/// Hash a reader with several algorithms in one pass (lowercase hex).
pub fn hash_reader(
    ctx: &ToolContext,
    r: impl Read,
    algos: &[String],
    on_bytes: impl FnMut(u64),
) -> ToolResult<Vec<String>> {
    Ok(digest_reader(ctx, r, algos, on_bytes)?
        .into_iter()
        .map(hex::encode)
        .collect())
}

/// Hash a reader with several algorithms in one pass (raw digests).
pub fn digest_reader(
    ctx: &ToolContext,
    mut r: impl Read,
    algos: &[String],
    mut on_bytes: impl FnMut(u64),
) -> ToolResult<Vec<Vec<u8>>> {
    let mut hs: Vec<Hasher> = algos
        .iter()
        .map(|a| {
            Hasher::new(a)
                .ok_or_else(|| ToolError::invalid("algorithms", format!("unknown algorithm '{a}'")))
        })
        .collect::<ToolResult<_>>()?;
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for h in hs.iter_mut() {
            h.update(&buf[..n]);
        }
        total += n as u64;
        on_bytes(total);
        ctx.check_cancelled()?;
    }
    Ok(hs.into_iter().map(Hasher::finish).collect())
}

pub fn hash_file(ctx: &ToolContext, path: &Path, algos: &[String]) -> ToolResult<Vec<String>> {
    let f = std::fs::File::open(path)?;
    hash_reader(ctx, f, algos, |_| {})
}

pub fn blake3_file(ctx: &ToolContext, path: &Path) -> ToolResult<String> {
    Ok(hash_file(ctx, path, &["blake3".to_string()])?.remove(0))
}

/// Candidate algorithms for a hex digest of the given length.
pub fn algos_for_len(len: usize) -> &'static [&'static str] {
    match len {
        8 => &["crc32"],
        16 => &["xxh3"],
        32 => &["md5"],
        40 => &["sha1"],
        56 => &["sha224", "sha3-224"],
        64 => &[
            "sha256",
            "blake3",
            "sha3-256",
            "sha512_256",
            "blake2s",
            "keccak256",
        ],
        96 => &["sha384", "sha3-384"],
        128 => &["sha512", "sha3-512", "blake2b"],
        _ => &[],
    }
}

/// Sniff whether a byte prefix looks like text (no NULs, mostly printable).
pub fn looks_binary(b: &[u8]) -> bool {
    if b.contains(&0) {
        return true;
    }
    if std::str::from_utf8(b).is_ok() {
        return false;
    }
    let ctrl = b
        .iter()
        .filter(|&&c| c < 0x09 || (0x0E..0x20).contains(&c))
        .count();
    ctrl * 10 > b.len()
}

pub fn read_prefix(path: &Path, n: usize) -> std::io::Result<Vec<u8>> {
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        let k = f.read(&mut buf[got..])?;
        if k == 0 {
            break;
        }
        got += k;
    }
    buf.truncate(got);
    Ok(buf)
}

/// Host path param that must be a directory.
pub fn dir_param(name: &str, label: &str) -> ParamSpec {
    ParamSpec::path(name, PathKind::Dir)
        .label(label)
        .required()
        .primary()
}

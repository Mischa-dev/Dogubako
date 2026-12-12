//! Shared helpers for the network tools.

use dogubako_core::prelude::*;

#[cfg(not(target_os = "wasi"))]
mod network;
#[cfg(not(target_os = "wasi"))]
pub use network::*;

/// Colon-separated upper-case hex (fingerprint style).
pub fn colon_hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

pub fn sha256(b: &[u8]) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::digest(b).to_vec()
}

pub fn sha1(b: &[u8]) -> Vec<u8> {
    use sha1::Digest;
    sha1::Sha1::digest(b).to_vec()
}

pub fn b64(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(b)
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(clean.as_bytes())
        .ok()
}

/// Build a `data.table` value.
pub fn table(columns: &[&str], rows: Vec<Vec<Value>>) -> Value {
    json!({ "columns": columns, "rows": rows })
}

/// One PEM block.
pub struct PemBlock {
    pub label: String,
    pub headers: Vec<(String, String)>,
    pub der: Vec<u8>,
}

/// Lenient PEM parser: returns all well-formed blocks.
pub fn parse_pem(text: &str) -> Vec<PemBlock> {
    let mut out = vec![];
    let mut lines = text.lines().map(|l| l.trim());
    while let Some(line) = lines.next() {
        let Some(label) = line
            .strip_prefix("-----BEGIN ")
            .and_then(|l| l.strip_suffix("-----"))
        else {
            continue;
        };
        let label = label.to_string();
        let end = format!("-----END {label}-----");
        let mut headers = vec![];
        let mut body = String::new();
        let mut closed = false;
        for l in lines.by_ref() {
            if l == end {
                closed = true;
                break;
            }
            if body.is_empty() && l.contains(':') {
                if let Some((k, v)) = l.split_once(':') {
                    headers.push((k.trim().to_string(), v.trim().to_string()));
                    continue;
                }
            }
            body.push_str(l);
        }
        if !closed {
            break;
        }
        if let Some(der) = b64_decode(&body) {
            out.push(PemBlock {
                label,
                headers,
                der,
            });
        }
    }
    out
}

pub fn pem_encode(label: &str, der: &[u8]) -> String {
    let b = b64(der);
    let mut s = format!("-----BEGIN {label}-----\n");
    for chunk in b.as_bytes().chunks(64) {
        s.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        s.push('\n');
    }
    s.push_str(&format!("-----END {label}-----\n"));
    s
}

// ---------------------------------------------------------------------------
// Minimal DER reader/writer (for key structures x509-parser doesn't cover).

pub struct Tlv<'a> {
    pub tag: u8,
    pub content: &'a [u8],
}

/// Parse one TLV; returns it and the remaining input.
pub fn der_read(input: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    let (&tag, rest) = input.split_first()?;
    if tag & 0x1f == 0x1f {
        return None; // high tag numbers not needed here
    }
    let (&l0, rest) = rest.split_first()?;
    let (len, rest) = if l0 < 0x80 {
        (l0 as usize, rest)
    } else {
        let n = (l0 & 0x7f) as usize;
        if n == 0 || n > 4 || rest.len() < n {
            return None;
        }
        let mut len = 0usize;
        for b in &rest[..n] {
            len = (len << 8) | *b as usize;
        }
        (len, &rest[n..])
    };
    if rest.len() < len {
        return None;
    }
    Some((
        Tlv {
            tag,
            content: &rest[..len],
        },
        &rest[len..],
    ))
}

/// All TLVs inside a constructed value.
pub fn der_children(content: &[u8]) -> Option<Vec<Tlv<'_>>> {
    let mut out = vec![];
    let mut cur = content;
    while !cur.is_empty() {
        let (t, rest) = der_read(cur)?;
        out.push(t);
        cur = rest;
    }
    Some(out)
}

pub fn der_write(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let len = content.len();
    if len < 0x80 {
        out.push(len as u8);
    } else {
        let bytes: Vec<u8> = len
            .to_be_bytes()
            .iter()
            .copied()
            .skip_while(|b| *b == 0)
            .collect();
        out.push(0x80 | bytes.len() as u8);
        out.extend(bytes);
    }
    out.extend_from_slice(content);
    out
}

pub fn der_seq(parts: &[Vec<u8>]) -> Vec<u8> {
    der_write(0x30, &parts.concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_port_split() {
        assert_eq!(
            split_host_port("example.com", 443).unwrap(),
            ("example.com".into(), 443)
        );
        assert_eq!(
            split_host_port("example.com:8443", 443).unwrap(),
            ("example.com".into(), 8443)
        );
        assert_eq!(
            split_host_port("[::1]:22", 443).unwrap(),
            ("::1".into(), 22)
        );
        assert_eq!(split_host_port("::1", 443).unwrap(), ("::1".into(), 443));
        assert_eq!(
            split_host_port("https://a.b/c", 1).unwrap(),
            ("a.b".into(), 443)
        );
        assert!(split_host_port("a:b", 1).is_err());
    }

    #[test]
    fn der_roundtrip() {
        let big = vec![7u8; 300];
        let enc = der_write(0x04, &big);
        let (t, rest) = der_read(&enc).unwrap();
        assert_eq!(t.tag, 0x04);
        assert_eq!(t.content.len(), 300);
        assert!(rest.is_empty());
    }
}

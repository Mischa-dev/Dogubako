//! Our own PDF writer: compact files with objects packed into compressed
//! object streams and a compressed cross-reference stream, encrypted ones
//! included (lopdf writes encrypted files without object streams).

use dogubako_core::prelude::*;
use flate2::{write::ZlibEncoder, Compression};
use lopdf::{Dictionary, Document, EncryptionState, Object, ObjectId, Stream, StringFormat};
use std::collections::HashMap;
use std::io::Write;

/// Serialize `doc` compactly, encrypting it with `encryption` when given.
/// Objects are renumbered 1..n in their current order.
pub fn write_compact(
    mut doc: Document,
    encryption: Option<&EncryptionState>,
) -> ToolResult<Vec<u8>> {
    doc.compress();
    doc.trailer.remove(b"Encrypt");
    let mut encrypt_id = None;
    if let Some(state) = encryption {
        crate::assemble::ensure_id(&mut doc);
        let mut enc = state.encode().ctx("encrypting PDF")?;
        crate::assemble::complete_encrypt(&mut enc);
        encrypt_id = Some(doc.add_object(Object::Dictionary(enc)));
        doc.trailer
            .set("Encrypt", Object::Reference(encrypt_id.unwrap()));
    }
    // New numbers in id order; object streams get numbers after the objects.
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    let renum: HashMap<ObjectId, u32> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, i as u32 + 1))
        .collect();
    fn fix(o: &mut Object, map: &HashMap<ObjectId, u32>) {
        match o {
            Object::Reference(id) => match map.get(id) {
                Some(n) => *id = (*n, 0),
                None => *o = Object::Null,
            },
            Object::Array(a) => a.iter_mut().for_each(|x| fix(x, map)),
            Object::Dictionary(d) => d.iter_mut().for_each(|(_, x)| fix(x, map)),
            Object::Stream(s) => s.dict.iter_mut().for_each(|(_, x)| fix(x, map)),
            _ => {}
        }
    }
    let compressible =
        |id: &ObjectId, o: &Object| !matches!(o, Object::Stream(_)) && Some(*id) != encrypt_id;
    let mut packed: Vec<Vec<u32>> = vec![];
    let mut loose: Vec<u32> = vec![];
    let mut current = vec![];
    for id in &ids {
        let n = renum[id];
        if compressible(id, &doc.objects[id]) {
            current.push(n);
            if current.len() == OBJECTS_PER_STREAM {
                packed.push(std::mem::take(&mut current));
            }
        } else {
            loose.push(n);
        }
    }
    if current.len() > 1 {
        packed.push(current);
    } else {
        loose.extend(current);
    }
    let mut objects: HashMap<u32, Object> = HashMap::with_capacity(ids.len());
    for id in &ids {
        let mut o = doc.objects.remove(id).unwrap_or(Object::Null);
        fix(&mut o, &renum);
        objects.insert(renum[id], o);
    }
    let encrypt_num = encrypt_id.map(|id| renum[&id]);
    let encrypt = |num: u32, o: &mut Object| -> ToolResult<()> {
        if let (Some(state), false) = (encryption, Some(num) == encrypt_num) {
            lopdf::encryption::encrypt_object(state, (num, 0), o).ctx("encrypting PDF")?;
        }
        if let Object::Stream(s) = o {
            let n = s.content.len() as i64;
            s.dict.set("Length", Object::Integer(n));
        }
        Ok(())
    };

    let version = match doc.version.as_str() {
        "" | "1.0" | "1.1" | "1.2" | "1.3" | "1.4" => "1.5".to_string(),
        v => v.to_string(),
    };
    let mut out = header_bytes(&format!("%PDF-{version}\n%\u{bf}\u{f7}\u{a2}\u{fe}\n"));
    // xref entries: number -> (type, field 2, field 3)
    let mut xref: HashMap<u32, (u8, u64, u64)> = HashMap::new();
    loose.sort_unstable();
    for num in loose {
        let mut o = objects.remove(&num).unwrap_or(Object::Null);
        encrypt(num, &mut o)?;
        xref.insert(num, (1, out.len() as u64, 0));
        write_indirect(&mut out, num, &o);
    }
    let mut next = ids.len() as u32 + 1;
    for members in &packed {
        let snum = next;
        next += 1;
        let mut header = String::new();
        let mut data = Vec::new();
        for (i, m) in members.iter().enumerate() {
            header.push_str(&format!("{m} {} ", data.len()));
            write_object(&mut data, &objects[m]);
            data.push(b'\n');
            xref.insert(*m, (2, snum as u64, i as u64));
        }
        let first = header.len();
        let mut content = header.into_bytes();
        content.extend_from_slice(&data);
        let mut dict = Dictionary::new();
        dict.set("Type", Object::Name(b"ObjStm".to_vec()));
        dict.set("N", Object::Integer(members.len() as i64));
        dict.set("First", Object::Integer(first as i64));
        dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        let mut o = Object::Stream(Stream::new(dict, zlib(&content)?).with_compression(false));
        encrypt(snum, &mut o)?;
        xref.insert(snum, (1, out.len() as u64, 0));
        write_indirect(&mut out, snum, &o);
    }
    // The cross-reference stream.
    let xnum = next;
    let size = xnum + 1;
    let xoff = out.len() as u64;
    xref.insert(xnum, (1, xoff, 0));
    let w2 = (1..=8).find(|b| xoff < 1u64 << (8 * b)).unwrap_or(8);
    let mut rows = Vec::with_capacity(size as usize * (w2 + 3));
    for num in 0..size {
        let (t, a, b) = if num == 0 {
            (0, 0, 0xFFFF)
        } else {
            xref.get(&num).copied().unwrap_or((0, 0, 0))
        };
        rows.push(t);
        rows.extend_from_slice(&a.to_be_bytes()[8 - w2..]);
        rows.extend_from_slice(&(b as u16).to_be_bytes());
    }
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"XRef".to_vec()));
    d.set("Size", Object::Integer(size as i64));
    d.set(
        "W",
        Object::Array(vec![
            Object::Integer(1),
            Object::Integer(w2 as i64),
            Object::Integer(2),
        ]),
    );
    d.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    // PNG "Up" prediction: rows differ little from the one above.
    let width = w2 + 3;
    let mut parms = Dictionary::new();
    parms.set("Predictor", Object::Integer(12));
    parms.set("Columns", Object::Integer(width as i64));
    d.set("DecodeParms", Object::Dictionary(parms));
    let mut predicted = Vec::with_capacity(rows.len() + rows.len() / width);
    for (i, row) in rows.chunks(width).enumerate() {
        predicted.push(2);
        for (j, b) in row.iter().enumerate() {
            let above = if i == 0 { 0 } else { rows[(i - 1) * width + j] };
            predicted.push(b.wrapping_sub(above));
        }
    }
    let rows = predicted;
    for key in [&b"Root"[..], b"Info", b"ID", b"Encrypt"] {
        if let Ok(v) = doc.trailer.get(key) {
            let mut v = v.clone();
            fix(&mut v, &renum);
            if !matches!(v, Object::Null) {
                d.set(key.to_vec(), v);
            }
        }
    }
    let x = Object::Stream(Stream::new(d, zlib(&rows)?).with_compression(false));
    write_indirect(&mut out, xnum, &x);
    out.extend_from_slice(format!("startxref\n{xoff}\n%%EOF\n").as_bytes());
    Ok(out)
}

/// `num 0 obj … endobj` with a newline after.
pub(crate) fn write_indirect(out: &mut Vec<u8>, num: u32, o: &Object) {
    out.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
    write_object(out, o);
    out.extend_from_slice(b"\nendobj\n");
}

/// Objects per object stream, as qpdf.
pub(crate) const OBJECTS_PER_STREAM: usize = 100;

pub(crate) fn zlib(data: &[u8]) -> ToolResult<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::with_capacity(data.len() / 2), Compression::best());
    z.write_all(data)?;
    Ok(z.finish()?)
}

/// The header's binary marker must be raw bytes, not UTF-8.
pub(crate) fn header_bytes(s: &str) -> Vec<u8> {
    s.chars().map(|c| c as u32 as u8).collect()
}

/// Serialize one PDF object.
pub(crate) fn write_object(out: &mut Vec<u8>, o: &Object) {
    match o {
        Object::Null => out.extend_from_slice(b"null"),
        Object::Boolean(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Object::Integer(i) => out.extend_from_slice(i.to_string().as_bytes()),
        Object::Real(r) => {
            let r = if r.is_finite() { *r } else { 0.0 };
            out.extend_from_slice(format!("{r}").as_bytes());
        }
        Object::Name(n) => write_name(out, n),
        Object::String(s, StringFormat::Hexadecimal) => {
            out.push(b'<');
            for b in s {
                out.extend_from_slice(format!("{b:02X}").as_bytes());
            }
            out.push(b'>');
        }
        Object::String(s, StringFormat::Literal) => {
            out.push(b'(');
            for &b in s {
                match b {
                    b'(' | b')' | b'\\' => {
                        out.push(b'\\');
                        out.push(b);
                    }
                    b'\r' => out.extend_from_slice(b"\\r"),
                    _ => out.push(b),
                }
            }
            out.push(b')');
        }
        Object::Array(a) => {
            out.push(b'[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                write_object(out, x);
            }
            out.push(b']');
        }
        Object::Dictionary(d) => write_dict(out, d),
        Object::Stream(s) => {
            write_dict(out, &s.dict);
            out.extend_from_slice(b"\nstream\n");
            out.extend_from_slice(&s.content);
            out.extend_from_slice(b"\nendstream");
        }
        Object::Reference((n, g)) => out.extend_from_slice(format!("{n} {g} R").as_bytes()),
    }
}

pub(crate) fn write_dict(out: &mut Vec<u8>, d: &Dictionary) {
    out.extend_from_slice(b"<<");
    for (k, v) in d.iter() {
        write_name(out, k);
        out.push(b' ');
        write_object(out, v);
    }
    out.extend_from_slice(b">>");
}

pub(crate) fn write_name(out: &mut Vec<u8>, n: &[u8]) {
    out.push(b'/');
    for &b in n {
        if b" \t\n\r\x0C()<>[]{}/%#".contains(&b) || !(33..=126).contains(&b) {
            out.extend_from_slice(format!("#{b:02X}").as_bytes());
        } else {
            out.push(b);
        }
    }
}

//! Lossless PDF optimization on our own code (formerly qpdf's
//! `--object-streams=generate --recompress-flate --compression-level=9
//! --remove-unreferenced-resources=yes`), plus merging identical streams.

use crate::appearance::{tokenize, Tok};
use flate2::{write::ZlibEncoder, Compression};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::Write;

/// Rewrite `doc` losslessly so it saves smaller. Saving with
/// `assemble::save` then packs objects into compressed object streams.
pub fn optimize(doc: &mut Document) {
    remove_unreferenced_resources(doc);
    crate::assemble::prune(doc);
    recompress(doc);
    merge_identical_streams(doc);
    crate::assemble::prune(doc);
}

fn zlib9(data: &[u8]) -> Option<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::with_capacity(data.len() / 2), Compression::best());
    z.write_all(data).ok()?;
    z.finish().ok()
}

fn is_plain_flate(d: &Dictionary) -> bool {
    match d.get(b"Filter") {
        Ok(Object::Name(n)) => n == b"FlateDecode",
        Ok(Object::Array(a)) => a.len() == 1 && a[0].as_name().ok() == Some(b"FlateDecode"),
        _ => false,
    }
}

/// Recompress Flate streams at the highest level (keeping whichever is
/// smaller) and compress streams that have no filter.
fn recompress(doc: &mut Document) -> usize {
    const LIMIT: usize = 256 * 1024 * 1024;
    let mut n = 0;
    for o in doc.objects.values_mut() {
        let Object::Stream(s) = o else { continue };
        if s.dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Metadata") {
            continue;
        }
        if !s.dict.has(b"Filter") {
            if let Some(z) = zlib9(&s.content) {
                if z.len() + 19 < s.content.len() {
                    s.dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
                    s.set_content(z);
                    n += 1;
                }
            }
            continue;
        }
        if !is_plain_flate(&s.dict) {
            continue;
        }
        let Ok(raw) = s.decompressed_content_with_limit(LIMIT) else {
            continue;
        };
        if let Some(z) = zlib9(&raw) {
            if z.len() < s.content.len() {
                s.dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
                s.dict.remove(b"DecodeParms");
                s.set_content(z);
                n += 1;
            }
        }
    }
    n
}

fn refs_into(o: &mut Object, map: &HashMap<ObjectId, ObjectId>) {
    match o {
        Object::Reference(id) => {
            if let Some(n) = map.get(id) {
                *id = *n;
            }
        }
        Object::Array(a) => a.iter_mut().for_each(|x| refs_into(x, map)),
        Object::Dictionary(d) => d.iter_mut().for_each(|(_, x)| refs_into(x, map)),
        Object::Stream(s) => s.dict.iter_mut().for_each(|(_, x)| refs_into(x, map)),
        _ => {}
    }
}

/// Point every reference to a byte-identical stream at one copy (fonts and
/// images repeated across merged documents, for instance).
fn merge_identical_streams(doc: &mut Document) -> usize {
    let mut seen: HashMap<u64, Vec<ObjectId>> = HashMap::new();
    let mut map: HashMap<ObjectId, ObjectId> = HashMap::new();
    let key = |o: &Object| -> Option<(u64, Vec<u8>)> {
        let Object::Stream(s) = o else { return None };
        let mut d = s.dict.clone();
        d.remove(b"Length");
        let mut bytes = format!("{:?}", d).into_bytes();
        bytes.push(0);
        bytes.extend_from_slice(&s.content);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut h);
        Some((h.finish(), bytes))
    };
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    let mut cache: HashMap<ObjectId, Vec<u8>> = HashMap::new();
    for id in ids {
        let Some((h, bytes)) = doc.objects.get(&id).and_then(key) else {
            continue;
        };
        let bucket = seen.entry(h).or_default();
        if let Some(first) = bucket.iter().find(|o| cache.get(o) == Some(&bytes)) {
            map.insert(id, *first);
        } else {
            bucket.push(id);
            cache.insert(id, bytes);
        }
    }
    if map.is_empty() {
        return 0;
    }
    for o in doc.objects.values_mut() {
        refs_into(o, &map);
    }
    doc.trailer.iter_mut().for_each(|(_, o)| refs_into(o, &map));
    map.len()
}

const RESOURCE_KINDS: [&[u8]; 7] = [
    b"Font",
    b"XObject",
    b"ExtGState",
    b"Pattern",
    b"Shading",
    b"ColorSpace",
    b"Properties",
];

/// Drop page resources that the page's content never names. A page whose
/// content cannot be read keeps everything.
fn remove_unreferenced_resources(doc: &mut Document) -> usize {
    let mut removed = 0;
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    for page in pages {
        let Some(names) = content_names(doc, page) else {
            continue;
        };
        let Some(res) = inherited(doc, page, b"Resources") else {
            continue;
        };
        let Some(mut res) = deref(doc, &res).and_then(|r| r.as_dict().ok().cloned()) else {
            continue;
        };
        let mut changed = 0;
        for kind in RESOURCE_KINDS {
            let Some(sub) = res
                .get(kind)
                .ok()
                .and_then(|s| deref(doc, s))
                .and_then(|s| s.as_dict().ok().cloned())
            else {
                continue;
            };
            let mut kept = Dictionary::new();
            for (k, v) in sub.iter() {
                if names.contains(k.as_slice()) {
                    kept.set(k.clone(), v.clone());
                } else {
                    changed += 1;
                }
            }
            if kept.len() != sub.len() {
                res.set(kind.to_vec(), Object::Dictionary(kept));
            }
        }
        if changed > 0 {
            removed += changed;
            if let Ok(p) = doc.get_dictionary_mut(page) {
                p.set("Resources", Object::Dictionary(res));
            }
        }
    }
    removed
}

fn deref(doc: &Document, o: &Object) -> Option<Object> {
    match o {
        Object::Reference(id) => doc.objects.get(id).cloned(),
        o => Some(o.clone()),
    }
}

fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut id = page;
    for _ in 0..64 {
        let d = doc.get_dictionary(id).ok()?;
        if let Ok(v) = d.get(key) {
            return Some(v.clone());
        }
        id = d.get(b"Parent").and_then(Object::as_reference).ok()?;
    }
    None
}

/// Every name the page's content streams use, or None when one of them
/// cannot be decoded.
fn content_names(doc: &Document, page: ObjectId) -> Option<HashSet<Vec<u8>>> {
    let contents = doc
        .get_dictionary(page)
        .ok()?
        .get(b"Contents")
        .ok()?
        .clone();
    let streams: Vec<Object> = match deref(doc, &contents)? {
        Object::Array(a) => a,
        s @ Object::Stream(_) => vec![s],
        _ => return None,
    };
    let mut names = HashSet::new();
    for s in streams {
        let Object::Stream(s) = deref(doc, &s)? else {
            return None;
        };
        let data = if s.dict.has(b"Filter") {
            s.decompressed_content_with_limit(256 * 1024 * 1024).ok()?
        } else {
            s.content.clone()
        };
        for (kind, raw) in tokenize(&data) {
            if kind == Tok::Name {
                names.insert(raw[1..].to_vec());
            }
        }
    }
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Stream};

    #[test]
    fn drops_unused_resources_and_merges_duplicates() {
        let mut doc = Document::with_version("1.7");
        let pages = doc.new_object_id();
        let font = doc.add_object(
            dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"},
        );
        let unused = doc.add_object(
            dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier"},
        );
        let mut kids = vec![];
        for _ in 0..2 {
            let c = doc.add_object(Stream::new(
                dictionary! {},
                b"BT /F1 12 Tf (x) Tj ET".to_vec(),
            ));
            kids.push(Object::Reference(doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => pages, "Contents" => c,
                "Resources" => dictionary! {"Font" => dictionary! {"F1" => font, "F2" => unused}},
            })));
        }
        doc.objects.insert(
            pages,
            Object::Dictionary(
                dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => 2,
                "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()]},
            ),
        );
        let cat = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
        doc.trailer.set("Root", cat);
        assert_eq!(remove_unreferenced_resources(&mut doc), 2);
        assert_eq!(merge_identical_streams(&mut doc), 1);
        optimize(&mut doc);
        assert!(!doc.objects.contains_key(&unused));
        let contents: HashSet<ObjectId> = doc
            .get_pages()
            .values()
            .map(|p| {
                doc.get_dictionary(*p)
                    .unwrap()
                    .get(b"Contents")
                    .unwrap()
                    .as_reference()
                    .unwrap()
            })
            .collect();
        assert_eq!(contents.len(), 1);
    }
}

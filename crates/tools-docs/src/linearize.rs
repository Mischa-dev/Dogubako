//! Linearization ("fast web view") on our own code.
//!
//! Follows PDF 1.7 Annex F the way qpdf writes it, so qpdf's own checker
//! accepts the result: the catalog and document-open objects come first, then
//! everything the first page needs, then each other page with its private
//! objects, then objects shared between pages, then the rest. A hint stream
//! tells viewers where every page starts. Objects are written uncompressed
//! (no object streams), each stream keeping its own filters.

use dogubako_core::prelude::*;
use flate2::{write::ZlibEncoder, Compression};
use lopdf::{Dictionary, Document, EncryptionState, Object, ObjectId, Stream, StringFormat};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;

/// Placement categories, in priority order (lower wins), as in qpdf.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Cat {
    Root,
    OpenDocument,
    FirstShared,
    FirstPrivate,
    OtherShared,
    OtherPrivate,
    ThumbShared,
    ThumbPrivate,
    PagesObj,
    OutlinesObj,
    Outlines,
    Other,
}

#[derive(Clone, Copy, Debug)]
struct Category {
    cat: Cat,
    page: i64,
}

impl Default for Category {
    fn default() -> Self {
        Category {
            cat: Cat::Other,
            page: -1,
        }
    }
}

impl Category {
    /// Fold in one more reference (qpdf's ObjCategory::update).
    fn update(&mut self, other: Category) {
        let min = self.cat.min(other.cat);
        let max = self.cat.max(other.cat);
        let this_page = self.page;
        self.page = if this_page <= 0 || other.page <= 0 {
            this_page.max(other.page)
        } else {
            this_page.min(other.page)
        };
        use Cat::*;
        self.cat = match min {
            Root | OpenDocument | FirstShared => min,
            FirstPrivate if matches!(max, OtherPrivate | OtherShared) => FirstShared,
            FirstPrivate => FirstPrivate,
            OtherShared => OtherShared,
            OtherPrivate if max == OtherPrivate && this_page != other.page => OtherShared,
            OtherPrivate => OtherPrivate,
            ThumbShared => ThumbShared,
            ThumbPrivate if max == ThumbPrivate && this_page != other.page => ThumbShared,
            ThumbPrivate => ThumbPrivate,
            _ => min,
        };
    }
}

#[derive(Clone, Copy)]
enum User {
    Page(usize),
    Thumb(usize),
    Key(Cat),
    Root,
}

impl User {
    fn base(self) -> Cat {
        match self {
            User::Page(0) => Cat::FirstPrivate,
            User::Page(_) => Cat::OtherPrivate,
            User::Thumb(_) => Cat::ThumbPrivate,
            User::Key(c) => c,
            User::Root => Cat::Root,
        }
    }
    fn page(self) -> Option<usize> {
        match self {
            User::Page(n) => Some(n),
            _ => None,
        }
    }
    fn category(self, top: bool) -> Category {
        match self {
            User::Page(n) | User::Thumb(n) => Category {
                cat: self.base(),
                page: n as i64,
            },
            User::Key(Cat::Outlines) if top => Category {
                cat: Cat::OutlinesObj,
                page: -1,
            },
            _ => Category {
                cat: self.base(),
                page: -1,
            },
        }
    }
}

fn root_key_category(key: &[u8]) -> Cat {
    match key {
        b"ViewerPreferences" | b"PageMode" | b"Threads" | b"OpenAction" | b"AcroForm" => {
            Cat::OpenDocument
        }
        b"Outlines" => Cat::Outlines,
        b"Pages" => Cat::PagesObj,
        _ => Cat::Other,
    }
}

fn type_of(o: &Object) -> Option<&[u8]> {
    match o {
        Object::Dictionary(d) => d.get(b"Type").and_then(Object::as_name).ok(),
        _ => None,
    }
}

struct Maps<'r> {
    cats: BTreeMap<ObjectId, Category>,
    page_objs: Vec<Vec<ObjectId>>,
    /// Compressed object -> the object stream holding it. Users of a
    /// compressed object are users of its stream.
    resolve: &'r HashMap<ObjectId, ObjectId>,
}

impl Maps<'_> {
    /// Walk everything `start` reaches for `user`, without crossing into
    /// other pages or back up the page tree (qpdf's updateObjectMaps).
    fn walk(&mut self, doc: &Document, user: User, start: &Object) {
        let mut visited: HashSet<ObjectId> = HashSet::new();
        let mut pending: Vec<(User, &Object, bool)> = vec![(user, start, true)];
        while let Some((u, o, top)) = pending.pop() {
            let mut is_page = false;
            let mut target = o;
            if let Object::Reference(id) = o {
                let Some(resolved) = doc.objects.get(id) else {
                    continue;
                };
                if !visited.insert(*id) {
                    continue;
                }
                match type_of(resolved) {
                    Some(b"Page") => {
                        is_page = true;
                        if !top {
                            continue;
                        }
                    }
                    Some(b"Pages") if user.page().is_some() => continue,
                    _ => {}
                }
                let unit = self.resolve.get(id).copied().unwrap_or(*id);
                self.cats.entry(unit).or_default().update(u.category(top));
                if let Some(n) = u.page() {
                    self.page_objs[n].push(unit);
                }
                target = resolved;
            }
            let dict = match target {
                Object::Array(items) => {
                    pending.extend(items.iter().map(|x| (u, x, false)));
                    continue;
                }
                Object::Dictionary(d) => d,
                Object::Stream(s) => &s.dict,
                _ => continue,
            };
            for (k, v) in dict.iter() {
                if matches!(v, Object::Null) {
                    continue;
                }
                if is_page && k == b"Thumb" {
                    if let Some(n) = u.page() {
                        pending.push((User::Thumb(n), v, false));
                    }
                } else if is_page && k == b"Parent" {
                } else {
                    pending.push((u, v, false));
                }
            }
        }
    }
}

const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// Make the page tree regular: every node indirect, every page object used
/// once, inherited attributes pushed down onto the pages. Returns the pages
/// in order.
fn prepare_pages(doc: &mut Document) -> ToolResult<Vec<ObjectId>> {
    let root = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| ToolError::invalid("input", "the PDF has no catalog"))?;
    let pages_root = doc
        .get_dictionary(root)
        .and_then(|d| d.get(b"Pages"))
        .and_then(Object::as_reference)
        .map_err(|_| ToolError::invalid("input", "the PDF has no page tree"))?;
    let mut pages = vec![];
    let mut seen: HashSet<ObjectId> = HashSet::new();
    // (node, inherited attributes, depth)
    let mut stack: Vec<(ObjectId, Dictionary, u32)> = vec![(pages_root, Dictionary::new(), 0)];
    seen.insert(pages_root);
    while let Some((id, mut inherited, depth)) = stack.pop() {
        let Ok(Object::Dictionary(node)) = doc.get_object_mut(id) else {
            continue;
        };
        let is_tree_node = node.has(b"Kids") && type_of_dict(node) != Some(b"Page");
        if !is_tree_node {
            for key in INHERITED {
                if !node.has(key) {
                    if let Ok(v) = inherited.get(key) {
                        node.set(key.to_vec(), v.clone());
                    }
                }
            }
            pages.push(id);
            continue;
        }
        for key in INHERITED {
            if let Some(v) = node.remove(key) {
                inherited.set(key.to_vec(), v);
            }
        }
        if depth > 256 {
            continue;
        }
        let kids = node
            .get(b"Kids")
            .and_then(Object::as_array)
            .cloned()
            .unwrap_or_default();
        let mut new_kids = Vec::with_capacity(kids.len());
        let mut children = vec![];
        for kid in kids {
            let kid_id = match kid {
                Object::Reference(k) if doc.objects.contains_key(&k) => {
                    if seen.insert(k) {
                        k
                    } else {
                        // A page used twice: give the second use its own copy.
                        let copy = doc.objects[&k].clone();
                        if !matches!(copy, Object::Dictionary(_)) {
                            continue;
                        }
                        let n = doc.add_object(copy);
                        seen.insert(n);
                        n
                    }
                }
                Object::Dictionary(d) => {
                    let n = doc.add_object(Object::Dictionary(d));
                    seen.insert(n);
                    n
                }
                _ => continue,
            };
            if let Ok(Object::Dictionary(k)) = doc.get_object_mut(kid_id) {
                k.set("Parent", Object::Reference(id));
            }
            new_kids.push(Object::Reference(kid_id));
            children.push(kid_id);
        }
        if let Ok(Object::Dictionary(node)) = doc.get_object_mut(id) {
            node.set("Kids", Object::Array(new_kids));
        }
        // Inherited resources shared by many pages: store them once.
        if let Ok(res @ (Object::Dictionary(_) | Object::Array(_))) = inherited.get(b"Resources") {
            let res = res.clone();
            let n = doc.add_object(res);
            inherited.set("Resources", Object::Reference(n));
        }
        for c in children.into_iter().rev() {
            stack.push((c, inherited.clone(), depth + 1));
        }
    }
    if pages.is_empty() {
        return Err(ToolError::invalid("input", "the PDF has no pages"));
    }
    Ok(pages)
}

fn type_of_dict(d: &Dictionary) -> Option<&[u8]> {
    d.get(b"Type").and_then(Object::as_name).ok()
}

/// Rewrite `doc` as a linearized PDF. `encryption` re-encrypts the output
/// with the input's own encryption (files that open without a password).
pub fn linearize(mut doc: Document, encryption: Option<&EncryptionState>) -> ToolResult<Vec<u8>> {
    doc.compress();
    // Stream lengths become direct numbers; the /Outlines dictionary must be
    // indirect.
    for o in doc.objects.values_mut() {
        if let Object::Stream(s) = o {
            let n = s.content.len() as i64;
            s.dict.set("Length", Object::Integer(n));
        }
    }
    let root_id = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| ToolError::invalid("input", "the PDF has no catalog"))?;
    if let Ok(Object::Dictionary(o)) = doc.get_dictionary(root_id).and_then(|d| d.get(b"Outlines"))
    {
        let o = o.clone();
        let n = doc.add_object(Object::Dictionary(o));
        if let Ok(root) = doc.get_dictionary_mut(root_id) {
            root.set("Outlines", Object::Reference(n));
        }
    }
    let pages = prepare_pages(&mut doc)?;
    let mut encrypt_id = None;
    doc.trailer.remove(b"Encrypt");
    if let Some(state) = encryption {
        crate::assemble::ensure_id(&mut doc);
        let mut enc = state.encode().ctx("encrypting PDF")?;
        crate::assemble::complete_encrypt(&mut enc);
        let n = doc.add_object(Object::Dictionary(enc));
        doc.trailer.set("Encrypt", Object::Reference(n));
        encrypt_id = Some(n);
    }

    // Categorize every object reachable from the pages, the trailer and the
    // catalog: first object by object, to group compressible objects into
    // object streams by placement, then again with each stream standing for
    // its objects (as qpdf's checker sees the file).
    let categorize = |resolve: &HashMap<ObjectId, ObjectId>| {
        let mut maps = Maps {
            cats: BTreeMap::new(),
            page_objs: vec![vec![]; pages.len()],
            resolve,
        };
        for (i, p) in pages.iter().enumerate() {
            maps.walk(&doc, User::Page(i), &Object::Reference(*p));
        }
        for (k, v) in doc.trailer.iter() {
            if k != b"Root" && !matches!(v, Object::Null) {
                let cat = if k == b"Encrypt" {
                    Cat::OpenDocument
                } else {
                    Cat::Other
                };
                maps.walk(&doc, User::Key(cat), v);
            }
        }
        if let Ok(root) = doc.get_dictionary(root_id) {
            for (k, v) in root.iter() {
                if !matches!(v, Object::Null) {
                    maps.walk(&doc, User::Key(root_key_category(k)), v);
                }
            }
        }
        maps.cats
            .entry(root_id)
            .or_default()
            .update(User::Root.category(true));
        (maps.cats, maps.page_objs)
    };
    let no_streams = HashMap::new();
    let (first_cats, _) = categorize(&no_streams);
    let page_set: HashSet<ObjectId> = pages.iter().copied().collect();
    let mut groups: BTreeMap<(Cat, i64), Vec<ObjectId>> = BTreeMap::new();
    for (id, c) in &first_cats {
        let compressible = id.1 == 0
            && *id != root_id
            && Some(*id) != encrypt_id
            && !page_set.contains(id)
            && !matches!(doc.objects.get(id), Some(Object::Stream(_)) | None);
        if compressible {
            let page = if matches!(
                c.cat,
                Cat::FirstPrivate | Cat::OtherPrivate | Cat::ThumbPrivate
            ) {
                c.page
            } else {
                -1
            };
            groups.entry((c.cat, page)).or_default().push(*id);
        }
    }
    // Object stream id -> its objects, in order.
    let mut streams: BTreeMap<ObjectId, Vec<ObjectId>> = BTreeMap::new();
    let mut resolve: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut next_free = doc
        .max_id
        .max(doc.objects.keys().map(|k| k.0).max().unwrap_or(0))
        + 1;
    for members in groups.values() {
        for chunk in members.chunks(OBJECTS_PER_STREAM) {
            if chunk.len() < 2 {
                continue;
            }
            let sid = (next_free, 0);
            next_free += 1;
            for m in chunk {
                resolve.insert(*m, sid);
            }
            streams.insert(sid, chunk.to_vec());
        }
    }
    let (cats, page_objs) = categorize(&resolve);

    // Split into parts (qpdf's calculateLinearizationData).
    let outlines_first = doc
        .get_dictionary(root_id)
        .ok()
        .filter(|r| r.has(b"Outlines"))
        .and_then(|r| r.get(b"PageMode").and_then(Object::as_name).ok())
        == Some(b"UseOutlines");
    let page_index: HashMap<ObjectId, usize> =
        pages.iter().enumerate().map(|(i, p)| (*p, i)).collect();
    let thumbs: HashMap<ObjectId, usize> = pages
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let t = doc
                .get_dictionary(*p)
                .ok()?
                .get(b"Thumb")
                .ok()?
                .as_reference()
                .ok()?;
            Some((resolve.get(&t).copied().unwrap_or(t), i))
        })
        .collect();
    let n = pages.len();
    let mut part4 = vec![root_id];
    let mut part4a = vec![];
    let mut part6 = vec![pages[0]];
    let (mut part6a, mut part6b) = (vec![], vec![]);
    let mut part7a: Vec<Vec<ObjectId>> = vec![vec![]; n];
    let mut part7b: Vec<Vec<ObjectId>> = vec![vec![]; n];
    let mut part8 = vec![];
    let mut part9 = vec![];
    let mut part9a: Vec<Vec<ObjectId>> = vec![vec![]; n];
    let mut part9b: Vec<Vec<ObjectId>> = vec![vec![]; n];
    let (mut part9c, mut part9d) = (vec![], vec![]);
    let (mut outlines_obj, mut outlines) = (vec![], vec![]);
    let mut shared: HashSet<ObjectId> = HashSet::new();
    let mut placed_root = false;
    for (&id, c) in &cats {
        match c.cat {
            Cat::Root => placed_root = id == root_id,
            Cat::OpenDocument => part4a.push(id),
            Cat::FirstShared => {
                shared.insert(id);
                part6b.push(id);
            }
            Cat::FirstPrivate => {
                if id != pages[0] {
                    part6a.push(id);
                }
            }
            Cat::OtherShared => {
                shared.insert(id);
                part8.push(id);
            }
            Cat::OtherPrivate => {
                let p = c.page.max(0) as usize;
                if page_index.get(&id) == Some(&p) {
                    part7a[p].push(id);
                } else {
                    part7b[p].push(id);
                }
            }
            Cat::ThumbPrivate => {
                let p = c.page.max(0) as usize;
                if thumbs.get(&id) == Some(&p) {
                    part9a[p].push(id);
                } else {
                    part9b[p].push(id);
                }
            }
            Cat::ThumbShared => part9c.push(id),
            Cat::OutlinesObj => outlines_obj.push(id),
            Cat::Outlines => outlines.push(id),
            Cat::PagesObj => part9.push(id),
            Cat::Other => part9d.push(id),
        }
    }
    let first_ok = cats.get(&pages[0]).map(|c| c.cat) == Some(Cat::FirstPrivate);
    if !placed_root || !first_ok || (1..n).any(|i| part7a[i] != [pages[i]]) {
        return Err(ToolError::invalid(
            "input",
            "the page tree is too irregular to linearize",
        ));
    }
    let outline_first_object = outlines_obj.first().or(outlines.first()).copied();
    let outline_count = outlines_obj.len().min(1) + outlines.len();
    part4.extend(part4a);
    part6.extend(part6a);
    part6.extend(part6b);
    if outlines_first {
        part6.append(&mut outlines_obj);
        part6.append(&mut outlines);
    }
    let mut page_nobjects = vec![part6.len()];
    let mut part7 = vec![];
    for i in 1..n {
        part7.push(pages[i]);
        page_nobjects.push(1 + part7b[i].len());
        part7.append(&mut part7b[i]);
    }
    for i in 0..n {
        part9.append(&mut part9a[i]);
        part9.append(&mut part9b[i]);
    }
    part9.append(&mut part9c);
    if !outlines_first {
        part9.append(&mut outlines_obj);
        part9.append(&mut outlines);
    }
    part9.append(&mut part9d);

    // Number the objects. The first-page section (linearization dictionary,
    // its cross-reference stream, part 4, hint stream, part 6) comes after
    // the rest (parts 7, 8 and 9, then the main cross-reference stream). In
    // each section the objects inside object streams come last.
    let members_of = |units: &[ObjectId]| -> Vec<ObjectId> {
        units
            .iter()
            .filter_map(|u| streams.get(u))
            .flatten()
            .copied()
            .collect()
    };
    let mut renum: HashMap<ObjectId, u32> = HashMap::new();
    let mut next = 1u32;
    for id in part7.iter().chain(&part8).chain(&part9) {
        renum.insert(*id, next);
        next += 1;
    }
    let main_xref_num = next;
    next += 1;
    let rest: Vec<ObjectId> = [part7.as_slice(), &part8, &part9].concat();
    for id in members_of(&rest) {
        renum.insert(id, next);
        next += 1;
    }
    let m = next - 1; // objects 1..=m are in the main section
    let lin_num = m + 1;
    let x1_num = m + 2;
    next = m + 3;
    for id in &part4 {
        renum.insert(*id, next);
        next += 1;
    }
    let hint_num = next;
    next += 1;
    for id in &part6 {
        renum.insert(*id, next);
        next += 1;
    }
    let front: Vec<ObjectId> = [part4.as_slice(), &part6].concat();
    for id in members_of(&front) {
        renum.insert(id, next);
        next += 1;
    }
    let size = next; // highest object number + 1
    let num = |id: &ObjectId| renum[id];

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
    let encrypt = |num: u32, o: &mut Object| -> ToolResult<()> {
        if let Some(state) = encryption {
            lopdf::encryption::encrypt_object(state, (num, 0), o).ctx("encrypting PDF")?;
        }
        if let Object::Stream(s) = o {
            let n = s.content.len() as i64;
            s.dict.set("Length", Object::Integer(n));
        }
        Ok(())
    };
    let wrap = |num: u32, o: &Object| -> Vec<u8> {
        let mut b = format!("{num} 0 obj\n").into_bytes();
        write_object(&mut b, o);
        b.extend_from_slice(b"\nendobj\n");
        b
    };

    // Serialize every written object once; offsets follow from the lengths.
    // Object `num` -> (object stream number, index) for compressed objects.
    let mut compressed: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut bodies: HashMap<u32, Vec<u8>> = HashMap::with_capacity(renum.len());
    for (unit, members) in &streams {
        let snum = num(unit);
        let mut header = String::new();
        let mut data = Vec::new();
        for (i, mid) in members.iter().enumerate() {
            let mnum = num(mid);
            compressed.insert(mnum, (snum, i as u32));
            let mut o = doc.objects.get(mid).cloned().unwrap_or(Object::Null);
            fix(&mut o, &renum);
            header.push_str(&format!("{mnum} {} ", data.len()));
            write_object(&mut data, &o);
            data.push(b'\n');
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
        bodies.insert(snum, wrap(snum, &o));
    }
    for (old, new) in &renum {
        if compressed.contains_key(new) || streams.contains_key(old) {
            continue;
        }
        let mut o = doc.objects.get(old).cloned().unwrap_or(Object::Null);
        fix(&mut o, &renum);
        if Some(*old) != encrypt_id {
            encrypt(*new, &mut o)?;
        }
        bodies.insert(*new, wrap(*new, &o));
    }
    let mut trailer = Dictionary::new();
    for key in [&b"Root"[..], b"Info", b"ID", b"Encrypt"] {
        if let Ok(v) = doc.trailer.get(key) {
            let mut v = v.clone();
            fix(&mut v, &renum);
            if !matches!(v, Object::Null) {
                trailer.set(key.to_vec(), v);
            }
        }
    }
    let len_of = |num: u32| bodies[&num].len() as u64;

    // Fixed-size front matter: header, linearization dictionary (padded) and
    // the first-page cross-reference stream (uncompressed, /Prev padded).
    let version = match doc.version.as_str() {
        "" | "1.0" | "1.1" | "1.2" | "1.3" | "1.4" => "1.5".to_string(),
        v => v.to_string(),
    };
    let header = header_bytes(&format!("%PDF-{version}\n%\u{bf}\u{f7}\u{a2}\u{fe}\n"));
    const LIN_WIDTH: usize = 120;
    const PREV_WIDTH: usize = 24;
    let lin_off = header.len() as u64;
    let lin_obj_len = format!("{lin_num} 0 obj\n").len() + LIN_WIDTH + "\nendobj\n".len();
    let x1_off = lin_off + lin_obj_len as u64;
    let n1 = size - lin_num;
    // Entries: type (1 byte), offset or stream number (4), generation or index (2).
    let x1_obj = |entries: &[u8], prev: u64| -> Vec<u8> {
        let mut d = trailer.clone();
        d.set("Type", Object::Name(b"XRef".to_vec()));
        d.set("Size", Object::Integer(size as i64));
        d.set(
            "Index",
            Object::Array(vec![
                Object::Integer(lin_num as i64),
                Object::Integer(n1 as i64),
            ]),
        );
        d.set(
            "W",
            Object::Array(vec![
                Object::Integer(1),
                Object::Integer(4),
                Object::Integer(2),
            ]),
        );
        d.set("Length", Object::Integer(entries.len() as i64));
        let mut b = format!("{x1_num} 0 obj\n").into_bytes();
        write_object(&mut b, &Object::Dictionary(d));
        b.truncate(b.len() - 2); // before ">>"
        b.extend_from_slice(format!("{:<PREV_WIDTH$}>>", format!(" /Prev {prev}")).as_bytes());
        b.extend_from_slice(b"\nstream\n");
        b.extend_from_slice(entries);
        b.extend_from_slice(b"\nendstream\nendobj\n");
        b
    };
    let x1_len = x1_obj(&vec![0; 7 * n1 as usize], 0).len() as u64;
    let part4_off = x1_off + x1_len;
    let mut off = part4_off;
    let mut offsets: HashMap<u32, u64> = HashMap::new();
    for id in &part4 {
        offsets.insert(num(id), off);
        off += len_of(num(id));
    }
    let hint_off = off;
    // Everything after the hint stream, laid out as if the hint stream were
    // empty: those are the offsets the hint tables record.
    let mut after: Vec<u32> = part6.iter().map(num).collect();
    after.extend(rest.iter().map(num));
    let mut adj: HashMap<u32, u64> = HashMap::new();
    for nm in &after {
        adj.insert(*nm, off);
        off += len_of(*nm);
    }
    let length_next =
        |first: u32, count: usize| -> u64 { (0..count as u32).map(|i| len_of(first + i)).sum() };

    // Page offset hint table.
    let page_len: Vec<u64> = (0..n)
        .map(|i| length_next(num(&pages[i]), page_nobjects[i]))
        .collect();
    let shared_index: HashMap<u32, u64> = part6
        .iter()
        .chain(&part8)
        .enumerate()
        .map(|(i, id)| (num(id), i as u64))
        .collect();
    let shared_total = part6.len() + part8.len();
    let page_shared: Vec<Vec<u64>> = (0..n)
        .map(|i| {
            if i == 0 {
                return vec![];
            }
            let mut ids: Vec<u32> = page_objs[i]
                .iter()
                .filter(|id| shared.contains(id))
                .map(num)
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids.iter().map(|x| shared_index[x]).collect()
        })
        .collect();
    let min_nobj = *page_nobjects.iter().min().unwrap_or(&0) as u64;
    let max_nobj = *page_nobjects.iter().max().unwrap_or(&0) as u64;
    let min_len = *page_len.iter().min().unwrap_or(&0);
    let max_len = *page_len.iter().max().unwrap_or(&0);
    let max_shared = page_shared.iter().map(Vec::len).max().unwrap_or(0) as u64;
    let nb_nobj = nbits(max_nobj - min_nobj);
    let nb_len = nbits(max_len - min_len);
    let nb_nshared = nbits(max_shared);
    let nb_sid = nbits(shared_total as u64);
    let mut w = BitWriter::default();
    w.put(min_nobj, 32);
    w.put(adj[&num(&pages[0])], 32);
    w.put(nb_nobj as u64, 16);
    w.put(min_len, 32);
    w.put(nb_len as u64, 16);
    w.put(0, 32);
    w.put(0, 16);
    w.put(min_len, 32);
    w.put(nb_len as u64, 16);
    w.put(nb_nshared as u64, 16);
    w.put(nb_sid as u64, 16);
    w.put(0, 16);
    w.put(4, 16);
    for v in &page_nobjects {
        w.put(*v as u64 - min_nobj, nb_nobj);
    }
    w.flush();
    for v in &page_len {
        w.put(v - min_len, nb_len);
    }
    w.flush();
    for s in &page_shared {
        w.put(s.len() as u64, nb_nshared);
    }
    w.flush();
    for s in &page_shared {
        for x in s {
            w.put(*x, nb_sid);
        }
    }
    w.flush();
    // Numerators (0 bits each) and content offsets (0 bits): empty rows.
    w.flush();
    w.flush();
    for v in &page_len {
        w.put(v - min_len, nb_len);
    }
    w.flush();
    let s_offset = w.bytes.len();

    // Shared object hint table.
    let shared_lens: Vec<u64> = part6
        .iter()
        .chain(&part8)
        .map(|id| len_of(num(id)))
        .collect();
    let min_g = *shared_lens.iter().min().unwrap_or(&0);
    let max_g = *shared_lens.iter().max().unwrap_or(&0);
    let nb_g = nbits(max_g - min_g);
    let (first_shared, first_shared_off) = match part8.first() {
        Some(id) => (num(id) as u64, adj[&num(id)]),
        None => (0, 0),
    };
    w.put(first_shared, 32);
    w.put(first_shared_off, 32);
    w.put(part6.len() as u64, 32);
    w.put(shared_total as u64, 32);
    w.put(0, 16);
    w.put(min_g, 32);
    w.put(nb_g as u64, 16);
    for l in &shared_lens {
        w.put(l - min_g, nb_g);
    }
    w.flush();
    for _ in &shared_lens {
        w.put(0, 1);
    }
    w.flush();
    w.flush();

    // Outline hint table.
    let mut o_offset = None;
    if let (Some(first), true) = (outline_first_object, outline_count > 0) {
        o_offset = Some(w.bytes.len());
        let f = num(&first);
        w.put(f as u64, 32);
        w.put(adj[&f], 32);
        w.put(outline_count as u64, 32);
        w.put(length_next(f, outline_count), 32);
    }

    let mut hint_dict = Dictionary::new();
    hint_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    hint_dict.set("S", Object::Integer(s_offset as i64));
    if let Some(o) = o_offset {
        hint_dict.set("O", Object::Integer(o as i64));
    }
    let mut hint = Object::Stream(Stream::new(hint_dict, zlib(&w.bytes)?).with_compression(false));
    encrypt(hint_num, &mut hint)?;
    let hint_body = wrap(hint_num, &hint);
    let h_len = hint_body.len() as u64;

    // Real offsets.
    offsets.insert(hint_num, hint_off);
    for nm in &after {
        offsets.insert(*nm, adj[nm] + h_len);
    }
    let main_off = off + h_len;
    offsets.insert(main_xref_num, main_off);
    offsets.insert(lin_num, lin_off);
    offsets.insert(x1_num, x1_off);
    let entries = |range: std::ops::Range<u32>| -> ToolResult<Vec<u8>> {
        let mut e = Vec::with_capacity(7 * range.len());
        for nm in range {
            let (t, a, b) = if nm == 0 {
                (0u8, 0u64, 0xFFFFu64)
            } else if let Some((s, i)) = compressed.get(&nm) {
                (2, *s as u64, *i as u64)
            } else {
                (1, offsets[&nm], 0)
            };
            if a > u32::MAX as u64 || b > 0xFFFF {
                return Err(ToolError::Failed {
                    message: "file too large to linearize".into(),
                });
            }
            e.push(t);
            e.extend_from_slice(&(a as u32).to_be_bytes());
            e.extend_from_slice(&(b as u16).to_be_bytes());
        }
        Ok(e)
    };
    let main_body = {
        let data = zlib(&entries(0..m + 1)?)?;
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"XRef".to_vec()));
        d.set("Size", Object::Integer(m as i64 + 1));
        d.set(
            "W",
            Object::Array(vec![
                Object::Integer(1),
                Object::Integer(4),
                Object::Integer(2),
            ]),
        );
        d.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        if let Ok(id) = trailer.get(b"ID") {
            d.set("ID", id.clone());
        }
        wrap(
            main_xref_num,
            &Object::Stream(Stream::new(d, data).with_compression(false)),
        )
    };
    let t_value = main_off - 1;
    let tail = format!("startxref\n{x1_off}\n%%EOF\n");
    let total = main_off + main_body.len() as u64 + tail.len() as u64;
    let last6 = num(part6.last().unwrap_or(&pages[0]));
    let first_page_end = adj[&last6] + len_of(last6) + h_len;

    // Write the file.
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(&header);
    let lin = format!(
        "<< /Linearized 1 /L {total} /H [ {hint_off} {h_len} ] /O {} /E {first_page_end} /N {n} /T {t_value} >>",
        num(&pages[0])
    );
    if lin.len() > LIN_WIDTH {
        return Err(ToolError::Failed {
            message: "linearization dictionary too long".into(),
        });
    }
    out.extend_from_slice(format!("{lin_num} 0 obj\n{lin:<LIN_WIDTH$}\nendobj\n").as_bytes());
    let x1 = x1_obj(&entries(lin_num..size)?, main_off);
    if out.len() as u64 != x1_off || x1.len() as u64 != x1_len {
        return Err(ToolError::Failed {
            message: "linearized layout came out inconsistent".into(),
        });
    }
    out.extend_from_slice(&x1);
    for id in &part4 {
        out.extend_from_slice(&bodies[&num(id)]);
    }
    out.extend_from_slice(&hint_body);
    for nm in &after {
        out.extend_from_slice(&bodies[nm]);
    }
    out.extend_from_slice(&main_body);
    out.extend_from_slice(tail.as_bytes());
    if out.len() as u64 != total {
        return Err(ToolError::Failed {
            message: "linearized layout came out inconsistent".into(),
        });
    }
    Ok(out)
}

/// Objects per object stream, as qpdf.
const OBJECTS_PER_STREAM: usize = 100;

fn zlib(data: &[u8]) -> ToolResult<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::with_capacity(data.len() / 2), Compression::default());
    z.write_all(data)?;
    Ok(z.finish()?)
}

/// The header's binary marker must be raw bytes, not UTF-8.
fn header_bytes(s: &str) -> Vec<u8> {
    s.chars().map(|c| c as u32 as u8).collect()
}

fn nbits(v: u64) -> u32 {
    64 - v.leading_zeros()
}

#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    cur: u8,
    used: u32,
}

impl BitWriter {
    fn put(&mut self, v: u64, bits: u32) {
        for i in (0..bits).rev() {
            let bit = ((v >> i) & 1) as u8;
            self.cur = (self.cur << 1) | bit;
            self.used += 1;
            if self.used == 8 {
                self.bytes.push(self.cur);
                self.cur = 0;
                self.used = 0;
            }
        }
    }
    /// Pad to the next byte boundary.
    fn flush(&mut self) {
        if self.used > 0 {
            self.cur <<= 8 - self.used;
            self.bytes.push(self.cur);
            self.cur = 0;
            self.used = 0;
        }
    }
}

/// Serialize one PDF object.
fn write_object(out: &mut Vec<u8>, o: &Object) {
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

fn write_dict(out: &mut Vec<u8>, d: &Dictionary) {
    out.extend_from_slice(b"<<");
    for (k, v) in d.iter() {
        write_name(out, k);
        out.push(b' ');
        write_object(out, v);
    }
    out.extend_from_slice(b">>");
}

fn write_name(out: &mut Vec<u8>, n: &[u8]) {
    out.push(b'/');
    for &b in n {
        if b" \t\n\r\x0C()<>[]{}/%#".contains(&b) || !(33..=126).contains(&b) {
            out.extend_from_slice(format!("#{b:02X}").as_bytes());
        } else {
            out.push(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bit_writer_packs_msb_first_and_pads_rows() {
        let mut w = BitWriter::default();
        w.put(0b101, 3);
        w.flush();
        w.put(0xABCD, 16);
        w.put(1, 1);
        w.flush();
        assert_eq!(w.bytes, vec![0b1010_0000, 0xAB, 0xCD, 0b1000_0000]);
        assert_eq!(nbits(0), 0);
        assert_eq!(nbits(1), 1);
        assert_eq!(nbits(255), 8);
        assert_eq!(nbits(256), 9);
    }

    #[test]
    fn categories_follow_qpdf_precedence() {
        let first = Category {
            cat: Cat::FirstPrivate,
            page: 0,
        };
        let other = |p| Category {
            cat: Cat::OtherPrivate,
            page: p,
        };
        let mut c = Category::default();
        c.update(other(3));
        assert_eq!(c.cat, Cat::OtherPrivate);
        c.update(other(3));
        assert_eq!(c.cat, Cat::OtherPrivate);
        c.update(other(5));
        assert_eq!(c.cat, Cat::OtherShared);
        c.update(first);
        assert_eq!(c.cat, Cat::FirstShared);
        let mut d = Category::default();
        d.update(first);
        assert_eq!(d.cat, Cat::FirstPrivate);
        d.update(Category {
            cat: Cat::OpenDocument,
            page: -1,
        });
        assert_eq!(d.cat, Cat::OpenDocument);
    }
}

//! Build new PDFs out of pages of existing ones: the engine behind merge,
//! split, extract, reorder and delete (formerly qpdf's `--pages`).
//!
//! Pages are copied into a fresh document by walking only what they reference,
//! so dropped pages (and everything only they use) never reach the output.
//! References to dropped pages, e.g. from outlines or links, become null, the
//! same as qpdf leaves them.

use crate::common::{deref, deref_dict, load_pdf_keeping_encryption};
use dogubako_core::prelude::*;
use lopdf::EncryptionState;
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Attributes a page may inherit from its ancestors in the page tree.
const INHERITABLE: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// A loaded PDF and its pages in order.
pub struct Source {
    pub doc: Document,
    pub pages: Vec<ObjectId>,
    /// Encryption of a file that opens without a password (permission
    /// restrictions only); kept when the output keeps the document.
    pub encryption: Option<EncryptionState>,
}

impl Source {
    pub fn open(path: &Path, param: &str) -> ToolResult<Source> {
        let (doc, encryption) = load_pdf_keeping_encryption(path, param)?;
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        if pages.is_empty() {
            return Err(ToolError::invalid(param, "the PDF has no readable pages"));
        }
        Ok(Source {
            doc,
            pages,
            encryption,
        })
    }

    pub fn count(&self) -> u32 {
        self.pages.len() as u32
    }

    /// Ids of the intermediate page-tree nodes (`/Type /Pages`).
    fn tree_nodes(&self) -> HashSet<ObjectId> {
        let mut nodes = HashSet::new();
        let Ok(root) = self
            .doc
            .catalog()
            .and_then(|c| c.get(b"Pages"))
            .and_then(Object::as_reference)
        else {
            return nodes;
        };
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Ok(d) = self.doc.get_dictionary(id) else {
                continue;
            };
            let Ok(kids) = d.get(b"Kids").and_then(Object::as_array) else {
                continue;
            };
            if !nodes.insert(id) {
                continue;
            }
            stack.extend(kids.iter().filter_map(|k| k.as_reference().ok()));
        }
        nodes
    }
}

/// What the output keeps besides the pages.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keep {
    /// The first source's document-level data: outlines, names, metadata,
    /// structure tree, forms, page labels, document info (qpdf `--pages .`).
    Document,
    /// A fresh document that keeps only forms and page labels of the pages
    /// it takes (qpdf `--empty`, `--split-pages`).
    Pages,
}

/// One output page: `(source index, 0-based page index)`.
pub type Pick = (usize, usize);

/// Copies objects of one source into the output, renumbering as it goes.
struct Copier<'a> {
    src: &'a Document,
    map: HashMap<ObjectId, ObjectId>,
    dropped: HashSet<ObjectId>,
    queue: Vec<ObjectId>,
}

impl Copier<'_> {
    fn map_ref(&mut self, out: &mut Document, id: ObjectId) -> Object {
        if self.dropped.contains(&id) {
            return Object::Null;
        }
        if let Some(n) = self.map.get(&id) {
            return Object::Reference(*n);
        }
        if !self.src.objects.contains_key(&id) {
            return Object::Null;
        }
        let n = out.new_object_id();
        self.map.insert(id, n);
        self.queue.push(id);
        Object::Reference(n)
    }

    fn rewrite(&mut self, out: &mut Document, obj: &mut Object) {
        match obj {
            Object::Reference(id) => *obj = self.map_ref(out, *id),
            Object::Array(a) => a.iter_mut().for_each(|o| self.rewrite(out, o)),
            Object::Dictionary(d) => d.iter_mut().for_each(|(_, o)| self.rewrite(out, o)),
            Object::Stream(s) => s.dict.iter_mut().for_each(|(_, o)| self.rewrite(out, o)),
            _ => {}
        }
    }

    /// Copy everything queued (and whatever it references).
    fn drain(&mut self, out: &mut Document) {
        while let Some(id) = self.queue.pop() {
            let mut o = self.src.objects[&id].clone();
            self.rewrite(out, &mut o);
            out.objects.insert(self.map[&id], o);
        }
    }

    /// Copy a value from the source (resolving its references).
    fn copy(&mut self, out: &mut Document, obj: &Object) -> Object {
        let mut o = obj.clone();
        self.rewrite(out, &mut o);
        self.drain(out);
        o
    }
}

/// Build a new document from `picks` (pages may repeat and come from any source).
pub fn assemble(sources: &[&Source], picks: &[Pick], keep: Keep) -> ToolResult<Document> {
    if picks.is_empty() {
        return Err(ToolError::failed("no pages selected"));
    }
    let mut out = Document::with_version(
        sources
            .iter()
            .map(|s| s.doc.version.as_str())
            .max()
            .unwrap_or("1.7")
            .to_string(),
    );
    let root = out.new_object_id();
    let mut kids: Vec<Object> = Vec::with_capacity(picks.len());
    // Output page ids whose page has already been placed once.
    let mut placed: HashSet<ObjectId> = HashSet::new();
    let mut copiers: Vec<Option<Copier>> = Vec::new();
    let mut forms = FormMerge::default();
    let mut labels: Vec<Label> = Vec::with_capacity(picks.len());
    let any_labels = sources
        .iter()
        .enumerate()
        .any(|(i, s)| (keep == Keep::Pages || i == 0) && !page_labels(&s.doc).is_empty());

    for (si, src) in sources.iter().enumerate() {
        let mine: Vec<usize> = picks
            .iter()
            .filter(|(s, _)| *s == si)
            .map(|(_, p)| *p)
            .collect();
        if mine.is_empty() && !(keep == Keep::Document && si == 0) {
            copiers.push(None);
            continue;
        }
        let picked: HashSet<ObjectId> = mine.iter().map(|&p| src.pages[p]).collect();
        let mut dropped = src.tree_nodes();
        dropped.extend(src.pages.iter().filter(|id| !picked.contains(id)));
        let mut c = Copier {
            src: &src.doc,
            map: HashMap::new(),
            dropped,
            queue: Vec::new(),
        };
        // Register the pages first so references between them survive.
        let mut ids: Vec<ObjectId> = picked.iter().copied().collect();
        ids.sort();
        for &pid in &ids {
            let n = out.new_object_id();
            c.map.insert(pid, n);
        }
        for &pid in &ids {
            let mut page = flattened_page(&src.doc, pid)?;
            page.remove(b"Parent");
            let mut o = Object::Dictionary(page);
            c.rewrite(&mut out, &mut o);
            if let Object::Dictionary(d) = &mut o {
                d.set("Parent", Object::Reference(root));
            }
            out.objects.insert(c.map[&pid], o);
        }
        c.drain(&mut out);
        if keep == Keep::Pages || si == 0 {
            forms.collect(&mut out, &mut c, si);
        }
        copiers.push(Some(c));
    }

    let src_labels: Vec<Vec<LabelRange>> = sources.iter().map(|s| page_labels(&s.doc)).collect();
    for &(si, p) in picks {
        let src = sources[si];
        let c = copiers[si]
            .as_ref()
            .expect("source with picks has a copier");
        let id = c.map[&src.pages[p]];
        let id = if placed.insert(id) {
            id
        } else {
            let (copy, fields) = duplicate_page(&mut out, id)?;
            if keep == Keep::Pages || si == 0 {
                forms.add_copies(&mut out, fields);
            }
            copy
        };
        kids.push(Object::Reference(id));
        if any_labels {
            let ranges = if keep == Keep::Pages || si == 0 {
                &src_labels[si]
            } else {
                &src_labels[0]
            };
            labels.push(label_of(ranges, p));
        }
    }

    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Count", Object::Integer(kids.len() as i64));
    pages.set("Kids", Object::Array(kids));
    out.objects.insert(root, Object::Dictionary(pages));

    let catalog = match keep {
        Keep::Document => {
            let src = sources[0];
            let c = copiers[0].as_mut().expect("first source copier");
            let mut cat = src.doc.catalog().ctx("reading the PDF catalog")?.clone();
            for key in [b"Pages".as_slice(), b"PageLabels", b"AcroForm"] {
                cat.remove(key);
            }
            let Object::Dictionary(mut cat) = c.copy(&mut out, &Object::Dictionary(cat)) else {
                unreachable!()
            };
            if let Ok(info) = src.doc.trailer.get(b"Info") {
                let info = c.copy(&mut out, info);
                out.trailer.set("Info", info);
            }
            // Older security handlers derive the key from the file ID.
            if let Ok(id) = src.doc.trailer.get(b"ID") {
                out.trailer.set("ID", id.clone());
            }
            cat.set("Type", Object::Name(b"Catalog".to_vec()));
            cat
        }
        Keep::Pages => {
            let mut cat = Dictionary::new();
            cat.set("Type", Object::Name(b"Catalog".to_vec()));
            cat
        }
    };
    let mut catalog = catalog;
    catalog.set("Pages", Object::Reference(root));
    if let Some(acro) = forms.finish(&mut out) {
        catalog.set("AcroForm", acro);
    }
    if any_labels {
        catalog.set("PageLabels", labels_tree(&labels));
    }
    let cat_id = out.add_object(Object::Dictionary(catalog));
    out.trailer.set("Root", Object::Reference(cat_id));
    prune(&mut out);
    // Number objects in source order: neighbours in the original file tend to
    // be alike, which packs (and compresses) object streams much better.
    let mut origin: HashMap<ObjectId, (usize, ObjectId)> = HashMap::new();
    for (si, c) in copiers.iter().enumerate() {
        if let Some(c) = c {
            origin.extend(c.map.iter().map(|(old, new)| (*new, (si, *old))));
        }
    }
    renumber(&mut out, |id| {
        origin.get(&id).copied().unwrap_or((usize::MAX, id))
    });
    Ok(out)
}

/// A copy of the page dictionary with inherited attributes made explicit.
fn flattened_page(doc: &Document, pid: ObjectId) -> ToolResult<Dictionary> {
    let mut page = doc.get_dictionary(pid).ctx("reading a page")?.clone();
    for key in INHERITABLE {
        if page.has(key) {
            continue;
        }
        if let Some(v) = inherited_raw(doc, pid, key) {
            page.set(key.to_vec(), v.clone());
        }
    }
    if !page.has(b"MediaBox") {
        // Required; the PDF default page is US Letter.
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
    }
    Ok(page)
}

/// Like `common::inherited` but without resolving the found value, so shared
/// resources stay shared.
fn inherited_raw<'a>(doc: &'a Document, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut cur = doc.get_dictionary(page).ok()?;
    for _ in 0..64 {
        if let Ok(v) = cur.get(key) {
            return Some(v);
        }
        cur = deref_dict(doc, cur.get(b"Parent").ok()?)?;
    }
    None
}

/// Place a page a second time: a new page object sharing content and
/// resources, with its own copies of the annotations (an annotation may
/// appear on one page only).
/// Copy a page that is placed more than once. Its widgets get copies of
/// their fields (the whole chain up to the top-level field, as qpdf does),
/// returned so they can join the form under new names.
fn duplicate_page(out: &mut Document, id: ObjectId) -> ToolResult<(ObjectId, Vec<ObjectId>)> {
    let mut page = out.get_dictionary(id).ctx("copying a page")?.clone();
    let new_id = out.new_object_id();
    let annots: Vec<Object> = match page.get(b"Annots") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(Object::Reference(r)) => out
            .get_object(*r)
            .and_then(Object::as_array)
            .cloned()
            .unwrap_or_default(),
        _ => vec![],
    };
    let mut parents: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut tops = vec![];
    if !annots.is_empty() {
        let mut copies = Vec::with_capacity(annots.len());
        for a in annots {
            let Ok(r) = a.as_reference() else {
                continue;
            };
            let Ok(mut d) = out.get_dictionary(r).cloned() else {
                continue;
            };
            d.set("P", Object::Reference(new_id));
            d.remove(b"Popup");
            let is_widget = d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget");
            let parent = d.get(b"Parent").and_then(Object::as_reference).ok();
            let n = out.add_object(Object::Dictionary(Dictionary::new()));
            match (is_widget, parent) {
                (true, Some(p)) => {
                    let np = copy_field_chain(out, p, &mut parents, &mut tops, 0);
                    d.set("Parent", Object::Reference(np));
                    add_kid(out, np, n);
                }
                (true, None) if d.has(b"T") => tops.push(n),
                _ => {
                    d.remove(b"Parent");
                }
            }
            out.objects.insert(n, Object::Dictionary(d));
            copies.push(Object::Reference(n));
        }
        page.set("Annots", Object::Array(copies));
    }
    out.objects.insert(new_id, Object::Dictionary(page));
    Ok((new_id, tops))
}

/// Copy a field and its ancestors (once each), with empty /Kids.
fn copy_field_chain(
    out: &mut Document,
    field: ObjectId,
    copies: &mut HashMap<ObjectId, ObjectId>,
    tops: &mut Vec<ObjectId>,
    depth: u32,
) -> ObjectId {
    if let Some(n) = copies.get(&field) {
        return *n;
    }
    let mut d = out.get_dictionary(field).cloned().unwrap_or_default();
    d.set("Kids", Object::Array(vec![]));
    let n = out.add_object(Object::Dictionary(Dictionary::new()));
    copies.insert(field, n);
    match d.get(b"Parent").and_then(Object::as_reference) {
        Ok(gp) if depth < 32 => {
            let ngp = copy_field_chain(out, gp, copies, tops, depth + 1);
            d.set("Parent", Object::Reference(ngp));
            add_kid(out, ngp, n);
        }
        _ => {
            d.remove(b"Parent");
            tops.push(n);
        }
    }
    out.objects.insert(n, Object::Dictionary(d));
    n
}

/// A field name with "+k" appended, in the name's own encoding.
fn with_suffix(t: &[u8], k: u32) -> Vec<u8> {
    let suffix = format!("+{k}");
    if t.starts_with(&[0xFE, 0xFF]) {
        let wide: Vec<u8> = suffix.encode_utf16().flat_map(u16::to_be_bytes).collect();
        [t, wide.as_slice()].concat()
    } else {
        [t, suffix.as_bytes()].concat()
    }
}

fn add_kid(out: &mut Document, parent: ObjectId, kid: ObjectId) {
    if let Ok(Object::Dictionary(p)) = out.get_object_mut(parent) {
        if let Ok(Object::Array(k)) = p.get_mut(b"Kids") {
            k.push(Object::Reference(kid));
        }
    }
}

// ---------------------------------------------------------------------------
// Interactive forms

#[derive(Default)]
struct FormMerge {
    fields: Vec<Object>,
    names: HashSet<Vec<u8>>,
    /// Shared settings (default resources, appearance) of the first form.
    base: Option<Dictionary>,
}

impl FormMerge {
    /// Take the fields of source `si` that were copied with its pages.
    fn collect(&mut self, out: &mut Document, c: &mut Copier, si: usize) {
        let Some(acro) = c
            .src
            .catalog()
            .ok()
            .and_then(|cat| cat.get(b"AcroForm").ok())
            .and_then(|a| deref_dict(c.src, a))
            .cloned()
        else {
            return;
        };
        let fields: Vec<ObjectId> = acro
            .get(b"Fields")
            .ok()
            .map(|f| deref(c.src, f))
            .and_then(|f| f.as_array().ok())
            .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
            .unwrap_or_default();
        for f in fields {
            // Only fields reached from a kept page's widgets were copied.
            let Some(&n) = c.map.get(&f) else { continue };
            if let Ok(Object::Dictionary(d)) = out.get_object_mut(n) {
                if let Ok(Object::String(t, fmt)) = d.get(b"T").cloned() {
                    let mut name = t.clone();
                    let mut k = 1;
                    while self.names.contains(&name) {
                        k += 1;
                        name = with_suffix(&t, k);
                    }
                    if si > 0 && name != t {
                        d.set("T", Object::String(name.clone(), fmt));
                    }
                    self.names.insert(name);
                }
            }
            self.fields.push(Object::Reference(n));
        }
        if self.base.is_none() {
            let mut base = acro;
            base.remove(b"Fields");
            base.remove(b"XFA"); // describes the original form only
            if let Object::Dictionary(d) = c.copy(out, &Object::Dictionary(base)) {
                self.base = Some(d);
            }
        }
    }

    /// Fields copied along with a page placed twice: rename them apart
    /// from the originals and add them to the form.
    fn add_copies(&mut self, out: &mut Document, tops: Vec<ObjectId>) {
        for n in tops {
            if let Ok(Object::Dictionary(d)) = out.get_object_mut(n) {
                if let Ok(Object::String(t, fmt)) = d.get(b"T").cloned() {
                    let mut name = t.clone();
                    let mut k = 1;
                    while self.names.contains(&name) {
                        k += 1;
                        name = with_suffix(&t, k);
                    }
                    d.set("T", Object::String(name.clone(), fmt));
                    self.names.insert(name);
                }
            }
            self.fields.push(Object::Reference(n));
        }
    }

    fn finish(self, out: &mut Document) -> Option<Object> {
        let mut acro = self.base?;
        let kept = kept_annotations(out);
        let fields: Vec<Object> = self
            .fields
            .into_iter()
            .filter(|f| {
                f.as_reference()
                    .is_ok_and(|id| keep_field(out, id, &kept, 0))
            })
            .collect();
        if fields.is_empty() {
            return None;
        }
        acro.set("Fields", Object::Array(fields));
        Some(Object::Dictionary(acro))
    }
}

/// Annotations placed on the output's pages.
fn kept_annotations(out: &Document) -> HashSet<ObjectId> {
    let mut kept = HashSet::new();
    let pages: Vec<ObjectId> = out
        .objects
        .iter()
        .filter(|(_, o)| {
            o.as_dict()
                .ok()
                .and_then(|d| d.get(b"Type").ok())
                .is_some_and(|t| t.as_name().ok() == Some(b"Page"))
        })
        .map(|(id, _)| *id)
        .collect();
    for p in pages {
        let Ok(d) = out.get_dictionary(p) else {
            continue;
        };
        let Ok(a) = d.get(b"Annots") else { continue };
        if let Ok(a) = deref(out, a).as_array() {
            kept.extend(a.iter().filter_map(|o| o.as_reference().ok()));
        }
    }
    kept
}

/// Keep a field if any of its widgets is on a kept page; trims its kids.
fn keep_field(out: &mut Document, id: ObjectId, kept: &HashSet<ObjectId>, depth: u32) -> bool {
    if kept.contains(&id) {
        return true;
    }
    if depth > 32 {
        return false;
    }
    let kids: Vec<ObjectId> = match out
        .get_dictionary(id)
        .ok()
        .and_then(|d| d.get(b"Kids").ok())
    {
        Some(k) => deref(out, k)
            .as_array()
            .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
            .unwrap_or_default(),
        None => return false,
    };
    let kept_kids: Vec<Object> = kids
        .into_iter()
        .filter(|&k| keep_field(out, k, kept, depth + 1))
        .map(Object::Reference)
        .collect();
    let any = !kept_kids.is_empty();
    if let Ok(d) = out.get_dictionary_mut(id) {
        d.set("Kids", Object::Array(kept_kids));
    }
    any
}

// ---------------------------------------------------------------------------
// Page labels

#[derive(Clone, PartialEq, Debug)]
struct Label {
    style: Option<Vec<u8>>,
    prefix: Option<Object>,
    value: i64,
}

struct LabelRange {
    start: usize,
    style: Option<Vec<u8>>,
    prefix: Option<Object>,
    first: i64,
}

/// The page-label ranges of a document, in page order.
fn page_labels(doc: &Document) -> Vec<LabelRange> {
    let Some(tree) = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"PageLabels").ok())
        .and_then(|t| deref_dict(doc, t))
    else {
        return vec![];
    };
    let mut nums = Vec::new();
    collect_nums(doc, tree, &mut nums, 0);
    let mut out: Vec<LabelRange> = nums
        .chunks(2)
        .filter_map(|pair| {
            let start = pair.first()?.as_i64().ok().filter(|s| *s >= 0)? as usize;
            let d = deref_dict(doc, pair.get(1)?)?;
            Some(LabelRange {
                start,
                style: d
                    .get(b"S")
                    .ok()
                    .and_then(|s| s.as_name().ok())
                    .map(<[u8]>::to_vec),
                prefix: d.get(b"P").ok().map(|p| deref(doc, p).clone()),
                first: d.get(b"St").ok().and_then(|s| s.as_i64().ok()).unwrap_or(1),
            })
        })
        .collect();
    out.sort_by_key(|r| r.start);
    out
}

fn collect_nums(doc: &Document, node: &Dictionary, out: &mut Vec<Object>, depth: u32) {
    if depth > 32 {
        return;
    }
    if let Ok(n) = node.get(b"Nums") {
        if let Ok(a) = deref(doc, n).as_array() {
            out.extend(a.iter().cloned());
        }
    }
    if let Ok(k) = node.get(b"Kids") {
        if let Ok(kids) = deref(doc, k).as_array() {
            for kid in kids {
                if let Some(d) = deref_dict(doc, kid) {
                    collect_nums(doc, d, out, depth + 1);
                }
            }
        }
    }
}

/// The label of page `p` (0-based); unlabeled documents count 1, 2, 3...
fn label_of(ranges: &[LabelRange], p: usize) -> Label {
    match ranges.iter().rev().find(|r| r.start <= p) {
        Some(r) => Label {
            style: r.style.clone(),
            prefix: r.prefix.clone(),
            value: r.first + (p - r.start) as i64,
        },
        None if ranges.is_empty() => Label {
            style: Some(b"D".to_vec()),
            prefix: None,
            value: p as i64 + 1,
        },
        // Pages before the first range have no label.
        None => Label {
            style: None,
            prefix: None,
            value: p as i64 + 1,
        },
    }
}

/// A flat number tree with one range per run of consecutive labels.
fn labels_tree(labels: &[Label]) -> Object {
    let mut nums = Vec::new();
    let mut prev: Option<&Label> = None;
    for (i, l) in labels.iter().enumerate() {
        let continues = prev
            .is_some_and(|p| p.style == l.style && p.prefix == l.prefix && p.value + 1 == l.value);
        if !continues {
            let mut d = Dictionary::new();
            if let Some(s) = &l.style {
                d.set("S", Object::Name(s.clone()));
            }
            if let Some(p) = &l.prefix {
                d.set("P", p.clone());
            }
            if l.value != 1 {
                d.set("St", Object::Integer(l.value));
            }
            nums.push(Object::Integer(i as i64));
            nums.push(Object::Dictionary(d));
        }
        prev = Some(l);
    }
    let mut tree = Dictionary::new();
    tree.set("Nums", Object::Array(nums));
    Object::Dictionary(tree)
}

// ---------------------------------------------------------------------------
// Output

/// Drop objects nothing reachable from the trailer refers to (linear time).
pub fn prune(doc: &mut Document) {
    let mut seen: HashSet<ObjectId> = HashSet::with_capacity(doc.objects.len());
    let mut stack: Vec<ObjectId> = Vec::new();
    fn refs(o: &Object, stack: &mut Vec<ObjectId>) {
        match o {
            Object::Reference(id) => stack.push(*id),
            Object::Array(a) => a.iter().for_each(|x| refs(x, stack)),
            Object::Dictionary(d) => d.iter().for_each(|(_, x)| refs(x, stack)),
            Object::Stream(s) => s.dict.iter().for_each(|(_, x)| refs(x, stack)),
            _ => {}
        }
    }
    doc.trailer.iter().for_each(|(_, o)| refs(o, &mut stack));
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(o) = doc.objects.get(&id) {
            refs(o, &mut stack);
        }
    }
    doc.objects.retain(|id, _| seen.contains(id));
}

/// Renumber objects 1..n in the order of `key`, with generation 0.
fn renumber<K: Ord>(doc: &mut Document, key: impl Fn(ObjectId) -> K) {
    let mut ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    ids.sort_by_cached_key(|id| key(*id));
    let map: HashMap<ObjectId, ObjectId> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, (i as u32 + 1, 0)))
        .collect();
    fn fix(o: &mut Object, map: &HashMap<ObjectId, ObjectId>) {
        match o {
            Object::Reference(id) => match map.get(id) {
                Some(n) => *id = *n,
                None => *o = Object::Null,
            },
            Object::Array(a) => a.iter_mut().for_each(|x| fix(x, map)),
            Object::Dictionary(d) => d.iter_mut().for_each(|(_, x)| fix(x, map)),
            Object::Stream(s) => s.dict.iter_mut().for_each(|(_, x)| fix(x, map)),
            _ => {}
        }
    }
    let objects = std::mem::take(&mut doc.objects);
    for (id, mut o) in objects {
        fix(&mut o, &map);
        doc.objects.insert(map[&id], o);
    }
    doc.trailer.iter_mut().for_each(|(_, o)| fix(o, &map));
    doc.max_id = ids.len() as u32;
}

/// Write a document compactly (object and cross-reference streams),
/// encrypting it with `encryption` when given.
pub fn save(
    doc: &mut Document,
    path: &Path,
    encryption: Option<&EncryptionState>,
) -> ToolResult<()> {
    let doc = std::mem::replace(doc, Document::with_version("1.7"));
    let bytes = crate::writer::write_compact(doc, encryption)?;
    std::fs::write(path, bytes)?;
    Ok(())
}

/// Add the key lengths lopdf leaves out of an AES encryption dictionary.
pub(crate) fn complete_encrypt(enc: &mut Dictionary) {
    let bits = match enc.get(b"V").and_then(Object::as_i64) {
        Ok(5) => 256,
        Ok(4) => 128,
        _ => return,
    };
    if !enc.has(b"Length") {
        enc.set("Length", Object::Integer(bits));
    }
    if let Ok(Object::Dictionary(cf)) = enc.get_mut(b"CF") {
        for (_, filter) in cf.iter_mut() {
            if let Object::Dictionary(f) = filter {
                if !f.has(b"Length") {
                    f.set("Length", Object::Integer(bits / 8));
                }
                if !f.has(b"AuthEvent") {
                    f.set("AuthEvent", Object::Name(b"DocOpen".to_vec()));
                }
            }
        }
    }
}

/// Give the document a file ID if it has none (required with encryption).
pub fn ensure_id(doc: &mut Document) {
    if doc.trailer.has(b"ID") {
        return;
    }
    let mut id = [0u8; 16];
    rand::fill(&mut id);
    let s = Object::String(id.to_vec(), lopdf::StringFormat::Hexadecimal);
    doc.trailer.set("ID", Object::Array(vec![s.clone(), s]));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(style: &str, value: i64) -> Label {
        Label {
            style: Some(style.as_bytes().to_vec()),
            prefix: None,
            value,
        }
    }

    #[test]
    fn compact_writer_packs_objects_also_when_encrypted() {
        let mut doc = Document::with_version("1.7");
        let pages = doc.new_object_id();
        let mut kids = vec![];
        for _ in 0..50 {
            let mut p = Dictionary::new();
            p.set("Type", Object::Name(b"Page".to_vec()));
            p.set("Parent", Object::Reference(pages));
            p.set(
                "MediaBox",
                Object::Array(vec![0.into(), 0.into(), 10.into(), 10.into()]),
            );
            kids.push(Object::Reference(doc.add_object(Object::Dictionary(p))));
        }
        let mut tree = Dictionary::new();
        tree.set("Type", Object::Name(b"Pages".to_vec()));
        tree.set("Count", Object::Integer(kids.len() as i64));
        tree.set("Kids", Object::Array(kids));
        doc.objects.insert(pages, Object::Dictionary(tree));
        let mut cat = Dictionary::new();
        cat.set("Type", Object::Name(b"Catalog".to_vec()));
        cat.set("Pages", Object::Reference(pages));
        let root = doc.add_object(Object::Dictionary(cat));
        doc.trailer.set("Root", Object::Reference(root));
        let mut plain = Vec::new();
        doc.clone().save_modern(&mut plain).unwrap();
        let packed = crate::writer::write_compact(doc.clone(), None).unwrap();
        assert!(
            packed.len() < plain.len(),
            "{} !< {}",
            packed.len(),
            plain.len()
        );
        let back = Document::load_mem(&packed).unwrap();
        assert_eq!(back.get_pages().len(), 50);
        // Encrypted files keep their object streams.
        let state = crate::crypt::aes256("", "owner", &[]).unwrap();
        let locked = crate::writer::write_compact(doc, Some(&state)).unwrap();
        assert!(String::from_utf8_lossy(&locked).contains("/ObjStm"));
        let back = Document::load_mem(&locked).unwrap();
        assert_eq!(back.get_pages().len(), 50);
    }

    #[test]
    fn labels_compress_into_runs() {
        let labels = [
            label("r", 3),
            label("r", 4),
            label("D", 1),
            label("D", 2),
            label("D", 7),
        ];
        let Object::Dictionary(tree) = labels_tree(&labels) else {
            panic!()
        };
        let nums = tree.get(b"Nums").unwrap().as_array().unwrap();
        let starts: Vec<i64> = nums
            .iter()
            .step_by(2)
            .map(|n| n.as_i64().unwrap())
            .collect();
        assert_eq!(starts, [0, 2, 4]);
        let st = |i: usize| {
            nums[i]
                .as_dict()
                .unwrap()
                .get(b"St")
                .ok()
                .map(|s| s.as_i64().unwrap())
        };
        assert_eq!(st(1), Some(3));
        assert_eq!(st(3), None);
        assert_eq!(st(5), Some(7));
    }

    #[test]
    fn label_lookup_uses_the_range_before_a_page() {
        let ranges = vec![
            LabelRange {
                start: 0,
                style: Some(b"r".to_vec()),
                prefix: None,
                first: 1,
            },
            LabelRange {
                start: 4,
                style: Some(b"D".to_vec()),
                prefix: None,
                first: 1,
            },
        ];
        assert_eq!(label_of(&ranges, 2), label("r", 3));
        assert_eq!(label_of(&ranges, 6), label("D", 3));
        assert_eq!(label_of(&[], 6), label("D", 7));
    }
}

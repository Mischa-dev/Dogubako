//! EPUB: the chapters in reading order, each read as HTML, with pictures
//! embedded as `data:` URLs, links between chapters turned into links inside
//! the document, and the title, authors and date from the package.

use crate::util::{assign_ids, normalize, walk_inlines};
use crate::{Block, Doc, Error, Inline, Meta};
use base64::Engine;
use roxmltree::Document;
use std::collections::HashMap;
use std::io::Read;

/// Largest part we read from the package, so a zip bomb cannot exhaust memory.
const MAX_PART: u64 = 64 * 1024 * 1024;
/// Most chapters we read.
const MAX_CHAPTERS: usize = 2000;

struct Package {
    zip: zip::ZipArchive<std::io::Cursor<Vec<u8>>>,
    /// Bytes read so far: a package's parts together may not pass MAX_PART * 4.
    total: u64,
}

impl Package {
    fn part(&mut self, name: &str) -> Option<Vec<u8>> {
        let f = self.zip.by_name(name).ok()?;
        if f.size() > MAX_PART || self.total + f.size() > 4 * MAX_PART {
            return None;
        }
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.take(MAX_PART).read_to_end(&mut buf).ok()?;
        self.total += buf.len() as u64;
        Some(buf)
    }

    fn text(&mut self, name: &str) -> Option<String> {
        self.part(name).map(|b| {
            String::from_utf8_lossy(&b)
                .trim_start_matches('\u{feff}')
                .to_string()
        })
    }
}

/// `target` relative to the folder `dir`, without `..` escaping the root;
/// percent-escapes decoded.
fn resolve(dir: &str, target: &str) -> String {
    let target = percent_decode(target);
    let mut parts: Vec<&str> = if target.starts_with('/') {
        vec![]
    } else {
        dir.split('/').filter(|p| !p.is_empty()).collect()
    };
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

pub fn read(input: &[u8]) -> Result<Doc, Error> {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(input.to_vec()))
        .map_err(|e| Error::Input(format!("not an EPUB file: {e}")))?;
    let mut pkg = Package { zip, total: 0 };
    let container = pkg.text("META-INF/container.xml").ok_or_else(|| {
        Error::Input("not an EPUB file: META-INF/container.xml is missing".into())
    })?;
    let opf_path = Document::parse(&container)
        .ok()
        .and_then(|d| {
            d.descendants()
                .find(|n| n.tag_name().name() == "rootfile")
                .and_then(|r| r.attribute("full-path"))
                .map(str::to_string)
        })
        .ok_or_else(|| Error::Input("broken EPUB: no package document".into()))?;
    let opf = pkg
        .text(&opf_path)
        .ok_or_else(|| Error::Input(format!("broken EPUB: {opf_path} is missing")))?;
    let opf = Document::parse(&opf).map_err(|e| Error::Input(format!("broken EPUB: {e}")))?;
    let base = dir_of(&opf_path).to_string();

    let mut meta = Meta::default();
    for n in opf.descendants().filter(|n| n.is_element()) {
        let text = || {
            normalize(vec![Inline::Text(
                n.text().unwrap_or("").trim().to_string(),
            )])
        };
        match n.tag_name().name() {
            "title" if meta.title.is_none() && n.text().is_some_and(|t| !t.trim().is_empty()) => {
                meta.title = Some(text())
            }
            "creator" if n.text().is_some_and(|t| !t.trim().is_empty()) => {
                meta.authors.push(text())
            }
            "date" if meta.date.is_none() && n.text().is_some_and(|t| !t.trim().is_empty()) => {
                meta.date = Some(text())
            }
            "language" if meta.lang.is_none() => meta.lang = n.text().map(|t| t.trim().to_string()),
            _ => {}
        }
    }
    // Manifest: id to (path, media type).
    let mut items: HashMap<&str, (String, &str)> = HashMap::new();
    for it in opf.descendants().filter(|n| n.tag_name().name() == "item") {
        if let (Some(id), Some(href)) = (it.attribute("id"), it.attribute("href")) {
            items.insert(
                id,
                (
                    resolve(&base, href),
                    it.attribute("media-type").unwrap_or(""),
                ),
            );
        }
    }
    let nav: Option<String> = opf
        .descendants()
        .find(|n| {
            n.tag_name().name() == "item"
                && n.attribute("properties")
                    .is_some_and(|p| p.split_whitespace().any(|w| w == "nav"))
        })
        .and_then(|n| n.attribute("id"))
        .and_then(|id| items.get(id))
        .map(|(p, _)| p.clone());
    let spine: Vec<String> = opf
        .descendants()
        .filter(|n| n.tag_name().name() == "itemref")
        .filter(|n| n.attribute("linear") != Some("no"))
        .filter_map(|n| n.attribute("idref"))
        .filter_map(|id| items.get(id))
        .filter(|(_, mt)| mt.contains("html"))
        .map(|(p, _)| p.clone())
        .filter(|p| Some(p) != nav.as_ref())
        .take(MAX_CHAPTERS)
        .collect();
    if spine.is_empty() {
        return Err(Error::Input(
            "broken EPUB: the reading order is empty".into(),
        ));
    }

    let mut blocks = vec![];
    let mut media: HashMap<String, Option<String>> = HashMap::new();
    for path in &spine {
        let Some(xhtml) = pkg.text(path) else {
            continue;
        };
        let mut doc = super::html::read(&xhtml);
        let dir = dir_of(path).to_string();
        let mut missing = vec![];
        walk_inlines(&mut doc.blocks, &mut |v| {
            for i in v.iter_mut() {
                match i {
                    Inline::Image { url, .. } if !url.contains(':') => {
                        let p = resolve(&dir, url.split('#').next().unwrap_or(""));
                        match media.get(&p) {
                            Some(Some(data)) => *url = data.clone(),
                            Some(None) => {}
                            None => {
                                missing.push(p.clone());
                                *url = format!("\u{0}{p}");
                            }
                        }
                    }
                    // Links between chapters point at the anchor alone; a
                    // link to a whole chapter has nothing left to point at.
                    Inline::Link { url, .. } if !url.contains(':') => match url.split_once('#') {
                        Some((_, frag)) => *url = format!("#{frag}"),
                        None => url.clear(),
                    },
                    _ => {}
                }
            }
        });
        for p in missing {
            let data = pkg.part(&p).and_then(|bytes| {
                let mime = items
                    .values()
                    .find(|(ip, _)| *ip == p)
                    .map(|(_, mt)| *mt)
                    .filter(|m| m.starts_with("image/"))?;
                let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                Some(format!("data:{mime};base64,{b64}"))
            });
            media.insert(p, data);
        }
        walk_inlines(&mut doc.blocks, &mut |v| {
            for i in v.iter_mut() {
                if let Inline::Image { url, .. } = i {
                    if let Some(p) = url.strip_prefix('\u{0}') {
                        *url = media.get(p).cloned().flatten().unwrap_or_default();
                    }
                }
            }
            if v.iter().any(|i| matches!(i, Inline::Link { url, .. } | Inline::Image { url, .. } if url.is_empty())) {
                *v = std::mem::take(v)
                    .into_iter()
                    .flat_map(|i| match i {
                        Inline::Link { url, content, .. } if url.is_empty() => content,
                        Inline::Image { url, alt, .. } if url.is_empty() => alt,
                        i => vec![i],
                    })
                    .collect();
            }
        });
        // A title page only repeats the metadata.
        let known: Vec<String> = meta
            .title
            .iter()
            .chain(meta.authors.iter())
            .chain(meta.date.iter())
            .map(|v| crate::util::stringify(v))
            .collect();
        let title_page = !doc.blocks.is_empty()
            && doc.blocks.iter().all(|b| match b {
                Block::Heading { content: v, .. } | Block::Para(v) | Block::Plain(v) => {
                    known.contains(&crate::util::stringify(v))
                }
                Block::Div { blocks, .. } => blocks.iter().all(|b| match b {
                    Block::Para(v) | Block::Plain(v) | Block::Heading { content: v, .. } => {
                        known.contains(&crate::util::stringify(v))
                    }
                    _ => false,
                }),
                _ => false,
            });
        if !title_page {
            blocks.extend(doc.blocks);
        }
    }
    // The title page some writers add repeats the title as a heading.
    if let (Some(t), Some(Block::Heading { content, .. })) = (&meta.title, blocks.first()) {
        if crate::util::stringify(t) == crate::util::stringify(content) {
            blocks.remove(0);
        }
    }
    assign_ids(&mut blocks);
    Ok(Doc { meta, blocks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, Writer};
    use std::io::Write;

    #[test]
    fn round_trips_our_own_writer() {
        let src = "---\ntitle: Book\nauthor: Ada\n---\n\n# One\n\nSee [two](#two) and a note.[^1]\n\n- [x] done\n- [ ] open\n\n# Two\n\nMath $x^2$.\n\n![dot](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC)\n\n[^1]: The note.\n";
        let doc = crate::read(src.as_bytes(), crate::Reader::Markdown).unwrap();
        let bytes = crate::write(&doc, Writer::Epub, &Options::default());
        let back = read(&bytes).unwrap();
        assert_eq!(
            crate::util::stringify(back.meta.title.as_ref().unwrap()),
            "Book"
        );
        let md = crate::write_text(&back, Writer::Markdown, &Options::default());
        for want in [
            "# One",
            "See [two](#two) and a note.[^1]",
            "- [x] done\n- [ ] open",
            "$x^2$",
            "![dot](data:image/png;base64,",
            "[^1]: The note.",
        ] {
            assert!(md.contains(want), "missing {want:?} in\n{md}");
        }
        assert!(
            !md.contains("Ada"),
            "the title page is metadata only:\n{md}"
        );
    }

    #[test]
    fn rejects_broken_packages() {
        assert!(read(b"not a zip").is_err());
        let mut out = std::io::Cursor::new(vec![]);
        let mut z = zip::ZipWriter::new(&mut out);
        z.start_file("mimetype", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"application/epub+zip").unwrap();
        z.finish().unwrap();
        assert!(read(&out.into_inner()).is_err());
    }

    #[test]
    fn paths_stay_inside_the_package() {
        assert_eq!(
            resolve("OEBPS/text", "../images/a%20b.png"),
            "OEBPS/images/a b.png"
        );
        assert_eq!(resolve("a", "../../../../etc/passwd"), "etc/passwd");
    }
}

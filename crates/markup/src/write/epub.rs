//! EPUB 3: one XHTML chapter per top-level heading, a navigation document
//! with the heading outline, MathML for formulas and embedded images.

use super::media::{decode_data_url, Package};
use crate::util::{stringify, walk_inlines, xml_escape as esc};
use crate::{Block, Doc, Inline, Options};
use std::collections::HashMap;

const CSS: &str = "body { margin: 5%; text-align: justify; font-size: medium; line-height: 1.4; }
code { font-family: monospace; }
h1, h2, h3, h4, h5, h6 { text-align: left; }
h1.title { text-align: center; }
p.author, p.date { text-align: center; }
pre { white-space: pre-wrap; }
img { max-width: 100%; }
blockquote { margin-left: 1em; padding-left: 1em; border-left: 2px solid #ccc; }
table { border-collapse: collapse; }
th, td { border-bottom: 1px solid #ccc; padding: 0.2em 0.5em; }
ul.task-list { list-style: none; }
.footnotes { font-size: 0.9em; }
";

struct Chapter {
    file: String,
    title: String,
    blocks: Vec<Block>,
}

pub fn write(doc: &Doc, opts: &Options) -> Vec<u8> {
    let mut doc = doc.clone();
    let media = embed_images(&mut doc.blocks);
    let title = doc
        .meta
        .title
        .as_ref()
        .map(|t| stringify(t))
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            if opts.fallback_title.is_empty() {
                "Untitled".into()
            } else {
                opts.fallback_title.clone()
            }
        });
    let lang = doc.meta.lang.clone().unwrap_or_else(|| "en".into());
    let mut chapters = split(&doc.blocks);
    link_across(&mut chapters);

    let page = |title: &str, body: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{l}\" xml:lang=\"{l}\">\n<head>\n<meta charset=\"utf-8\" />\n<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"../styles/stylesheet.css\" />\n</head>\n<body>\n{body}</body>\n</html>\n",
            esc(title),
            l = esc(&lang)
        )
    };

    let mut pkg = Package::new();
    pkg.stored("mimetype", b"application/epub+zip");
    pkg.file(
        "META-INF/container.xml",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"EPUB/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>\n",
    );

    // Title page.
    let mut tp = format!(
        "<section epub:type=\"titlepage\">\n<h1 class=\"title\">{}</h1>\n",
        esc(&title)
    );
    for a in &doc.meta.authors {
        tp.push_str(&format!("<p class=\"author\">{}</p>\n", esc(&stringify(a))));
    }
    if let Some(d) = &doc.meta.date {
        tp.push_str(&format!("<p class=\"date\">{}</p>\n", esc(&stringify(d))));
    }
    tp.push_str("</section>\n");
    pkg.file("EPUB/text/title_page.xhtml", page(&title, &tp).as_bytes());

    let mut has_math = vec![];
    for c in &chapters {
        let body = super::html::body(&c.blocks, true);
        has_math.push(body.contains("<math"));
        pkg.file(
            &format!("EPUB/text/{}", c.file),
            page(
                if c.title.trim().is_empty() {
                    &title
                } else {
                    &c.title
                },
                &body,
            )
            .as_bytes(),
        );
    }

    // Navigation: every heading down to level 3.
    let mut nav = String::from("<nav epub:type=\"toc\" id=\"toc\">\n<h1 id=\"toc-title\">Contents</h1>\n<ol class=\"toc\">\n");
    let mut toc_entries = vec![];
    for c in &chapters {
        for b in &c.blocks {
            if let Block::Heading { level, id, content } = b {
                if *level <= 3 {
                    let href = if id.is_empty() {
                        c.file.clone()
                    } else {
                        format!("{}#{}", c.file, id)
                    };
                    toc_entries.push((*level, href, stringify(content)));
                }
            }
        }
    }
    if toc_entries.is_empty() {
        toc_entries.push((1, chapters[0].file.clone(), title.clone()));
    }
    nav.push_str(&toc_list(&toc_entries));
    nav.push_str("</ol>\n</nav>\n<nav epub:type=\"landmarks\" id=\"landmarks\" hidden=\"hidden\">\n<ol>\n<li><a href=\"text/title_page.xhtml\" epub:type=\"titlepage\">Title Page</a></li>\n");
    nav.push_str(&format!(
        "<li><a href=\"text/{}\" epub:type=\"bodymatter\">Start of content</a></li>\n</ol>\n</nav>\n",
        chapters[0].file
    ));
    let nav_page = page(&title, &nav).replace("../styles/", "styles/");
    pkg.file("EPUB/nav.xhtml", nav_page.as_bytes());
    pkg.file("EPUB/styles/stylesheet.css", CSS.as_bytes());

    let mut manifest = String::from(
        "<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n<item id=\"css\" href=\"styles/stylesheet.css\" media-type=\"text/css\"/>\n<item id=\"title_page\" href=\"text/title_page.xhtml\" media-type=\"application/xhtml+xml\"/>\n",
    );
    let mut spine = String::from("<itemref idref=\"title_page\" linear=\"yes\"/>\n");
    for (i, c) in chapters.iter().enumerate() {
        let props = if has_math[i] {
            " properties=\"mathml\""
        } else {
            ""
        };
        manifest.push_str(&format!(
            "<item id=\"ch{i}\" href=\"text/{}\" media-type=\"application/xhtml+xml\"{props}/>\n",
            c.file
        ));
        spine.push_str(&format!("<itemref idref=\"ch{i}\"/>\n"));
    }
    for (i, (name, mime, bytes)) in media.iter().enumerate() {
        manifest.push_str(&format!(
            "<item id=\"img{i}\" href=\"media/{name}\" media-type=\"{mime}\"/>\n"
        ));
        pkg.file(&format!("EPUB/media/{name}"), bytes);
    }
    let creators: String = doc
        .meta
        .authors
        .iter()
        .enumerate()
        .map(|(i, a)| {
            format!(
                "<dc:creator id=\"creator{i}\">{}</dc:creator>\n",
                esc(&stringify(a))
            )
        })
        .collect();
    let date = doc
        .meta
        .date
        .as_ref()
        .map(|d| stringify(d))
        .filter(|d| looks_like_date(d))
        .map(|d| format!("<dc:date>{}</dc:date>\n", esc(&d)))
        .unwrap_or_default();
    let ident = format!("urn:uuid:{}", pseudo_uuid(&title, &chapters));
    let opf = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package version=\"3.0\" xmlns=\"http://www.idpf.org/2007/opf\" unique-identifier=\"epub-id-1\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<dc:identifier id=\"epub-id-1\">{ident}</dc:identifier>\n<dc:title id=\"epub-title-1\">{}</dc:title>\n{creators}{date}<dc:language>{}</dc:language>\n<meta property=\"dcterms:modified\">2000-01-01T00:00:00Z</meta>\n</metadata>\n<manifest>\n{manifest}</manifest>\n<spine>\n{spine}</spine>\n</package>\n",
        esc(&title),
        esc(&lang)
    );
    pkg.file("EPUB/content.opf", opf.as_bytes());
    pkg.finish()
}

/// Chapters start at each heading of the top level used in the document.
fn split(blocks: &[Block]) -> Vec<Chapter> {
    let top = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Heading { level, .. } => Some(*level),
            _ => None,
        })
        .min();
    let mut out: Vec<Chapter> = vec![];
    for b in blocks {
        let starts = matches!(b, Block::Heading { level, .. } if Some(*level) == top);
        if starts || out.is_empty() {
            let title = match b {
                Block::Heading { content, .. } if starts => stringify(content),
                _ => String::new(),
            };
            out.push(Chapter {
                file: format!("ch{:03}.xhtml", out.len() + 1),
                title,
                blocks: vec![],
            });
        }
        out.last_mut().unwrap().blocks.push(b.clone());
    }
    if out.is_empty() {
        out.push(Chapter {
            file: "ch001.xhtml".into(),
            title: String::new(),
            blocks: vec![],
        });
    }
    out
}

/// `#id` links to a heading in another chapter point at that chapter's file.
fn link_across(chapters: &mut [Chapter]) {
    let mut home: HashMap<String, String> = HashMap::new();
    for c in chapters.iter() {
        collect_ids(&c.blocks, &c.file, &mut home);
    }
    for c in chapters.iter_mut() {
        let me = c.file.clone();
        walk_inlines(&mut c.blocks, &mut |v| {
            for i in v.iter_mut() {
                if let Inline::Link { url, content, .. } = i {
                    // Relative links point at files the book does not carry.
                    let scheme = url.split_once(':').is_some_and(|(s, _)| {
                        !s.is_empty()
                            && s.chars()
                                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
                    });
                    if !scheme && !url.starts_with('#') {
                        *i = Inline::Span(std::mem::take(content));
                        continue;
                    }
                    if let Some(id) = url.strip_prefix('#') {
                        if let Some(file) = home.get(id) {
                            if *file != me {
                                *url = format!("{file}#{id}");
                            }
                        }
                    }
                }
            }
        });
    }
}

fn collect_ids(blocks: &[Block], file: &str, home: &mut HashMap<String, String>) {
    for b in blocks {
        match b {
            Block::Heading { id, .. } if !id.is_empty() => {
                home.insert(id.clone(), file.to_string());
            }
            Block::Quote(b) | Block::Div { blocks: b, .. } => collect_ids(b, file, home),
            _ => {}
        }
    }
}

/// Data-URL images become package files; other images become their alt text.
fn embed_images(blocks: &mut [Block]) -> Vec<(String, &'static str, Vec<u8>)> {
    let mut media = vec![];
    walk_inlines(blocks, &mut |v| {
        for i in v.iter_mut() {
            if let Inline::Image { url, alt, .. } = i {
                match decode_data_url(url) {
                    Some(img) => {
                        let name = format!("file{}.{}", media.len(), img.ext);
                        *url = format!("../media/{name}");
                        media.push((name, img.mime, img.bytes));
                    }
                    None => *i = Inline::Span(std::mem::take(alt)),
                }
            }
        }
    });
    media
}

fn toc_list(entries: &[(u8, String, String)]) -> String {
    // Nest by level: each entry closes deeper lists before it.
    let mut s = String::new();
    let mut stack: Vec<u8> = vec![];
    for (level, href, text) in entries {
        while let Some(&top) = stack.last() {
            if top <= *level {
                break;
            }
            if stack.len() == 1 {
                // Shallower than the first entry: a sibling at the outer level.
                stack[0] = *level;
            } else {
                s.push_str("</li>\n</ol>\n");
                stack.pop();
            }
        }
        match stack.last() {
            Some(&top) if top == *level => s.push_str("</li>\n"),
            Some(_) => s.push_str("\n<ol>\n"),
            None => {}
        }
        if stack.last() != Some(level) {
            stack.push(*level);
        }
        s.push_str(&format!(
            "<li><a href=\"text/{}\">{}</a>",
            esc(href),
            esc(text)
        ));
    }
    if !stack.is_empty() {
        s.push_str("</li>\n");
        for _ in 1..stack.len() {
            s.push_str("</ol>\n</li>\n");
        }
    }
    s
}

fn looks_like_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 4 && b[..4].iter().all(u8::is_ascii_digit)
}

/// A stable identifier from the content, so the same input gives the same file.
fn pseudo_uuid(title: &str, chapters: &[Chapter]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut feed = |s: &str| {
        for b in s.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
            h2 = (h2 ^ b as u64)
                .wrapping_mul(0x5851_f42d_4c95_7f2d)
                .rotate_left(17);
        }
    };
    feed(title);
    for c in chapters {
        feed(&c.title);
        feed(&format!("{:?}", c.blocks));
    }
    let x = format!("{h:016x}{h2:016x}");
    format!(
        "{}-{}-4{}-8{}-{}",
        &x[0..8],
        &x[8..12],
        &x[13..16],
        &x[17..20],
        &x[20..32]
    )
}

//! LaTeX.

use crate::util::stringify;
use crate::{Align, Block, Doc, Inline, ListKind, Options};

const PREAMBLE: &str = r"\documentclass{article}
\usepackage{amsmath,amssymb}
\usepackage{iftex}
\ifPDFTeX
  \usepackage[T1]{fontenc}
  \usepackage[utf8]{inputenc}
  \usepackage{textcomp}
\else
  \usepackage{unicode-math}
\fi
\usepackage{lmodern}
\usepackage{graphicx}
\makeatletter
\def\maxwidth{\ifdim\Gin@nat@width>\linewidth\linewidth\else\Gin@nat@width\fi}
\makeatother
\setkeys{Gin}{width=\maxwidth,keepaspectratio}
\usepackage{longtable,booktabs,array}
\usepackage{fancyvrb}
\usepackage[normalem]{ulem}
\usepackage{xcolor}
\setlength{\emergencystretch}{3em}
\providecommand{\tightlist}{\setlength{\itemsep}{0pt}\setlength{\parskip}{0pt}}
\usepackage{hyperref}
\hypersetup{hidelinks}
";

pub fn write(doc: &Doc, opts: &Options) -> String {
    let body = blocks(&doc.blocks);
    if !opts.standalone {
        return body;
    }
    let mut head = String::from(PREAMBLE);
    if let Some(lang) = &doc.meta.lang {
        head.push_str(&format!("% language: {}\n", lang.replace(['\n', '%'], "")));
    }
    let has_title = doc.meta.title.is_some();
    if let Some(t) = &doc.meta.title {
        head.push_str(&format!("\\title{{{}}}\n", inlines(t)));
    }
    if !doc.meta.authors.is_empty() {
        let a: Vec<String> = doc.meta.authors.iter().map(|a| inlines(a)).collect();
        head.push_str(&format!("\\author{{{}}}\n", a.join(" \\and ")));
    }
    head.push_str(&format!(
        "\\date{{{}}}\n",
        doc.meta
            .date
            .as_ref()
            .map(|d| inlines(d))
            .unwrap_or_default()
    ));
    format!(
        "{head}\n\\begin{{document}}\n{}\n{body}\n\n\\end{{document}}\n",
        if has_title { "\\maketitle\n" } else { "" }
    )
}

pub fn escape(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '\\' => o.push_str("\\textbackslash{}"),
            '{' | '}' | '#' | '$' | '%' | '&' | '_' => {
                o.push('\\');
                o.push(c);
            }
            '~' => o.push_str("\\textasciitilde{}"),
            '^' => o.push_str("\\^{}"),
            '<' => o.push_str("\\textless{}"),
            '>' => o.push_str("\\textgreater{}"),
            '|' => o.push_str("\\textbar{}"),
            '“' => o.push_str("``"),
            '”' => o.push_str("''"),
            '‘' => o.push('`'),
            '’' => o.push('\''),
            '–' => o.push_str("--"),
            '—' => o.push_str("---"),
            '…' => o.push_str("\\ldots{}"),
            '\u{a0}' => o.push('~'),
            _ => o.push(c),
        }
    }
    o
}

fn blocks(bs: &[Block]) -> String {
    bs.iter()
        .map(block)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn block(b: &Block) -> String {
    match b {
        Block::Para(i) | Block::Plain(i) => {
            if let [Inline::Image { url, alt, .. }] = i.as_slice() {
                if matches!(b, Block::Para(_)) {
                    let cap = inlines(alt);
                    return format!(
                        "\\begin{{figure}}\n\\centering\n\\includegraphics{{{}}}\n\\caption{{{cap}}}\n\\end{{figure}}",
                        url_arg(url)
                    );
                }
            }
            inlines(i)
        }
        Block::Heading { level, id, content } => {
            let cmd = match level {
                1 => "section",
                2 => "subsection",
                3 => "subsubsection",
                4 => "paragraph",
                _ => "subparagraph",
            };
            let label = if id.is_empty() {
                String::new()
            } else {
                format!("\\label{{{}}}", id.replace(['{', '}', '\\', '#', '%'], ""))
            };
            format!("\\{cmd}{{{}}}{label}", inlines(content))
        }
        Block::Code { text, .. } => format!(
            "\\begin{{verbatim}}\n{}\n\\end{{verbatim}}",
            text.replace("\\end{verbatim}", "\\end {verbatim}")
        ),
        Block::Quote(b) => format!("\\begin{{quote}}\n{}\n\\end{{quote}}", blocks(b)),
        Block::List { kind, tight, items } => {
            let (env, start) = match kind {
                ListKind::Bullet => ("itemize", None),
                ListKind::Ordered(n) => ("enumerate", Some(*n)),
            };
            let mut s = format!("\\begin{{{env}}}\n");
            if let Some(n) = start.filter(|n| *n != 1) {
                s.push_str(&format!(
                    "\\setcounter{{enumi}}{{{}}}\n",
                    n.saturating_sub(1)
                ));
            }
            if *tight {
                s.push_str("\\tightlist\n");
            }
            for it in items {
                let mark = match it.task {
                    Some(true) => "[$\\boxtimes$]",
                    Some(false) => "[$\\square$]",
                    None => "",
                };
                s.push_str(&format!(
                    "\\item{mark}\n  {}\n",
                    blocks(&it.blocks).replace('\n', "\n  ")
                ));
            }
            s.push_str(&format!("\\end{{{env}}}"));
            s
        }
        Block::Definitions(d) => {
            let mut s = String::from("\\begin{description}\n");
            for (t, defs) in d {
                s.push_str(&format!("\\item[{}]\n", inlines(t)));
                for def in defs {
                    s.push_str(&format!("  {}\n", blocks(def).replace('\n', "\n  ")));
                }
            }
            s.push_str("\\end{description}");
            s
        }
        Block::Table(t) => {
            let cols = t.aligns.len().max(1);
            let spec: String = (0..cols)
                .map(|j| match t.aligns.get(j).copied().unwrap_or_default() {
                    Align::Center => 'c',
                    Align::Right => 'r',
                    _ => 'l',
                })
                .collect();
            let row = |r: &Vec<Vec<Block>>| {
                r.iter()
                    .map(|c| blocks(c).replace("\n\n", " "))
                    .collect::<Vec<_>>()
                    .join(" & ")
                    + " \\\\"
            };
            let mut s = format!("\\begin{{longtable}}[]{{@{{}}{spec}@{{}}}}\n");
            if !t.caption.is_empty() {
                s.push_str(&format!(
                    "\\caption{{{}}}\\tabularnewline\n",
                    inlines(&t.caption)
                ));
            }
            s.push_str("\\toprule\\noalign{}\n");
            if !t.head.is_empty() {
                for r in &t.head {
                    s.push_str(&row(r));
                    s.push('\n');
                }
                s.push_str("\\midrule\\noalign{}\n\\endhead\n");
            }
            for r in &t.rows {
                s.push_str(&row(r));
                s.push('\n');
            }
            s.push_str("\\bottomrule\\noalign{}\n\\end{longtable}");
            s
        }
        Block::Rule => "\\begin{center}\\rule{0.5\\linewidth}{0.5pt}\\end{center}".into(),
        Block::Raw { format, text } => {
            if format == "latex" || format == "tex" {
                text.clone()
            } else {
                String::new()
            }
        }
        Block::Div { blocks: b, .. } => blocks(b),
    }
}

fn url_arg(u: &str) -> String {
    u.replace('\\', "/").replace(['{', '}', '%', '#'], "")
}

fn inlines(v: &[Inline]) -> String {
    let mut s = String::new();
    for i in v {
        match i {
            Inline::Text(t) => s.push_str(&escape(t)),
            Inline::Space => s.push(' '),
            Inline::SoftBreak => s.push('\n'),
            Inline::LineBreak => s.push_str("\\\\\n"),
            Inline::Emph(c) => s.push_str(&format!("\\emph{{{}}}", inlines(c))),
            Inline::Strong(c) => s.push_str(&format!("\\textbf{{{}}}", inlines(c))),
            Inline::Strike(c) => s.push_str(&format!("\\sout{{{}}}", inlines(c))),
            Inline::Super(c) => s.push_str(&format!("\\textsuperscript{{{}}}", inlines(c))),
            Inline::Sub(c) => s.push_str(&format!("\\textsubscript{{{}}}", inlines(c))),
            Inline::Underline(c) => s.push_str(&format!("\\uline{{{}}}", inlines(c))),
            Inline::SmallCaps(c) => s.push_str(&format!("\\textsc{{{}}}", inlines(c))),
            Inline::Span(c) => s.push_str(&inlines(c)),
            Inline::Quoted { double, content } => {
                if *double {
                    s.push_str(&format!("``{}''", inlines(content)));
                } else {
                    s.push_str(&format!("`{}'", inlines(content)));
                }
            }
            Inline::Code(t) => s.push_str(&format!("\\texttt{{{}}}", escape(t))),
            Inline::Link { url, content, .. } => {
                let text = inlines(content);
                let u = url
                    .replace('\\', "\\\\")
                    .replace('#', "\\#")
                    .replace('%', "\\%")
                    .replace(['{', '}'], "");
                if stringify(content) == *url {
                    s.push_str(&format!("\\url{{{u}}}"));
                } else if let Some(anchor) = url.strip_prefix('#') {
                    s.push_str(&format!(
                        "\\hyperref[{}]{{{text}}}",
                        anchor.replace(['{', '}', ']'], "")
                    ));
                } else {
                    s.push_str(&format!("\\href{{{u}}}{{{text}}}"));
                }
            }
            Inline::Image { url, .. } => {
                s.push_str(&format!("\\includegraphics{{{}}}", url_arg(url)))
            }
            Inline::Math { display, tex } => {
                if *display {
                    s.push_str(&format!("\\[{tex}\\]"));
                } else {
                    s.push_str(&format!("\\({tex}\\)"));
                }
            }
            Inline::Note(b) => s.push_str(&format!("\\footnote{{{}}}", blocks(b))),
            Inline::Raw { format, text } => {
                if format == "latex" || format == "tex" {
                    s.push_str(text);
                }
            }
        }
    }
    s
}

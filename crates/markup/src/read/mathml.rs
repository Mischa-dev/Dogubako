//! MathML (as LibreOffice, EPUB and our own writers produce it) into TeX.
//! A TeX annotation, when present, is taken as it is.

use super::omml::{escape_text, symbol};
use roxmltree::Node;

/// Deepest nesting we follow, so a hostile file cannot overflow the stack.
const MAX_DEPTH: usize = 64;

/// TeX for a `<math>` element (or any MathML element).
pub fn to_tex(n: &Node) -> String {
    if let Some(a) = n.descendants().find(|d| {
        d.tag_name().name() == "annotation"
            && matches!(
                d.attribute("encoding"),
                Some("application/x-tex" | "TeX" | "LaTeX")
            )
    }) {
        return a.text().unwrap_or("").trim().to_string();
    }
    let mut s = String::new();
    seq(n, &mut s, 0);
    s.trim().to_string()
}

fn kids<'a, 'i>(n: &Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    n.children().filter(|c| c.is_element()).collect()
}

fn seq(n: &Node, out: &mut String, d: usize) {
    if d > MAX_DEPTH {
        return;
    }
    for c in kids(n) {
        elem(&c, out, d + 1);
    }
}

fn one(n: Option<&Node>, d: usize) -> String {
    let mut s = String::new();
    if let Some(n) = n {
        elem(n, &mut s, d + 1);
    }
    s.trim().to_string()
}

fn braced(n: Option<&Node>, d: usize) -> String {
    format!("{{{}}}", one(n, d))
}

/// A base for scripts: one symbol bare, anything longer in braces.
fn base(n: Option<&Node>, d: usize) -> String {
    let b = one(n, d);
    let simple = b.chars().count() == 1
        || (b.starts_with('\\') && b[1..].trim_end().chars().all(|c| c.is_ascii_alphabetic()));
    if simple {
        b.trim_end().to_string()
    } else {
        format!("{{{b}}}")
    }
}

fn push(out: &mut String, tok: &str) {
    let word = out.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if word.len() < out.len()
        && word.ends_with('\\')
        && tok.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        out.push(' ');
    }
    out.push_str(tok);
}

fn text_of(n: &Node) -> String {
    n.descendants()
        .filter(|t| t.is_text())
        .filter_map(|t| t.text())
        .collect::<String>()
}

fn chars(t: &str) -> String {
    t.trim().chars().map(symbol).collect()
}

fn elem(n: &Node, out: &mut String, d: usize) {
    if d > MAX_DEPTH {
        return;
    }
    let k = kids(n);
    match n.tag_name().name() {
        "mi" => {
            let t = text_of(n);
            let t = t.trim();
            let normal = n.attribute("mathvariant") == Some("normal");
            let known = [
                "sin", "cos", "tan", "log", "ln", "exp", "lim", "max", "min", "det", "sup", "inf",
            ];
            if t.chars().count() > 1 && known.contains(&t) {
                push(out, &format!("\\{t} "));
            } else if t.chars().count() > 1 && t.chars().all(|c| c.is_ascii_alphabetic()) {
                push(out, &format!("\\mathrm{{{t}}}"));
            } else if normal && t.chars().all(|c| c.is_ascii_alphabetic()) {
                push(out, &format!("\\mathrm{{{t}}}"));
            } else {
                push(out, &chars(t));
            }
        }
        "mn" => push(out, &chars(&text_of(n))),
        "mo" => {
            let t = text_of(n);
            let t = t.trim();
            let s = match t {
                "⁡" | "⁢" | "⁣" | "" => String::new(),
                "lim" | "max" | "min" | "sin" | "cos" | "log" => format!("\\{t} "),
                _ => chars(t),
            };
            push(out, &s);
        }
        "mtext" | "ms" => {
            let t = text_of(n);
            if !t.trim().is_empty() {
                push(out, &format!("\\text{{{}}}", escape_text(&t)));
            }
        }
        "mspace" => push(out, "\\,"),
        "msup" => push(
            out,
            &format!("{}^{}", base(k.first(), d), braced(k.get(1), d)),
        ),
        "msub" => push(
            out,
            &format!("{}_{}", base(k.first(), d), braced(k.get(1), d)),
        ),
        "msubsup" => push(
            out,
            &format!(
                "{}_{}^{}",
                base(k.first(), d),
                braced(k.get(1), d),
                braced(k.get(2), d)
            ),
        ),
        "munder" | "mover" | "munderover" => {
            let b = one(k.first(), d);
            let accent = |s: &str| match s {
                "^" | "ˆ" | "\u{302}" => Some("\\hat"),
                "~" | "˜" | "\u{303}" => Some("\\tilde"),
                "¯" | "‾" | "_" | "\u{304}" | "\u{305}" => Some("\\bar"),
                "→" | "\u{20D7}" => Some("\\vec"),
                "˙" | "\u{307}" | "." => Some("\\dot"),
                "¨" | "\u{308}" => Some("\\ddot"),
                "⏞" => Some("\\overbrace"),
                _ => None,
            };
            let name = n.tag_name().name();
            if name == "mover" {
                let top = k.get(1).map(text_of).unwrap_or_default();
                let top = top.trim();
                // Our writer puts a spacing accent over the base.
                if let Some(cmd) = accent(top) {
                    push(out, &format!("{cmd}{{{b}}}"));
                    return;
                }
                push(out, &format!("\\overset{}{{{b}}}", braced(k.get(1), d)));
            } else if name == "munder" {
                let below = one(k.get(1), d);
                if matches!(
                    b.trim(),
                    "\\lim" | "\\max" | "\\min" | "\\sup" | "\\inf" | "\\sum" | "\\prod"
                ) || b.starts_with("\\lim")
                {
                    push(out, &format!("{}_{{{below}}}", b.trim()));
                } else if below.trim() == "_" || below.trim() == "‾" {
                    push(out, &format!("\\underline{{{b}}}"));
                } else {
                    push(out, &format!("\\underset{{{below}}}{{{b}}}"));
                }
            } else {
                push(
                    out,
                    &format!(
                        "{}_{}^{}",
                        base(k.first(), d),
                        braced(k.get(1), d),
                        braced(k.get(2), d)
                    ),
                );
            }
        }
        "mfrac" => {
            let cmd = if n
                .attribute("linethickness")
                .is_some_and(|t| t == "0" || t == "0pt")
            {
                "\\binom"
            } else {
                "\\frac"
            };
            push(
                out,
                &format!("{cmd}{}{}", braced(k.first(), d), braced(k.get(1), d)),
            );
        }
        "msqrt" => {
            let mut s = String::new();
            seq(n, &mut s, d);
            push(out, &format!("\\sqrt{{{}}}", s.trim()));
        }
        "mroot" => push(
            out,
            &format!("\\sqrt[{}]{}", one(k.get(1), d), braced(k.first(), d)),
        ),
        "mfenced" => {
            let open = n.attribute("open").unwrap_or("(");
            let close = n.attribute("close").unwrap_or(")");
            let parts: Vec<String> = k.iter().map(|c| one(Some(c), d)).collect();
            push(
                out,
                &format!(
                    "\\left{} {} \\right{}",
                    fence(open),
                    parts.join(", "),
                    fence(close)
                ),
            );
        }
        "mtable" => {
            let rows: Vec<String> = k
                .iter()
                .filter(|r| matches!(r.tag_name().name(), "mtr" | "mlabeledtr"))
                .map(|r| {
                    kids(r)
                        .iter()
                        .filter(|c| c.tag_name().name() == "mtd")
                        .map(|c| {
                            let mut s = String::new();
                            seq(c, &mut s, d);
                            s.trim().to_string()
                        })
                        .collect::<Vec<_>>()
                        .join(" & ")
                })
                .collect();
            push(
                out,
                &format!("\\begin{{matrix}} {} \\end{{matrix}}", rows.join(" \\\\ ")),
            );
        }
        "annotation" | "annotation-xml" | "none" | "mprescripts" | "maligngroup" | "malignmark" => {
        }
        "semantics" => {
            if let Some(first) = k.first() {
                elem(first, out, d + 1);
            }
        }
        "mphantom" => {}
        _ => seq(n, out, d),
    }
}

fn fence(c: &str) -> String {
    match c {
        "" => ".".into(),
        "{" => "\\{".into(),
        "}" => "\\}".into(),
        "⟨" | "〈" => "\\langle".into(),
        "⟩" | "〉" => "\\rangle".into(),
        "‖" => "\\|".into(),
        other => other.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tex(xml: &str) -> String {
        let src = format!(r#"<math xmlns="http://www.w3.org/1998/Math/MathML">{xml}</math>"#);
        let doc = roxmltree::Document::parse(&src).unwrap();
        to_tex(&doc.root_element())
    }

    #[test]
    fn reads_common_layouts() {
        assert_eq!(tex("<mfrac><mi>a</mi><mi>b</mi></mfrac>"), "\\frac{a}{b}");
        assert_eq!(
            tex("<msup><mi>x</mi><mn>2</mn></msup><mo>+</mo><mi>α</mi>"),
            "x^{2}+\\alpha"
        );
        assert_eq!(tex("<mroot><mi>x</mi><mn>3</mn></mroot>"), "\\sqrt[3]{x}");
        assert_eq!(
            tex("<munderover><mo>∑</mo><mrow><mi>i</mi><mo>=</mo><mn>1</mn></mrow><mi>n</mi></munderover>"),
            "\\sum_{i=1}^{n}"
        );
        assert_eq!(
            tex(
                r#"<semantics><mi>x</mi><annotation encoding="application/x-tex">x^2</annotation></semantics>"#
            ),
            "x^2"
        );
    }
}

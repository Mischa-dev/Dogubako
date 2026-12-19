//! Office Math (OMML) into TeX, as the Markdown and Typst writers expect it.

use super::docx::{child, is, val, M};
use roxmltree::Node;

/// TeX for one `m:oMath` (or any OMML element).
pub fn to_tex(n: &Node) -> String {
    let mut s = String::new();
    seq(n, &mut s, 0);
    s.trim().to_string()
}

/// Deepest nesting we follow, so a hostile file cannot overflow the stack.
const MAX_DEPTH: usize = 64;

fn seq(n: &Node, out: &mut String, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for c in n.children().filter(|c| c.is_element()) {
        elem(&c, out, depth + 1);
    }
}

/// TeX of the named child's content, braced.
fn arg(n: &Node, name: &str, depth: usize) -> String {
    let mut s = String::new();
    if let Some(c) = child(n, M, name) {
        seq(&c, &mut s, depth);
    }
    format!("{{{}}}", s.trim())
}

/// The named child's content without braces.
fn bare(n: &Node, name: &str, depth: usize) -> String {
    let mut s = String::new();
    if let Some(c) = child(n, M, name) {
        seq(&c, &mut s, depth);
    }
    s.trim().to_string()
}

/// A property value such as `<m:fPr><m:type m:val="noBar"/></m:fPr>`.
fn prop<'a>(n: &Node<'a, '_>, pr: &str, name: &str) -> Option<&'a str> {
    child(n, M, pr)
        .and_then(|p| child(&p, M, name))
        .and_then(|c| val(&c, M))
}

fn push_tok(out: &mut String, tok: &str) {
    // Keep a command like `\alpha` from running into the following letter.
    let word = out.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if word.len() < out.len()
        && word.ends_with('\\')
        && tok.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        out.push(' ');
    }
    out.push_str(tok);
}

fn elem(n: &Node, out: &mut String, d: usize) {
    if !n.tag_name().namespace().is_some_and(|ns| ns == M) {
        return;
    }
    match n.tag_name().name() {
        "r" => run(n, out),
        "f" => {
            let num = arg(n, "num", d);
            let den = arg(n, "den", d);
            let cmd = match prop(n, "fPr", "type") {
                Some("noBar") => "\\binom",
                Some("lin") => {
                    push_tok(out, &format!("{}/{}", num, den));
                    return;
                }
                _ => "\\frac",
            };
            push_tok(out, &format!("{cmd}{num}{den}"));
        }
        "sSup" => push_tok(out, &format!("{}^{}", base(n, d), arg(n, "sup", d))),
        "sSub" => push_tok(out, &format!("{}_{}", base(n, d), arg(n, "sub", d))),
        "sSubSup" => push_tok(
            out,
            &format!("{}_{}^{}", base(n, d), arg(n, "sub", d), arg(n, "sup", d)),
        ),
        "sPre" => push_tok(
            out,
            &format!(
                "{{}}_{}^{}{}",
                arg(n, "sub", d),
                arg(n, "sup", d),
                base(n, d)
            ),
        ),
        "rad" => {
            let deg = bare(n, "deg", d);
            let e = arg(n, "e", d);
            if deg.is_empty() || prop(n, "radPr", "degHide").is_some_and(|v| v != "0" && v != "off")
            {
                push_tok(out, &format!("\\sqrt{e}"));
            } else {
                push_tok(out, &format!("\\sqrt[{deg}]{e}"));
            }
        }
        "nary" => {
            let chr = prop(n, "naryPr", "chr").unwrap_or("∫");
            let op = match chr {
                "∑" => "\\sum",
                "∏" => "\\prod",
                "∐" => "\\coprod",
                "∬" => "\\iint",
                "∭" => "\\iiint",
                "∮" => "\\oint",
                "⋃" => "\\bigcup",
                "⋂" => "\\bigcap",
                "⋁" => "\\bigvee",
                "⋀" => "\\bigwedge",
                _ => "\\int",
            };
            let mut s = op.to_string();
            let hide = |name| prop(n, "naryPr", name).is_some_and(|v| v != "0" && v != "off");
            let sub = bare(n, "sub", d);
            let sup = bare(n, "sup", d);
            if !hide("subHide") && !sub.is_empty() {
                s.push_str(&format!("_{{{sub}}}"));
            }
            if !hide("supHide") && !sup.is_empty() {
                s.push_str(&format!("^{{{sup}}}"));
            }
            let e = bare(n, "e", d);
            push_tok(out, &s);
            out.push(' ');
            out.push_str(&e);
        }
        "d" => {
            let beg = prop(n, "dPr", "begChr").unwrap_or("(");
            let end = prop(n, "dPr", "endChr").unwrap_or(")");
            let sep = prop(n, "dPr", "sepChr").unwrap_or("|");
            let parts: Vec<String> = n
                .children()
                .filter(|c| is(c, M, "e"))
                .map(|e| {
                    let mut s = String::new();
                    seq(&e, &mut s, d);
                    s.trim().to_string()
                })
                .collect();
            // A lone matrix in brackets is pmatrix and friends; a brace
            // with no closing fence is cases.
            let es: Vec<Node> = n.children().filter(|c| is(c, M, "e")).collect();
            let lone_m = match es.as_slice() {
                [e] => {
                    let kids: Vec<Node> = e.children().filter(|c| c.is_element()).collect();
                    match kids.as_slice() {
                        [m] if is(m, M, "m") || is(m, M, "eqArr") => Some(*m),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(m) = lone_m {
                let env = match (beg, end) {
                    ("(", ")") => Some("pmatrix"),
                    ("[", "]") => Some("bmatrix"),
                    ("{", "}") => Some("Bmatrix"),
                    ("|", "|") => Some("vmatrix"),
                    ("‖", "‖") => Some("Vmatrix"),
                    ("{", "") => Some("cases"),
                    _ => None,
                };
                let env = if is(&m, M, "eqArr") {
                    env.filter(|e| *e == "cases")
                } else {
                    env
                };
                if let Some(env) = env {
                    push_tok(
                        out,
                        &format!("\\begin{{{env}}} {} \\end{{{env}}}", matrix_rows(&m, d)),
                    );
                    return;
                }
            }
            let inner = parts.join(&fence(sep).replace("\\left", "").replace("\\right", ""));
            let (l, r) = (fence(beg), fence(end));
            if l == "("
                && r == ")"
                && !inner.contains("\\frac")
                && !inner.contains("\\sum")
                && !inner.contains("\\int")
            {
                push_tok(out, &format!("({inner})"));
            } else {
                push_tok(out, &format!("\\left{l} {inner} \\right{r}"));
            }
        }
        "acc" => {
            let chr = prop(n, "accPr", "chr").unwrap_or("\u{302}");
            let cmd = match chr {
                "\u{303}" | "~" => "\\tilde",
                "\u{307}" | "˙" => "\\dot",
                "\u{308}" | "¨" => "\\ddot",
                "\u{20D7}" | "→" | "\u{20D1}" => "\\vec",
                "\u{304}" | "\u{305}" | "¯" | "‾" => "\\bar",
                "\u{30C}" | "ˇ" => "\\check",
                "\u{301}" | "´" => "\\acute",
                "\u{300}" | "`" => "\\grave",
                "\u{306}" | "˘" => "\\breve",
                _ => "\\hat",
            };
            push_tok(out, &format!("{cmd}{}", arg(n, "e", d)));
        }
        "bar" => {
            let cmd = if prop(n, "barPr", "pos") == Some("top") {
                "\\overline"
            } else {
                "\\underline"
            };
            push_tok(out, &format!("{cmd}{}", arg(n, "e", d)));
        }
        "groupChr" => {
            let chr = prop(n, "groupChrPr", "chr").unwrap_or("⏟");
            let top = prop(n, "groupChrPr", "pos") == Some("top");
            let cmd = match (chr, top) {
                ("⏞", _) | ("⏟", true) => "\\overbrace",
                ("⏟", _) => "\\underbrace",
                (_, true) => "\\overset{\\frown}",
                _ => "\\underbrace",
            };
            push_tok(out, &format!("{cmd}{}", arg(n, "e", d)));
        }
        "m" => push_tok(
            out,
            &format!("\\begin{{matrix}} {} \\end{{matrix}}", matrix_rows(n, d)),
        ),
        "eqArr" => push_tok(
            out,
            &format!("\\begin{{aligned}} {} \\end{{aligned}}", eq_rows(n, d)),
        ),
        "func" => {
            let name = bare(n, "fName", d);
            let plain = name.trim_start_matches("\\mathrm{").trim_end_matches('}');
            let head = if let Some(op) = op_name(&name) {
                op
            } else if name.starts_with('\\') {
                name.clone()
            } else if KNOWN.contains(&plain) {
                format!("\\{plain}")
            } else if plain.chars().all(|c| c.is_alphabetic()) && !plain.is_empty() {
                format!("\\operatorname{{{plain}}}")
            } else {
                name.clone()
            };
            push_tok(out, &head);
            out.push(' ');
            out.push_str(&bare(n, "e", d));
        }
        "limLow" => push_tok(out, &format!("{}_{}", limit_base(n, d), arg(n, "lim", d))),
        "limUpp" => push_tok(out, &format!("{}^{}", limit_base(n, d), arg(n, "lim", d))),
        "box" | "borderBox" | "phant" | "e" | "oMath" => seq(n, out, d),
        _ if n.tag_name().name().ends_with("Pr") => {}
        _ => seq(n, out, d),
    }
}

fn matrix_rows(m: &Node, d: usize) -> String {
    if is(m, M, "eqArr") {
        return eq_rows(m, d);
    }
    let rows: Vec<String> = m
        .children()
        .filter(|c| is(c, M, "mr"))
        .map(|r| {
            r.children()
                .filter(|c| is(c, M, "e"))
                .map(|e| {
                    let mut s = String::new();
                    seq(&e, &mut s, d);
                    s.trim().to_string()
                })
                .collect::<Vec<_>>()
                .join(" & ")
        })
        .collect();
    rows.join(" \\\\ ")
}

/// Rows of an equation array; `&` in its text marks alignment points.
fn eq_rows(n: &Node, d: usize) -> String {
    let rows: Vec<String> = n
        .children()
        .filter(|c| is(c, M, "e"))
        .map(|e| {
            let mut s = String::new();
            seq(&e, &mut s, d);
            // Our writer separates the columns of `cases` with an em space.
            s.trim().replace("\\&", "&").replace('\u{2003}', " & ")
        })
        .collect();
    rows.join(" \\\\ ")
}

/// `\text{lim}` or `\mathrm{sin}` as the command TeX has for it.
fn op_name(b: &str) -> Option<String> {
    let plain = b
        .strip_prefix("\\mathrm{")
        .or_else(|| b.strip_prefix("\\text{"))?
        .strip_suffix('}')?;
    KNOWN.contains(&plain).then(|| format!("\\{plain}"))
}

const KNOWN: [&str; 31] = [
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh",
    "coth", "log", "ln", "lg", "exp", "lim", "max", "min", "sup", "inf", "det", "dim", "ker",
    "deg", "gcd", "arg", "Pr", "liminf", "limsup",
];

fn base(n: &Node, d: usize) -> String {
    let b = bare(n, "e", d);
    if let Some(op) = op_name(&b) {
        return op;
    }
    let simple = b.chars().count() == 1
        || (b.starts_with('\\') && b[1..].chars().all(|c| c.is_ascii_alphabetic()));
    if simple {
        b
    } else {
        format!("{{{b}}}")
    }
}

/// `lim` written as `\lim` keeps its limits below in TeX.
fn limit_base(n: &Node, d: usize) -> String {
    let b = bare(n, "e", d);
    let plain = b
        .trim_start_matches("\\mathrm{")
        .trim_start_matches("\\text{")
        .trim_end_matches('}');
    match plain {
        "lim" | "max" | "min" | "sup" | "inf" | "liminf" | "limsup" => format!("\\{plain}"),
        _ if b.starts_with('\\') => b,
        _ => format!("{{{b}}}"),
    }
}

fn fence(c: &str) -> String {
    match c {
        "" => ".".into(),
        "{" => "\\{".into(),
        "}" => "\\}".into(),
        "‖" => "\\|".into(),
        "⟨" | "〈" => "\\langle".into(),
        "⟩" | "〉" => "\\rangle".into(),
        "⌊" => "\\lfloor".into(),
        "⌋" => "\\rfloor".into(),
        "⌈" => "\\lceil".into(),
        "⌉" => "\\rceil".into(),
        other => other.into(),
    }
}

fn run(n: &Node, out: &mut String) {
    let text: String = n
        .children()
        .filter(|t| is(t, M, "t"))
        .filter_map(|t| t.text())
        .collect();
    if text.is_empty() {
        return;
    }
    let rpr = child(n, M, "rPr");
    let normal = rpr.is_some_and(|p| child(&p, M, "nor").is_some());
    let sty = rpr
        .and_then(|p| child(&p, M, "sty"))
        .and_then(|s| val(&s, M));
    if normal {
        push_tok(out, &format!("\\text{{{}}}", escape_text(&text)));
        return;
    }
    let mut s = String::new();
    for ch in text.chars() {
        s.push_str(&symbol(ch));
    }
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    if sty == Some("p") && letters > 1 && text.chars().all(|c| c.is_ascii_alphabetic()) {
        push_tok(out, &format!("\\mathrm{{{s}}}"));
    } else if sty == Some("b") {
        push_tok(out, &format!("\\mathbf{{{s}}}"));
    } else {
        push_tok(out, &s);
    }
}

pub(crate) fn escape_text(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\\' => "\\textbackslash{}".into(),
            '{' | '}' | '$' | '&' | '#' | '%' | '_' => format!("\\{c}"),
            c => c.to_string(),
        })
        .collect()
}

/// TeX for one character of a math run.
pub(crate) fn symbol(c: char) -> String {
    let s = match c {
        '{' => "\\{",
        '}' => "\\}",
        '#' | '$' | '%' | '&' | '_' => return format!("\\{c}"),
        '\\' => "\\backslash ",
        '~' => "\\sim ",
        'α' => "\\alpha ",
        'β' => "\\beta ",
        'γ' => "\\gamma ",
        'δ' => "\\delta ",
        'ε' => "\\epsilon ",
        'ϵ' => "\\epsilon ",
        'ζ' => "\\zeta ",
        'η' => "\\eta ",
        'θ' => "\\theta ",
        'ϑ' => "\\vartheta ",
        'ι' => "\\iota ",
        'κ' => "\\kappa ",
        'λ' => "\\lambda ",
        'μ' => "\\mu ",
        'ν' => "\\nu ",
        'ξ' => "\\xi ",
        'π' => "\\pi ",
        'ρ' => "\\rho ",
        'σ' => "\\sigma ",
        'τ' => "\\tau ",
        'υ' => "\\upsilon ",
        'φ' => "\\phi ",
        'ϕ' => "\\phi ",
        'χ' => "\\chi ",
        'ψ' => "\\psi ",
        'ω' => "\\omega ",
        'Γ' => "\\Gamma ",
        'Δ' => "\\Delta ",
        'Θ' => "\\Theta ",
        'Λ' => "\\Lambda ",
        'Ξ' => "\\Xi ",
        'Π' => "\\Pi ",
        'Σ' => "\\Sigma ",
        'Φ' => "\\Phi ",
        'Ψ' => "\\Psi ",
        'Ω' => "\\Omega ",
        '∞' => "\\infty ",
        '±' => "\\pm ",
        '∓' => "\\mp ",
        '×' => "\\times ",
        '÷' => "\\div ",
        '⋅' | '·' => "\\cdot ",
        '…' => "\\ldots ",
        '⋯' => "\\cdots ",
        '≤' => "\\leq ",
        '≥' => "\\geq ",
        '≠' => "\\neq ",
        '≈' => "\\approx ",
        '≡' => "\\equiv ",
        '∼' => "\\sim ",
        '≃' => "\\simeq ",
        '∝' => "\\propto ",
        '∈' => "\\in ",
        '∉' => "\\notin ",
        '⊂' => "\\subset ",
        '⊆' => "\\subseteq ",
        '⊃' => "\\supset ",
        '⊇' => "\\supseteq ",
        '∪' => "\\cup ",
        '∩' => "\\cap ",
        '∅' => "\\emptyset ",
        '∀' => "\\forall ",
        '∃' => "\\exists ",
        '¬' => "\\neg ",
        '∧' => "\\wedge ",
        '∨' => "\\vee ",
        '→' => "\\to ",
        '←' => "\\leftarrow ",
        '↔' => "\\leftrightarrow ",
        '⇒' => "\\Rightarrow ",
        '⇐' => "\\Leftarrow ",
        '⇔' => "\\Leftrightarrow ",
        '↦' => "\\mapsto ",
        '∂' => "\\partial ",
        '∇' => "\\nabla ",
        '√' => "\\surd ",
        '∑' => "\\sum ",
        '∏' => "\\prod ",
        '∫' => "\\int ",
        '′' => "'",
        '″' => "''",
        'ℝ' => "\\mathbb{R}",
        'ℕ' => "\\mathbb{N}",
        'ℤ' => "\\mathbb{Z}",
        'ℚ' => "\\mathbb{Q}",
        'ℂ' => "\\mathbb{C}",
        '\u{2061}' | '\u{2062}' | '\u{2063}' | '\u{200B}' => "",
        '\u{2212}' => "-",
        c => return c.to_string(),
    };
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tex(xml: &str) -> String {
        let src = format!(r#"<m:oMath xmlns:m="{M}">{xml}</m:oMath>"#);
        let doc = roxmltree::Document::parse(&src).unwrap();
        to_tex(&doc.root_element())
    }

    #[test]
    fn fractions_scripts_and_roots() {
        assert_eq!(
            tex("<m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>"),
            "\\frac{a}{b}"
        );
        assert_eq!(
            tex("<m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>"),
            "x^{2}"
        );
        assert_eq!(tex("<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad>"), "\\sqrt{x}");
        assert_eq!(tex("<m:r><m:t>α+β</m:t></m:r>"), "\\alpha +\\beta");
    }

    #[test]
    fn nary_with_limits() {
        let t = tex("<m:nary><m:naryPr><m:chr m:val=\"∑\"/></m:naryPr><m:sub><m:r><m:t>i=1</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>i</m:t></m:r></m:e></m:nary>");
        assert_eq!(t, "\\sum_{i=1}^{n} i");
    }

    #[test]
    fn deep_nesting_stops() {
        let mut x = String::new();
        for _ in 0..500 {
            x.push_str("<m:box><m:e>");
        }
        for _ in 0..500 {
            x.push_str("</m:e></m:box>");
        }
        let _ = tex(&x);
    }
}

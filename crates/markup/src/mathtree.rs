//! TeX math as a small tree, written out as Office Math (OMML, for DOCX) or
//! MathML (for ODT and EPUB). Covers what documents commonly use: fractions,
//! roots, scripts, big operators, accents, fonts, delimiters, matrices, cases
//! and aligned rows. Unknown commands keep their name as upright text.

use crate::math::{tokenize, T};
use crate::util::xml_escape as esc;

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    /// A letter or symbol in italic (identifiers) or upright (everything else).
    Ident,
    Number,
    Op,
    /// Upright text: `\text`, function names.
    Text,
}

#[derive(Debug, Clone, PartialEq)]
enum M {
    Run {
        s: String,
        kind: Kind,
        font: Option<&'static str>,
    },
    Frac(Vec<M>, Vec<M>, bool),
    Scripts {
        base: Vec<M>,
        sub: Option<Vec<M>>,
        sup: Option<Vec<M>>,
    },
    Nary {
        chr: String,
        sub: Option<Vec<M>>,
        sup: Option<Vec<M>>,
        body: Vec<M>,
        limits: bool,
    },
    Rad(Option<Vec<M>>, Vec<M>),
    Acc(char, Vec<M>),
    Bar(bool, Vec<M>),
    Delim(String, String, Vec<M>),
    Matrix(Vec<Vec<Vec<M>>>),
    Rows(Vec<Vec<M>>),
    Space(&'static str),
}

/// TeX to an `<m:oMath>` element.
pub fn tex_to_omml(tex: &str) -> String {
    let tree = parse(tex);
    let mut out = String::from("<m:oMath>");
    omml(&tree, &mut out);
    out.push_str("</m:oMath>");
    out
}

/// TeX to a `<math>` element in the MathML namespace.
pub fn tex_to_mathml(tex: &str, display: bool) -> String {
    let tree = parse(tex);
    let mut out = format!(
        "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"{}><semantics><mrow>",
        if display { " display=\"block\"" } else { "" }
    );
    mathml(&tree, &mut out);
    out.push_str(&format!(
        "</mrow><annotation encoding=\"application/x-tex\">{}</annotation></semantics></math>",
        esc(tex)
    ));
    out
}

fn parse(tex: &str) -> Vec<M> {
    let toks = tokenize(tex);
    let mut p = P {
        t: &toks,
        i: 0,
        font: None,
    };
    p.seq(&[])
}

fn uni(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "neq" | "ne" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "propto" => "∝",
        "ll" => "≪",
        "gg" => "≫",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "setminus" => "∖",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "cdot" => "⋅",
        "cdots" => "⋯",
        "dots" | "ldots" => "…",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "times" => "×",
        "div" => "÷",
        "pm" => "±",
        "mp" => "∓",
        "ast" => "∗",
        "star" => "⋆",
        "circ" => "∘",
        "bullet" => "∙",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "odot" => "⊙",
        "rightarrow" | "to" => "→",
        "leftarrow" | "gets" => "←",
        "Rightarrow" => "⇒",
        "Leftarrow" => "⇐",
        "iff" | "Leftrightarrow" => "⇔",
        "leftrightarrow" => "↔",
        "mapsto" => "↦",
        "implies" => "⟹",
        "longrightarrow" => "⟶",
        "longleftarrow" => "⟵",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "lnot" | "neg" => "¬",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "varnothing" | "emptyset" => "∅",
        "ell" => "ℓ",
        "hbar" => "ℏ",
        "prime" => "′",
        "aleph" => "ℵ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "angle" => "∠",
        "triangle" => "△",
        "perp" => "⊥",
        "parallel" => "∥",
        "mid" => "∣",
        "nmid" => "∤",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "vert" | "rvert" | "lvert" | "|" => "|",
        "Vert" => "‖",
        "backslash" => "∖",
        "colon" => ":",
        "dagger" => "†",
        "deg" => "°",
        "lbrace" | "{" => "{",
        "rbrace" | "}" => "}",
        "%" => "%",
        "$" => "$",
        "#" => "#",
        "&" => "&",
        "_" => "_",
        _ => return None,
    })
}

fn big_op(name: &str) -> Option<&'static str> {
    Some(match name {
        "sum" => "∑",
        "prod" => "∏",
        "coprod" => "∐",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "bigcup" => "⋃",
        "bigcap" => "⋂",
        "bigoplus" => "⨁",
        "bigotimes" => "⨂",
        _ => return None,
    })
}

const FUNCS: &[&str] = &[
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh",
    "log", "ln", "lg", "exp", "lim", "liminf", "limsup", "max", "min", "sup", "inf", "det", "gcd",
    "dim", "ker", "arg", "Pr",
];

fn accent(name: &str) -> Option<char> {
    Some(match name {
        "hat" | "widehat" => '\u{302}',
        "tilde" | "widetilde" => '\u{303}',
        "bar" => '\u{305}',
        "vec" | "overrightarrow" => '\u{20d7}',
        "dot" => '\u{307}',
        "ddot" => '\u{308}',
        "check" => '\u{30c}',
        "breve" => '\u{306}',
        "acute" => '\u{301}',
        "grave" => '\u{300}',
        _ => return None,
    })
}

fn font(name: &str) -> Option<&'static str> {
    Some(match name {
        "mathbf" | "boldsymbol" | "bm" | "textbf" => "bold",
        "mathit" | "textit" => "italic",
        "mathrm" => "normal",
        "mathbb" => "double-struck",
        "mathcal" => "script",
        "mathfrak" => "fraktur",
        "mathsf" => "sans-serif",
        "mathtt" | "texttt" => "monospace",
        _ => return None,
    })
}

struct P<'a> {
    t: &'a [T],
    i: usize,
    font: Option<&'static str>,
}

impl P<'_> {
    fn peek(&self) -> Option<&T> {
        self.t.get(self.i)
    }

    fn skip_space(&mut self) {
        while self.peek() == Some(&T::Space) {
            self.i += 1;
        }
    }

    fn seq(&mut self, stop: &[&str]) -> Vec<M> {
        let mut out = vec![];
        loop {
            self.skip_space();
            match self.peek() {
                None | Some(T::Close) | Some(T::Amp) | Some(T::NewRow) => break,
                Some(T::Cmd(c)) if stop.contains(&c.as_str()) || c == "end" => break,
                _ => {}
            }
            let start = self.i;
            if let Some(m) = self.atom() {
                // A big operator takes the next atom as its operand.
                if let M::Nary { body, .. } = &m {
                    if body.is_empty() {
                        let mut m = m;
                        self.skip_space();
                        if let Some(next) = self.peek().cloned() {
                            let operand = !matches!(next, T::Close | T::Amp | T::NewRow)
                                && !matches!(&next, T::Cmd(c) if c == "end" || stop.contains(&c.as_str()));
                            if operand {
                                if let Some(b) = self.atom() {
                                    if let M::Nary { body, .. } = &mut m {
                                        body.push(b);
                                    }
                                }
                            }
                        }
                        out.push(m);
                        continue;
                    }
                }
                out.push(m);
            }
            if self.i == start {
                self.i += 1;
            }
        }
        merge(out)
    }

    fn group(&mut self) -> Vec<M> {
        self.skip_space();
        match self.peek() {
            Some(T::Open) => {
                self.i += 1;
                let s = self.seq(&[]);
                if self.peek() == Some(&T::Close) {
                    self.i += 1;
                }
                s
            }
            Some(_) => self.base().into_iter().collect(),
            None => vec![],
        }
    }

    fn raw(&mut self) -> String {
        let mut s = String::new();
        self.skip_space();
        if self.peek() != Some(&T::Open) {
            return s;
        }
        self.i += 1;
        let mut depth = 0;
        while let Some(t) = self.peek().cloned() {
            self.i += 1;
            match t {
                T::Open => depth += 1,
                T::Close if depth == 0 => break,
                T::Close => depth -= 1,
                T::Ch(c) => s.push(c),
                T::Space => s.push(' '),
                T::Cmd(c) if c == " " => s.push(' '),
                T::Cmd(c) => s.push_str(&c),
                _ => {}
            }
        }
        s
    }

    fn delim(&mut self) -> String {
        self.skip_space();
        match self.peek().cloned() {
            Some(T::Ch('.')) => {
                self.i += 1;
                String::new()
            }
            Some(T::Ch(c)) => {
                self.i += 1;
                c.to_string()
            }
            Some(T::Cmd(c)) => {
                self.i += 1;
                uni(&c).unwrap_or("").to_string()
            }
            _ => String::new(),
        }
    }

    /// One atom with its scripts.
    fn atom(&mut self) -> Option<M> {
        let base = self.base()?;
        let mut sub = None;
        let mut sup = None;
        loop {
            let save = self.i;
            self.skip_space();
            match self.peek() {
                Some(T::Sub) if sub.is_none() => {
                    self.i += 1;
                    sub = Some(self.group());
                }
                Some(T::Sup) if sup.is_none() => {
                    self.i += 1;
                    sup = Some(self.group());
                }
                Some(T::Ch('\'')) if sup.is_none() => {
                    let mut primes = String::new();
                    while self.peek() == Some(&T::Ch('\'')) {
                        self.i += 1;
                        primes.push('′');
                    }
                    sup = Some(vec![run(&primes, Kind::Op, None)]);
                }
                _ => {
                    self.i = save;
                    break;
                }
            }
        }
        if let M::Nary {
            chr, body, limits, ..
        } = base
        {
            return Some(M::Nary {
                chr,
                sub,
                sup,
                body,
                limits,
            });
        }
        if sub.is_none() && sup.is_none() {
            return Some(base);
        }
        let base = match base {
            M::Run { .. } | M::Frac(..) | M::Rad(..) | M::Acc(..) | M::Bar(..) | M::Delim(..) => {
                vec![base]
            }
            other => vec![other],
        };
        Some(M::Scripts { base, sub, sup })
    }

    fn base(&mut self) -> Option<M> {
        self.skip_space();
        let t = self.peek().cloned()?;
        self.i += 1;
        Some(match t {
            T::Open => {
                let s = self.seq(&[]);
                if self.peek() == Some(&T::Close) {
                    self.i += 1;
                }
                if s.len() == 1 {
                    s.into_iter().next().unwrap()
                } else {
                    M::Delim(String::new(), String::new(), s)
                }
            }
            T::Close | T::Amp | T::NewRow | T::Space => return None,
            T::Sup | T::Sub => {
                self.i -= 1;
                run("", Kind::Ident, None)
            }
            T::Ch(c) if c.is_ascii_digit() || c == '.' => {
                let mut s = c.to_string();
                while let Some(T::Ch(d)) = self.peek() {
                    if d.is_ascii_digit() || (*d == '.' && s.chars().all(|c| c != '.')) {
                        s.push(*d);
                        self.i += 1;
                    } else {
                        break;
                    }
                }
                run(&s, Kind::Number, self.font)
            }
            T::Ch(c) if c.is_alphabetic() => run(&c.to_string(), Kind::Ident, self.font),
            T::Ch('-') => run("−", Kind::Op, None),
            T::Ch('*') => run("∗", Kind::Op, None),
            T::Ch('\'') => run("′", Kind::Op, None),
            T::Ch(c) => run(&c.to_string(), Kind::Op, None),
            T::Cmd(name) => return self.command(&name),
        })
    }

    fn command(&mut self, name: &str) -> Option<M> {
        Some(match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let a = self.group();
                let b = self.group();
                M::Frac(a, b, true)
            }
            "binom" | "dbinom" | "tbinom" => {
                let a = self.group();
                let b = self.group();
                M::Delim("(".into(), ")".into(), vec![M::Frac(a, b, false)])
            }
            "sqrt" => {
                self.skip_space();
                let deg = if self.peek() == Some(&T::Ch('[')) {
                    self.i += 1;
                    let mut d = vec![];
                    while let Some(t) = self.peek() {
                        if *t == T::Ch(']') {
                            self.i += 1;
                            break;
                        }
                        let at = self.i;
                        if let Some(m) = self.atom() {
                            d.push(m);
                        }
                        if self.i == at {
                            self.i += 1;
                        }
                    }
                    Some(merge(d))
                } else {
                    None
                };
                M::Rad(deg, self.group())
            }
            "text" | "textrm" | "textnormal" | "mbox" | "textit" | "textbf" | "texttt" => {
                let s = self.raw();
                run(&s, Kind::Text, font(name))
            }
            "operatorname" => {
                let s = self.raw();
                run(&s, Kind::Text, None)
            }
            "left" => {
                let open = self.delim();
                let body = self.seq(&["right"]);
                let close = if matches!(self.peek(), Some(T::Cmd(c)) if c == "right") {
                    self.i += 1;
                    self.delim()
                } else {
                    String::new()
                };
                M::Delim(open, close, body)
            }
            "right" | "middle" | "bigl" | "bigr" | "Bigl" | "Bigr" | "biggl" | "biggr" | "big"
            | "Big" | "bigg" | "Bigg" => {
                let d = self.delim();
                if d.is_empty() {
                    return None;
                }
                run(&d, Kind::Op, None)
            }
            "displaystyle" | "textstyle" | "scriptstyle" | "limits" | "nolimits" | "nonumber"
            | "notag" => return None,
            "label" | "tag" | "end" => {
                self.raw();
                return None;
            }
            "quad" => M::Space("\u{2003}"),
            "qquad" => M::Space("\u{2003}\u{2003}"),
            "," | ":" | ";" | ">" => M::Space("\u{2009}"),
            " " => M::Space(" "),
            "!" => return None,
            "overline" => M::Bar(true, self.group()),
            "underline" => M::Bar(false, self.group()),
            "begin" => {
                let env = self.raw();
                self.environment(&env)
            }
            n => {
                if let Some(f) = font(n) {
                    let save = self.font;
                    self.font = Some(f);
                    let g = self.group();
                    self.font = save;
                    return Some(if g.len() == 1 {
                        g.into_iter().next().unwrap()
                    } else {
                        M::Delim(String::new(), String::new(), g)
                    });
                }
                if let Some(a) = accent(n) {
                    return Some(M::Acc(a, self.group()));
                }
                if let Some(c) = big_op(n) {
                    let limits = !n.contains("int");
                    return Some(M::Nary {
                        chr: c.into(),
                        sub: None,
                        sup: None,
                        body: vec![],
                        limits,
                    });
                }
                if FUNCS.contains(&n) {
                    return Some(run(n, Kind::Text, None));
                }
                if let Some(s) = uni(n) {
                    let kind = if s.chars().next().is_some_and(|c| c.is_alphabetic()) {
                        Kind::Ident
                    } else {
                        Kind::Op
                    };
                    return Some(run(s, kind, self.font));
                }
                run(n, Kind::Text, None)
            }
        })
    }

    fn environment(&mut self, env: &str) -> M {
        let env = env.trim_end_matches('*');
        if env == "array" {
            // Column spec.
            self.raw();
        }
        let mut rows: Vec<Vec<Vec<M>>> = vec![vec![]];
        loop {
            let cell = self.seq(&[]);
            match self.peek().cloned() {
                Some(T::Amp) => {
                    self.i += 1;
                    rows.last_mut().unwrap().push(cell);
                }
                Some(T::NewRow) => {
                    self.i += 1;
                    rows.last_mut().unwrap().push(cell);
                    rows.push(vec![]);
                }
                Some(T::Cmd(c)) if c == "end" => {
                    self.i += 1;
                    self.raw();
                    rows.last_mut().unwrap().push(cell);
                    break;
                }
                Some(T::Close) => {
                    self.i += 1;
                    rows.last_mut().unwrap().push(cell);
                }
                None => {
                    rows.last_mut().unwrap().push(cell);
                    break;
                }
                _ => {
                    self.i += 1;
                }
            }
        }
        rows.retain(|r| r.iter().any(|c| !c.is_empty()));
        let (open, close) = match env {
            "pmatrix" => ("(", ")"),
            "bmatrix" => ("[", "]"),
            "Bmatrix" => ("{", "}"),
            "vmatrix" => ("|", "|"),
            "Vmatrix" => ("‖", "‖"),
            "matrix" | "smallmatrix" | "array" => ("", ""),
            "cases" | "dcases" => {
                let rows = rows
                    .into_iter()
                    .map(|r| {
                        let mut out = vec![];
                        for (k, c) in r.into_iter().enumerate() {
                            if k > 0 {
                                out.push(M::Space("\u{2003}"));
                            }
                            out.extend(c);
                        }
                        out
                    })
                    .collect();
                return M::Delim("{".into(), String::new(), vec![M::Rows(rows)]);
            }
            _ => {
                // align, aligned, gather, equation, split: one row per line.
                let rows = rows
                    .into_iter()
                    .map(|r| r.into_iter().flatten().collect())
                    .collect();
                return M::Rows(rows);
            }
        };
        let m = M::Matrix(rows);
        if open.is_empty() {
            m
        } else {
            M::Delim(open.into(), close.into(), vec![m])
        }
    }
}

fn run(s: &str, kind: Kind, font: Option<&'static str>) -> M {
    M::Run {
        s: s.to_string(),
        kind,
        font,
    }
}

/// Join adjacent digits and operators of the same kind into one run.
fn merge(v: Vec<M>) -> Vec<M> {
    let mut out: Vec<M> = vec![];
    for m in v {
        if let (
            Some(M::Run {
                s,
                kind: Kind::Text,
                font,
            }),
            M::Run {
                s: s2,
                kind: Kind::Text,
                font: f2,
            },
        ) = (out.last_mut(), &m)
        {
            if font == f2 {
                s.push_str(s2);
                continue;
            }
        }
        out.push(m);
    }
    out
}

// ---------- OMML ----------

fn omml(v: &[M], out: &mut String) {
    for m in v {
        omml_one(m, out);
    }
}

fn omml_arg(tag: &str, v: &[M], out: &mut String) {
    out.push_str(&format!("<m:{tag}>"));
    omml(v, out);
    out.push_str(&format!("</m:{tag}>"));
}

fn omml_one(m: &M, out: &mut String) {
    match m {
        M::Run { s, kind, font } => {
            if s.is_empty() {
                return;
            }
            let mut pr = String::new();
            if let Some(f) = font {
                match *f {
                    "bold" => pr.push_str("<m:sty m:val=\"b\"/>"),
                    "italic" => pr.push_str("<m:sty m:val=\"i\"/>"),
                    "normal" => pr.push_str("<m:sty m:val=\"p\"/>"),
                    scr => pr.push_str(&format!("<m:scr m:val=\"{scr}\"/><m:sty m:val=\"p\"/>")),
                }
            }
            if *kind == Kind::Text && font.is_none() {
                pr.push_str("<m:sty m:val=\"p\"/>");
            }
            if *kind == Kind::Text {
                pr.insert_str(0, "<m:nor/>");
            }
            out.push_str("<m:r>");
            if !pr.is_empty() {
                out.push_str(&format!("<m:rPr>{pr}</m:rPr>"));
            }
            out.push_str(&format!(
                "<m:t xml:space=\"preserve\">{}</m:t></m:r>",
                esc(s)
            ));
        }
        M::Space(s) => out.push_str(&format!("<m:r><m:t xml:space=\"preserve\">{s}</m:t></m:r>")),
        M::Frac(a, b, bar) => {
            out.push_str("<m:f>");
            if !bar {
                out.push_str("<m:fPr><m:type m:val=\"noBar\"/></m:fPr>");
            }
            omml_arg("num", a, out);
            omml_arg("den", b, out);
            out.push_str("</m:f>");
        }
        M::Scripts { base, sub, sup } => {
            let tag = match (sub, sup) {
                (Some(_), Some(_)) => "sSubSup",
                (Some(_), None) => "sSub",
                _ => "sSup",
            };
            out.push_str(&format!("<m:{tag}>"));
            omml_arg("e", base, out);
            if let Some(s) = sub {
                omml_arg("sub", s, out);
            }
            if let Some(s) = sup {
                omml_arg("sup", s, out);
            }
            out.push_str(&format!("</m:{tag}>"));
        }
        M::Nary {
            chr,
            sub,
            sup,
            body,
            limits,
        } => {
            out.push_str(&format!("<m:nary><m:naryPr><m:chr m:val=\"{chr}\"/>"));
            out.push_str(if *limits {
                "<m:limLoc m:val=\"undOvr\"/>"
            } else {
                "<m:limLoc m:val=\"subSup\"/>"
            });
            if sub.is_none() {
                out.push_str("<m:subHide m:val=\"1\"/>");
            }
            if sup.is_none() {
                out.push_str("<m:supHide m:val=\"1\"/>");
            }
            out.push_str("</m:naryPr>");
            omml_arg("sub", sub.as_deref().unwrap_or(&[]), out);
            omml_arg("sup", sup.as_deref().unwrap_or(&[]), out);
            omml_arg("e", body, out);
            out.push_str("</m:nary>");
        }
        M::Rad(deg, e) => {
            out.push_str("<m:rad>");
            if deg.is_none() {
                out.push_str("<m:radPr><m:degHide m:val=\"1\"/></m:radPr>");
            }
            omml_arg("deg", deg.as_deref().unwrap_or(&[]), out);
            omml_arg("e", e, out);
            out.push_str("</m:rad>");
        }
        M::Acc(c, e) => {
            out.push_str(&format!("<m:acc><m:accPr><m:chr m:val=\"{c}\"/></m:accPr>"));
            omml_arg("e", e, out);
            out.push_str("</m:acc>");
        }
        M::Bar(top, e) => {
            out.push_str(&format!(
                "<m:bar><m:barPr><m:pos m:val=\"{}\"/></m:barPr>",
                if *top { "top" } else { "bot" }
            ));
            omml_arg("e", e, out);
            out.push_str("</m:bar>");
        }
        M::Delim(open, close, e) => {
            if open.is_empty() && close.is_empty() {
                // A plain group.
                omml(e, out);
                return;
            }
            out.push_str(&format!(
                "<m:d><m:dPr><m:begChr m:val=\"{}\"/><m:endChr m:val=\"{}\"/></m:dPr>",
                esc(open),
                esc(close)
            ));
            omml_arg("e", e, out);
            out.push_str("</m:d>");
        }
        M::Matrix(rows) => {
            out.push_str("<m:m>");
            for r in rows {
                out.push_str("<m:mr>");
                for c in r {
                    omml_arg("e", c, out);
                }
                out.push_str("</m:mr>");
            }
            out.push_str("</m:m>");
        }
        M::Rows(rows) => {
            out.push_str("<m:eqArr>");
            for r in rows {
                omml_arg("e", r, out);
            }
            out.push_str("</m:eqArr>");
        }
    }
}

// ---------- MathML ----------

fn mathml(v: &[M], out: &mut String) {
    for m in v {
        mathml_one(m, out);
    }
}

fn mrow(v: &[M], out: &mut String) {
    if v.len() == 1 {
        mathml_one(&v[0], out);
    } else {
        out.push_str("<mrow>");
        mathml(v, out);
        out.push_str("</mrow>");
    }
}

fn mo(s: &str, out: &mut String) {
    if !s.is_empty() {
        out.push_str(&format!("<mo>{}</mo>", esc(s)));
    }
}

fn mathml_one(m: &M, out: &mut String) {
    match m {
        M::Run { s, kind, font } => {
            if s.is_empty() {
                out.push_str("<mrow/>");
                return;
            }
            let variant = match font {
                Some(f) => format!(" mathvariant=\"{f}\""),
                None if *kind == Kind::Text || (*kind == Kind::Ident && s.chars().count() > 1) => {
                    " mathvariant=\"normal\"".into()
                }
                None => String::new(),
            };
            let tag = match kind {
                Kind::Ident => "mi",
                Kind::Number => "mn",
                Kind::Op => "mo",
                Kind::Text if font.is_none() && s.chars().all(|c| c.is_alphabetic()) => "mi",
                Kind::Text => "mtext",
            };
            out.push_str(&format!("<{tag}{variant}>{}</{tag}>", esc(s)));
        }
        M::Space(s) => out.push_str(&format!("<mtext>{s}</mtext>")),
        M::Frac(a, b, bar) => {
            out.push_str(if *bar {
                "<mfrac>"
            } else {
                "<mfrac linethickness=\"0\">"
            });
            mrow(a, out);
            mrow(b, out);
            out.push_str("</mfrac>");
        }
        M::Scripts { base, sub, sup } => {
            let tag = match (sub, sup) {
                (Some(_), Some(_)) => "msubsup",
                (Some(_), None) => "msub",
                _ => "msup",
            };
            out.push_str(&format!("<{tag}>"));
            mrow(base, out);
            if let Some(s) = sub {
                mrow(s, out);
            }
            if let Some(s) = sup {
                mrow(s, out);
            }
            out.push_str(&format!("</{tag}>"));
        }
        M::Nary {
            chr,
            sub,
            sup,
            body,
            limits,
        } => {
            let (u, b, s) = if *limits {
                ("munderover", "munder", "mover")
            } else {
                ("msubsup", "msub", "msup")
            };
            match (sub, sup) {
                (Some(x), Some(y)) => {
                    out.push_str(&format!("<{u}>"));
                    mo(chr, out);
                    mrow(x, out);
                    mrow(y, out);
                    out.push_str(&format!("</{u}>"));
                }
                (Some(x), None) => {
                    out.push_str(&format!("<{b}>"));
                    mo(chr, out);
                    mrow(x, out);
                    out.push_str(&format!("</{b}>"));
                }
                (None, Some(y)) => {
                    out.push_str(&format!("<{s}>"));
                    mo(chr, out);
                    mrow(y, out);
                    out.push_str(&format!("</{s}>"));
                }
                (None, None) => mo(chr, out),
            }
            mathml(body, out);
        }
        M::Rad(deg, e) => match deg {
            Some(d) => {
                out.push_str("<mroot>");
                mrow(e, out);
                mrow(d, out);
                out.push_str("</mroot>");
            }
            None => {
                out.push_str("<msqrt>");
                mathml(e, out);
                out.push_str("</msqrt>");
            }
        },
        M::Acc(c, e) => {
            // Spacing forms, without `accent="true"`, which LibreOffice drops.
            let spacing = match c {
                '\u{302}' => 'ˆ',
                '\u{303}' => '˜',
                '\u{305}' => '¯',
                '\u{20d7}' => '→',
                '\u{307}' => '˙',
                '\u{308}' => '¨',
                '\u{30c}' => 'ˇ',
                '\u{306}' => '˘',
                '\u{301}' => '´',
                '\u{300}' => '`',
                c => *c,
            };
            out.push_str("<mover>");
            mrow(e, out);
            out.push_str(&format!("<mo>{}</mo></mover>", esc(&spacing.to_string())));
        }
        M::Bar(top, e) => {
            let tag = if *top { "mover" } else { "munder" };
            out.push_str(&format!("<{tag}>"));
            mrow(e, out);
            out.push_str(&format!(
                "<mo>{}</mo></{tag}>",
                if *top { "¯" } else { "_" }
            ));
        }
        M::Delim(open, close, e) if open.is_empty() && close.is_empty() => mrow(e, out),
        M::Delim(open, close, e) => {
            // Stretchy fences; an empty one keeps the other side unpaired.
            let fence = |c: &str| format!("<mo fence=\"true\" stretchy=\"true\">{}</mo>", esc(c));
            out.push_str("<mrow>");
            out.push_str(&fence(open));
            mathml(e, out);
            out.push_str(&fence(close));
            out.push_str("</mrow>");
        }
        M::Matrix(rows) => {
            out.push_str("<mtable>");
            for r in rows {
                out.push_str("<mtr>");
                for c in r {
                    out.push_str("<mtd>");
                    mrow(c, out);
                    out.push_str("</mtd>");
                }
                out.push_str("</mtr>");
            }
            out.push_str("</mtable>");
        }
        M::Rows(rows) => {
            out.push_str("<mtable>");
            for r in rows {
                out.push_str("<mtr><mtd>");
                mrow(r, out);
                out.push_str("</mtd></mtr>");
            }
            out.push_str("</mtable>");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omml_structures() {
        let o = tex_to_omml(r"\frac{a}{b}");
        assert!(o.contains("<m:f><m:num>"), "{o}");
        let o = tex_to_omml(r"\sum_{i=1}^{n} i^2");
        assert!(o.contains("<m:chr m:val=\"∑\"/>"), "{o}");
        assert!(o.contains("<m:e><m:sSup>"), "{o}");
        let o = tex_to_omml(r"\sqrt{x} + \alpha");
        assert!(o.contains("<m:degHide") && o.contains("α"), "{o}");
        let o = tex_to_omml(r"\left( x \right)");
        assert!(o.contains("<m:begChr m:val=\"(\"/>"), "{o}");
        let o = tex_to_omml(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}");
        assert_eq!(o.matches("<m:mr>").count(), 2, "{o}");
        let o = tex_to_omml(r"\sin x + \text{if } y");
        assert!(o.contains(">sin<") && o.contains(">if <"), "{o}");
        let o = tex_to_omml(r"E = mc^2");
        assert!(
            o.contains("<m:sSup><m:e><m:r><m:t xml:space=\"preserve\">c</m:t>"),
            "{o}"
        );
    }

    #[test]
    fn mathml_structures() {
        let m = tex_to_mathml(r"\frac{1}{i^2}", false);
        assert!(
            m.contains("<mfrac><mn>1</mn><msup><mi>i</mi><mn>2</mn></msup></mfrac>"),
            "{m}"
        );
        let m = tex_to_mathml(r"\sum_{i=1}^{n} x", true);
        assert!(m.contains("<munderover><mo>∑</mo>"), "{m}");
        assert!(m.contains("display=\"block\""));
    }
}

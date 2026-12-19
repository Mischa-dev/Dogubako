//! TeX math to Typst math, for the common subset documents use: fractions,
//! roots, scripts, Greek, operators, relations, fonts, accents, delimiters,
//! matrices, cases and aligned equations. Unknown commands keep their name.

/// Translate a TeX formula (without `$` delimiters) into Typst math.
pub fn tex_to_typst(tex: &str) -> String {
    let toks = tokenize(tex);
    let mut p = P { t: &toks, i: 0 };
    let out = p.seq(&[]);
    tidy(&out)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum T {
    Cmd(String),
    Open,
    Close,
    Sup,
    Sub,
    Amp,
    NewRow,
    Space,
    Ch(char),
}

pub(crate) fn tokenize(s: &str) -> Vec<T> {
    let mut v = vec![];
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        match c {
            '\\' => {
                i += 1;
                if i >= cs.len() {
                    break;
                }
                if cs[i] == '\\' {
                    v.push(T::NewRow);
                    i += 1;
                } else if cs[i].is_ascii_alphabetic() {
                    let st = i;
                    while i < cs.len() && cs[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    v.push(T::Cmd(cs[st..i].iter().collect()));
                } else {
                    v.push(T::Cmd(cs[i].to_string()));
                    i += 1;
                }
                continue;
            }
            '{' => v.push(T::Open),
            '}' => v.push(T::Close),
            '^' => v.push(T::Sup),
            '_' => v.push(T::Sub),
            '&' => v.push(T::Amp),
            '%' => {
                while i < cs.len() && cs[i] != '\n' {
                    i += 1;
                }
            }
            c if c.is_whitespace() => {
                if v.last() != Some(&T::Space) {
                    v.push(T::Space);
                }
            }
            c => v.push(T::Ch(c)),
        }
        i += 1;
    }
    v
}

struct P<'a> {
    t: &'a [T],
    i: usize,
}

fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "alpha",
        "beta" => "beta",
        "gamma" => "gamma",
        "delta" => "delta",
        "epsilon" => "epsilon.alt",
        "varepsilon" => "epsilon",
        "zeta" => "zeta",
        "eta" => "eta",
        "theta" => "theta",
        "vartheta" => "theta.alt",
        "iota" => "iota",
        "kappa" => "kappa",
        "lambda" => "lambda",
        "mu" => "mu",
        "nu" => "nu",
        "xi" => "xi",
        "pi" => "pi",
        "varpi" => "pi.alt",
        "rho" => "rho",
        "varrho" => "rho.alt",
        "sigma" => "sigma",
        "varsigma" => "sigma.alt",
        "tau" => "tau",
        "upsilon" => "upsilon",
        "phi" => "phi.alt",
        "varphi" => "phi",
        "chi" => "chi",
        "psi" => "psi",
        "omega" => "omega",
        "Gamma" => "Gamma",
        "Delta" => "Delta",
        "Theta" => "Theta",
        "Lambda" => "Lambda",
        "Xi" => "Xi",
        "Pi" => "Pi",
        "Sigma" => "Sigma",
        "Upsilon" => "Upsilon",
        "Phi" => "Phi",
        "Psi" => "Psi",
        "Omega" => "Omega",
        "sum" => "sum",
        "prod" => "product",
        "coprod" => "product.co",
        "int" => "integral",
        "iint" => "integral.double",
        "iiint" => "integral.triple",
        "oint" => "integral.cont",
        "bigcup" => "union.big",
        "bigcap" => "sect.big",
        "bigoplus" => "plus.circle.big",
        "bigotimes" => "times.circle.big",
        "leq" | "le" => "<=",
        "geq" | "ge" => ">=",
        "neq" | "ne" => "!=",
        "approx" => "approx",
        "equiv" => "equiv",
        "sim" => "tilde.op",
        "simeq" => "tilde.eq",
        "cong" => "tilde.equiv",
        "propto" => "prop",
        "ll" => "<<",
        "gg" => ">>",
        "in" => "in",
        "notin" => "in.not",
        "ni" => "in.rev",
        "subset" => "subset",
        "subseteq" => "subset.eq",
        "supset" => "supset",
        "supseteq" => "supset.eq",
        "cup" => "union",
        "cap" => "sect",
        "setminus" => "without",
        "infty" => "infinity",
        "partial" => "diff",
        "nabla" => "nabla",
        "cdot" => "dot.op",
        "cdots" => "dots.c",
        "ldots" | "dots" => "dots",
        "vdots" => "dots.v",
        "ddots" => "dots.down",
        "times" => "times",
        "div" => "div",
        "pm" => "plus.minus",
        "mp" => "minus.plus",
        "ast" => "ast",
        "star" => "star",
        "circ" => "compose",
        "bullet" => "bullet",
        "oplus" => "plus.circle",
        "otimes" => "times.circle",
        "odot" => "dot.circle",
        "to" | "rightarrow" => "->",
        "leftarrow" | "gets" => "<-",
        "Rightarrow" => "=>",
        "Leftarrow" => "arrow.l.double",
        "Leftrightarrow" | "iff" => "<=>",
        "leftrightarrow" => "<->",
        "mapsto" => "|->",
        "implies" => "==>",
        "longrightarrow" => "-->",
        "longleftarrow" => "<--",
        "uparrow" => "arrow.t",
        "downarrow" => "arrow.b",
        "forall" => "forall",
        "exists" => "exists",
        "nexists" => "exists.not",
        "neg" | "lnot" => "not",
        "land" | "wedge" => "and",
        "lor" | "vee" => "or",
        "emptyset" | "varnothing" => "emptyset",
        "ell" => "ell",
        "hbar" => "planck.reduce",
        "prime" => "prime",
        "aleph" => "aleph",
        "Re" => "Re",
        "Im" => "Im",
        "angle" => "angle",
        "triangle" => "triangle",
        "perp" => "perp",
        "parallel" => "parallel",
        "mid" => "divides",
        "nmid" => "divides.not",
        "langle" => "angle.l",
        "rangle" => "angle.r",
        "lfloor" => "floor.l",
        "rfloor" => "floor.r",
        "lceil" => "ceil.l",
        "rceil" => "ceil.r",
        "vert" | "lvert" | "rvert" => "|",
        "Vert" | "lVert" | "rVert" | "|" => "||",
        "backslash" => "\\\\",
        "quad" => "quad",
        "qquad" => "wide",
        "," => "thin",
        ":" | ">" | ";" => "med",
        "!" => "",
        " " => "space",
        "colon" => ":",
        "dagger" => "dagger",
        "deg" => "deg",
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "cot" => "cot",
        "sec" => "sec",
        "csc" => "csc",
        "arcsin" => "arcsin",
        "arccos" => "arccos",
        "arctan" => "arctan",
        "sinh" => "sinh",
        "cosh" => "cosh",
        "tanh" => "tanh",
        "log" => "log",
        "ln" => "ln",
        "lg" => "lg",
        "exp" => "exp",
        "lim" => "lim",
        "liminf" => "liminf",
        "limsup" => "limsup",
        "max" => "max",
        "min" => "min",
        "sup" => "sup",
        "inf" => "inf",
        "det" => "det",
        "gcd" => "gcd",
        "dim" => "dim",
        "ker" => "ker",
        "arg" => "arg",
        "Pr" => "Pr",
        "{" | "lbrace" => "\\{",
        "}" | "rbrace" => "\\}",
        "%" => "%",
        "$" => "\\$",
        "#" => "\\#",
        "&" => "\\&",
        "_" => "\\_",
        _ => return None,
    })
}

fn unary(name: &str) -> Option<&'static str> {
    Some(match name {
        "sqrt" => "sqrt",
        "mathbf" | "boldsymbol" | "bm" => "bold",
        "mathit" => "italic",
        "mathrm" => "upright",
        "mathbb" => "bb",
        "mathcal" => "cal",
        "mathfrak" => "frak",
        "mathsf" => "sans",
        "mathtt" => "mono",
        "hat" | "widehat" => "hat",
        "bar" => "macron",
        "overline" => "overline",
        "underline" => "underline",
        "tilde" | "widetilde" => "tilde",
        "vec" | "overrightarrow" => "arrow",
        "dot" => "dot",
        "ddot" => "dot.double",
        "check" => "caron",
        "breve" => "breve",
        "acute" => "acute",
        "grave" => "grave",
        "abs" => "abs",
        "norm" => "norm",
        "overbrace" => "overbrace",
        "underbrace" => "underbrace",
        "cancel" => "cancel",
        _ => return None,
    })
}

impl P<'_> {
    fn peek(&self) -> Option<&T> {
        self.t.get(self.i)
    }

    /// Parse until one of `stop` (not consumed) or end.
    fn seq(&mut self, stop: &[T]) -> String {
        let mut out = String::new();
        while let Some(t) = self.peek() {
            if stop.contains(t) {
                break;
            }
            if *t == T::Close {
                break;
            }
            if *t == T::Space {
                self.i += 1;
                continue;
            }
            let atom = self.atom();
            push(&mut out, &atom);
        }
        out
    }

    /// One argument: a group or a single token.
    fn arg(&mut self) -> String {
        while self.peek() == Some(&T::Space) {
            self.i += 1;
        }
        match self.peek() {
            Some(T::Open) => {
                self.i += 1;
                let s = self.seq(&[]);
                if self.peek() == Some(&T::Close) {
                    self.i += 1;
                }
                s
            }
            // A lone token: scripts after it belong to the outer atom.
            Some(_) => self.atom_with(false),
            None => String::new(),
        }
    }

    fn raw_arg(&mut self) -> String {
        let mut s = String::new();
        while self.peek() == Some(&T::Space) {
            self.i += 1;
        }
        if self.peek() == Some(&T::Open) {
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
        }
        s
    }

    fn atom(&mut self) -> String {
        self.atom_with(true)
    }

    fn atom_with(&mut self, scripts: bool) -> String {
        let Some(t) = self.peek().cloned() else {
            return String::new();
        };
        self.i += 1;
        let base = match t {
            T::Open => {
                let s = self.seq(&[]);
                if self.peek() == Some(&T::Close) {
                    self.i += 1;
                }
                // A group stays grouped where it matters (scripts, fractions).
                if needs_parens(&s) {
                    format!("({s})")
                } else {
                    s
                }
            }
            T::Close | T::Space => return String::new(),
            T::Sup | T::Sub => {
                // A script without a base.
                self.i -= 1;
                "\"\"".into()
            }
            T::Amp => "&".into(),
            T::NewRow => "\\\n".into(),
            T::Ch(c) => match c {
                '/' => "\\/".into(),
                '"' => "\\\"".into(),
                '@' => "\\@".into(),
                '#' => "\\#".into(),
                '$' => "\\$".into(),
                ',' => ",".into(),
                '\'' => "'".into(),
                c => c.to_string(),
            },
            T::Cmd(name) => self.command(&name),
        };
        if !scripts {
            return base;
        }
        // Scripts bind to the atom just read.
        let mut s = base;
        loop {
            let save = self.i;
            while self.peek() == Some(&T::Space) {
                self.i += 1;
            }
            if !matches!(self.peek(), Some(T::Sub | T::Sup)) {
                self.i = save;
            }
            match self.peek() {
                Some(T::Sub) => {
                    self.i += 1;
                    let a = self.arg();
                    s = format!("{s}_({})", a);
                }
                Some(T::Sup) => {
                    self.i += 1;
                    let a = self.arg();
                    s = format!("{s}^({})", a);
                }
                _ => break,
            }
        }
        s
    }

    fn command(&mut self, name: &str) -> String {
        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let a = self.arg();
                let b = self.arg();
                format!("frac({}, {})", arg_text(&a), arg_text(&b))
            }
            "binom" | "dbinom" | "tbinom" => {
                let a = self.arg();
                let b = self.arg();
                format!("binom({}, {})", arg_text(&a), arg_text(&b))
            }
            "sqrt" if self.peek() == Some(&T::Ch('[')) => {
                self.i += 1;
                let mut n = String::new();
                while let Some(t) = self.peek() {
                    if *t == T::Ch(']') {
                        self.i += 1;
                        break;
                    }
                    push(&mut n, &self.atom());
                }
                let x = self.arg();
                format!("root({}, {})", arg_text(&n), arg_text(&x))
            }
            "text" | "textrm" | "textnormal" | "mbox" | "textit" | "textbf" | "texttt" => {
                let t = self.raw_arg();
                format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""))
            }
            "operatorname" => {
                let t = self.raw_arg();
                format!("op(\"{}\")", t.replace('"', ""))
            }
            "left" | "right" | "bigl" | "bigr" | "Bigl" | "Bigr" | "biggl" | "biggr" | "big"
            | "Big" | "bigg" | "Bigg" | "middle" => {
                // Typst sizes delimiters itself; `\left.` is no delimiter at all.
                while self.peek() == Some(&T::Space) {
                    self.i += 1;
                }
                if self.peek() == Some(&T::Ch('.')) {
                    self.i += 1;
                    return String::new();
                }
                String::new()
            }
            "displaystyle" | "textstyle" | "scriptstyle" | "limits" | "nolimits" | "nonumber"
            | "notag" => String::new(),
            "label" | "tag" => {
                self.raw_arg();
                String::new()
            }
            "begin" => {
                let env = self.raw_arg();
                self.environment(&env)
            }
            "end" => {
                self.raw_arg();
                String::new()
            }
            n => {
                if let Some(f) = unary(n) {
                    let a = self.arg();
                    return format!("{f}({})", arg_text(&a));
                }
                if let Some(s) = symbol(n) {
                    return s.to_string();
                }
                format!("\"{n}\"")
            }
        }
    }

    fn environment(&mut self, env: &str) -> String {
        let env = env.trim_end_matches('*');
        let mut rows: Vec<Vec<String>> = vec![vec![]];
        let mut cell = String::new();
        loop {
            match self.peek().cloned() {
                None => break,
                Some(T::Cmd(c)) if c == "end" => {
                    self.i += 1;
                    self.raw_arg();
                    break;
                }
                Some(T::Amp) => {
                    self.i += 1;
                    rows.last_mut().unwrap().push(std::mem::take(&mut cell));
                }
                Some(T::NewRow) => {
                    self.i += 1;
                    rows.last_mut().unwrap().push(std::mem::take(&mut cell));
                    rows.push(vec![]);
                }
                Some(T::Close | T::Space) => {
                    self.i += 1;
                }
                Some(_) => {
                    let a = self.atom();
                    push(&mut cell, &a);
                }
            }
        }
        rows.last_mut().unwrap().push(cell);
        rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
        let delim = match env {
            "pmatrix" => Some("\"(\""),
            "bmatrix" => Some("\"[\""),
            "Bmatrix" => Some("\"{\""),
            "vmatrix" => Some("\"|\""),
            "Vmatrix" => Some("\"||\""),
            "matrix" | "smallmatrix" => Some("#none"),
            _ => None,
        };
        if let Some(d) = delim {
            let body: Vec<String> = rows
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|c| arg_text(c.trim()))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .collect();
            return format!("mat(delim: {d}, {})", body.join("; "));
        }
        if env == "cases" || env == "dcases" {
            let body: Vec<String> = rows
                .iter()
                .map(|r| arg_text(&r.iter().map(|c| c.trim()).collect::<Vec<_>>().join(" & ")))
                .collect();
            return format!("cases({})", body.join(", "));
        }
        // align, aligned, gather, equation, split, array: alignment points and line breaks.
        rows.iter()
            .map(|r| {
                r.iter()
                    .map(|c| c.trim().to_string())
                    .collect::<Vec<_>>()
                    .join(" & ")
            })
            .collect::<Vec<_>>()
            .join(" \\\n")
    }
}

/// Whether a translated group must keep parentheses to stay one unit.
fn needs_parens(s: &str) -> bool {
    let t = s.trim();
    !(t.chars().count() <= 1 || t.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// Text used as a function argument: top-level commas are escaped.
fn arg_text(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut prev = '\0';
    for c in s.chars() {
        match c {
            '"' if prev != '\\' => in_str = !in_str,
            '(' | '[' if !in_str => depth += 1,
            ')' | ']' if !in_str => depth -= 1,
            ',' | ';' if !in_str && depth == 0 && prev != '\\' => out.push('\\'),
            _ => {}
        }
        out.push(c);
        prev = c;
    }
    out
}

/// Append an atom, separating letters and names so Typst reads them apart.
fn push(out: &mut String, atom: &str) {
    if atom.is_empty() {
        return;
    }
    let last = out.chars().last();
    let first = atom.chars().next().unwrap();
    let wordy = |c: char| c.is_alphanumeric() || c == '"' || c == '.' || c == ')';
    if let Some(l) = last {
        let both_digits = l.is_ascii_digit() && first.is_ascii_digit();
        if wordy(l) && (first.is_alphanumeric() || first == '"') && !both_digits {
            out.push(' ');
        }
    }
    out.push_str(atom);
}

fn tidy(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        "\"\"".into()
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::tex_to_typst as t;

    #[test]
    fn translates_common_tex() {
        assert_eq!(
            t(r"\frac{a+b}{2}"),
            "frac((a+b), 2)".replace("(a+b)", "a+b")
        );
        assert_eq!(t(r"x^{2} + y_i"), "x^(2)+y_(i)");
        assert_eq!(t(r"\alpha\beta"), "alpha beta");
        assert_eq!(t(r"ab"), "a b");
        assert_eq!(t(r"\sqrt[3]{x}"), "root(3, x)");
        assert_eq!(t(r"\mathbb{R}^n"), "bb(R)^(n)");
        assert_eq!(t(r"\sum_{i=1}^{n} i"), "sum_(i=1)^(n) i");
        assert_eq!(
            t(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"),
            "mat(delim: \"(\", a, b; c, d)"
        );
        assert_eq!(t(r"\text{if } x"), "\"if \" x");
        assert_eq!(t(r"\left( x \right)"), "(x)");
        assert_eq!(t(r"12"), "12");
        assert_eq!(t(r"\int_0^\infty x"), "integral_(0)^(infinity) x");
        assert_eq!(t(r"x_i^2"), "x_(i)^(2)");
    }
}

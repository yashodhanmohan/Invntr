//! Math written between `$…$` in TeX, parsed once and shown three ways.
//!
//! Authors (agents, mostly) write math explicitly, `$e^{-t/\tau}$`, `$k_B T$`, `$\sum_i w_i x_i$`,
//! instead of the surface guessing what is math. One parser turns a defined subset of TeX into a
//! tree; the tree becomes
//!
//! - [`mathml`]: MathML for web pages and reports, typeset by the browser itself (no script);
//! - [`linear`]: the best one-line Unicode form for surfaces that cannot typeset (the viewer, its
//!   HUD, terminals): `e^{-t/\tau}` → e^(−t/τ), `k_B T` → k_B T, `x_{\max}` → xₘₐₓ;
//! - the TeX source itself, which is what agents read.
//!
//! The subset (anything else is refused, so a package's math is checked when it is submitted):
//! letters, numbers, operators and brackets; `^` and `_` with one token or a `{group}`; `'` primes;
//! `\frac \dfrac \tfrac \binom \sqrt[n]{}`; `\sum \prod \int \iint \iiint \oint \lim`; the usual
//! functions (`\sin` … `\exp \ln \log \max \min \det \arg`, `\operatorname{…}`); Greek letters;
//! relations, arrows and symbols (`\le \approx \propto \to \infty \partial \nabla \times \cdot \pm`
//! …); `\text \mathrm \mathbf \mathit \mathcal \mathbb`; accents `\hat \bar \vec \dot \ddot \tilde
//! \overline`; `\left( … \right)`; `pmatrix bmatrix vmatrix matrix cases` environments; spaces.

use std::fmt::Write;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Row(Vec<Node>),
    /// A letter or a name set in italic (one letter) or upright (a function name, longer text).
    Ident(String),
    Number(String),
    Op(String),
    /// Upright words: `\text{…}`, `\mathrm{…}`.
    Text(String),
    /// A function name such as sin or log (upright, as an operator).
    Func(String),
    Styled(Style, Box<Node>),
    Frac(Box<Node>, Box<Node>),
    Binom(Box<Node>, Box<Node>),
    Sqrt(Box<Node>, Option<Box<Node>>),
    Scripts { base: Box<Node>, sub: Option<Box<Node>>, sup: Option<Box<Node>> },
    /// ∑ ∏ ∫ lim, with limits.
    Big { op: String, sub: Option<Box<Node>>, sup: Option<Box<Node>> },
    Accent(char, Box<Node>),
    Fenced(String, Box<Node>, String),
    Matrix { kind: String, rows: Vec<Vec<Node>> },
    Space(u8),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Bold,
    Italic,
    Roman,
    Script,
    DoubleStruck,
}

/// Why a piece of math was not accepted, with where.
#[derive(Debug, Clone, PartialEq)]
pub struct MathError {
    pub message: String,
    pub at: usize,
}

impl std::fmt::Display for MathError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} (at character {})", self.message, self.at + 1)
    }
}

// ---------------------------------------------------------------- tables

const GREEK: &[(&str, &str)] = &[
    ("alpha", "α"), ("beta", "β"), ("gamma", "γ"), ("delta", "δ"), ("epsilon", "ϵ"), ("varepsilon", "ε"), ("zeta", "ζ"), ("eta", "η"), ("theta", "θ"),
    ("vartheta", "ϑ"), ("iota", "ι"), ("kappa", "κ"), ("lambda", "λ"), ("mu", "μ"), ("nu", "ν"), ("xi", "ξ"), ("pi", "π"), ("varpi", "ϖ"), ("rho", "ρ"),
    ("varrho", "ϱ"), ("sigma", "σ"), ("varsigma", "ς"), ("tau", "τ"), ("upsilon", "υ"), ("phi", "ϕ"), ("varphi", "φ"), ("chi", "χ"), ("psi", "ψ"),
    ("omega", "ω"), ("Gamma", "Γ"), ("Delta", "Δ"), ("Theta", "Θ"), ("Lambda", "Λ"), ("Xi", "Ξ"), ("Pi", "Π"), ("Sigma", "Σ"), ("Upsilon", "Υ"),
    ("Phi", "Φ"), ("Psi", "Ψ"), ("Omega", "Ω"), ("ell", "ℓ"), ("hbar", "ℏ"), ("aleph", "ℵ"), ("imath", "ı"),
];

const SYMBOLS: &[(&str, &str)] = &[
    ("times", "×"), ("cdot", "·"), ("div", "÷"), ("pm", "±"), ("mp", "∓"), ("ast", "∗"), ("star", "⋆"), ("circ", "∘"), ("bullet", "•"), ("dagger", "†"),
    ("le", "≤"), ("leq", "≤"), ("ge", "≥"), ("geq", "≥"), ("ne", "≠"), ("neq", "≠"), ("ll", "≪"), ("gg", "≫"), ("approx", "≈"), ("sim", "∼"),
    ("simeq", "≃"), ("cong", "≅"), ("equiv", "≡"), ("propto", "∝"), ("to", "→"), ("rightarrow", "→"), ("leftarrow", "←"), ("Rightarrow", "⇒"),
    ("Leftarrow", "⇐"), ("leftrightarrow", "↔"), ("Leftrightarrow", "⇔"), ("mapsto", "↦"), ("uparrow", "↑"), ("downarrow", "↓"), ("rightleftharpoons", "⇌"),
    ("in", "∈"), ("notin", "∉"), ("ni", "∋"), ("subset", "⊂"), ("subseteq", "⊆"), ("supset", "⊃"), ("cup", "∪"), ("cap", "∩"), ("emptyset", "∅"),
    ("forall", "∀"), ("exists", "∃"), ("neg", "¬"), ("land", "∧"), ("lor", "∨"), ("wedge", "∧"), ("vee", "∨"), ("oplus", "⊕"), ("otimes", "⊗"),
    ("infty", "∞"), ("partial", "∂"), ("nabla", "∇"), ("degree", "°"), ("prime", "′"), ("angle", "∠"), ("perp", "⊥"), ("parallel", "∥"), ("mid", "∣"),
    ("ldots", "…"), ("cdots", "⋯"), ("vdots", "⋮"), ("ddots", "⋱"), ("dots", "…"), ("langle", "⟨"), ("rangle", "⟩"), ("lceil", "⌈"), ("rceil", "⌉"),
    ("lfloor", "⌊"), ("rfloor", "⌋"), ("lvert", "|"), ("rvert", "|"), ("vert", "|"), ("lVert", "‖"), ("rVert", "‖"), ("Vert", "‖"), ("AA", "Å"),
    ("triangle", "△"), ("square", "□"), ("top", "⊤"), ("intercal", "⊺"), ("bot", "⊥"), ("checkmark", "✓"), ("therefore", "∴"), ("because", "∵"), ("colon", ":"),
];

const FUNCS: &[&str] = &[
    "sin", "cos", "tan", "sec", "csc", "cot", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "coth", "exp", "ln", "log", "lg", "max", "min",
    "det", "arg", "sup", "inf", "gcd", "deg", "dim", "ker", "Pr", "lim", "limsup", "liminf",
];

const BIG: &[(&str, &str)] = &[("sum", "∑"), ("prod", "∏"), ("coprod", "∐"), ("int", "∫"), ("iint", "∬"), ("iiint", "∭"), ("oint", "∮"), ("bigcup", "⋃"), ("bigcap", "⋂")];

const ACCENTS: &[(&str, char)] = &[("hat", '\u{302}'), ("widehat", '\u{302}'), ("bar", '\u{304}'), ("overline", '\u{305}'), ("vec", '\u{20D7}'), ("dot", '\u{307}'), ("ddot", '\u{308}'), ("tilde", '\u{303}'), ("widetilde", '\u{303}'), ("check", '\u{30C}'), ("underline", '\u{332}')];

fn accent_mo(c: char) -> &'static str {
    match c {
        '\u{302}' => "^",
        '\u{304}' | '\u{305}' => "¯",
        '\u{20D7}' => "→",
        '\u{307}' => "˙",
        '\u{308}' => "¨",
        '\u{303}' => "~",
        '\u{30C}' => "ˇ",
        _ => "_",
    }
}

// ---------------------------------------------------------------- parser

pub fn parse(src: &str) -> Result<Node, MathError> {
    let mut p = Parser { s: src.chars().collect(), i: 0 };
    let row = p.row(&[])?;
    if p.i < p.s.len() {
        return Err(p.err(if p.s[p.i] == '}' { "a } has no {".to_string() } else { format!("unexpected {:?}", p.s[p.i]) }));
    }
    Ok(row)
}

struct Parser {
    s: Vec<char>,
    i: usize,
}

impl Parser {
    fn err(&self, m: impl Into<String>) -> MathError {
        MathError { message: m.into(), at: self.i }
    }
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_whitespace()) {
            self.i += 1;
        }
    }
    fn command_name(&mut self) -> String {
        // after the backslash
        let start = self.i;
        if self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                self.i += 1;
            }
        } else if self.peek().is_some() {
            self.i += 1;
        }
        self.s[start..self.i].iter().collect()
    }
    fn at_command(&self, name: &str) -> bool {
        self.peek() == Some('\\') && self.s[self.i + 1..].iter().take(name.len()).collect::<String>() == name && !self.s.get(self.i + 1 + name.len()).is_some_and(|c| c.is_ascii_alphabetic())
    }

    /// Items until `}` / end / a stop word (`\right`, `&`, `\\`, `\end`).
    fn row(&mut self, stops: &[&str]) -> Result<Node, MathError> {
        let mut items = vec![];
        loop {
            self.skip_ws();
            match self.peek() {
                None | Some('}') => break,
                Some('&') if stops.contains(&"&") => break,
                Some('\\') if stops.iter().any(|s| s.starts_with('\\') && (self.at_command(&s[1..]) || (*s == "\\\\" && self.s.get(self.i + 1) == Some(&'\\')))) => break,
                _ => {}
            }
            let atom = self.atom()?;
            let atom = self.scripts(atom)?;
            items.push(atom);
        }
        Ok(if items.len() == 1 { items.pop().unwrap() } else { Node::Row(items) })
    }

    fn group(&mut self) -> Result<Node, MathError> {
        self.skip_ws();
        if self.peek() == Some('{') {
            self.i += 1;
            let r = self.row(&[])?;
            if self.peek() != Some('}') {
                return Err(self.err("a { is not closed"));
            }
            self.i += 1;
            Ok(r)
        } else {
            // one token: \frac12, x^2
            let a = self.atom()?;
            Ok(a)
        }
    }

    fn text_group(&mut self) -> Result<String, MathError> {
        self.skip_ws();
        if self.peek() != Some('{') {
            return Err(self.err("expected {…}"));
        }
        self.i += 1;
        let start = self.i;
        let mut depth = 0;
        while let Some(c) = self.peek() {
            match c {
                '{' => depth += 1,
                '}' if depth == 0 => break,
                '}' => depth -= 1,
                _ => {}
            }
            self.i += 1;
        }
        if self.peek() != Some('}') {
            return Err(self.err("a { is not closed"));
        }
        let t: String = self.s[start..self.i].iter().collect();
        self.i += 1;
        Ok(t.replace("\\,", " ").replace("\\ ", " ").replace("\\%", "%").replace("\\_", "_").replace("\\&", "&"))
    }

    fn scripts(&mut self, base: Node) -> Result<Node, MathError> {
        let (mut sub, mut sup) = (None, None);
        let mut primes = 0;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('^') if sup.is_none() => {
                    self.i += 1;
                    sup = Some(Box::new(self.group()?));
                }
                Some('_') if sub.is_none() => {
                    self.i += 1;
                    sub = Some(Box::new(self.group()?));
                }
                Some('\'') => {
                    self.i += 1;
                    primes += 1;
                }
                Some('^') | Some('_') => return Err(self.err("two ^ or two _ on one thing: use braces")),
                _ => break,
            }
        }
        if primes > 0 {
            let p = Node::Op("′".repeat(primes));
            sup = Some(Box::new(match sup {
                Some(s) => Node::Row(vec![p, *s]),
                None => p,
            }));
        }
        Ok(match base {
            Node::Big { op, sub: None, sup: None } => Node::Big { op, sub, sup },
            b if sub.is_none() && sup.is_none() => b,
            b => Node::Scripts { base: Box::new(b), sub, sup },
        })
    }

    fn atom(&mut self) -> Result<Node, MathError> {
        self.skip_ws();
        let Some(c) = self.peek() else { return Err(self.err("something is missing at the end")) };
        match c {
            '{' => self.group(),
            '\\' => {
                self.i += 1;
                let name = self.command_name();
                self.command(&name)
            }
            '0'..='9' | '.' if c != '.' || self.s.get(self.i + 1).is_some_and(|d| d.is_ascii_digit()) => {
                let start = self.i;
                while self.peek().is_some_and(|d| d.is_ascii_digit() || d == '.' && self.s.get(self.i + 1).is_some_and(|e| e.is_ascii_digit())) {
                    self.i += 1;
                }
                Ok(Node::Number(self.s[start..self.i].iter().collect()))
            }
            c if c.is_alphabetic() => {
                self.i += 1;
                Ok(Node::Ident(c.to_string()))
            }
            '}' => Err(self.err("a } has no {")),
            '^' | '_' => Err(self.err(format!("{c} has nothing before it"))),
            '$' => Err(self.err("a $ inside math")),
            '#' | '&' | '~' => Err(self.err(format!("{c} is not allowed here"))),
            '-' => {
                self.i += 1;
                Ok(Node::Op("−".into()))
            }
            '*' => {
                self.i += 1;
                Ok(Node::Op("∗".into()))
            }
            c => {
                self.i += 1;
                Ok(Node::Op(c.to_string()))
            }
        }
    }

    fn command(&mut self, name: &str) -> Result<Node, MathError> {
        if let Some((_, g)) = GREEK.iter().find(|(n, _)| *n == name) {
            return Ok(Node::Ident(g.to_string()));
        }
        if let Some((_, s)) = SYMBOLS.iter().find(|(n, _)| *n == name) {
            return Ok(Node::Op(s.to_string()));
        }
        if let Some((_, b)) = BIG.iter().find(|(n, _)| *n == name) {
            return Ok(Node::Big { op: b.to_string(), sub: None, sup: None });
        }
        if FUNCS.contains(&name) {
            return Ok(if name == "lim" || name == "max" || name == "min" { Node::Big { op: name.to_string(), sub: None, sup: None } } else { Node::Func(name.to_string()) });
        }
        if let Some((_, a)) = ACCENTS.iter().find(|(n, _)| *n == name) {
            return Ok(Node::Accent(*a, Box::new(self.group()?)));
        }
        Ok(match name {
            "frac" | "dfrac" | "tfrac" => Node::Frac(Box::new(self.group()?), Box::new(self.group()?)),
            "binom" => Node::Binom(Box::new(self.group()?), Box::new(self.group()?)),
            "sqrt" => {
                self.skip_ws();
                let index = if self.peek() == Some('[') {
                    self.i += 1;
                    let start = self.i;
                    while self.peek().is_some_and(|c| c != ']') {
                        self.i += 1;
                    }
                    if self.peek() != Some(']') {
                        return Err(self.err("a [ is not closed"));
                    }
                    let inner: String = self.s[start..self.i].iter().collect();
                    self.i += 1;
                    Some(Box::new(parse(&inner)?))
                } else {
                    None
                };
                Node::Sqrt(Box::new(self.group()?), index)
            }
            "text" | "textrm" | "textup" => Node::Text(self.text_group()?),
            // \mathrm is upright math: H_2O keeps its subscript; \text is literal words.
            "mathrm" => Node::Styled(Style::Roman, Box::new(self.group()?)),
            "operatorname" => Node::Func(self.text_group()?),
            "mathbf" | "boldsymbol" | "bm" => Node::Styled(Style::Bold, Box::new(self.group()?)),
            "mathit" | "textit" => Node::Styled(Style::Italic, Box::new(self.group()?)),
            "mathcal" => Node::Styled(Style::Script, Box::new(self.group()?)),
            "mathbb" => Node::Styled(Style::DoubleStruck, Box::new(self.group()?)),
            "left" => {
                self.skip_ws();
                let open = self.delimiter()?;
                let inner = self.row(&["\\right"])?;
                if !self.at_command("right") {
                    return Err(self.err("\\left has no \\right"));
                }
                self.i += 6;
                self.skip_ws();
                let close = self.delimiter()?;
                Node::Fenced(open, Box::new(inner), close)
            }
            "right" => return Err(self.err("\\right has no \\left")),
            "begin" => {
                let env = self.text_group()?;
                let kind = match env.as_str() {
                    "pmatrix" | "bmatrix" | "vmatrix" | "Vmatrix" | "matrix" | "cases" | "array" | "aligned" => env.clone(),
                    other => return Err(self.err(format!("environment {other} is not supported (use pmatrix, bmatrix, vmatrix, matrix, cases)"))),
                };
                if kind == "array" {
                    let _cols = self.text_group()?;
                }
                let mut rows = vec![vec![]];
                loop {
                    let cell = self.row(&["&", "\\\\", "\\end"])?;
                    rows.last_mut().unwrap().push(cell);
                    self.skip_ws();
                    if self.peek() == Some('&') {
                        self.i += 1;
                    } else if self.peek() == Some('\\') && self.s.get(self.i + 1) == Some(&'\\') {
                        self.i += 2;
                        rows.push(vec![]);
                    } else if self.at_command("end") {
                        self.i += 4;
                        let end = self.text_group()?;
                        if end != env {
                            return Err(self.err(format!("\\begin{{{env}}} ends with \\end{{{end}}}")));
                        }
                        break;
                    } else {
                        return Err(self.err(format!("\\begin{{{env}}} has no \\end")));
                    }
                }
                if rows.last().is_some_and(|r| r.len() == 1 && r[0] == Node::Row(vec![])) {
                    rows.pop();
                }
                Node::Matrix { kind, rows }
            }
            "," | ":" | ";" | " " => Node::Space(1),
            "quad" => Node::Space(2),
            "qquad" => Node::Space(3),
            "!" => Node::Space(0),
            "{" | "}" | "%" | "$" | "#" | "&" | "_" => Node::Op(name.to_string()),
            "|" => Node::Op("‖".into()),
            "" => return Err(self.err("a \\ at the end")),
            other => return Err(self.err(format!("\\{other} is not in Invntr's math subset"))),
        })
    }

    fn delimiter(&mut self) -> Result<String, MathError> {
        match self.peek() {
            Some('\\') => {
                self.i += 1;
                let n = self.command_name();
                Ok(match n.as_str() {
                    "{" => "{".into(),
                    "}" => "}".into(),
                    "|" => "‖".into(),
                    "langle" => "⟨".into(),
                    "rangle" => "⟩".into(),
                    "lvert" | "rvert" | "vert" => "|".into(),
                    "lVert" | "rVert" | "Vert" => "‖".into(),
                    "lfloor" => "⌊".into(),
                    "rfloor" => "⌋".into(),
                    "lceil" => "⌈".into(),
                    "rceil" => "⌉".into(),
                    o => return Err(self.err(format!("\\{o} is not a bracket"))),
                })
            }
            Some('.') => {
                self.i += 1;
                Ok(String::new())
            }
            Some(c) if "()[]|/".contains(c) => {
                self.i += 1;
                Ok(c.to_string())
            }
            _ => Err(self.err("\\left and \\right need a bracket")),
        }
    }
}

// ---------------------------------------------------------------- MathML

/// MathML (`<math>…</math>`), typeset by the browser.
pub fn mathml(n: &Node, display: bool) -> String {
    let mut o = String::new();
    let _ = write!(o, "<math{}>", if display { " display=\"block\"" } else { "" });
    ml(n, &mut o);
    o.push_str("</math>");
    o
}

fn esc(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn ml(n: &Node, o: &mut String) {
    match n {
        Node::Row(items) => {
            o.push_str("<mrow>");
            let is_func = |n: &Node| matches!(n, Node::Func(_)) || matches!(n, Node::Scripts { base, .. } if matches!(**base, Node::Func(_)));
            for (k, i) in items.iter().enumerate() {
                // a thin space sets a function name apart (RT ln 10, sin x), not from its bracket
                if is_func(i) && k > 0 && !matches!(items[k - 1], Node::Op(_)) {
                    o.push_str("<mspace width=\"0.17em\"/>");
                }
                ml(i, o);
                if is_func(i) && items.get(k + 1).is_some_and(|n| !matches!(n, Node::Op(_) | Node::Fenced(..))) {
                    o.push_str("<mspace width=\"0.17em\"/>");
                }
            }
            o.push_str("</mrow>");
        }
        Node::Ident(t) => {
            let _ = write!(o, "<mi>{}</mi>", esc(t));
        }
        Node::Number(t) => {
            let _ = write!(o, "<mn>{}</mn>", esc(t));
        }
        Node::Op(t) => {
            // a slash in a formula sits tight against its neighbours (1/2, d/dt), unlike a relation
            if t == "/" {
                o.push_str("<mo lspace=\"0\" rspace=\"0\">/</mo>");
            } else {
                let _ = write!(o, "<mo>{}</mo>", esc(t));
            }
        }
        Node::Text(t) => {
            let _ = write!(o, "<mtext>{}</mtext>", esc(t));
        }
        Node::Func(t) => {
            let _ = write!(o, "<mi mathvariant=\"normal\">{}</mi><mo>&#x2061;</mo>", esc(t));
        }
        Node::Styled(st, inner) => {
            let v = match st {
                Style::Bold => "bold",
                Style::Italic => "italic",
                Style::Roman => "normal",
                Style::Script => "script",
                Style::DoubleStruck => "double-struck",
            };
            // MathML Core keeps only mathvariant="normal"; the others are mapped to Unicode letters.
            if *st == Style::Roman {
                let mut inner_s = String::new();
                ml(inner, &mut inner_s);
                let _ = write!(o, "<mrow>{}</mrow>", inner_s.replace("<mi>", "<mi mathvariant=\"normal\">"));
                return;
            }
            match **inner {
                Node::Ident(_) | Node::Row(_) => {
                    let mut inner_s = String::new();
                    ml(inner, &mut inner_s);
                    let _ = write!(o, "<mrow class=\"{v}\">{}</mrow>", restyle(&inner_s, *st));
                }
                _ => ml(inner, o),
            }
        }
        Node::Frac(a, b) => {
            o.push_str("<mfrac>");
            ml(a, o);
            ml(b, o);
            o.push_str("</mfrac>");
        }
        Node::Binom(a, b) => {
            o.push_str("<mrow><mo>(</mo><mfrac linethickness=\"0\">");
            ml(a, o);
            ml(b, o);
            o.push_str("</mfrac><mo>)</mo></mrow>");
        }
        Node::Sqrt(x, None) => {
            o.push_str("<msqrt>");
            ml(x, o);
            o.push_str("</msqrt>");
        }
        Node::Sqrt(x, Some(k)) => {
            o.push_str("<mroot>");
            ml(x, o);
            ml(k, o);
            o.push_str("</mroot>");
        }
        Node::Scripts { base, sub, sup } => {
            let tag = match (sub, sup) {
                (Some(_), Some(_)) => "msubsup",
                (Some(_), None) => "msub",
                _ => "msup",
            };
            let _ = write!(o, "<{tag}>");
            ml(base, o);
            if let Some(s) = sub {
                ml(s, o);
            }
            if let Some(s) = sup {
                ml(s, o);
            }
            let _ = write!(o, "</{tag}>");
        }
        Node::Big { op, sub, sup } => {
            let word = op.chars().all(|c| c.is_ascii_alphabetic());
            let base = if word { format!("<mi mathvariant=\"normal\">{}</mi>", esc(op)) } else { format!("<mo largeop=\"true\">{}</mo>", esc(op)) };
            let tag = match (sub, sup) {
                (Some(_), Some(_)) => "munderover",
                (Some(_), None) => "munder",
                (None, Some(_)) => "mover",
                (None, None) => "",
            };
            if tag.is_empty() {
                o.push_str(&base);
                return;
            }
            // Integrals keep their limits at the side; sums and limits put them under and over.
            let side = op.starts_with('∫') || op.starts_with('∬') || op.starts_with('∭') || op.starts_with('∮');
            let tag = if side { match tag { "munderover" => "msubsup", "munder" => "msub", _ => "msup" } } else { tag };
            let _ = write!(o, "<{tag}>{base}");
            if let Some(s) = sub {
                ml(s, o);
            }
            if let Some(s) = sup {
                ml(s, o);
            }
            let _ = write!(o, "</{tag}>");
        }
        Node::Accent(c, x) => {
            let _ = write!(o, "<mover accent=\"true\">");
            ml(x, o);
            let _ = write!(o, "<mo>{}</mo></mover>", accent_mo(*c));
        }
        Node::Fenced(a, x, b) => {
            o.push_str("<mrow>");
            if !a.is_empty() {
                let _ = write!(o, "<mo>{}</mo>", esc(a));
            }
            ml(x, o);
            if !b.is_empty() {
                let _ = write!(o, "<mo>{}</mo>", esc(b));
            }
            o.push_str("</mrow>");
        }
        Node::Matrix { kind, rows } => {
            let (a, b) = fences(kind);
            o.push_str("<mrow>");
            if !a.is_empty() {
                let _ = write!(o, "<mo>{a}</mo>");
            }
            let _ = write!(o, "<mtable{}>", if kind == "cases" { " columnalign=\"left\"" } else { "" });
            for r in rows {
                o.push_str("<mtr>");
                for c in r {
                    o.push_str("<mtd>");
                    ml(c, o);
                    o.push_str("</mtd>");
                }
                o.push_str("</mtr>");
            }
            o.push_str("</mtable>");
            if !b.is_empty() {
                let _ = write!(o, "<mo>{b}</mo>");
            }
            o.push_str("</mrow>");
        }
        Node::Space(k) => {
            let _ = write!(o, "<mspace width=\"{}em\"/>", [0.0, 0.17, 1.0, 2.0][*k as usize]);
        }
    }
}

fn fences(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "pmatrix" => ("(", ")"),
        "bmatrix" => ("[", "]"),
        "vmatrix" => ("|", "|"),
        "Vmatrix" => ("‖", "‖"),
        "cases" => ("{", ""),
        _ => ("", ""),
    }
}

/// Bold, script and double-struck letters as their Unicode code points (what MathML Core expects).
fn restyle(s: &str, st: Style) -> String {
    s.chars().map(|c| styled_char(c, st)).collect()
}

fn styled_char(c: char, st: Style) -> char {
    let (upper, lower): (u32, u32) = match st {
        Style::Bold => (0x1D400, 0x1D41A),
        Style::Script => (0x1D49C, 0x1D4B6),
        Style::DoubleStruck => (0x1D538, 0x1D552),
        _ => return c,
    };
    // Letters with their own older code points.
    let special = match (st, c) {
        (Style::DoubleStruck, 'R') => Some('ℝ'),
        (Style::DoubleStruck, 'N') => Some('ℕ'),
        (Style::DoubleStruck, 'Z') => Some('ℤ'),
        (Style::DoubleStruck, 'Q') => Some('ℚ'),
        (Style::DoubleStruck, 'C') => Some('ℂ'),
        (Style::Script, 'H') => Some('ℋ'),
        (Style::Script, 'L') => Some('ℒ'),
        (Style::Script, 'R') => Some('ℛ'),
        (Style::Script, 'B') => Some('ℬ'),
        (Style::Script, 'E') => Some('ℰ'),
        (Style::Script, 'F') => Some('ℱ'),
        (Style::Script, 'M') => Some('ℳ'),
        (Style::Script, 'I') => Some('ℐ'),
        _ => None,
    };
    if let Some(s) = special {
        return s;
    }
    if c.is_ascii_uppercase() {
        char::from_u32(upper + (c as u32 - 'A' as u32)).unwrap_or(c)
    } else if c.is_ascii_lowercase() {
        char::from_u32(lower + (c as u32 - 'a' as u32)).unwrap_or(c)
    } else {
        c
    }
}

// ---------------------------------------------------------------- one line of Unicode

const SUPS: &[(char, char)] = &[
    ('0', '⁰'), ('1', '¹'), ('2', '²'), ('3', '³'), ('4', '⁴'), ('5', '⁵'), ('6', '⁶'), ('7', '⁷'), ('8', '⁸'), ('9', '⁹'), ('+', '⁺'), ('−', '⁻'), ('-', '⁻'),
    ('=', '⁼'), ('(', '⁽'), (')', '⁾'), ('a', 'ᵃ'), ('b', 'ᵇ'), ('c', 'ᶜ'), ('d', 'ᵈ'), ('e', 'ᵉ'), ('f', 'ᶠ'), ('g', 'ᵍ'), ('h', 'ʰ'), ('i', 'ⁱ'), ('j', 'ʲ'),
    ('k', 'ᵏ'), ('l', 'ˡ'), ('m', 'ᵐ'), ('n', 'ⁿ'), ('o', 'ᵒ'), ('p', 'ᵖ'), ('r', 'ʳ'), ('s', 'ˢ'), ('t', 'ᵗ'), ('u', 'ᵘ'), ('v', 'ᵛ'), ('w', 'ʷ'), ('x', 'ˣ'),
    ('y', 'ʸ'), ('z', 'ᶻ'), ('T', 'ᵀ'), ('′', '′'), ('β', 'ᵝ'), ('γ', 'ᵞ'), ('δ', 'ᵟ'), ('θ', 'ᶿ'), ('φ', 'ᵠ'), ('χ', 'ᵡ'), ('·', '˙'), ('∗', '*'), ('∘', '°'), ('°', '°'), ('⊤', 'ᵀ'), ('⊺', 'ᵀ'),
];
const SUBS: &[(char, char)] = &[
    ('0', '₀'), ('1', '₁'), ('2', '₂'), ('3', '₃'), ('4', '₄'), ('5', '₅'), ('6', '₆'), ('7', '₇'), ('8', '₈'), ('9', '₉'), ('+', '₊'), ('−', '₋'), ('-', '₋'),
    ('=', '₌'), ('(', '₍'), (')', '₎'), ('a', 'ₐ'), ('e', 'ₑ'), ('h', 'ₕ'), ('i', 'ᵢ'), ('j', 'ⱼ'), ('k', 'ₖ'), ('l', 'ₗ'), ('m', 'ₘ'), ('n', 'ₙ'), ('o', 'ₒ'),
    ('p', 'ₚ'), ('r', 'ᵣ'), ('s', 'ₛ'), ('t', 'ₜ'), ('u', 'ᵤ'), ('v', 'ᵥ'), ('x', 'ₓ'), ('β', 'ᵦ'), ('γ', 'ᵧ'), ('ρ', 'ᵨ'), ('φ', 'ᵩ'), ('χ', 'ᵪ'),
];

/// A script as Unicode script characters, if every character has one (and, for a small font, is
/// a digit or a sign).
fn script(s: &str, table: &[(char, char)], basic: bool) -> Option<String> {
    let s = &s.replace('∘', "°");
    if basic && !s.chars().filter(|c| *c != ' ').all(basic_script) {
        return None;
    }
    map_all(s, table)
}

/// Symbols a small font lacks, written with ones it has.
fn small_font(t: &str) -> String {
    t.replace('ℏ', "ħ").replace('ℝ', "R").replace('ℕ', "N").replace('ℤ', "Z").replace('ℚ', "Q").replace('ℂ', "C").replace('≪', "<<").replace('≫', ">>").replace('ϵ', "ε").replace('ϕ', "φ")
}

fn map_all(s: &str, table: &[(char, char)]) -> Option<String> {
    s.chars().filter(|c| *c != ' ').map(|c| table.iter().find(|(a, _)| *a == c).map(|(_, b)| *b)).collect()
}

/// The best one-line Unicode form: what terminals and plain-text pages show.
pub fn linear(n: &Node) -> String {
    let mut o = String::new();
    lin(n, &mut o, false);
    o.trim().to_string()
}

/// One line for surfaces with a small font (the viewer, its HUD): scripts only as digits and
/// signs (x², x₀), the rest written out (x_(max), hat(x)), no letter forms a small font lacks.
pub fn linear_basic(n: &Node) -> String {
    let mut o = String::new();
    lin(n, &mut o, true);
    o.trim().to_string()
}

fn lin_s(n: &Node, basic: bool) -> String {
    let mut o = String::new();
    lin(n, &mut o, basic);
    o.trim().to_string()
}

/// Characters a small font has: digits, signs, brackets, n and i as superscripts.
fn basic_script(c: char) -> bool {
    c.is_ascii_digit() || "+−-=()′°".contains(c)
}

/// Whether a node prints as one unbroken piece (no parentheses needed around it).
fn simple(n: &Node) -> bool {
    match n {
        Node::Ident(_) | Node::Number(_) | Node::Text(_) | Node::Fenced(..) | Node::Sqrt(..) | Node::Accent(..) => true,
        Node::Scripts { base, .. } => simple(base),
        Node::Styled(_, x) => simple(x),
        Node::Row(items) => items.len() == 1 && simple(&items[0]),
        _ => false,
    }
}

fn wrapped(n: &Node, basic: bool) -> String {
    let s = lin_s(n, basic);
    if simple(n) { s } else { format!("({s})") }
}

fn lin(n: &Node, o: &mut String, basic: bool) {
    match n {
        Node::Row(items) => {
            for (k, i) in items.iter().enumerate() {
                // k_B T: after a script written with _ or ^, a space keeps the next letter apart
                if k > 0 && matches!(i, Node::Ident(_) | Node::Number(_) | Node::Styled(..)) {
                    if let Node::Scripts { .. } = &items[k - 1] {
                        let prev = lin_s(&items[k - 1], basic);
                        if prev.contains('_') || prev.contains('^') {
                            o.push(' ');
                        }
                    }
                }
                // spacing around relations and binary operators, as typeset math has
                if let Node::Op(t) = i {
                    let wide = matches!(t.as_str(), "=" | "<" | ">" | "≤" | "≥" | "≠" | "≈" | "∼" | "≃" | "≡" | "∝" | "→" | "←" | "⇒" | "⇔" | "↔" | "∈" | "×" | "±" | "∓" | "÷" | "⇌");
                    let plusminus = matches!(t.as_str(), "+" | "−") && k > 0 && !matches!(items[k - 1], Node::Op(_));
                    if wide || plusminus {
                        let _ = write!(o, " {t} ");
                        continue;
                    }
                }
                // a function name stands apart from a letter before it (RT ln 10) and from a
                // plain argument after it (sin x), but not from a bracket (sin(x))
                let is_func = |n: &Node| matches!(n, Node::Func(_)) || matches!(n, Node::Scripts { base, .. } if matches!(**base, Node::Func(_)));
                if is_func(i) && o.ends_with(|c: char| c.is_alphanumeric() || c == ')' || c == '′') {
                    o.push(' ');
                }
                lin(i, o, basic);
                if is_func(i) && items.get(k + 1).is_some_and(|n| !matches!(n, Node::Op(_) | Node::Fenced(..))) {
                    o.push(' ');
                }
            }
        }
        Node::Ident(t) | Node::Number(t) | Node::Op(t) => o.push_str(&if basic { small_font(t) } else { t.clone() }),
        Node::Text(t) => o.push_str(t),
        Node::Func(t) => o.push_str(t),
        Node::Styled(st, x) => o.push_str(&if basic { lin_s(x, basic) } else { restyle(&lin_s(x, basic), *st) }),
        Node::Frac(a, b) => {
            let _ = write!(o, "{}/{}", wrapped(a, basic), wrapped(b, basic));
        }
        Node::Binom(a, b) => {
            let _ = write!(o, "C({}, {})", lin_s(a, basic), lin_s(b, basic));
        }
        Node::Sqrt(x, None) => {
            let _ = write!(o, "√{}", wrapped(x, basic));
        }
        Node::Sqrt(x, Some(k)) => {
            let idx = script(&lin_s(k, basic), SUPS, basic).unwrap_or_else(|| format!("({})", lin_s(k, basic)));
            let _ = write!(o, "{idx}√{}", wrapped(x, basic));
        }
        Node::Scripts { base, sub, sup } => {
            // {}^{37}Cl: scripts on nothing (isotopes, prescripts) print bare
            let empty = matches!(&**base, Node::Row(v) if v.is_empty());
            let b = if empty { String::new() } else { lin_s(base, basic) };
            let needs = !empty && !simple(base) && !matches!(**base, Node::Func(_) | Node::Op(_));
            let b = if needs { format!("({b})") } else { b.trim_end().to_string() };
            o.push_str(&b);
            if let Some(s) = sub {
                let t = lin_s(s, basic);
                match script(&t, SUBS, basic) {
                    Some(x) => o.push_str(&x),
                    None => {
                        let _ = write!(o, "_{}", if t.chars().count() == 1 || simple(s) { t } else { format!("({t})") });
                    }
                }
            }
            if let Some(s) = sup {
                let t = lin_s(s, basic);
                match script(&t, SUPS, basic) {
                    Some(x) => o.push_str(&x),
                    None => {
                        let _ = write!(o, "^{}", if t.chars().count() == 1 { t } else { format!("({t})") });
                    }
                }
            }

        }
        Node::Big { op, sub, sup } => {
            o.push_str(op);
            if let Some(s) = sub {
                let t = lin_s(s, basic);
                o.push_str(&script(&t, SUBS, basic).unwrap_or_else(|| format!("_({t})")));
            }
            if let Some(s) = sup {
                let t = lin_s(s, basic);
                o.push_str(&script(&t, SUPS, basic).unwrap_or_else(|| format!("^({t})")));
            }
            o.push(' ');
        }
        Node::Accent(c, x) => {
            let t = lin_s(x, basic);
            if t.chars().count() == 1 && !basic {
                o.push_str(&t);
                o.push(*c);
            } else {
                let name = match c {
                    '\u{302}' => "hat",
                    '\u{304}' | '\u{305}' => "mean",
                    '\u{20D7}' => "vec",
                    '\u{307}' => "d/dt",
                    '\u{308}' => "d²/dt²",
                    _ => "accent",
                };
                let _ = write!(o, "{name}({t})");
            }
        }
        Node::Fenced(a, x, b) => {
            let _ = write!(o, "{a}{}{b}", lin_s(x, basic));
        }
        Node::Matrix { kind, rows } => {
            let cells: Vec<String> = rows.iter().map(|r| r.iter().map(linear).collect::<Vec<_>>().join(", ")).collect();
            if kind == "cases" {
                let _ = write!(o, "{{ {} }}", cells.join("; "));
            } else {
                let (a, b) = fences(kind);
                let (a, b) = if a.is_empty() { ("[", "]") } else { (a, b) };
                let _ = write!(o, "{a}{}{b}", cells.iter().map(|c| format!("[{c}]")).collect::<Vec<_>>().join(", "));
            }
        }
        Node::Space(k) => {
            if *k > 0 {
                o.push(' ');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin(s: &str) -> String {
        linear(&parse(s).unwrap_or_else(|e| panic!("{s}: {e}")))
    }

    #[test]
    fn one_line_forms() {
        let mut bad = vec![];
        for (src, want) in [
            (r"e^{-t/\tau}", "e^(−t/τ)"),
            (r"k_B T", "k_B T"),
            (r"x_{\max}", "xₘₐₓ"),
            (r"x_{max}", "xₘₐₓ"),
            (r"\sum_i w_i x_i", "∑ᵢ wᵢxᵢ"),
            (r"\frac{d^2 y}{dx^2}", "(d²y)/(dx²)"),
            (r"\frac{1}{2}", "1/2"),
            (r"\sqrt{z^2 + a^2}", "√(z² + a²)"),
            (r"|p| = 2 \rho c u_0 \left|\sin\left(\frac{k(\sqrt{z^2+a^2}-z)}{2}\right)\right|", "|p| = 2ρcu₀|sin((k(√(z² + a²) − z))/2)|"),
            (r"\mathrm{H_2O}", "H₂O"),
            (r"\Delta G^\circ", "ΔG°"),
            (r"10^{-6}", "10⁻⁶"),
            (r"\hat{x}", "x\u{302}"),
            (r"\vec{F} = m\vec{a}", "F\u{20D7} = ma\u{20D7}"),
            (r"\int_0^\infty e^{-x}\,dx = 1", "∫₀^(∞) e⁻ˣ dx = 1"),
            (r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", "([a, b], [c, d])"),
            (r"\mathbb{R}^n", "ℝⁿ"),
            (r"f'(x)", "f′(x)"),
            (r"\sqrt[3]{x}", "³√x"),
            (r"\lim_{n \to \infty} a_n", "lim_(n → ∞) aₙ"),
            (r"{}^{37}\mathrm{Cl}", "³⁷Cl"),
            (r"R T \ln 10 / F", "RT ln 10/F"),
            (r"2 \arcsin(\lambda/2d)", "2 arcsin(λ/2d)"),
            (r"\operatorname{cov} = 4.5", "cov = 4.5"),
            (r"\sin x + \cos^2 \theta", "sin x + cos² θ"),
            (r"60^\circ", "60°"),
        ] {
            let got = lin(src);
            if got != want {
                bad.push(format!("{src}\n   got  {got:?}\n   want {want:?}"));
            }
        }
        assert!(bad.is_empty(), "\n{}", bad.join("\n"));
    }

    #[test]
    fn small_font_forms() {
        let b = |s: &str| linear_basic(&parse(s).unwrap());
        assert_eq!(b(r"x_{max}"), "x_(max)");
        assert_eq!(b(r"x_0^2"), "x₀²");
        assert_eq!(b(r"\hat{x}"), "hat(x)");
        assert_eq!(b(r"e^{-t}"), "e^(−t)");
        assert_eq!(b(r"\mathbb{R}^n"), "Rⁿ".replace('ⁿ', "^n").as_str());
        assert_eq!(b(r"10^{-6}"), "10⁻⁶");
    }

    #[test]
    fn mathml_is_well_formed() {
        let m = mathml(&parse(r"\frac{a}{b} + \sqrt{x} \le \sum_{i=1}^n x_i^2").unwrap(), false);
        assert!(m.starts_with("<math><mrow><mfrac><mi>a</mi><mi>b</mi></mfrac>"), "{m}");
        assert!(m.contains("<munderover><mo largeop=\"true\">∑</mo>"), "{m}");
        assert!(m.contains("<msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup>"), "{m}");
        assert!(m.contains("<mo>≤</mo>"), "{m}");
        // balanced tags
        let opens = m.matches('<').count() - m.matches("</").count() * 2 - m.matches("/>").count();
        assert_eq!(opens, 0, "{m}");
    }

    #[test]
    fn mistakes_are_refused_with_where() {
        for (src, says) in [
            (r"\frac{a}{b", "not closed"),
            (r"x^^2", "nothing before"),
            (r"\foo x", "not in Invntr's math subset"),
            (r"\left( x", "no \\right"),
            (r"\begin{align} x \end{align}", "not supported"),
            (r"x_1_2", "two ^ or two _"),
            (r"a}", "has no {"),
        ] {
            match parse(src) {
                Err(e) => assert!(e.message.contains(says), "{src}: {e}"),
                Ok(n) => panic!("{src} was accepted: {n:?}"),
            }
        }
    }
}

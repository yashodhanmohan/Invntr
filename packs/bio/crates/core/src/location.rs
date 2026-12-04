//! GenBank feature locations (INSDC feature table, section 3.4): parsing to 0-based half-open
//! spans and writing back.
//!
//! Modelled forms: a base (`10`), a range (`10..20`), partial ends (`<10..>20`), a site between
//! two adjacent bases (`5^6`), `complement(...)` around any of those, and `join(...)` or
//! `order(...)` of those, optionally inside one `complement(...)`. Anything else that is
//! well-formed (a remote entry `J00194.1:100..202`, `102.110`, `n^1`, nested joins, other
//! operators) is kept as written in `verbatim`, with no spans.

use crate::CoreError;

/// Deepest nesting of `complement`, `join`, `order` (and unknown operators) the parser accepts
pub const MAX_LOCATION_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Strand {
    #[default]
    Forward,
    Reverse,
}

/// A contiguous stretch, 0-based half-open. `partial_start` is a `<` on the lower coordinate,
/// `partial_end` a `>` on the higher one, whatever the strand. A `between` span (`5^6`) is the
/// gap after base `start` (1-based), so `start == end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub strand: Strand,
    pub partial_start: bool,
    pub partial_end: bool,
    pub between: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LocationOp {
    #[default]
    Single,
    Join,
    Order,
}

/// Where a feature is. `spans` are in biological (5' to 3') order: for `complement(join(a,b))`
/// that is `b` then `a`. `verbatim` holds a location the model can't represent, written back as is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Location {
    pub spans: Vec<Span>,
    pub op: LocationOp,
    pub verbatim: Option<String>,
}

impl Location {
    /// Parse GenBank location text against a sequence of `seq_len` bases. Whitespace is ignored
    /// (wrapped locations). Malformed text, coordinates outside the sequence, a range that runs
    /// backwards and nesting deeper than [`MAX_LOCATION_DEPTH`] are errors.
    pub fn parse(s: &str, seq_len: usize) -> Result<Location, CoreError> {
        let text: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        let err = |msg: &str| CoreError::Location { text: text.clone(), msg: msg.to_string() };
        if text.is_empty() {
            return Err(err("empty"));
        }
        let mut p = Parser { b: text.as_bytes(), i: 0, seq_len };
        let node = p.node(0).map_err(|m| err(&m))?;
        if p.i != p.b.len() {
            return Err(err(&format!("unexpected text at character {}", p.i + 1)));
        }
        Ok(match lower(node) {
            Some((spans, op)) => Location { spans, op, verbatim: None },
            None => Location { spans: Vec::new(), op: LocationOp::Single, verbatim: Some(text) },
        })
    }

    /// GenBank text (1-based inclusive). A location parsed from text writes back the same text,
    /// except that equivalent spellings are normalised: a `join` of complemented ranges that
    /// are all on the reverse strand is written `complement(join(...))`.
    pub fn to_genbank(&self) -> String {
        if let Some(v) = &self.verbatim {
            return v.clone();
        }
        let all_reverse = !self.spans.is_empty() && self.spans.iter().all(|s| s.strand == Strand::Reverse);
        let op = match (self.op, self.spans.len()) {
            (LocationOp::Single, 0 | 1) => None,
            (LocationOp::Single | LocationOp::Join, _) => Some("join"),
            (LocationOp::Order, _) => Some("order"),
        };
        match op {
            None => self.spans.first().map(|s| strand_text(s, true)).unwrap_or_default(),
            Some(op) if all_reverse => {
                let parts: Vec<String> = self.spans.iter().rev().map(span_text).collect();
                format!("complement({op}({}))", parts.join(","))
            }
            Some(op) => {
                let parts: Vec<String> = self.spans.iter().map(|s| strand_text(s, true)).collect();
                format!("{op}({})", parts.join(","))
            }
        }
    }

    /// Bases covered (a `between` span covers none)
    pub fn len(&self) -> usize {
        self.spans.iter().fold(0usize, |n, s| n.saturating_add(s.end.saturating_sub(s.start)))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn strand_text(s: &Span, with_complement: bool) -> String {
    if with_complement && s.strand == Strand::Reverse { format!("complement({})", span_text(s)) } else { span_text(s) }
}

fn span_text(s: &Span) -> String {
    let first = s.start.saturating_add(1);
    if s.between {
        return format!("{}^{}", s.start, first);
    }
    let lt = if s.partial_start { "<" } else { "" };
    if s.end == first {
        // One base. NCBI writes `<23231` but `21737..>21737`; both are read back the same.
        return if s.partial_end { format!("{lt}{first}..>{first}") } else { format!("{lt}{first}") };
    }
    let gt = if s.partial_end { ">" } else { "" };
    format!("{lt}{first}..{gt}{}", s.end)
}

enum Node {
    Span(Span),
    Complement(Box<Node>),
    Join(Vec<Node>),
    Order(Vec<Node>),
    /// Well-formed but not modelled
    Opaque,
}

/// `None` when the tree has a shape the model can't hold
fn lower(node: Node) -> Option<(Vec<Span>, LocationOp)> {
    fn leaf(node: Node) -> Option<Span> {
        match node {
            Node::Span(s) => Some(s),
            Node::Complement(inner) => match *inner {
                Node::Span(s) => Some(Span { strand: Strand::Reverse, ..s }),
                _ => None,
            },
            _ => None,
        }
    }
    fn plain(nodes: Vec<Node>) -> Option<Vec<Span>> {
        nodes.into_iter().map(|n| if let Node::Span(s) = n { Some(Span { strand: Strand::Reverse, ..s }) } else { None }).collect()
    }
    match node {
        Node::Join(children) => Some((children.into_iter().map(leaf).collect::<Option<_>>()?, LocationOp::Join)),
        Node::Order(children) => Some((children.into_iter().map(leaf).collect::<Option<_>>()?, LocationOp::Order)),
        Node::Complement(inner) => match *inner {
            Node::Join(children) => Some((plain(children)?.into_iter().rev().collect(), LocationOp::Join)),
            Node::Order(children) => Some((plain(children)?.into_iter().rev().collect(), LocationOp::Order)),
            other => Some((vec![leaf(Node::Complement(Box::new(other)))?], LocationOp::Single)),
        },
        other => Some((vec![leaf(other)?], LocationOp::Single)),
    }
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    seq_len: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: u8) -> Result<(), String> {
        if self.eat(c) { Ok(()) } else { Err(format!("expected '{}' at character {}", c as char, self.i + 1)) }
    }

    fn node(&mut self, depth: usize) -> Result<Node, String> {
        if depth > MAX_LOCATION_DEPTH {
            return Err(format!("nested deeper than {MAX_LOCATION_DEPTH}"));
        }
        match self.peek() {
            Some(c) if c.is_ascii_digit() || c == b'<' || c == b'>' => self.position(),
            Some(c) if c.is_ascii_alphabetic() => self.word(depth),
            Some(c) => Err(format!("unexpected '{}' at character {}", c as char, self.i + 1)),
            None => Err("location ends early".into()),
        }
    }

    /// `complement(..)`, `join(..)`, `order(..)`, another operator, or a remote entry `ACC.1:..`
    fn word(&mut self, depth: usize) -> Result<Node, String> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-')) {
            self.i += 1;
        }
        let word = self.b.get(start..self.i).unwrap_or_default();
        if self.eat(b':') {
            // remote entry: the location in another record can't be checked against this sequence
            self.remote_position()?;
            return Ok(Node::Opaque);
        }
        self.expect(b'(')?;
        let mut children = Vec::new();
        if word != b"complement" && word != b"join" && word != b"order" {
            // an operator the model has no place for (gap, bond, one-of, ...): check that it is
            // well-formed and keep it as text
            if !self.eat(b')') {
                loop {
                    self.node(depth + 1)?;
                    if self.eat(b')') {
                        break;
                    }
                    self.expect(b',')?;
                }
            }
            return Ok(Node::Opaque);
        }
        loop {
            children.push(self.node(depth + 1)?);
            if self.eat(b')') {
                break;
            }
            self.expect(b',')?;
        }
        match word {
            b"complement" => {
                let mut children = children.into_iter();
                match (children.next(), children.next()) {
                    (Some(only), None) => Ok(Node::Complement(Box::new(only))),
                    _ => Err("complement() takes one location".into()),
                }
            }
            b"join" => Ok(Node::Join(children)),
            _ => Ok(Node::Order(children)),
        }
    }

    fn partial_mark(&mut self) {
        if !self.eat(b'<') {
            self.eat(b'>');
        }
    }

    fn remote_position(&mut self) -> Result<(), String> {
        self.partial_mark();
        self.number()?;
        if self.eat(b'.') {
            self.eat(b'.');
            self.partial_mark();
            self.number()?;
        } else if self.eat(b'^') {
            self.number()?;
        }
        Ok(())
    }

    fn number(&mut self) -> Result<usize, String> {
        let start = self.i;
        let mut n: usize = 0;
        while let Some(c) = self.peek().filter(u8::is_ascii_digit) {
            n = n.checked_mul(10).and_then(|n| n.checked_add(usize::from(c - b'0'))).ok_or("number too large")?;
            self.i += 1;
        }
        if self.i == start {
            return Err(format!("expected a number at character {}", self.i + 1));
        }
        Ok(n)
    }

    fn check(&self, first: usize, last: usize) -> Result<(), String> {
        if first == 0 {
            return Err("positions start at 1".into());
        }
        if last > self.seq_len {
            return Err(format!("position {last} is past the end of the {} bp sequence", self.seq_len));
        }
        Ok(())
    }

    fn position(&mut self) -> Result<Node, String> {
        let lt = self.eat(b'<');
        let gt_first = !lt && self.eat(b'>');
        let a = self.number()?;
        if self.eat(b'^') {
            let b = self.number()?;
            self.check(a, b)?;
            if lt || gt_first || b != a.saturating_add(1) {
                return Ok(Node::Opaque); // `n^1` across the origin of a circle, or partial marks on a site
            }
            return Ok(Node::Span(Span { start: a, end: a, strand: Strand::Forward, partial_start: false, partial_end: false, between: true }));
        }
        if self.eat(b'.') {
            if !self.eat(b'.') {
                // `102.110`: one base somewhere in the range
                let b = self.number()?;
                self.check(a.min(b), a.max(b))?;
                return Ok(Node::Opaque);
            }
            let lt_last = self.eat(b'<');
            let gt = !lt_last && self.eat(b'>');
            let b = self.number()?;
            self.check(a, b)?;
            if a > b {
                return Err(format!("range {a}..{b} runs backwards"));
            }
            if gt_first || lt_last {
                return Ok(Node::Opaque);
            }
            return Ok(Node::Span(Span { start: a.saturating_sub(1), end: b, strand: Strand::Forward, partial_start: lt, partial_end: gt, between: false }));
        }
        self.check(a, a)?;
        Ok(Node::Span(Span { start: a.saturating_sub(1), end: a, strand: Strand::Forward, partial_start: lt, partial_end: gt_first, between: false }))
    }
}

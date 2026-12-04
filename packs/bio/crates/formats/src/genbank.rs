//! GenBank flat files, written from the INSDC feature table definition and NCBI's flat file
//! layout: keywords in column 1, feature keys in column 6, locations and qualifiers in column 22,
//! `ORIGIN` then the bases, `//` at the end of each record.
//!
//! Reading keeps everything the model does not interpret: the LOCUS line's molecule type,
//! division and date, every header block raw and in order, qualifiers in file order (valueless
//! ones as `None`), and locations it can't model as text. What it can't keep it refuses: a record
//! that is not DNA (`aa`), a record with no sequence.
//!
//! Two entries in `Header::blocks` carry position rather than a block of their own:
//! `("FEATURES", "")` marks where the feature table sat when keyword blocks follow it (`BASE COUNT`,
//! `CONTIG`); blocks after the marker are written between the feature table and `ORIGIN`. And
//! `("ORIGIN", text)` holds text written on the `ORIGIN` line itself.

use bench_core::{Feature, Header, Location, Qualifier, Record, Topology};

use crate::{FormatError, Result};

/// Column (0-based) where locations and qualifiers start
const VALUE_COLUMN: usize = 21;
/// Characters after `VALUE_COLUMN` on a line (NCBI lines end at column 79)
const VALUE_WIDTH: usize = 58;

/// Qualifiers whose value format (INSDC) is written without quotes
const UNQUOTED: &[&str] = &[
    "anticodon",
    "citation",
    "codon_start",
    "compare",
    "direction",
    "estimated_length",
    "mod_base",
    "number",
    "rpt_type",
    "rpt_unit_range",
    "tag_peptide",
    "transl_except",
    "transl_table",
];

/// Qualifiers whose wrapped lines are joined with nothing instead of a space
fn joins_without_space(key: &str) -> bool {
    key == "translation"
}

fn parse_err(line: usize, msg: impl Into<String>) -> FormatError {
    FormatError::Parse { line, msg: msg.into() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Header,
    Features,
    Origin,
}

/// Header key that marks the feature table's place among the blocks
const FEATURES_MARK: &str = "FEATURES";
/// Header key for text on the ORIGIN line
const ORIGIN_TEXT: &str = "ORIGIN";

struct RawQualifier {
    line: usize,
    /// The value starts with `"`
    quoted: bool,
    /// The first line after the `/`
    first: String,
    /// Continuation lines, trimmed
    more: Vec<String>,
}

struct RawFeature {
    line: usize,
    kind: String,
    location: String,
    qualifiers: Vec<RawQualifier>,
}

struct Builder {
    line: usize,
    locus_name: String,
    locus_rest: String,
    locus_len: Option<usize>,
    topology: Topology,
    blocks: Vec<(String, String)>,
    features: Vec<RawFeature>,
    seq: Vec<u8>,
    section: Section,
    /// The last qualifier has an odd number of `"` so far: its value continues
    quote_open: bool,
    features_seen: bool,
    origin_seen: bool,
}

impl Builder {
    fn new(line: &str, n: usize) -> Result<Builder> {
        let mut tokens = line.split_whitespace().skip(1).peekable();
        let not_dna = |unit: &str| parse_err(n, format!("LifeCraft opens DNA records only; this record is in {unit} (LOCUS line)"));
        let locus_name = tokens.next().ok_or_else(|| parse_err(n, "LOCUS line without a name"))?.to_string();
        let mut rest = Vec::new();
        let mut locus_len = None;
        let mut topology = Topology::Linear;
        while let Some(t) = tokens.next() {
            let unit = tokens.peek().copied().filter(|u| ["bp", "aa", "rc"].iter().any(|x| u.eq_ignore_ascii_case(x)));
            match (t.parse::<usize>(), unit) {
                (Ok(len), Some(unit)) if locus_len.is_none() => {
                    if !unit.eq_ignore_ascii_case("bp") {
                        return Err(not_dna(unit));
                    }
                    locus_len = Some(len);
                    tokens.next();
                    continue;
                }
                _ => {}
            }
            if t.eq_ignore_ascii_case("circular") {
                topology = Topology::Circular;
            } else if !t.eq_ignore_ascii_case("linear") {
                rest.push(t);
            }
        }
        Ok(Builder {
            line: n,
            locus_name,
            locus_rest: rest.join(" "),
            locus_len,
            topology,
            blocks: Vec::new(),
            features: Vec::new(),
            seq: Vec::new(),
            section: Section::Header,
            quote_open: false,
            features_seen: false,
            origin_seen: false,
        })
    }

    /// A line that starts in column 1 (not `//`)
    fn keyword_line(&mut self, line: &str, n: usize, notices: &mut Vec<String>) -> Result<()> {
        self.quote_open = false;
        let keyword = if line.starts_with("BASE COUNT") { "BASE COUNT" } else { line.split_ascii_whitespace().next().unwrap_or_default() };
        let rest = line.get(keyword.len()..).unwrap_or_default().trim_ascii_start();
        match keyword {
            "LOCUS" => return Err(parse_err(n, format!("a new LOCUS before the end (//) of record {}", self.locus_name))),
            "FEATURES" => {
                self.section = Section::Features;
                self.features_seen = true;
            }
            "ORIGIN" => {
                self.section = Section::Origin;
                self.origin_seen = true;
                if !rest.is_empty() {
                    self.blocks.push((ORIGIN_TEXT.to_string(), rest.to_string()));
                }
            }
            _ => {
                if self.section == Section::Features && keyword != "BASE COUNT" && keyword != "CONTIG" {
                    notices.push(format!(
                        "line {n}: {keyword:?} starts in column 1 inside the feature table; it and the lines after it are kept as text after the features"
                    ));
                }
                if self.features_seen && !self.blocks.iter().any(|(k, _)| k == FEATURES_MARK) {
                    self.blocks.push((FEATURES_MARK.to_string(), String::new()));
                }
                self.blocks.push((keyword.to_string(), rest.to_string()));
                self.section = Section::Header;
            }
        }
        Ok(())
    }

    fn header_line(&mut self, line: &str, n: usize) -> Result<()> {
        // a blank line inside a block (between COMMENT paragraphs) is part of it
        let Some((_, value)) = self.blocks.last_mut() else {
            return if line.is_empty() { Ok(()) } else { Err(parse_err(n, "indented text before the first keyword")) };
        };
        value.push('\n');
        value.push_str(line);
        Ok(())
    }

    fn feature_line(&mut self, line: &str, n: usize, notices: &mut Vec<String>) -> Result<()> {
        let line: std::borrow::Cow<str> = if line.contains('\t') { line.replace('\t', " ").into() } else { line.into() };
        let content = line.trim_ascii_start();
        if content.is_empty() {
            return Ok(());
        }
        if let Some(c) = content.chars().find(|c| c.is_control()) {
            return Err(parse_err(n, format!("control character U+{:04X} in the feature table", u32::from(c))));
        }
        let indent = line.len().saturating_sub(content.len());
        let odd_quotes = |s: &str| s.bytes().filter(|&b| b == b'"').count() % 2 == 1;
        if self.quote_open {
            let Some(q) = self.features.last_mut().and_then(|f| f.qualifiers.last_mut()) else {
                return Err(parse_err(n, "continuation line without a qualifier"));
            };
            if indent < VALUE_COLUMN {
                // a new feature key while a value is open: a stray or doubled `"` upstream
                return Err(parse_err(n, format!("a feature starts while the quoted value opened on line {} is not closed", q.line)));
            }
            if content.starts_with('/') {
                notices.push(format!("line {n}: read as part of the quoted value opened on line {}, not as a new qualifier", q.line));
            }
            q.more.push(content.to_string());
            self.quote_open ^= odd_quotes(content);
            return Ok(());
        }
        if let Some(q) = content.strip_prefix('/') {
            let feature = self.features.last_mut().ok_or_else(|| parse_err(n, "qualifier before the first feature"))?;
            let value = q.split_once('=').map(|(_, v)| v);
            let quoted = value.is_some_and(|v| v.starts_with('"'));
            self.quote_open = quoted && value.is_some_and(odd_quotes);
            feature.qualifiers.push(RawQualifier { line: n, quoted, first: q.to_string(), more: Vec::new() });
            return Ok(());
        }
        if indent < VALUE_COLUMN {
            let (kind, location) = content.split_once(' ').unwrap_or((content, ""));
            self.features.push(RawFeature { line: n, kind: kind.to_string(), location: location.trim_ascii().to_string(), qualifiers: Vec::new() });
            return Ok(());
        }
        let feature = self.features.last_mut().ok_or_else(|| parse_err(n, "indented text before the first feature"))?;
        match feature.qualifiers.last_mut() {
            None => feature.location.push_str(content),
            Some(q) => {
                self.quote_open = q.quoted && odd_quotes(content);
                q.more.push(content.to_string());
            }
        }
        Ok(())
    }

    fn sequence_line(&mut self, line: &str, n: usize) -> Result<()> {
        for c in line.bytes() {
            // letters, and the gap and stop marks FASTA allows, so every record LifeCraft writes reads back
            if c.is_ascii_alphabetic() || c == b'-' || c == b'*' {
                self.seq.push(c);
            } else if !c.is_ascii_digit() && !c.is_ascii_whitespace() {
                return Err(parse_err(n, format!("unexpected character {:?} in the sequence", char::from(c))));
            }
        }
        Ok(())
    }

    /// `terminated`: the record ended with `//`. `last` is the last non-blank line read.
    fn finish(self, terminated: bool, last: usize, notices: &mut Vec<String>) -> Result<Record> {
        let name = self.locus_name;
        if terminated && !self.origin_seen {
            return Err(parse_err(last, format!("record {name} (LOCUS on line {}) has no sequence: no ORIGIN before //", self.line)));
        }
        if terminated && self.seq.is_empty() && self.locus_len.is_some_and(|l| l > 0) {
            return Err(parse_err(last, format!("record {name} (LOCUS on line {}) has no sequence: ORIGIN is empty", self.line)));
        }
        if !terminated {
            if !self.origin_seen {
                return Err(parse_err(last, format!("the file ends inside record {name} (no ORIGIN or //)")));
            }
            if let Some(expected) = self.locus_len.filter(|&l| l > self.seq.len()) {
                return Err(parse_err(last, format!("the file ends inside the sequence of {name}: {} of {expected} bases and no //", self.seq.len())));
            }
            notices.push(format!("line {last}: record {name} has no final //"));
        }
        if let Some(expected) = self.locus_len.filter(|&l| l != self.seq.len()) {
            notices.push(format!("line {}: LOCUS of {name} says {expected} bp, the sequence has {}", self.line, self.seq.len()));
        }
        let seq_len = self.seq.len();
        let mut features = Vec::with_capacity(self.features.len());
        for raw in self.features {
            if raw.location.is_empty() {
                return Err(parse_err(raw.line, format!("feature {} has no location", raw.kind)));
            }
            let location = match Location::parse(&raw.location, seq_len) {
                Ok(l) => l,
                Err(e) => {
                    notices.push(format!("line {}: {} kept as written: {e}", raw.line, raw.kind));
                    Location { verbatim: Some(raw.location.split_whitespace().collect()), ..Location::default() }
                }
            };
            let qualifiers = raw.qualifiers.into_iter().map(qualifier).collect::<Result<Vec<_>>>()?;
            features.push(Feature { kind: raw.kind, location, qualifiers });
        }
        let mut blocks = self.blocks;
        let (name, locus_name) = match restore_name(&name, seq_len, &mut blocks) {
            Some(full) => {
                let word = full.split_whitespace().collect::<Vec<_>>().join("_");
                (full, word)
            }
            None => (name.clone(), name),
        };
        Ok(Record { name, topology: self.topology, seq: self.seq, features, header: Header { locus_name, locus_rest: self.locus_rest, blocks } })
    }
}

fn qualifier(raw: RawQualifier) -> Result<Qualifier> {
    let (key, value) = match raw.first.split_once('=') {
        Some((k, v)) => (k.trim_ascii(), Some(v)),
        None => (raw.first.trim_ascii(), None),
    };
    if key.is_empty() {
        return Err(parse_err(raw.line, "qualifier without a name"));
    }
    let Some(first) = value else {
        if !raw.more.is_empty() {
            return Err(parse_err(raw.line, format!("/{key} has no '=' but continues on the next line")));
        }
        return Ok(Qualifier { key: key.to_string(), value: None });
    };
    let sep = if joins_without_space(key) { "" } else { " " };
    let mut joined = first.to_string();
    for more in &raw.more {
        joined.push_str(sep);
        joined.push_str(more);
    }
    let value = match joined.strip_prefix('"') {
        Some(quoted) => unquote(quoted).map_err(|m| parse_err(raw.line, format!("/{key}: {m}")))?,
        None => joined,
    };
    Ok(Qualifier { key: key.to_string(), value: Some(value) })
}

/// The text after an opening quote: `""` is a quote, a lone `"` ends the value
fn unquote(s: &str) -> std::result::Result<String, &'static str> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c != '"' {
            out.push(c);
        } else if chars.peek().is_some_and(|&(_, n)| n == '"') {
            chars.next();
            out.push('"');
        } else if s.get(i + 1..).unwrap_or_default().trim_ascii().is_empty() {
            return Ok(out);
        } else {
            return Err("text after the closing quote");
        }
    }
    Err("the quoted value is never closed")
}

pub(crate) fn read(text: &str, notices: &mut Vec<String>) -> Result<Vec<Record>> {
    let mut records = Vec::new();
    let mut current: Option<Builder> = None;
    let mut last = 0;
    for (index, raw) in text.split('\n').enumerate() {
        let n = index.saturating_add(1);
        let line = raw.trim_ascii_end();
        if !line.is_empty() {
            last = n;
        }
        let Some(b) = current.as_mut() else {
            if line.is_empty() {
                continue;
            }
            if line.starts_with("LOCUS") {
                current = Some(Builder::new(line, n)?);
                continue;
            }
            return Err(parse_err(n, "expected a LOCUS line"));
        };
        if line.starts_with("//") {
            if let Some(b) = current.take() {
                records.push(b.finish(true, n, notices)?);
            }
            continue;
        }
        let starts_in_column_1 = line.bytes().next().is_some_and(|c| !c.is_ascii_whitespace());
        if b.section == Section::Origin {
            if line.starts_with("LOCUS") {
                return Err(parse_err(n, format!("a new LOCUS before the end (//) of record {}", b.locus_name)));
            }
            b.sequence_line(line, n)?;
        } else if starts_in_column_1 {
            b.keyword_line(line, n, notices)?;
        } else {
            match b.section {
                Section::Header => b.header_line(line, n)?,
                Section::Features => b.feature_line(line, n, notices)?,
                Section::Origin => {}
            }
        }
    }
    if let Some(b) = current.take() {
        records.push(b.finish(false, last, notices)?);
    }
    if records.is_empty() {
        return Err(parse_err(1, "no LOCUS line: not a GenBank file"));
    }
    Ok(records)
}

/// The record as a GenBank flat file
pub fn write(rec: &Record) -> String {
    let mut out = String::with_capacity(rec.seq.len().saturating_mul(2).saturating_add(4096));
    write_locus(rec, &mut out);
    let blocks = &rec.header.blocks;
    let mark = blocks.iter().position(|(k, _)| k == FEATURES_MARK).unwrap_or(blocks.len());
    let (before, after) = blocks.split_at(mark);
    for (keyword, value) in before.iter().filter(|(k, _)| k != ORIGIN_TEXT) {
        write_block_of(rec, keyword, value, &mut out);
    }
    // a name the LOCUS line could not hold, kept whole: the last block before the feature table
    if let (_, _, Some(full)) = locus_name_and_length(rec) {
        write_block("COMMENT", &name_block(&full), &mut out);
    }
    out.push_str("FEATURES             Location/Qualifiers\n");
    for f in &rec.features {
        write_feature(f, &mut out);
    }
    for (keyword, value) in after.iter().filter(|(k, _)| k != ORIGIN_TEXT && k != FEATURES_MARK) {
        write_block_of(rec, keyword, value, &mut out);
    }
    match blocks.iter().find(|(k, _)| k == ORIGIN_TEXT) {
        Some((_, text)) => write_block("ORIGIN", text.split('\n').next().unwrap_or_default(), &mut out),
        None => out.push_str("ORIGIN\n"),
    }
    for (i, chunk) in rec.seq.chunks(60).enumerate() {
        out.push_str(&format!("{:>9}", i.saturating_mul(60).saturating_add(1)));
        for group in chunk.chunks(10) {
            out.push(' ');
            out.extend(group.iter().map(|&b| char::from(b)));
        }
        out.push('\n');
    }
    out.push_str("//\n");
    out
}

fn one_word(s: &str) -> String {
    s.split_ascii_whitespace().collect::<Vec<_>>().join("_")
}

/// Columns 13 to 40 of a LOCUS line hold the name, at least one space and the length
const NAME_AND_LENGTH: usize = 28;

/// The first characters of the COMMENT block that keeps a name too long for the LOCUS line
const NAME_LABEL: &str = "LifeCraft name \"";
/// The most characters of the name block on one line, after the 12-column indent
const NAME_WIDTH: usize = 67;

/// The LOCUS name and length the writer puts on the line, and the record's full name when the
/// LOCUS name is not it.
///
/// A name fits when, with at least one space and the length, it fills no more than columns 13-40
/// (counted in characters, as Biopython counts them) and holds no control character or space of
/// any kind. A name that fits is written as it always was. One that does not is cut to fit, any
/// character that is not printable ASCII made `_`, so every reader takes the line in its columns;
/// the full name then goes in a COMMENT block (see [`name_block`]) that [`restore_name`] reads
/// back. Nothing is invented: the cut name is the start of the real one.
fn locus_name_and_length(rec: &Record) -> (String, String, Option<String>) {
    let full = if rec.name.trim().is_empty() { &rec.header.locus_name } else { &rec.name };
    let len = rec.seq.len().to_string();
    let (word, cut) = locus_word(full, &len);
    (word, len, cut.then(|| full.to_string()))
}

/// The LOCUS word for the name `full` with a sequence of `len` bases, and whether it differs from
/// the name. Decided on the full name: the name itself only when it is one word of printable ASCII
/// (no space of any kind, nothing outside ASCII, so a reader that decodes the file as cp1252 or
/// Latin-1 sees the same columns) that fits the columns. Anything else (spaces, as in every PCR
/// product's name; control characters; `Δ` or `🧬`; too long) becomes a printable-ASCII word:
/// every other character made `_`, cut to fit. An empty name is `untitled` and is not kept.
fn locus_word(full: &str, len: &str) -> (String, bool) {
    let room = NAME_AND_LENGTH.saturating_sub(len.len()).saturating_sub(1).max(1);
    if full.trim().is_empty() {
        return ("untitled".to_string(), false);
    }
    if full.chars().count() <= room && full.chars().all(|c| c.is_ascii_graphic()) {
        return (full.to_string(), false);
    }
    let word: String = full.trim().chars().map(|c| if c.is_ascii_graphic() { c } else { '_' }).take(room).collect();
    (word, true)
}

/// The COMMENT block that keeps `name` whole: `LifeCraft name "<name>"`. `\` and `"` are escaped
/// with a backslash and every character that is not printable ASCII is written `\u{hex}`, so the
/// block is plain ASCII. Lines hold at most [`NAME_WIDTH`] characters, an escape is never split,
/// and a space at either end of a line is written `\u{20}` so no reader trims it away.
/// `tests/oracle/dump_locus.py` writes the same block and Biopython reads it.
fn name_block(name: &str) -> String {
    let mut tokens: Vec<String> = vec![NAME_LABEL.to_string()];
    for c in name.chars() {
        tokens.push(match c {
            '\\' | '"' => format!("\\{c}"),
            ' '..='~' => c.to_string(),
            _ => format!("\\u{{{:x}}}", u32::from(c)),
        });
    }
    tokens.push("\"".to_string());
    let mut lines: Vec<Vec<String>> = vec![Vec::new()];
    let mut width = 0usize;
    for t in tokens {
        if width.saturating_add(t.len()) > NAME_WIDTH && lines.last().is_some_and(|l| !l.is_empty()) {
            lines.push(Vec::new());
            width = 0;
        }
        width = width.saturating_add(t.len());
        if let Some(l) = lines.last_mut() {
            l.push(t);
        }
    }
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    for mut l in lines {
        for end in [0, l.len().saturating_sub(1)] {
            if let Some(t) = l.get_mut(end).filter(|t| t.as_str() == " ") {
                *t = "\\u{20}".to_string();
            }
        }
        out.push(l.concat());
    }
    out.join("\n")
}

/// The name a [`name_block`] holds, or `None` if `value` is not exactly one
fn read_name_block(value: &str) -> Option<String> {
    let text: String = value.lines().map(str::trim_ascii).collect();
    let inner = text.strip_prefix(NAME_LABEL)?.strip_suffix('"')?;
    let mut name = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return None,
            '\\' => match chars.next()? {
                e @ ('\\' | '"') => name.push(e),
                'u' => {
                    if chars.next()? != '{' {
                        return None;
                    }
                    let mut hex = String::new();
                    loop {
                        match chars.next()? {
                            '}' => break,
                            h if hex.len() < 6 => hex.push(h),
                            _ => return None,
                        }
                    }
                    if hex.is_empty() {
                        return None;
                    }
                    name.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                _ => return None,
            },
            c => name.push(c),
        }
    }
    Some(name)
}

/// Put back a full name the writer cut for the LOCUS line: the last COMMENT block before the
/// feature table that is exactly a [`name_block`], whose name the writer would cut, at this length,
/// to the LOCUS name the file has. Any other comment, one that only looks like it included, is
/// left as it is. The block is taken out of the header (the writer makes it again) and the record
/// gets its full name.
fn restore_name(locus_name: &str, seq_len: usize, blocks: &mut Vec<(String, String)>) -> Option<String> {
    let len = seq_len.to_string();
    let end = blocks.iter().position(|(k, _)| k == FEATURES_MARK).unwrap_or(blocks.len());
    let at = blocks
        .get(..end)?
        .iter()
        .rposition(|(k, v)| k == "COMMENT" && read_name_block(v).is_some_and(|full| locus_word(&full, &len) == (locus_name.to_string(), true)))?;
    let (_, value) = blocks.remove(at);
    read_name_block(&value)
}

/// What other tools lose from a GenBank file of `rec`, or `None`: a name too long for columns
/// 13-40 with this length is cut short in the LOCUS line, and only the `LifeCraft name` COMMENT line
/// (which LifeCraft reads back) keeps it whole. A name that fits but is not one word of printable
/// ASCII gets `_` for its spaces and other characters there and is kept the same way; other tools
/// see an ordinary name and LifeCraft restores it, so that says nothing.
pub fn locus_notice(rec: &Record) -> Option<String> {
    let (word, len, full) = locus_name_and_length(rec);
    let full = full?;
    let chars = full.chars().count();
    if word.chars().count() >= full.trim().chars().count() {
        return None;
    }
    let room = NAME_AND_LENGTH.saturating_sub(len.len()).saturating_sub(1);
    let mut shown: String = full.chars().take(60).collect::<String>().escape_debug().collect();
    if full.chars().nth(60).is_some() {
        shown.push_str("...");
    }
    Some(format!(
        "the GenBank LOCUS name was shortened to {word}: the name's {chars} characters do not fit the {room} the LOCUS line holds with a {len} bp sequence. The full name \"{shown}\" is kept in a COMMENT line (LifeCraft name), and LifeCraft restores it when it opens the file"
    ))
}

/// The LOCUS line in GenBank's columns: name from column 13, the length right-aligned to column
/// 40, the molecule type in columns 45-54, the topology from column 56, then what the record's own
/// line had after them (division, date). Records LifeCraft makes (from FASTA and `.dna` files,
/// `file.new`, PCR and assembly products) carry `DNA`, which is true: LifeCraft opens DNA only.
/// The name is one that fits ([`locus_name_and_length`]). The line is padded with spaces to 79
/// columns, as NCBI writes it: Biopython 1.88 refuses a line that ends right after `circular` (it
/// looks for a space in column 64) and warns about any shorter line
/// (`tests/oracle/expected/locus.json`). So a LOCUS line of 79 columns or more from a real file
/// comes back unchanged, and a shorter one (some exporters, older LifeCraft files) or one with
/// trailing spaces past 79 (`messy.gb`) comes back as the same fields in 79 columns.
fn write_locus(rec: &Record, out: &mut String) {
    let (name, len, _) = locus_name_and_length(rec);
    // columns are characters, as Biopython counts them, not bytes (`pUC19_Δins_v2` is 13 of them)
    let pad = NAME_AND_LENGTH.saturating_sub(name.chars().count().saturating_add(len.len())).max(1);
    let mut line = format!("LOCUS       {name}{}{len} bp ", " ".repeat(pad));
    let mut rest = rec.header.locus_rest.split_whitespace().peekable();
    // molecule type in columns 45-54 (strandedness `ss-`/`ds-`/`ms-` in 45-47), topology from 56
    match rest.next_if(|t| t.to_ascii_uppercase().contains("DNA") || t.to_ascii_uppercase().contains("RNA")) {
        Some(mol) if mol.get(2..3) == Some("-") => line.push_str(&format!("{mol:<10} ")),
        Some(mol) => line.push_str(&format!("   {mol:<7} ")),
        // none known: the column stays blank, which Biopython reads (the record reads back the same)
        None => line.push_str(&" ".repeat(11)),
    }
    line.push_str(match rec.topology {
        Topology::Linear => "linear  ",
        Topology::Circular => "circular",
    });
    for t in rest {
        line.push(' ');
        line.push_str(t);
    }
    let line = line.trim_end();
    out.push_str(&format!("{line:<79}"));
    out.push('\n');
}

/// A header block; `BASE COUNT` is rebuilt from the sequence
fn write_block_of(rec: &Record, keyword: &str, value: &str, out: &mut String) {
    if keyword != BASE_COUNT {
        return write_block(keyword, value, out);
    }
    let counts = base_count(&rec.seq);
    if value.trim_ascii() == counts.trim_ascii_start() {
        // NCBI's own layout: written whole, so the count's leading spaces survive
        out.push_str(&format!("{BASE_COUNT}  {counts}\n"));
    } else if same_numbers(value, &counts) {
        // a correct block in another layout stays as it was written
        write_block(keyword, value, out);
    } else {
        out.push_str(&format!("{BASE_COUNT}  {counts}\n"));
    }
}

const BASE_COUNT: &str = "BASE COUNT";

/// The `BASE COUNT` text for a sequence, NCBI's layout: each count right-aligned in 7 columns
/// then its base, `others` for anything not A, C, G or T (any case)
fn base_count(seq: &[u8]) -> String {
    let mut n = [0usize; 5];
    for b in seq {
        let i = match b.to_ascii_lowercase() {
            b'a' => 0,
            b'c' => 1,
            b'g' => 2,
            b't' => 3,
            _ => 4,
        };
        if let Some(c) = n.get_mut(i) {
            *c = c.saturating_add(1);
        }
    }
    let [a, c, g, t, o] = n;
    let mut s = format!("{a:>7} a{c:>7} c{g:>7} g{t:>7} t");
    if o > 0 {
        s.push_str(&format!("{o:>7} others"));
    }
    s
}

/// Whether two `BASE COUNT` texts say the same thing, whatever their spacing
fn same_numbers(a: &str, b: &str) -> bool {
    a.split_ascii_whitespace().eq(b.split_ascii_whitespace())
}

fn write_block(keyword: &str, value: &str, out: &mut String) {
    let keyword = if keyword.trim_ascii().is_empty() { "COMMENT".to_string() } else { keyword.trim_ascii().to_string() };
    let mut lines = value.split('\n');
    let first = lines.next().unwrap_or_default().trim_ascii();
    if first.is_empty() {
        out.push_str(&keyword);
    } else {
        out.push_str(&format!("{keyword:<11} {first}"));
    }
    out.push('\n');
    for l in lines {
        let l = l.trim_ascii_end();
        if !l.is_empty() && !l.starts_with(|c: char| c.is_ascii_whitespace()) {
            out.push_str("            ");
        }
        out.push_str(l);
        out.push('\n');
    }
}

fn write_feature(f: &Feature, out: &mut String) {
    let kind = one_word(&f.kind);
    let kind = if kind.is_empty() { "misc_feature".to_string() } else { kind };
    let location = f.location.to_genbank();
    let location = if location.is_empty() { "1".to_string() } else { location };
    let mut first = true;
    for piece in wrap_location(&location) {
        if first {
            out.push_str(&format!("     {kind:<15} {piece}\n"));
            first = false;
        } else {
            out.push_str(&" ".repeat(VALUE_COLUMN));
            out.push_str(piece);
            out.push('\n');
        }
    }
    for q in &f.qualifiers {
        let key: String = q.key.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let text = match &q.value {
            None => format!("/{key}"),
            Some(v) => {
                let v: String = v.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
                let bare = UNQUOTED.contains(&key.as_str()) && !v.is_empty() && !v.contains(|c: char| c.is_whitespace() || c == '"');
                if bare { format!("/{key}={v}") } else { format!("/{key}=\"{}\"", v.replace('"', "\"\"")) }
            }
        };
        let pieces = if joins_without_space(&key) { wrap_anywhere(&text) } else { wrap_at_spaces(&text) };
        for piece in pieces {
            out.push_str(&" ".repeat(VALUE_COLUMN));
            out.push_str(piece);
            out.push('\n');
        }
    }
}

/// Break a long location after commas (read back by joining the lines with nothing). Never
/// before a `/`, which would read as a qualifier.
fn wrap_location(location: &str) -> Vec<&str> {
    let b = location.as_bytes();
    let breakable = |i: usize| b.get(i) == Some(&b',') && b.get(i + 1).is_some_and(|&c| c != b'/');
    let mut lines = Vec::new();
    let mut start = 0;
    while b.len().saturating_sub(start) > VALUE_WIDTH {
        let limit = start.saturating_add(VALUE_WIDTH);
        let cut = (start..limit).rev().find(|&i| breakable(i)).or_else(|| (limit..b.len()).find(|&i| breakable(i)));
        let Some(cut) = cut else { break };
        lines.push(location.get(start..=cut).unwrap_or_default());
        start = cut.saturating_add(1);
    }
    lines.push(location.get(start..).unwrap_or_default());
    lines
}

/// Break at single spaces in the value (read back by joining the lines with one space). A space
/// in the key, next to another space, or before a `/`, is never a break, so the value reads back unchanged; a word
/// longer than a line stays whole.
fn wrap_at_spaces(text: &str) -> Vec<&str> {
    let b = text.as_bytes();
    // never inside `/key=`: the key is everything up to the first `=` on the first line
    let value_start = text.find('=').unwrap_or(b.len());
    let breakable = |i: usize| {
        i > value_start && b.get(i) == Some(&b' ') && b.get(i - 1).is_some_and(|&c| c != b' ') && b.get(i + 1).is_some_and(|&c| c != b' ' && c != b'/')
    };
    let mut lines = Vec::new();
    let mut start = 0;
    while b.len().saturating_sub(start) > VALUE_WIDTH {
        let limit = start.saturating_add(VALUE_WIDTH);
        let cut = (start.saturating_add(1)..=limit).rev().find(|&i| breakable(i)).or_else(|| (limit..b.len()).find(|&i| breakable(i)));
        let Some(cut) = cut else { break };
        lines.push(text.get(start..cut).unwrap_or_default());
        start = cut.saturating_add(1);
    }
    lines.push(text.get(start..).unwrap_or_default());
    lines
}

/// Break anywhere (read back by joining the lines with nothing). Only for plain ASCII
/// residue strings; anything else stays on one line.
fn wrap_anywhere(text: &str) -> Vec<&str> {
    let plain = text.strip_prefix('/').is_some_and(|t| t.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'*' | b'-' | b'"' | b'=' | b'_')));
    if !plain {
        return vec![text];
    }
    text.as_bytes().chunks(VALUE_WIDTH).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_values_rejoin_to_the_same_text() {
        let text = format!("/note=\"{}\"", "word  two ".repeat(20) + "/slash x");
        let rejoined = wrap_at_spaces(&text).join(" ");
        assert_eq!(rejoined, text);
        assert!(wrap_at_spaces(&text).iter().all(|l| !l.starts_with([' ', '/']) || l.starts_with("/note")));
        let t = format!("/translation=\"{}\"", "MKV".repeat(50));
        assert_eq!(wrap_anywhere(&t).concat(), t);
        assert!(wrap_anywhere(&t).iter().all(|l| l.len() <= VALUE_WIDTH));
        let odd = "/translation=\"A B/C\"";
        assert_eq!(wrap_anywhere(odd), vec![odd]);
    }

    #[test]
    fn unquote_rules() {
        assert_eq!(unquote("a \"\"b\"\" c\""), Ok("a \"b\" c".to_string()));
        assert!(unquote("abc").is_err());
        assert!(unquote("ab\"c").is_err());
    }
}

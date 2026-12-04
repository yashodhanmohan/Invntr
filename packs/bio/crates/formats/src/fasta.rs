//! FASTA: `>name description` then the sequence. The description is kept as the record's
//! DEFINITION block, so it survives a trip through GenBank too.

use bench_core::{Header, Record, Topology};

use crate::detect::NUCLEOTIDES;
use crate::{FormatError, Result};

/// Bases per line on write
pub const LINE_WIDTH: usize = 70;

/// A share of letters outside the nucleotide codes above which a record is protein: more than 1 in 20
const PROTEIN_SHARE: usize = 20;

/// Read FASTA text. `name_hint` (the file name) names the record of plain sequence text, which has
/// no `>` header. `;` comment lines are skipped and counted; the count is returned with the records.
pub(crate) fn read(text: &str, name_hint: &str) -> Result<(Vec<Record>, usize)> {
    if !text.split('\n').any(|l| l.starts_with('>')) && crate::detect::is_plain_sequence(text.as_bytes()) {
        return Ok((vec![plain(text, name_hint)], 0));
    }
    let mut records: Vec<Record> = Vec::new();
    // the line each record's header is on
    let mut header_lines: Vec<usize> = Vec::new();
    let mut comments = 0usize;
    for (index, raw) in text.split('\n').enumerate() {
        let n = index.saturating_add(1);
        let line = raw.trim_end();
        if let Some(header) = line.strip_prefix('>') {
            let header = header.trim();
            let (name, description) = header.split_once(char::is_whitespace).unwrap_or((header, ""));
            if name.is_empty() {
                return Err(FormatError::Parse { line: n, msg: "'>' header without a name".into() });
            }
            let description = description.trim();
            let mut blocks = Vec::new();
            if !description.is_empty() {
                blocks.push(("DEFINITION".to_string(), description.to_string()));
            }
            records.push(Record {
                name: name.to_string(),
                topology: Topology::Linear,
                seq: Vec::new(),
                features: Vec::new(),
                header: Header { locus_name: name.to_string(), locus_rest: "DNA".into(), blocks },
            });
            header_lines.push(n);
            continue;
        }
        if line.starts_with(';') {
            comments = comments.saturating_add(1);
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        let Some(rec) = records.last_mut() else {
            return Err(FormatError::Parse { line: n, msg: "sequence before the first '>' header".into() });
        };
        for c in line.bytes() {
            if c.is_ascii_alphabetic() || c == b'-' || c == b'*' {
                rec.seq.push(c);
            } else if !c.is_ascii_whitespace() {
                return Err(FormatError::Parse { line: n, msg: format!("unexpected character {:?} in the sequence", char::from(c)) });
            }
        }
    }
    if records.is_empty() {
        return Err(FormatError::Parse { line: 1, msg: "no '>' header: not a FASTA file".into() });
    }
    for (rec, &line) in records.iter().zip(&header_lines) {
        let letters = rec.seq.iter().filter(|b| b.is_ascii_alphabetic()).count();
        let other = rec.seq.iter().filter(|b| b.is_ascii_alphabetic() && !NUCLEOTIDES.contains(&b.to_ascii_uppercase())).count();
        if other.saturating_mul(PROTEIN_SHARE) > letters {
            return Err(FormatError::Parse {
                line,
                msg: format!(
                    "{} looks like a protein ({other} of its {letters} letters are not nucleotide codes); protein sequences are not supported yet",
                    rec.name
                ),
            });
        }
    }
    Ok((records, comments))
}

/// What to say about `n` skipped comment lines
pub(crate) fn comment_notice(n: usize) -> String {
    if n == 1 { "1 comment line (;) is not kept".to_string() } else { format!("{n} comment lines (;) are not kept") }
}

/// Plain sequence text: one linear record named after the file, digits and whitespace dropped
fn plain(text: &str, name_hint: &str) -> Record {
    let stem = match name_hint.rsplit_once('.') {
        Some((stem, _)) if !stem.trim().is_empty() => stem,
        _ => name_hint,
    };
    let name = if stem.trim().is_empty() { "Untitled" } else { stem.trim() };
    let seq = text.bytes().filter(|b| NUCLEOTIDES.contains(&b.to_ascii_uppercase())).collect();
    Record {
        name: name.to_string(),
        topology: Topology::Linear,
        seq,
        features: Vec::new(),
        header: Header { locus_name: name.split_whitespace().collect::<Vec<_>>().join("_"), locus_rest: "DNA".into(), blocks: Vec::new() },
    }
}

/// `>name description`, then the sequence, 70 bases per line
pub fn write(rec: &Record) -> String {
    let name = if rec.name.is_empty() { rec.header.locus_name.as_str() } else { rec.name.as_str() };
    let name: String = name.split_whitespace().collect::<Vec<_>>().join("_");
    let description = rec.header.block("DEFINITION").map(|d| d.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let mut out = String::with_capacity(rec.seq.len() + rec.seq.len() / LINE_WIDTH + name.len() + description.len() + 4);
    out.push('>');
    out.push_str(&name);
    if !description.is_empty() {
        out.push(' ');
        out.push_str(&description);
    }
    out.push('\n');
    for chunk in rec.seq.chunks(LINE_WIDTH) {
        out.extend(chunk.iter().map(|&b| char::from(b)));
        out.push('\n');
    }
    out
}

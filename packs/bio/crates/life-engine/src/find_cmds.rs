//! Finding DNA and peptide sequences.

use bench_bio::{Hit, find_dna, find_protein};
use bench_core::Strand;
use serde_json::{Value as J, json};

use crate::args::{need_text, whole};
use crate::commands::{CommandSpec, always, bad};
use crate::{Result, Session, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "find.dna",
            "Find DNA",
            [],
            None,
            "{doc?, query: IUPAC bases} → {hits: [{start, end, strand}], count}. Both strands; 1-based inclusive, start > end runs across the origin",
            always,
            dna
        ),
        cmd!(
            "find.protein",
            "Find protein",
            [],
            None,
            "{doc?, query: amino acids (* stop, X any), table?: 1|11} → {hits: [{start, end, strand}], count}. Six frames; top-strand coordinates, 1-based inclusive",
            always,
            protein
        ),
    ]
}

fn hits_json(hits: &[Hit]) -> J {
    let list: Vec<J> =
        hits.iter().map(|h| json!({"start": h.start.saturating_add(1), "end": h.end, "strand": if h.strand == Strand::Forward { "+" } else { "-" }})).collect();
    json!({"count": list.len(), "hits": list})
}

fn dna(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "find.dna";
    let rec = &s.doc(p)?.record;
    let q = need_text(CMD, p, "query")?;
    let hits = find_dna(&rec.seq, rec.topology, q).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(hits_json(&hits))
}

fn protein(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "find.protein";
    let rec = &s.doc(p)?.record;
    let q = need_text(CMD, p, "query")?;
    let table = match whole(CMD, p, "table")? {
        None => 1,
        Some(t @ (1 | 11)) => t as u8,
        Some(t) => return Err(bad(CMD, format!("`table` must be 1 or 11, not {t}"))),
    };
    let hits = find_protein(&rec.seq, rec.topology, q, table).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(hits_json(&hits))
}

//! Open reading frames: whether the document shows them, and the list.

use bench_bio::find_orfs;
use bench_core::Strand;
use serde_json::{Value as J, json};

use crate::args::{flag, index};
use crate::commands::{CommandSpec, always, bad};
use crate::{Result, Session, cmd};

/// Longest minimum ORF length accepted, in amino acids
const MAX_MIN_AA: usize = 10_000_000;

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("orf.show", "Show ORFs", [], None, "{doc?, on: bool, min_aa?: 75} → {show_orfs, min_aa}", always, show),
        cmd!(
            "orf.list",
            "List ORFs",
            [],
            None,
            "{doc?} → [{start, end, strand, aa_len}]: ATG to stop, at least the document's min_aa; 1-based inclusive, start > end runs across the origin",
            always,
            list
        ),
    ]
}

fn show(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "orf.show";
    s.doc_id(p)?;
    let on = flag(CMD, p, "on")?.ok_or_else(|| bad(CMD, "`on` (true or false) is required"))?;
    let min = index(CMD, p, "min_aa")?;
    if let Some(m) = min
        && !(1..=MAX_MIN_AA).contains(&m)
    {
        return Err(bad(CMD, format!("`min_aa` must be 1 to {MAX_MIN_AA}")));
    }
    let d = s.doc_mut(p)?;
    d.show_orfs = on;
    if let Some(m) = min {
        d.orf_min_aa = m;
    }
    Ok(json!({"show_orfs": d.show_orfs, "min_aa": d.orf_min_aa}))
}

fn list(s: &mut Session, p: &J) -> Result<J> {
    let d = s.doc(p)?;
    let orfs = find_orfs(&d.record.seq, d.record.topology, d.orf_min_aa, 1);
    Ok(J::Array(
        orfs.iter()
            .map(|o| json!({"start": o.start.saturating_add(1), "end": o.end, "strand": if o.strand == Strand::Forward { "+" } else { "-" }, "aa_len": o.aa_len}))
            .collect(),
    ))
}

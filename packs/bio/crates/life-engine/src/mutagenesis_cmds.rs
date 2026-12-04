//! Site-directed mutagenesis primers (SEQ-05): `primer.mutagenesis`. The science is in
//! [`bench_bio::design_mutagenesis`]; this file reads the params, picks the codon for a
//! protein-level change and writes the result. Coordinates are 1-based inclusive on the wild-type
//! template, as everywhere at the command boundary; feature and residue numbers start at 1.
//!
//! The change is said one of two ways, never both:
//! - DNA: `{start, end, bases}` replaces bases start..end (`bases` may be empty: a deletion), or
//!   `{at, bases}` inserts before base `at` (`len + 1` appends), as `seq.replace` and `seq.insert`
//!   take them. On a circle start > end runs across the origin.
//! - Protein: `{feature, residue, to, codon?}`: codon `residue` of CDS `feature` becomes amino acid
//!   `to`. Without `codon`, the codon with the fewest base changes is used when it is the only one;
//!   a tie is an error that lists the candidates and asks for `codon` (AGENTS.md: never pick one
//!   answer silently).
//!
//! Nothing in the sequence changes. `add: true` stores the pair as primers (one undo step), each
//! over the bases it anneals to on the wild type with the rest as its 5′ tail, so the stored oligo
//! is the designed one.

use bench_bio::{
    Change, CodonSite, MutPrimer, MutagenesisParams, MutagenesisStyle, amino_acid_of, cds_codon, codon_change, codons_for, design_mutagenesis,
};
use bench_core::Record;
use bench_core::edit::Range;
use serde_json::{Value as J, json};

use crate::args::{bases, flag, gap, index, need_ordinal, need_text, range, shown, slice, text, whole};
use crate::commands::{CommandSpec, always, bad};
use crate::primer_cmds::{MAX_OLIGO, check_json, conditions_json, primer_feature, round1, strand_str};
use crate::{Result, Session, cmd};

const CMD: &str = "primer.mutagenesis";

/// The Tm model, stated with every Tm
const TM_MODEL: &str = "nearest-neighbour, SantaLucia 1998 (Allawi and SantaLucia 1997 table), salt correction Owczarzy 2008 (Na+, K+, Tris, Mg2+, dNTPs)";

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "primer.mutagenesis",
        "Mutagenesis primers",
        [],
        None,
        "{doc?, start, end, bases} | {doc?, at, bases} | {doc?, feature, residue, to, codon?}, style?: \"overlap\" (default) | \"back_to_back\", flank?, add?: false → {style, change: {start, end | at, old, new, kind, core_start, core_end | core_at, old_core, new_core}, protein?: {feature, residue, codons, table, old_codon, new_codon, old_aa, new_aa, changed_positions, base_changes, choice, candidates}, forward: {oligo, length, strand, start, end, anneal: {start, end, length}, tail, tm, tm_anneal, gc, checks, sites_on_mutant}, reverse: {…}, mutant: {start, end, bases}, tm_on, conditions: {…, model}, warnings, added?, revision?}. Site-directed mutagenesis primers; the sequence is not changed. DNA: replace start..end (1-based inclusive; bases \"\" deletes) or insert before `at`. Protein: codon `residue` (1 = the first codon) of CDS `feature` becomes `to` (one letter, * a stop) by the fewest base changes; a tie is an error listing the codons, so give `codon`. overlap: two complementary 25-45 nt primers, the change in the middle with 10 or more matching bases each side. back_to_back: the change at the forward primer's 5' end, the reverse ending just before it. flank: exact matching bases each side (default: searched, Tm 55 °C or more, 3' ends G or C where they can be). Positions are on the wild type; tm is on the mutant (whole oligo), tm_anneal the 3' part on the wild type, with the session's primer.conditions. add: true stores both as primers",
        always,
        mutagenesis
    )]
}

/// What the request asked for: the change, the protein-level details, a short name ("K132Q")
struct Request {
    change: Change,
    /// Insertion before 1-based `at`
    at: Option<usize>,
    protein: Option<J>,
    label: String,
}

fn has(p: &J, k: &str) -> bool {
    p.get(k).is_some_and(|v| !v.is_null())
}

fn acgt_only(key: &str, v: &[u8]) -> Result<Vec<u8>> {
    let up: Vec<u8> = v.iter().map(u8::to_ascii_uppercase).collect();
    if let Some((i, &b)) = up.iter().enumerate().find(|(_, b)| !matches!(b, b'A' | b'C' | b'G' | b'T')) {
        return Err(bad(
            CMD,
            format!("`{key}`: {:?} at position {} is not A, C, G or T; mutagenesis primers need defined bases", char::from(b), i.saturating_add(1)),
        ));
    }
    Ok(up)
}

fn dna_request(rec: &Record, p: &J) -> Result<Request> {
    let b = bases(CMD, p, "bases")?;
    if b.len() > MAX_OLIGO {
        return Err(bad(CMD, format!("`bases` is {} nt; the most is {MAX_OLIGO}", b.len())));
    }
    let new = acgt_only("bases", &b)?;
    if has(p, "at") {
        if has(p, "start") || has(p, "end") {
            return Err(bad(CMD, "give `start` and `end` (bases to replace) or `at` (where to insert), not both"));
        }
        let at = gap(CMD, rec, p, "at")?;
        if new.is_empty() {
            return Err(bad(CMD, "`bases` is empty: there is nothing to insert"));
        }
        return Ok(Request { change: Change { start: at, end: at, bases: new }, at: Some(at.saturating_add(1)), protein: None, label: String::new() });
    }
    if !has(p, "start") && !has(p, "end") {
        return Err(bad(CMD, "give `start` and `end` (the bases to replace; `bases` \"\" deletes them) or `at` (where to insert `bases`)"));
    }
    let r = range(CMD, rec, p)?;
    Ok(Request { change: Change { start: r.start, end: r.end, bases: new }, at: None, protein: None, label: String::new() })
}

fn codon_str(c: &[u8]) -> String {
    String::from_utf8_lossy(c).into_owned()
}

fn positions_str(v: &[usize]) -> String {
    v.iter().map(usize::to_string).collect::<Vec<_>>().join(", ")
}

fn protein_request(rec: &Record, p: &J) -> Result<Request> {
    let i = need_ordinal(CMD, p, "feature")?;
    let n = rec.features.len();
    let f = rec.features.get(i).ok_or_else(|| bad(CMD, format!("there is no feature {} ({n} features, numbered from 1)", shown(i))))?;
    if f.kind != "CDS" {
        return Err(bad(CMD, format!("feature {} is a {}, not a CDS; `residue` counts the codons of a CDS", shown(i), f.kind)));
    }
    let residue = index(CMD, p, "residue")?.ok_or_else(|| bad(CMD, "`residue` is required (1 is the first codon)"))?;
    let to_text = need_text(CMD, p, "to").map_err(|_| bad(CMD, "`to` is required: the new amino acid, one letter (such as Q), or * for a stop"))?;
    let to = match to_text.trim().as_bytes() {
        [c] => c.to_ascii_uppercase(),
        _ => return Err(bad(CMD, format!("`to` must be one letter (an amino acid such as Q) or * for a stop, not {to_text:?}"))),
    };
    let given = match text(CMD, p, "codon")? {
        None => None,
        Some(c) => {
            let v: Vec<u8> = c.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
            let ok = v.len() == 3 && v.iter().all(|b| matches!(b.to_ascii_uppercase(), b'A' | b'C' | b'G' | b'T'));
            if !ok {
                return Err(bad(CMD, format!("`codon` must be three bases (A, C, G or T), not {c:?}")));
            }
            let up = acgt_only("codon", &v)?;
            Some([up.first().copied().unwrap_or(b'N'), up.get(1).copied().unwrap_or(b'N'), up.get(2).copied().unwrap_or(b'N')])
        }
    };
    let site: CodonSite = cds_codon(rec, f, residue).map_err(|e| bad(CMD, format!("feature {}: {e}", shown(i))))?;
    let code = site.code;
    let old_aa = amino_acid_of(code, site.codon)
        .ok_or_else(|| bad(CMD, format!("codon {residue} reads {}, which holds letters other than A, C, G and T", codon_str(&site.codon))))?;
    let options = codons_for(code, site.codon, to).map_err(|e| bad(CMD, e.to_string()))?;
    let aa = |c: u8| char::from(c).to_string();
    let (chosen, choice) = match given {
        Some(c) => {
            let got = amino_acid_of(code, c).unwrap_or(b'X');
            if got != to {
                return Err(bad(CMD, format!("codon {} is {}, not {}, in genetic code {}", codon_str(&c), aa(got), aa(to), code.id)));
            }
            if c == site.codon {
                return Err(bad(CMD, format!("codon {residue} is already {}; nothing to change", codon_str(&c))));
            }
            (c, "given as `codon`".to_string())
        }
        None => {
            if old_aa == to {
                return Err(bad(
                    CMD,
                    format!(
                        "residue {residue} is already {} ({}); give `codon` to change it to another codon for the same amino acid",
                        aa(to),
                        codon_str(&site.codon)
                    ),
                ));
            }
            let fewest = options.first().map_or(0, |o| o.changed.len());
            let best: Vec<_> = options.iter().filter(|o| o.changed.len() == fewest).collect();
            match best.as_slice() {
                [one] => (one.codon, format!("the only {} codon with the fewest base changes ({fewest})", aa(to))),
                _ => {
                    let list: Vec<String> = best.iter().map(|o| format!("{} (positions {})", codon_str(&o.codon), positions_str(&o.changed))).collect();
                    return Err(bad(
                        CMD,
                        format!(
                            "residue {residue} ({}, {}) to {}: {} codons need the fewest base changes ({fewest}): {}; give `codon` to choose one",
                            aa(old_aa),
                            codon_str(&site.codon),
                            aa(to),
                            best.len(),
                            list.join(", ")
                        ),
                    ));
                }
            }
        }
    };
    let changed: Vec<usize> = (0..3).filter(|&j| chosen.get(j) != site.codon.get(j)).map(|j| j + 1).collect();
    let candidates: Vec<J> =
        options.iter().map(|o| json!({"codon": codon_str(&o.codon), "changed_positions": o.changed, "base_changes": o.changed.len()})).collect();
    let protein = json!({
        "feature": shown(i),
        "residue": residue,
        "codons": site.codons,
        "strand": strand_str(site.strand),
        "table": code.id,
        "old_codon": codon_str(&site.codon),
        "new_codon": codon_str(&chosen),
        "old_aa": aa(old_aa),
        "new_aa": aa(to),
        "changed_positions": changed,
        "base_changes": changed.len(),
        "choice": choice,
        "candidates": candidates,
    });
    let change = codon_change(&site, chosen, rec.seq.len());
    Ok(Request { change, at: None, protein: Some(protein), label: format!("{}{residue}{}", aa(old_aa), aa(to)) })
}

fn style_param(p: &J) -> Result<MutagenesisStyle> {
    match text(CMD, p, "style")? {
        None | Some("overlap") => Ok(MutagenesisStyle::Overlap),
        Some("back_to_back") => Ok(MutagenesisStyle::BackToBack),
        Some(o) => Err(bad(CMD, format!("`style` must be \"overlap\" or \"back_to_back\", not {o:?}"))),
    }
}

fn primer_json(m: &MutPrimer, n: usize) -> J {
    let end1 = |e: usize| if e == 0 { n } else { e };
    json!({
        "oligo": codon_str(&m.oligo),
        "length": m.oligo.len(),
        "strand": strand_str(m.strand),
        "start": m.start.saturating_add(1),
        "end": end1(m.end),
        "anneal": {"start": m.anneal_start.saturating_add(1), "end": end1(m.anneal_end), "length": m.anneal_len},
        "tail": codon_str(&m.tail),
        "tm": round1(m.tm),
        "tm_anneal": m.tm_anneal.map(round1),
        "gc": round1(m.gc),
        "checks": m.checks.iter().take(32).map(check_json).collect::<Vec<_>>(),
        "sites_on_mutant": m.mutant_sites,
    })
}

fn mutagenesis(s: &mut Session, p: &J) -> Result<J> {
    s.doc_id(p)?;
    let dna = ["start", "end", "at", "bases"].iter().any(|k| has(p, k));
    let prot = ["feature", "residue", "to", "codon"].iter().any(|k| has(p, k));
    if dna && prot {
        return Err(bad(CMD, "give the change as bases (`start`, `end`, `bases`, or `at`, `bases`) or as a residue (`feature`, `residue`, `to`), not both"));
    }
    if !dna && !prot {
        return Err(bad(
            CMD,
            "give the change as bases (`start`, `end`, `bases`, or `at`, `bases`) or as a residue of a CDS (`feature`, `residue`, `to`, `codon`?)",
        ));
    }
    let style = style_param(p)?;
    let flank = whole(CMD, p, "flank")?.map(|f| usize::try_from(f).unwrap_or(usize::MAX));
    let add = flag(CMD, p, "add")?.unwrap_or(false);
    let params = MutagenesisParams { style, flank, conditions: s.tm_conditions.clone(), min3: s.primer_min3 };
    let rec = &s.doc(p)?.record;
    let n = rec.seq.len();
    let req = if dna { dna_request(rec, p)? } else { protein_request(rec, p)? };
    let d = design_mutagenesis(&rec.seq, rec.topology, &req.change, &params).map_err(|e| bad(CMD, e.to_string()))?;

    // the change as asked, and the bases that really differ
    let old = slice(rec, Range { start: req.change.start, end: req.change.end });
    let old = if req.at.is_some() { Vec::new() } else { old.to_ascii_uppercase() };
    let kind = match (d.old.is_empty(), d.change.bases.is_empty()) {
        (true, _) => "insertion",
        (_, true) => "deletion",
        _ if d.old.len() == d.change.bases.len() => "substitution",
        _ => "deletion-insertion",
    };
    let mut change = serde_json::Map::new();
    match req.at {
        Some(at) => {
            change.insert("at".into(), json!(at));
        }
        None => {
            change.insert("start".into(), json!(req.change.start.saturating_add(1)));
            change.insert("end".into(), json!(if req.change.end == 0 { n } else { req.change.end }));
        }
    }
    change.insert("old".into(), json!(codon_str(&old)));
    change.insert("new".into(), json!(codon_str(&req.change.bases.to_ascii_uppercase())));
    change.insert("kind".into(), json!(kind));
    if d.old.is_empty() {
        change.insert("core_at".into(), json!(d.change.start.saturating_add(1)));
    } else {
        change.insert("core_start".into(), json!(d.change.start.saturating_add(1)));
        change.insert("core_end".into(), json!(if d.change.end == 0 { n } else { d.change.end }));
    }
    change.insert("old_core".into(), json!(codon_str(&d.old)));
    change.insert("new_core".into(), json!(codon_str(&d.change.bases)));

    let mut warnings: Vec<String> = Vec::new();
    for (who, m) in [("forward", &d.forward), ("reverse", &d.reverse)] {
        for c in m.checks.iter().take(16) {
            warnings.push(format!("{who}: {}", c.message));
        }
        match m.mutant_sites {
            Some(1) => {}
            Some(k) => {
                warnings.push(format!("{who}: binds the mutant at {k} places (exact 3' match of {} nt, both strands); check for repeats", s.primer_min3))
            }
            None => warnings.push(format!("{who}: binds the mutant at more than {} places", bench_bio::MAX_BINDINGS)),
        }
    }
    for c in &d.pair_checks {
        warnings.push(format!("pair: {}", c.message));
    }
    let label = if req.label.is_empty() { dna_label(&d, n) } else { req.label.clone() };
    let mut conditions = conditions_json(s);
    conditions["model"] = json!(TM_MODEL);
    let mut out = json!({
        "style": match style { MutagenesisStyle::Overlap => "overlap", MutagenesisStyle::BackToBack => "back_to_back" },
        "name": label,
        "change": J::Object(change),
        "forward": primer_json(&d.forward, n),
        "reverse": primer_json(&d.reverse, n),
        "mutant": {"start": d.span_start.saturating_add(1), "end": if d.span_end == 0 { n } else { d.span_end }, "bases": codon_str(&d.mutant)},
        "tm_on": "tm: the whole oligo on the mutant template, which it matches over its whole length; tm_anneal: its 3' part that matches the wild type",
        "conditions": conditions,
        "warnings": warnings,
    });
    if let Some(pr) = req.protein {
        out["protein"] = pr;
    }
    if add {
        let names = (format!("{label}_F"), format!("{label}_R"));
        let mut added = Vec::new();
        let r = s.edit(p, |rec| {
            let len = rec.seq.len();
            for (m, name) in [(&d.forward, &names.0), (&d.reverse, &names.1)] {
                rec.features.push(primer_feature(Range { start: m.anneal_start, end: m.anneal_end }, len, m.strand, name, &m.tail));
                added.push(shown(rec.features.len().saturating_sub(1)));
            }
            Ok(Vec::new())
        })?;
        out["added"] = json!(added);
        out["revision"] = r["revision"].clone();
    }
    Ok(out)
}

/// A short name for a DNA-level change, from the bases that differ: `A1000C`, `del1500-1505`,
/// `ins1500`, `sub2000-2002`
fn dna_label(d: &bench_bio::MutagenesisDesign, n: usize) -> String {
    let start = d.change.start.saturating_add(1);
    let end = if d.change.end == 0 { n } else { d.change.end };
    match (d.old.as_slice(), d.change.bases.as_slice()) {
        ([], _) => format!("ins{start}"),
        (_, []) => format!("del{start}-{end}"),
        ([o], [b]) => format!("{}{start}{}", char::from(*o), char::from(*b)),
        _ => format!("sub{start}-{end}"),
    }
}

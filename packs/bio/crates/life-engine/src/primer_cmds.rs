//! Primers (S2 spec §3.1–3.5, §3.7): list, add, edit, delete, info, binding sites, design, Tm
//! conditions. Coordinates and feature numbers are 1-based, as everywhere at the command boundary.
//!
//! A primer is a `primer_bind` feature over the bases it anneals to, `+` for a forward primer and
//! `−` for a reverse one, named by `/label`. Its 5′ tail, the part that doesn't anneal (Ruling
//! S2-R3), is `/bench_tail` (5′→3′); the full oligo is tail + annealing bases read 5′→3′ on
//! the primer's strand. Added by sequence, [`find_bindings`] decides the tail; added by
//! coordinates, the `tail` param is stored as given.
//!
//! Tm is computed on the annealing part with the session's [`TmConditions`]; `tm_full` is the
//! whole oligo. Either is `null` when it can't be computed (a letter other than A, C, G, T, or
//! fewer than 2 nt). GC, length checks and the rest of [`check_primer`] are about the annealing
//! part too, since that is what decides the PCR; `length` is the whole oligo.

use bench_bio::{
    Binding, BioError, CheckKind, DesignOutcome, DesignParams, MAX_CANDIDATES_PER_SIDE, MAX_FLANK, MIN3_RANGE, PrimerCheck, TmConditions, check_primer,
    design_pair_report, find_bindings, gc_percent, revcomp, tm,
};
use bench_core::edit::Range;
use bench_core::{Feature, Qualifier, Record, Strand};
use serde_json::{Value as J, json};

use crate::args::{index, need_ordinal, need_text, range, shown, text, whole};
use crate::commands::{CommandSpec, always, bad};
use crate::feature_cmds::{feature_mut, location, name_param, set_name, set_qualifier, strand_param, top_order};
use crate::{EngineError, Result, Session, cmd};

/// The feature key of a primer
pub(crate) const PRIMER_KEY: &str = "primer_bind";
/// The qualifier holding a primer's 5′ tail
pub(crate) const TAIL_KEY: &str = "bench_tail";
/// Longest oligo, tail or annealing part accepted, nt
pub(crate) const MAX_OLIGO: usize = 500;

/// Tm range (°C) where PCR primers anneal. A design range reaching outside it is allowed but
/// warned: 20-30 °C or 90 °C is almost always a typing slip, not a plan.
const PLAUSIBLE_DESIGN_TM: (f64, f64) = (40.0, 80.0);
/// The Tm range the primer checks hold a primer to, °C (the design defaults)
const TM_RANGE: (f64, f64) = (57.0, 63.0);
/// The IUPAC DNA letters an oligo or tail may hold (either case)
const IUPAC: &[u8] = b"ACGTRYSWKMBDHVN";

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "primer.list",
            "List primers",
            [],
            None,
            "{doc?, sites?: true} → [{index, name, strand, start, end, tail, oligo, length, anneal_length, tm, tm_full, gc, checks: [{kind, message}], sites}]. `sites: false` skips counting binding sites (a whole-sequence scan per primer) and gives sites null. index is the feature number; start/end 1-based (start > end runs across the origin) where it anneals; oligo = tail + annealing bases 5'→3'; tm (annealing part) and tm_full (whole oligo) in °C to 0.1, null when not computable; sites = how many places the oligo binds",
            always,
            list
        ),
        cmd!(
            "primer.add",
            "Add primer",
            [],
            None,
            "{doc?, start, end, strand: \"+\"|\"-\", name, tail?} → {index, warnings, revision}. start..end is where it anneals (at most 500 nt); tail (5'→3', IUPAC letters) is stored as given",
            always,
            add
        ),
        cmd!(
            "primer.add_sequence",
            "Add primer by sequence",
            [],
            None,
            "{doc?, sequence, name} → {added: [index], warnings, revision}. One primer per place the oligo binds (exact 3' match of min3 nt); the unmatched 5' part is its tail. An error if it binds nowhere",
            always,
            add_sequence
        ),
        cmd!(
            "primer.edit",
            "Edit primer",
            [],
            None,
            "{doc?, index, name?, tail? (\"\" removes it)} → {warnings, revision}. An error if feature index is not a primer_bind",
            always,
            edit
        ),
        cmd!(
            "primer.delete",
            "Delete primer",
            [],
            None,
            "{doc?, index} → {warnings, revision}. An error if feature index is not a primer_bind",
            always,
            delete
        ),
        cmd!(
            "primer.info",
            "Primer info",
            [],
            None,
            "{doc?, sequence} | {doc?, index} → {oligo, length, anneal_length, tail, tm, tm_full, gc, checks, sites: [{strand, start, end, tail}]}. By sequence the annealing part is that of its best site (longest match); with no document open, sites is null and the whole oligo anneals",
            always,
            info
        ),
        cmd!(
            "primer.sites",
            "Primer binding sites",
            [],
            None,
            "{doc?, sequence} → [{strand, start, end, tail}]: where the oligo binds (exact 3' match of min3 nt), 1-based",
            always,
            sites
        ),
        cmd!(
            "primer.design",
            "Design primers",
            [],
            None,
            "{doc?, start, end, flank?: 50 (0 to 500), tm_min?: 57, tm_max?: 63, tails?: {forward?, reverse?}} → {pairs: [{forward: {oligo, tail, start, end, tm, gc}, reverse: {…}, product_len, score, checks: [{primer: \"forward\"|\"reverse\"|\"pair\", kind, message}]}]} best first (up to 5), or {pairs: [], reason, relax_hint: {tm_min, tm_max} | null}; both carry cut and warnings. cut true means a side had more than 300 candidate primers and only the best 300 were paired, so a pair (or the only pair) can be missing: narrow flank, the Tm range or the region. warnings also names a Tm range reaching below 40 °C or above 80 °C. Each oligo is split as primer.add_pair will add it: tail bases that match the template next to the primer anneal, so tail is what doesn't, and start, end, tm and gc are the annealing part's. product_len includes the tails",
            always,
            design
        ),
        cmd!(
            "primer.add_pair",
            "Add primer pair",
            [],
            None,
            "{doc?, pair: {forward_oligo, reverse_oligo, names?: {forward?, reverse?}}} → {added: [index], warnings, revision}. Both oligos are added as by primer.add_sequence, in one undo step",
            always,
            add_pair
        ),
        cmd!(
            "primer.conditions",
            "Tm conditions",
            [],
            None,
            "{primer_nm?, template_nm?, na_mm?, k_mm?, tris_mm?, mg_mm?, dntps_mm?, min3?} → the session's values after the change (empty params read them). min3 (the 3' exact match for binding) is 10 to 30, anything else is refused; bad conditions change nothing. `warnings` names each value that looks like a unit slip (primer_nm outside 1 to 10000, an ion between 0 and 1 mM or over 1000 mM, Mg²⁺ between 0 and 0.1 or over 20 mM, dNTPs over 10 mM, template over 1000 nM); the value is kept",
            always,
            conditions
        ),
    ]
}

// ---------- reading oligos ----------

/// An oligo or tail from a string: whitespace removed, uppercase, IUPAC letters only, at most
/// [`MAX_OLIGO`]. Empty is allowed (callers decide).
fn letters(cmd: &str, key: &str, s: &str) -> Result<Vec<u8>> {
    let v: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).map(|b| b.to_ascii_uppercase()).collect();
    if v.len() > MAX_OLIGO {
        return Err(bad(cmd, format!("`{key}` is {} nt; the most is {MAX_OLIGO}", v.len())));
    }
    if let Some((i, _)) = v.iter().enumerate().find(|(_, b)| !IUPAC.contains(b)) {
        let ch = s.chars().filter(|c| !c.is_whitespace()).nth(i).unwrap_or('?');
        return Err(bad(cmd, format!("`{key}`: {ch:?} at position {} is not a DNA letter (A, C, G, T or IUPAC)", i.saturating_add(1))));
    }
    Ok(v)
}

/// A required, non-empty oligo under `key`
pub(crate) fn oligo_param(cmd: &str, p: &J, key: &str) -> Result<Vec<u8>> {
    let v = letters(cmd, key, need_text(cmd, p, key)?)?;
    if v.is_empty() {
        return Err(bad(cmd, format!("`{key}` is empty")));
    }
    Ok(v)
}

/// An optional tail under `key` (`Some(empty)` for `""` or whitespace)
fn tail_param(cmd: &str, p: &J, key: &str) -> Result<Option<Vec<u8>>> {
    text(cmd, p, key)?.map(|t| letters(cmd, key, t)).transpose()
}

/// A required, non-empty primer name
fn need_name(cmd: &str, p: &J) -> Result<String> {
    name_param(cmd, p)?.filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`name` is required"))
}

/// An optional finite number
fn number(cmd: &str, p: &J, key: &str) -> Result<Option<f64>> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(v) => v.as_f64().filter(|f| f.is_finite()).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a number, not {v}"))),
    }
}

/// A bio error as a command error; oligo positions shown 1-based
pub(crate) fn bio_err(cmd: &str, e: BioError, min3: usize) -> EngineError {
    match e {
        BioError::BadOligoLetter { ch, pos } => {
            bad(cmd, format!("{ch:?} at position {} of the oligo is not A, C, G or T; the 3' {min3} nt must match the template exactly", pos.saturating_add(1)))
        }
        e => bad(cmd, e.to_string()),
    }
}

// ---------- primers in a record ----------

pub(crate) fn is_primer(f: &Feature) -> bool {
    f.kind == PRIMER_KEY
}

/// A primer's strand and its annealing bases 5′→3′ on that strand. `None` when they can't be read:
/// a location kept as text, mixed strands, a span outside the sequence, longer than [`MAX_OLIGO`].
pub(crate) fn annealing(rec: &Record, f: &Feature) -> Option<(Strand, Vec<u8>)> {
    if f.location.verbatim.is_some() {
        return None;
    }
    let strand = f.location.spans.first()?.strand;
    if f.location.spans.iter().any(|s| s.strand != strand) {
        return None;
    }
    let total = f.location.spans.iter().fold(0usize, |n, s| n.saturating_add(s.end.saturating_sub(s.start)));
    if total == 0 || total > MAX_OLIGO {
        return None;
    }
    let mut out = Vec::with_capacity(total);
    for s in &f.location.spans {
        let part = rec.seq.get(s.start..s.end)?;
        if strand == Strand::Reverse {
            out.extend(revcomp(part));
        } else {
            out.extend_from_slice(part);
        }
    }
    out.make_ascii_uppercase();
    Some((strand, out))
}

/// A primer's stored tail, uppercase, whitespace removed
pub(crate) fn stored_tail(f: &Feature) -> Vec<u8> {
    f.qualifier(TAIL_KEY).unwrap_or("").bytes().filter(|b| !b.is_ascii_whitespace()).map(|b| b.to_ascii_uppercase()).collect()
}

/// A primer's name: its `/label`, else what features show
pub(crate) fn primer_name(f: &Feature) -> String {
    f.qualifier("label").filter(|l| !l.trim().is_empty()).map_or_else(|| f.label(), str::to_string)
}

/// The primer at 0-based feature `i`: (strand, tail, annealing bases). An error naming the
/// feature when it is not a primer or can't be read.
pub(crate) fn primer_at(cmd: &str, rec: &Record, i: usize) -> Result<(Strand, Vec<u8>, Vec<u8>, String)> {
    let n = rec.features.len();
    let f = rec.features.get(i).ok_or_else(|| bad(cmd, format!("there is no feature {} ({n} features, numbered from 1)", shown(i))))?;
    if !is_primer(f) {
        return Err(bad(cmd, format!("feature {} is a {}, not a primer (primer_bind)", shown(i), f.kind)));
    }
    let (strand, anneal) = annealing(rec, f).ok_or_else(|| {
        bad(cmd, format!("primer {} can't be read: its location must be one strand, inside the sequence and at most {MAX_OLIGO} nt", shown(i)))
    })?;
    Ok((strand, stored_tail(f), anneal, primer_name(f)))
}

pub(crate) fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn kind_name(k: CheckKind) -> &'static str {
    match k {
        CheckKind::Length => "length",
        CheckKind::Gc => "gc",
        CheckKind::GcClamp => "gc_clamp",
        CheckKind::Run => "run",
        CheckKind::TmRange => "tm_range",
        CheckKind::SelfComplement3 => "self_complement_3",
        CheckKind::PairComplement3 => "pair_complement_3",
    }
}

pub(crate) fn check_json(c: &PrimerCheck) -> J {
    json!({"kind": kind_name(c.kind), "message": c.message})
}

/// The numbers and checks of an oligo (`tail` + `anneal`)
fn stats(tail: &[u8], anneal: &[u8], c: &TmConditions) -> serde_json::Map<String, J> {
    let mut oligo = tail.to_vec();
    oligo.extend_from_slice(anneal);
    let (t, tm_err) = match tm(anneal, c) {
        Ok(t) => (Some(t), None),
        Err(e) => (None, Some(e)),
    };
    let full = tm(&oligo, c).ok();
    let mut checks: Vec<J> = match t {
        Some(t) => check_primer(anneal, t, TM_RANGE).iter().map(check_json).collect(),
        None => {
            let mut v: Vec<J> = check_primer(anneal, TM_RANGE.0, TM_RANGE).iter().filter(|k| k.kind != CheckKind::TmRange).map(check_json).collect();
            let why = match tm_err {
                Some(BioError::BadOligoLetter { .. }) => "no Tm: the annealing part holds letters other than A, C, G and T".to_string(),
                Some(BioError::OligoTooShort { len }) => format!("no Tm: the annealing part is {len} nt; a Tm needs at least 2"),
                Some(BioError::BadConditions(m)) => format!("no Tm for this {} nt annealing part under these conditions: {m}", anneal.len()),
                Some(e) => format!("no Tm: {e}"),
                None => "no Tm".to_string(),
            };
            v.push(json!({"kind": "tm", "message": why}));
            v
        }
    };
    checks.truncate(32);
    let mut m = serde_json::Map::new();
    m.insert("oligo".into(), json!(String::from_utf8_lossy(&oligo)));
    m.insert("length".into(), json!(oligo.len()));
    m.insert("anneal_length".into(), json!(anneal.len()));
    m.insert("tail".into(), json!(String::from_utf8_lossy(tail)));
    m.insert("tm".into(), json!(t.map(round1)));
    m.insert("tm_full".into(), json!(full.map(round1)));
    m.insert("gc".into(), json!(round1(gc_percent(anneal))));
    m.insert("checks".into(), J::Array(checks));
    m
}

pub(crate) fn strand_str(s: Strand) -> &'static str {
    if s == Strand::Forward { "+" } else { "-" }
}

/// A binding site as JSON, 1-based (start > end runs across the origin)
fn site_json(b: &Binding) -> J {
    json!({"strand": strand_str(b.strand), "start": b.anneal_start.saturating_add(1), "end": b.anneal_end, "tail": String::from_utf8_lossy(&b.tail)})
}

fn list(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.list";
    let count_sites = match p.get("sites").filter(|v| !v.is_null()) {
        None => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(CMD, format!("`sites` must be true or false, not {v}")))?,
    };
    let (c, min3) = (s.tm_conditions.clone(), s.primer_min3);
    let rec = &s.doc(p)?.record;
    let mut out = Vec::new();
    for (i, f) in rec.features.iter().enumerate().filter(|(_, f)| is_primer(f)) {
        let spans = top_order(f);
        let mut m = serde_json::Map::new();
        m.insert("index".into(), json!(shown(i)));
        m.insert("name".into(), json!(primer_name(f)));
        m.insert("start".into(), json!(spans.first().map(|s| s.start.saturating_add(1))));
        m.insert("end".into(), json!(spans.last().map(|s| s.end)));
        let tail = stored_tail(f);
        match annealing(rec, f) {
            Some((strand, anneal)) => {
                m.insert("strand".into(), json!(strand_str(strand)));
                m.extend(stats(&tail, &anneal, &c));
                let mut oligo = tail.clone();
                oligo.extend_from_slice(&anneal);
                let sites = if count_sites { find_bindings(&oligo, &rec.seq, rec.topology, min3).ok().map(|b| b.len()) } else { None };
                m.insert("sites".into(), json!(sites));
            }
            None => {
                m.insert("strand".into(), J::Null);
                for k in ["oligo", "length", "anneal_length", "tm", "tm_full", "gc", "sites"] {
                    m.insert(k.into(), J::Null);
                }
                m.insert("tail".into(), json!(String::from_utf8_lossy(&tail)));
                m.insert(
                    "checks".into(),
                    json!([{"kind": "unreadable", "message": format!("its location must be one strand, inside the sequence and at most {MAX_OLIGO} nt")}]),
                );
            }
        }
        out.push(J::Object(m));
    }
    Ok(J::Array(out))
}

/// A primer feature over `r` on `strand`, with a tail qualifier when `tail` isn't empty
pub(crate) fn primer_feature(r: Range, len: usize, strand: Strand, name: &str, tail: &[u8]) -> Feature {
    let mut f = Feature { kind: PRIMER_KEY.into(), location: location(r, len, strand, (false, false)), qualifiers: Vec::new() };
    set_name(&mut f, name);
    if !tail.is_empty() {
        f.qualifiers.push(Qualifier { key: TAIL_KEY.into(), value: Some(String::from_utf8_lossy(tail).into_owned()) });
    }
    f
}

fn add(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.add";
    s.doc_id(p)?;
    let strand = strand_param(CMD, p)?.ok_or_else(|| bad(CMD, "`strand` (\"+\" or \"-\") is required"))?;
    let name = need_name(CMD, p)?;
    let tail = tail_param(CMD, p, "tail")?.unwrap_or_default();
    let mut added = 0usize;
    let mut r = s.edit(p, |rec| {
        let r = range(CMD, rec, p)?;
        let len = rec.seq.len();
        let n = if r.start < r.end { r.end - r.start } else { r.end.saturating_add(len - r.start) };
        if n > MAX_OLIGO {
            return Err(bad(CMD, format!("a primer anneals over at most {MAX_OLIGO} nt, not {n}")));
        }
        rec.features.push(primer_feature(r, len, strand, &name, &tail));
        added = rec.features.len().saturating_sub(1);
        Ok(Vec::new())
    })?;
    r["index"] = json!(shown(added));
    Ok(r)
}

/// Add one primer per binding site of `oligo` to `rec`; the 0-based feature numbers. An error if
/// it binds nowhere.
fn add_bindings(cmd: &str, rec: &mut Record, oligo: &[u8], name: &str, min3: usize, what: &str) -> Result<Vec<usize>> {
    let sites = find_bindings(oligo, &rec.seq, rec.topology, min3).map_err(|e| bio_err(cmd, e, min3))?;
    if sites.is_empty() {
        return Err(bad(cmd, format!("{what} binds nowhere on {} (exact 3' match of {} nt, both strands)", rec.name, min3.min(oligo.len()))));
    }
    let len = rec.seq.len();
    let mut out = Vec::with_capacity(sites.len());
    for b in sites {
        rec.features.push(primer_feature(Range { start: b.anneal_start, end: b.anneal_end }, len, b.strand, name, &b.tail));
        out.push(rec.features.len().saturating_sub(1));
    }
    Ok(out)
}

fn add_sequence(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.add_sequence";
    s.doc_id(p)?;
    let oligo = oligo_param(CMD, p, "sequence")?;
    let name = need_name(CMD, p)?;
    let min3 = s.primer_min3;
    let mut added = Vec::new();
    let mut r = s.edit(p, |rec| {
        added = add_bindings(CMD, rec, &oligo, &name, min3, "the primer")?;
        Ok(Vec::new())
    })?;
    r["added"] = json!(added.iter().map(|&i| shown(i)).collect::<Vec<_>>());
    Ok(r)
}

fn add_pair(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.add_pair";
    s.doc_id(p)?;
    let pair = p.get("pair").filter(|v| v.is_object()).ok_or_else(|| bad(CMD, "`pair` ({forward_oligo, reverse_oligo, names?}) is required"))?;
    let fwd = oligo_param(CMD, pair, "forward_oligo")?;
    let rev = oligo_param(CMD, pair, "reverse_oligo")?;
    let (mut fname, mut rname) = ("forward".to_string(), "reverse".to_string());
    match pair.get("names").filter(|v| !v.is_null()) {
        None => {}
        Some(n) if n.is_object() => {
            if let Some(f) = name_param(CMD, &json!({"name": n.get("forward")}))?.filter(|f| !f.is_empty()) {
                fname = f;
            }
            if let Some(r) = name_param(CMD, &json!({"name": n.get("reverse")}))?.filter(|r| !r.is_empty()) {
                rname = r;
            }
        }
        Some(n) => return Err(bad(CMD, format!("`names` must be {{forward?, reverse?}}, not {n}"))),
    }
    let min3 = s.primer_min3;
    let mut added = Vec::new();
    let mut r = s.edit(p, |rec| {
        added = add_bindings(CMD, rec, &fwd, &fname, min3, "the forward primer")?;
        added.extend(add_bindings(CMD, rec, &rev, &rname, min3, "the reverse primer")?);
        Ok(Vec::new())
    })?;
    r["added"] = json!(added.iter().map(|&i| shown(i)).collect::<Vec<_>>());
    Ok(r)
}

/// The primer feature at `i`, for changing; an error if it is not a primer
fn primer_mut<'a>(cmd: &str, rec: &'a mut Record, i: usize) -> Result<&'a mut Feature> {
    let f = feature_mut(cmd, rec, i)?;
    if !is_primer(f) {
        return Err(bad(cmd, format!("feature {} is a {}, not a primer (primer_bind)", shown(i), f.kind)));
    }
    Ok(f)
}

fn edit(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.edit";
    s.doc_id(p)?;
    let i = need_ordinal(CMD, p, "index")?;
    let name = name_param(CMD, p)?;
    if name.as_deref() == Some("") {
        return Err(bad(CMD, "a primer needs a name; `name` is empty"));
    }
    let tail = tail_param(CMD, p, "tail")?;
    s.edit(p, |rec| {
        let f = primer_mut(CMD, rec, i)?;
        if let Some(n) = &name {
            set_name(f, n);
        }
        if let Some(t) = &tail {
            let v = String::from_utf8_lossy(t);
            set_qualifier(f, TAIL_KEY, if t.is_empty() { None } else { Some(&v) }, false);
        }
        Ok(Vec::new())
    })
}

fn delete(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.delete";
    s.doc_id(p)?;
    let i = need_ordinal(CMD, p, "index")?;
    s.edit(p, |rec| {
        primer_mut(CMD, rec, i)?;
        rec.features.remove(i);
        Ok(Vec::new())
    })
}

fn info(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.info";
    let has = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    if has("doc") {
        s.doc_id(p)?;
    }
    let (c, min3) = (s.tm_conditions.clone(), s.primer_min3);
    match (has("sequence"), has("index")) {
        (true, true) => Err(bad(CMD, "give `sequence` or `index`, not both")),
        (false, false) => Err(bad(CMD, "`sequence` or `index` is required")),
        (false, true) => {
            let i = need_ordinal(CMD, p, "index")?;
            let rec = &s.doc(p)?.record;
            let (_, tail, anneal, _) = primer_at(CMD, rec, i)?;
            let mut oligo = tail.clone();
            oligo.extend_from_slice(&anneal);
            let sites = find_bindings(&oligo, &rec.seq, rec.topology, min3).map_err(|e| bio_err(CMD, e, min3))?;
            let mut m = stats(&tail, &anneal, &c);
            m.insert("sites".into(), J::Array(sites.iter().map(site_json).collect()));
            Ok(J::Object(m))
        }
        (true, false) => {
            let oligo = oligo_param(CMD, p, "sequence")?;
            let doc = if has("doc") || s.active.is_some() { Some(s.doc(p)?) } else { None };
            let Some(d) = doc else {
                let mut m = stats(&[], &oligo, &c);
                m.insert("sites".into(), J::Null);
                return Ok(J::Object(m));
            };
            let rec = &d.record;
            let sites = find_bindings(&oligo, &rec.seq, rec.topology, min3).map_err(|e| bio_err(CMD, e, min3))?;
            // the best site: the longest annealing part, so the shortest tail
            let tail_len = sites.iter().map(|b| b.tail.len()).min().unwrap_or(0);
            let (tail, anneal) = oligo.split_at(tail_len.min(oligo.len()));
            let mut m = stats(tail, anneal, &c);
            m.insert("sites".into(), J::Array(sites.iter().map(site_json).collect()));
            Ok(J::Object(m))
        }
    }
}

fn sites(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.sites";
    s.doc_id(p)?;
    let oligo = oligo_param(CMD, p, "sequence")?;
    let min3 = s.primer_min3;
    let rec = &s.doc(p)?.record;
    let sites = find_bindings(&oligo, &rec.seq, rec.topology, min3).map_err(|e| bio_err(CMD, e, min3))?;
    Ok(J::Array(sites.iter().map(site_json).collect()))
}

/// Where a designed primer anneals, 1-based inclusive on the top strand: from 0-based `start`
/// for `len` bases (start > end runs across the origin)
fn span_1based(start: usize, len: usize, n: usize) -> (usize, usize) {
    let end = start.saturating_add(len).saturating_sub(1).checked_rem(n).unwrap_or(0);
    (start.saturating_add(1), end.saturating_add(1))
}

fn design(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.design";
    s.doc_id(p)?;
    let flank = match whole(CMD, p, "flank")? {
        None => DesignParams::default().flank,
        Some(f) if f <= MAX_FLANK as u64 => f as usize,
        Some(f) => return Err(bad(CMD, format!("`flank` must be 0 to {MAX_FLANK} bp, not {f}"))),
    };
    let d = DesignParams::default();
    let tm_min = number(CMD, p, "tm_min")?;
    let tm_max = number(CMD, p, "tm_max")?;
    let tm_range = (tm_min.unwrap_or(d.tm.0), tm_max.unwrap_or(d.tm.1));
    if tm_range.0 > tm_range.1 {
        return Err(bad(CMD, format!("the Tm range {:.1}-{:.1} °C runs backwards: `tm_min` must be at most `tm_max`", tm_range.0, tm_range.1)));
    }
    let tm_target = if tm_min.is_some() || tm_max.is_some() { (tm_range.0 + tm_range.1) / 2.0 } else { d.tm_target };
    let (ftail, rtail) = match p.get("tails").filter(|v| !v.is_null()) {
        None => (Vec::new(), Vec::new()),
        Some(t) if t.is_object() => (tail_param(CMD, t, "forward")?.unwrap_or_default(), tail_param(CMD, t, "reverse")?.unwrap_or_default()),
        Some(t) => return Err(bad(CMD, format!("`tails` must be {{forward?, reverse?}}, not {t}"))),
    };
    let params = DesignParams { flank, tm: tm_range, tm_target, conditions: s.tm_conditions.clone(), min3: s.primer_min3, tails: (ftail, rtail), ..d };
    let rec = &s.doc(p)?.record;
    let r = range(CMD, rec, p)?;
    let n = rec.seq.len();
    let (outcome, cut) = design_pair_report(&rec.seq, rec.topology, (r.start, r.end), &params).map_err(|e| bio_err(CMD, e, params.min3))?;
    let mut warnings: Vec<String> = Vec::new();
    if cut {
        warnings.push(format!(
            "more than {MAX_CANDIDATES_PER_SIDE} candidate primers on a side; only the best {MAX_CANDIDATES_PER_SIDE} by Tm, GC and length were paired, so a pair can be missing. Narrow `flank`, the Tm range or the region"
        ));
    }
    if tm_range.0 < PLAUSIBLE_DESIGN_TM.0 || tm_range.1 > PLAUSIBLE_DESIGN_TM.1 {
        warnings.push(format!(
            "the Tm range {:.1}-{:.1} °C reaches outside {:.0}-{:.0} °C, where PCR primers anneal; is it what you meant?",
            tm_range.0, tm_range.1, PLAUSIBLE_DESIGN_TM.0, PLAUSIBLE_DESIGN_TM.1
        ));
    }
    let mut out = design_json(outcome, tm_range, n)?;
    out["cut"] = json!(cut);
    out["warnings"] = json!(warnings);
    Ok(out)
}

fn design_json(outcome: DesignOutcome, tm_range: (f64, f64), n: usize) -> Result<J> {
    match outcome {
        DesignOutcome::Pairs(pairs) => {
            let side = |tail: &[u8], seq: &[u8], at: (usize, usize), tm: f64| {
                let mut oligo = tail.to_vec();
                oligo.extend_from_slice(seq);
                json!({
                    "oligo": String::from_utf8_lossy(&oligo),
                    "tail": String::from_utf8_lossy(tail),
                    "start": at.0,
                    "end": at.1,
                    "tm": round1(tm),
                    "gc": round1(gc_percent(seq)),
                })
            };
            let out: Vec<J> = pairs
                .iter()
                .map(|q| {
                    let fwd_at = span_1based(q.fwd_start, q.forward.len(), n);
                    let rev_at = span_1based((q.rev_end.saturating_add(n).saturating_sub(q.reverse.len())) % n.max(1), q.reverse.len(), n);
                    let checks: Vec<J> = q
                        .checks
                        .iter()
                        .map(|c| {
                            let (who, msg) = ["forward", "reverse", "pair"]
                                .iter()
                                .find_map(|w| c.message.strip_prefix(&format!("{w}: ")).map(|m| (*w, m)))
                                .unwrap_or(("pair", c.message.as_str()));
                            json!({"primer": who, "kind": kind_name(c.kind), "message": msg})
                        })
                        .collect();
                    json!({
                        "forward": side(&q.fwd_tail, &q.forward, fwd_at, q.tm_f),
                        "reverse": side(&q.rev_tail, &q.reverse, rev_at, q.tm_r),
                        "product_len": q.product_len,
                        "score": (q.score * 1000.0).round() / 1000.0,
                        "checks": checks,
                    })
                })
                .collect();
            Ok(json!({"pairs": out}))
        }
        DesignOutcome::None { most_failed, relaxed_hint } => {
            let hint = relaxed_hint.then(|| json!({"tm_min": tm_range.0 - 3.0, "tm_max": tm_range.1 + 3.0}));
            Ok(json!({
                "pairs": [],
                "reason": format!("no primer pair meets every constraint; the one failed most often: {most_failed}"),
                "relax_hint": hint,
            }))
        }
    }
}

pub(crate) fn conditions_json(s: &Session) -> J {
    let c = &s.tm_conditions;
    json!({
        "primer_nm": c.primer_nm,
        "template_nm": c.template_nm,
        "na_mm": c.na_mm,
        "k_mm": c.k_mm,
        "tris_mm": c.tris_mm,
        "mg_mm": c.mg_mm,
        "dntps_mm": c.dntps_mm,
        "min3": s.primer_min3,
    })
}

/// A probe for checking new conditions before they are kept
const PROBE: &[u8] = b"ACGTGCATGCAGTCGATCGA";

fn conditions(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "primer.conditions";
    let mut c = s.tm_conditions.clone();
    for (key, slot) in [
        ("primer_nm", &mut c.primer_nm),
        ("template_nm", &mut c.template_nm),
        ("na_mm", &mut c.na_mm),
        ("k_mm", &mut c.k_mm),
        ("tris_mm", &mut c.tris_mm),
        ("mg_mm", &mut c.mg_mm),
        ("dntps_mm", &mut c.dntps_mm),
    ] {
        if let Some(v) = number(CMD, p, key)? {
            *slot = v;
        }
    }
    // a min3 outside the range was clamped before; a command that silently takes 99 as 30 keeps a
    // promise the caller never asked for (as S3-R39 rules for overlaps)
    let min3 = match index(CMD, p, "min3")? {
        Some(m) if !(MIN3_RANGE.0..=MIN3_RANGE.1).contains(&m) => {
            return Err(bad(CMD, format!("`min3` {m} must be {} to {} nt (the 3' bases that must match exactly)", MIN3_RANGE.0, MIN3_RANGE.1)));
        }
        m => m,
    };
    tm(PROBE, &c).map_err(|e| bad(CMD, e.to_string()))?;
    let warnings = bench_bio::condition_warnings(&c);
    for w in &warnings {
        s.log(format!("{}Tm conditions: {w}", crate::WARNING_PREFIX));
    }
    if c != s.tm_conditions {
        s.log(format!(
            "Tm conditions: primer {} nM, template {} nM, Na⁺ {} mM, K⁺ {} mM, Tris {} mM, Mg²⁺ {} mM, dNTPs {} mM",
            c.primer_nm, c.template_nm, c.na_mm, c.k_mm, c.tris_mm, c.mg_mm, c.dntps_mm
        ));
    }
    s.tm_conditions = c;
    if let Some(m) = min3
        && m != s.primer_min3
    {
        s.primer_min3 = m;
        s.log(format!("Primer 3' match: {m} nt"));
    }
    let mut out = conditions_json(s);
    out["warnings"] = json!(warnings);
    Ok(out)
}

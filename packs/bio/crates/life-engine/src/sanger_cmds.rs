//! Sanger reads against the active reference (S4 design §3.1, §3.6, §3.7): read a trace's facts,
//! verify it, list a verification's differences, record it in the construct history, export it.
//!
//! - **Verify is read-only.** It attaches what it found to the document, session-only
//!   ([`Attached`]), and changes nothing in the record. The verdict is never silently one answer
//!   (ruling S4-R39): `one` attaches its verification; `several` attaches every member, best
//!   first, each with its own index; `both_strands` attaches nothing and asks for `strand`;
//!   `no_match` attaches nothing and is an answer, not an error. Truncation is never silent
//!   (S4-R50): a `several` list that was cut says `cut: true` and `at_least`, also with one
//!   member, and a read inside a repeat too deep to place is `too_repetitive`, not `no_match`.
//! - **Stale is refused.** A verification carries the document revision it was computed at. Once
//!   the reference changes its coordinates are wrong, so `sanger.diffs`, `sanger.record` and
//!   `sanger.export` refuse it. `sanger.record` writes only the history, never a base, so the
//!   verifications that were current stay current across it; undoing that record makes them stale
//!   like any other change (the revision only moves forward).
//! - **Record is the one write.** It appends a `verify` step through [`Session::edit`] (one undo
//!   step) and may start a history block in a file LifeCraft did not make: the person asked for
//!   it, which the quiet-edit rule does not forbid. A verification under the score floor cannot be
//!   recorded (S4-R34).
//! - Coordinates are 1-based inclusive: `ref_start..ref_end` and `trim` like a selection, a
//!   substitution's `at` is its reference base, an insertion's `at` is the base it comes before
//!   (`len + 1` after the last, as `seq.insert` counts), a deletion runs `at..end`.

use base64::Engine as _;
use bench_bio::{AlignParams, BioError, Diff, History, MAX_CHAINS, MAX_OCCURRENCES, Step, StepKind, Trace, Verdict, Verification, verify_strand};
use bench_core::{Record, Strand};
use bench_formats::{MAX_INPUT_BYTES, read_trace};
use serde_json::{Value as J, json};

use crate::args::{flag, index, need_ordinal, need_text, shown, text};
use crate::commands::{CommandSpec, always, bad};
use crate::document::{Attached, DocId, Document};
use crate::history_cmds::short;
use crate::{EngineError, Result, Session, cmd};

/// Most verifications one document holds; `sanger.clear` empties the list
pub const MAX_VERIFICATIONS: usize = 256;
/// Biopython's `abi-trim` default
const DEFAULT_CUTOFF: f64 = 0.05;
/// The longest cutoff text a history line carries (any `f64` in exponent form fits)
const MAX_CUTOFF_TEXT: usize = 24;

pub(crate) fn specs() -> Vec<CommandSpec> {
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let mut v = vec![
        cmd!(
            "sanger.read_bytes",
            "Read a Sanger trace (bytes)",
            [],
            None,
            "{name?: file name, base64: .ab1 bytes, cutoff?: 0.05, points?: false} → {name, bases, qmin, qmean, qmax, trim: {start, end}, cutoff, order, notices, points?}. No document needed; trim is 1-based inclusive at the cutoff. points: true adds the trace itself, {calls, quality, peaks, A, C, G, T}: the called bases as text, per-base quality and peak (a 0-based sample index), and each base's channel samples, mapped through the file's channel order",
            always,
            read_bytes
        ),
        cmd!(
            "sanger.verify",
            "Verify a Sanger read",
            [],
            None,
            "{doc?, path | (base64, name?), strand?: \"+\"|\"-\", cutoff?: 0.05, k?: 12} → {verdict: \"one\"|\"several\"|\"both_strands\"|\"no_match\"|\"too_repetitive\", ...}. one: {index, name, strand, ref_start, ref_end, overhang: {start, end}, trim, cutoff, identity, below_floor, count, diffs: [{kind, at, end?, ref, read, qual}]} (end on a deletion only); several: {members: [the same, best first], cut, at_least?, reason}: cut true means the list was cut and the read fits at least at_least places (it can then hold one member); both_strands: {fwd, rev, fwd_below_floor, rev_below_floor, cut, reason} (pass strand to choose; cut as on several); no_match: {reason}; too_repetitive: {limit, reason}: pieces of the read are found in more than limit places (a repeat or a low-complexity stretch), so no single place can be named; nothing attached. Read-only: attaches one and several to the document, 1-based index; never an error for no match. An empty or all-N reference, or a circular one shorter than the read, is an error. path is native only",
            always,
            verify
        ),
        cmd!(
            "sanger.diffs",
            "Sanger read differences",
            [],
            None,
            "{doc?, index} → {index, name, count, diffs: [{kind, at, end?, ref, read, qual}]}: an attached verification's differences, 1-based. An error once the reference changed since it was verified",
            always,
            diffs
        ),
        cmd!(
            "sanger.record",
            "Record a Sanger read in the history",
            [],
            None,
            "{doc?, index} → {warnings, revision}: writes one `verify read=… strand=… diffs=… trim=… cutoff=…` step into the construct history (creating the block if there is none), one undo step. Refused when the reference changed since the verify, or the verification is under the score floor",
            always,
            record
        ),
        cmd!(
            "sanger.clear",
            "Clear Sanger verifications",
            [],
            None,
            "{doc?} → {cleared}: drops every verification attached to the document (not an edit, not undoable; the record is untouched)",
            always,
            clear
        ),
    ];
    #[cfg(not(target_arch = "wasm32"))]
    v.extend([
        cmd!(
            "sanger.read",
            "Read a Sanger trace",
            [],
            None,
            "{path, cutoff?: 0.05, points?: false} → {name, bases, qmin, qmean, qmax, trim: {start, end}, cutoff, order, notices, points?}. No document needed; points as sanger.read_bytes",
            always,
            native::read
        ),
        cmd!(
            "sanger.export",
            "Export a Sanger verification",
            [],
            None,
            "{doc?, index, path} → {path, rows}: writes one attached verification as a tab-separated report (a # header block, then kind, at, ref, read, qual per difference, the numbers sanger.diffs returns). Read-only on the document; refused when stale",
            always,
            native::export
        ),
    ]);
    v
}

// ---------- params ----------

fn cutoff(cmd: &str, p: &J) -> Result<f64> {
    match p.get("cutoff").filter(|v| !v.is_null()) {
        None => Ok(DEFAULT_CUTOFF),
        Some(v) => match v.as_f64() {
            Some(c) if c.is_finite() && (0.0..=1.0).contains(&c) => Ok(c),
            _ => Err(bad(cmd, format!("`cutoff` must be a number from 0 to 1 (the error rate the trim allows; default {DEFAULT_CUTOFF}), not {v}"))),
        },
    }
}

fn seed(cmd: &str, p: &J) -> Result<usize> {
    let refuse = || bad(cmd, "`k` must be a whole number from 1 to 32 (the seed length; default 12)");
    match index(cmd, p, "k").map_err(|_| refuse())? {
        None => Ok(AlignParams::default().k),
        Some(k) if (1..=32).contains(&k) => Ok(k),
        Some(_) => Err(refuse()),
    }
}

fn strand(cmd: &str, p: &J) -> Result<Option<Strand>> {
    match text(cmd, p, "strand")? {
        None => Ok(None),
        Some("+") => Ok(Some(Strand::Forward)),
        Some("-") => Ok(Some(Strand::Reverse)),
        Some(other) => Err(bad(cmd, format!("`strand` must be \"+\" or \"-\", not {other:?}"))),
    }
}

/// The file name without its folders: what a read is called in results and in the history
fn basename(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().filter(|n| !n.is_empty()).unwrap_or("read")
}

/// The read's bytes and file name: `path` (native) or `base64` with `name`
fn input(cmd: &str, p: &J) -> Result<(String, Vec<u8>)> {
    match (text(cmd, p, "path")?, text(cmd, p, "base64")?) {
        (Some(_), Some(_)) => Err(bad(cmd, "give `path` or `base64`, not both")),
        (Some(path), None) => host_bytes(cmd, path).map(|b| (basename(path).to_string(), b)),
        (None, Some(b64)) => Ok((basename(text(cmd, p, "name")?.unwrap_or_default()).to_string(), decode(cmd, b64)?)),
        (None, None) => Err(bad(cmd, "`path` or `base64` (the .ab1 file's bytes) is required")),
    }
}

fn decode(cmd: &str, b64: &str) -> Result<Vec<u8>> {
    if b64.len() > MAX_INPUT_BYTES.saturating_div(3).saturating_mul(4).saturating_add(4) {
        return Err(bad(cmd, format!("the file is larger than {MAX_INPUT_BYTES} bytes")));
    }
    base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|e| bad(cmd, format!("`base64` is not base64: {e}")))
}

#[cfg(not(target_arch = "wasm32"))]
fn host_bytes(_cmd: &str, path: &str) -> Result<Vec<u8>> {
    let meta = std::fs::metadata(path).map_err(|e| EngineError::Other(format!("cannot read {path}: {e}")))?;
    if !meta.is_file() {
        return Err(EngineError::Other(format!("cannot read {path}: not a file")));
    }
    if meta.len() > MAX_INPUT_BYTES as u64 {
        return Err(EngineError::Other(format!("cannot read {path}: it is {} bytes; the most LifeCraft reads is {MAX_INPUT_BYTES}", meta.len())));
    }
    std::fs::read(path).map_err(|e| EngineError::Other(format!("cannot read {path}: {e}")))
}

#[cfg(target_arch = "wasm32")]
fn host_bytes(cmd: &str, _path: &str) -> Result<Vec<u8>> {
    Err(bad(cmd, "`path` is not available here; pass the .ab1 file's bytes as `base64` with its `name`"))
}

/// The verification at 1-based `index` of `doc`, refused when stale
fn current<'a>(cmd: &str, doc: &'a Document, p: &J) -> Result<(usize, &'a Attached)> {
    let i = need_ordinal(cmd, p, "index")?;
    let n = doc.verifications.len();
    let a = doc.verifications.get(i).ok_or_else(|| {
        EngineError::Other(format!("no verification {}; this document has {n} verification{} attached", shown(i), if n == 1 { "" } else { "s" }))
    })?;
    if a.stale(doc.revision) {
        return Err(EngineError::Other(format!(
            "verification {}: the reference changed since this read was verified; verify it again (sanger.verify) before using it",
            shown(i)
        )));
    }
    Ok((i, a))
}

// ---------- JSON ----------

fn strand_text(s: Strand) -> &'static str {
    if s == Strand::Forward { "+" } else { "-" }
}

/// A half-open end as a 1-based inclusive one: an end of 0 on a range across the origin is the
/// last base
fn end_shown(end: usize, len: usize) -> usize {
    if end == 0 { len } else { end }
}

fn base_text(b: u8) -> String {
    char::from(b).to_string()
}

/// The reference bases `[start, end)`, across the origin when `start > end`
fn ref_bases(seq: &[u8], start: usize, end: usize) -> String {
    let bytes: Vec<u8> = if start <= end {
        seq.get(start..end).unwrap_or_default().to_vec()
    } else {
        let mut v = seq.get(start..).unwrap_or_default().to_vec();
        v.extend_from_slice(seq.get(..end).unwrap_or_default());
        v
    };
    String::from_utf8_lossy(&bytes).into_owned()
}

fn diff_json(d: &Diff, rec: &Record) -> J {
    let len = rec.seq.len();
    match d {
        Diff::Sub { at, ref_base, read_base, qual } => {
            json!({"kind": "sub", "at": shown(*at), "ref": base_text(*ref_base), "read": base_text(*read_base), "qual": qual})
        }
        Diff::Ins { at, bases, qual } => json!({"kind": "ins", "at": shown(*at), "ref": "", "read": String::from_utf8_lossy(bases), "qual": qual}),
        Diff::Del { start, end } => {
            json!({"kind": "del", "at": shown(*start), "end": end_shown(*end, len), "ref": ref_bases(&rec.seq, *start, *end), "read": "", "qual": null})
        }
    }
}

fn diffs_json(v: &Verification, rec: &Record) -> Vec<J> {
    v.diffs.iter().map(|d| diff_json(d, rec)).collect()
}

/// One attached verification as `sanger.verify` shows it
fn member_json(i: usize, a: &Attached, rec: &Record) -> J {
    let v = &a.verification;
    json!({
        "index": shown(i),
        "name": v.name,
        "strand": strand_text(v.strand),
        "ref_start": shown(v.ref_start),
        "ref_end": end_shown(v.ref_end, rec.seq.len()),
        "overhang": {"start": v.overhang_start, "end": v.overhang_end},
        "trim": {"start": shown(v.trim.start), "end": v.trim.end},
        "cutoff": v.trim_cutoff,
        "identity": v.identity,
        "below_floor": v.below_floor,
        "count": v.diffs.len(),
        "diffs": diffs_json(v, rec),
        "revision": v.revision,
    })
}

/// A trace's facts, as `sanger.read` returns them
fn facts(t: &Trace, cutoff: f64) -> J {
    let q = &t.quality;
    let mean = if q.is_empty() { None } else { Some((q.iter().map(|&x| f64::from(x)).sum::<f64>() / q.len() as f64 * 100.0).round() / 100.0) };
    // `Trace::trim` gives an empty (or, when the running sum only touches 0, a reversed) range
    // when no base is good enough: that is no trim at all, and it is said, never shown as `1..0`
    let trim = t.trim(cutoff);
    let mut notices = t.notices.clone();
    let trim_json = if trim.is_empty() {
        notices.push(format!("no base is good enough at cutoff {}: the read is too poor to use (a larger cutoff keeps more of it)", cutoff_text(cutoff)));
        J::Null
    } else {
        json!({"start": shown(trim.start), "end": trim.end})
    };
    json!({
        "name": t.name,
        "bases": t.bases.len(),
        "qmin": q.iter().min(),
        "qmean": mean,
        "qmax": q.iter().max(),
        "trim": trim_json,
        "cutoff": cutoff,
        "order": String::from_utf8_lossy(&t.order),
        "notices": notices,
    })
}

/// The trace itself (`points: true`): what a chromatogram view draws. Each channel is named by
/// its base through `FWO_1` ([`Trace::channel_of`]), never by its `DATA` number
fn points(t: &Trace) -> J {
    let channel = |b: u8| t.channel_of(b).map_or(J::Null, |c| json!(c));
    json!({
        "calls": String::from_utf8_lossy(&t.bases),
        "quality": t.quality,
        "peaks": t.peaks,
        "A": channel(b'A'),
        "C": channel(b'C'),
        "G": channel(b'G'),
        "T": channel(b'T'),
    })
}

/// `sanger.read`'s answer, with the trace when `points` asks for it
fn read_answer(cmd: &str, t: &Trace, p: &J) -> Result<J> {
    let cutoff = cutoff(cmd, p)?;
    let mut out = facts(t, cutoff);
    if flag(cmd, p, "points")?.unwrap_or(false) {
        out["points"] = points(t);
    }
    Ok(out)
}

// ---------- commands ----------

fn read_bytes(_: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "sanger.read_bytes";
    cutoff(CMD, p)?;
    let b64 = need_text(CMD, p, "base64")?;
    let name = basename(text(CMD, p, "name")?.unwrap_or_default()).to_string();
    let t = read_trace(&decode(CMD, b64)?, &name)?;
    read_answer(CMD, &t, p)
}

fn verify(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "sanger.verify";
    let id = s.doc_id(p)?;
    let (name, bytes) = input(CMD, p)?;
    verify_read(s, CMD, id, &name, &bytes, p)
}

/// What `file.open` and `file.open_bytes` do with an `.ab1` (§3.1): never a document. With no
/// reference open it is an error naming the verify flow; with one, it verifies the read against
/// the active document with the defaults.
pub(crate) fn open_read(s: &mut Session, cmd: &str, name: &str, bytes: &[u8]) -> Result<J> {
    let Some(id) = s.active_doc().map(|d| d.id) else {
        return Err(EngineError::Other(format!(
            "{name} is a Sanger read, not a sequence: open the reference first, then verify the read against it (sanger.verify, or open the read again)"
        )));
    };
    verify_read(s, cmd, id, basename(name), bytes, &json!({}))
}

/// Verify the read in `bytes` against document `id`, attach what the verdict rule says to attach,
/// and report it
fn verify_read(s: &mut Session, cmd: &str, id: DocId, name: &str, bytes: &[u8], p: &J) -> Result<J> {
    let cutoff = cutoff(cmd, p)?;
    let k = seed(cmd, p)?;
    let chosen = strand(cmd, p)?;
    let trace = read_trace(bytes, name)?;
    let doc = s.get(id).ok_or_else(|| EngineError::Other(format!("no document {} is open", id.0)))?;
    let params = AlignParams { k, ..AlignParams::default() };
    let verdict = verify_strand(&trace, &doc.record.seq, doc.record.topology, doc.revision, cutoff, &params, chosen).map_err(|e| bio_error(e, cutoff, k))?;
    let rec_name = doc.record.name.clone();
    let held = doc.verifications.len();
    let (found, cut): (Vec<Verification>, bool) = match verdict {
        Verdict::One(v) => (vec![v], false),
        Verdict::Several { members, cut } => (members, cut),
        Verdict::BothStrands { fwd, rev, fwd_below_floor, rev_below_floor, cut } => {
            let more = if cut { format!(" The search was cut, so the read can fit more places than these scores say: {}.", cut_why()) } else { String::new() };
            s.log(format!("{name}: fits both strands of {rec_name} (forward {fwd}, reverse {rev}); nothing attached"));
            return Ok(json!({
                "verdict": "both_strands",
                "doc": id.0,
                "name": name,
                "fwd": fwd,
                "rev": rev,
                "fwd_below_floor": fwd_below_floor,
                "rev_below_floor": rev_below_floor,
                "cut": cut,
                "reason": format!("the read fits both strands about equally well (forward score {fwd}, reverse {rev}); it is not chosen for you and nothing was attached. Pass strand \"+\" or \"-\" to choose.{more}"),
                "notices": trace.notices,
            }));
        }
        Verdict::TooRepetitive { limit } => {
            s.log(format!("{name}: its pieces are found in more than {limit} places in {rec_name}; nothing attached"));
            return Ok(json!({
                "verdict": "too_repetitive",
                "doc": id.0,
                "name": name,
                "limit": limit,
                "reason": format!("pieces of the read are found in more than {limit} places (a repeat or a low-complexity stretch such as a long run of one base); no single place can be named, and nothing was attached. This is not \"no match\". Verify against the region the read came from, cut out of the reference"),
                "notices": trace.notices,
            }));
        }
        Verdict::NoMatch => {
            s.log(format!("{name}: does not match {rec_name}"));
            return Ok(json!({
                "verdict": "no_match",
                "doc": id.0,
                "name": name,
                "reason": format!("the read does not match this reference on {}; check that this is the construct the read came from", if chosen.is_some() { "that strand" } else { "either strand" }),
                "notices": trace.notices,
            }));
        }
    };
    if held.saturating_add(found.len()) > MAX_VERIFICATIONS {
        return Err(EngineError::Other(format!(
            "this document already holds {held} verifications, and the most is {MAX_VERIFICATIONS}; drop them with sanger.clear and verify again"
        )));
    }
    let of = found.len();
    let doc = s.get_mut(id).ok_or_else(|| EngineError::Other(format!("no document {} is open", id.0)))?;
    let first = doc.verifications.len();
    doc.verifications.extend(found.into_iter().enumerate().map(|(r, verification)| Attached { verification, rank: r.saturating_add(1), of, cut }));
    let rec = &doc.record;
    let members: Vec<J> = doc.verifications.iter().enumerate().skip(first).map(|(i, a)| member_json(i, a, rec)).collect();
    let mut out = match members.as_slice() {
        [one] if !cut => {
            s.log(format!("{name}: verified against {rec_name}, verification {}", shown(first)));
            one.clone()
        }
        _ if cut => {
            s.log(format!(
                "{name}: fits at least {of} places in {rec_name} (the list was cut); verifications {} to {} attached",
                shown(first),
                first.saturating_add(of)
            ));
            json!({
                "members": members,
                "name": name,
                "cut": true,
                "at_least": of,
                "reason": format!("the read fits at least {} about equally well, maybe more: {}. Those found are attached with their own index, best first: compare them, then use sanger.diffs or sanger.record on the one you mean", if of == 1 { "one place".to_string() } else { format!("{of} places") }, cut_why()),
            })
        }
        _ => {
            s.log(format!("{name}: fits {of} places in {rec_name}; verifications {} to {} attached", shown(first), first.saturating_add(of)));
            json!({
                "members": members,
                "name": name,
                "cut": false,
                "reason": format!("the read fits {of} places about equally well; it is not chosen for you. Each is attached with its own index, best first: compare them, then use sanger.diffs or sanger.record on the one you mean"),
            })
        }
    };
    if let Some(o) = out.as_object_mut() {
        o.insert("verdict".into(), json!(if of == 1 && !cut { "one" } else { "several" }));
        o.insert("doc".into(), json!(id.0));
        o.insert("notices".into(), json!(trace.notices));
    }
    Ok(out)
}

/// Why a `several` list can be a lower bound (S4-R50), said wherever the list is shown
pub fn cut_why() -> String {
    format!(
        "the search aligns at most {MAX_CHAINS} places, and pieces of the read found more than {MAX_OCCURRENCES} times in the reference are not used to find places, so copies of a deep repeat can be missing from the list"
    )
}

/// A verify error by name (S4-R28)
fn bio_error(e: BioError, cutoff: f64, k: usize) -> EngineError {
    match e {
        BioError::ReadTooShort => EngineError::Other(format!(
            "the read is too poor to use: after trimming at cutoff {} its quality is too low to leave {k} bases (one seed) to align. A larger cutoff keeps more of the read; a better read is the real fix",
            cutoff_text(cutoff)
        )),
        BioError::AlignTraceback => EngineError::Other(format!("internal error: {e}")),
        e => EngineError::Other(e.to_string()),
    }
}

fn diffs(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "sanger.diffs";
    let doc = s.doc(p)?;
    let (i, a) = current(CMD, doc, p)?;
    let v = &a.verification;
    Ok(json!({"index": shown(i), "name": v.name, "count": v.diffs.len(), "diffs": diffs_json(v, &doc.record)}))
}

/// A cutoff as a history value: as typed when short, in exponent form otherwise
fn cutoff_text(c: f64) -> String {
    let plain = c.to_string();
    if plain.len() <= MAX_CUTOFF_TEXT { plain } else { format!("{c:e}") }
}

/// The `verify` step for a verification (§3.6)
fn verify_step(v: &Verification) -> Step {
    let key = |k: &str, v: String| (k.to_string(), v);
    Step {
        kind: StepKind::Verify,
        keys: vec![
            key("read", short(basename(&v.name))),
            key("strand", strand_text(v.strand).to_string()),
            key("diffs", v.diffs.len().to_string()),
            key("trim", format!("{}..{}", shown(v.trim.start), v.trim.end)),
            key("cutoff", cutoff_text(v.trim_cutoff)),
        ],
        refs: Vec::new(),
    }
}

fn record(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "sanger.record";
    let doc = s.doc(p)?;
    let (i, a) = current(CMD, doc, p)?;
    if a.verification.below_floor {
        return Err(EngineError::Other(format!(
            "verification {} is below the score floor: it is listed because it scores nearly as well as the best placement, but LifeCraft does not rate it a match, so it cannot be recorded",
            shown(i)
        )));
    }
    let step = verify_step(&a.verification);
    let before = doc.revision;
    let name = a.verification.name.clone();
    let out = s.edit(p, |rec| {
        let mut history = History::of_record(rec);
        history.push(step);
        history.write_to(rec).map_err(|e| EngineError::Other(format!("the step does not fit the history: {e}")))?;
        Ok(Vec::new())
    })?;
    // only the history changed, never a base: what was current is current at the new revision
    let doc = s.doc_mut(p)?;
    let now = doc.revision;
    for a in &mut doc.verifications {
        if a.verification.revision == before {
            a.verification.revision = now;
        }
    }
    let rec_name = doc.record.name.clone();
    s.log(format!("Recorded {name} (verification {}) in the history of {rec_name}", shown(i)));
    Ok(out)
}

fn clear(s: &mut Session, p: &J) -> Result<J> {
    let doc = s.doc_mut(p)?;
    let n = doc.verifications.len();
    doc.verifications.clear();
    Ok(json!({"cleared": n}))
}

/// Tabs and line breaks in a name would break a TSV row
fn cell(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '_' } else { c }).collect()
}

fn cell_of(v: &J) -> String {
    match v {
        J::String(t) => cell(t),
        J::Null => String::new(),
        other => other.to_string(),
    }
}

/// One verification as the TSV report (S4-R40)
fn report(i: usize, a: &Attached, rec: &Record) -> (String, usize) {
    let v = &a.verification;
    let mut notes = Vec::new();
    if v.below_floor {
        notes.push("below the score floor: listed because it scores nearly as well as the best placement, not rated a match".to_string());
    }
    if a.cut {
        notes.push(format!("one of at least {} places the read fits about equally well (number {} of them); the list was cut: {}", a.of, a.rank, cut_why()));
    } else if a.of > 1 {
        notes.push(format!("one of {} places the read fits about equally well (number {} of them)", a.of, a.rank));
    }
    if notes.is_empty() {
        notes.push("one placement".to_string());
    }
    let mut out = String::new();
    let mut line = |k: &str, val: String| {
        out.push_str(&format!("# {k}\t{val}\n"));
    };
    line("LifeCraft Sanger verification", format!("verification {}", shown(i)));
    line("read", cell(&v.name));
    line("reference", format!("{}\trevision {}", cell(&rec.name), v.revision));
    line("strand", strand_text(v.strand).to_string());
    line("placed", format!("{}..{}", shown(v.ref_start), end_shown(v.ref_end, rec.seq.len())));
    line("overhang", format!("{}\t{}", v.overhang_start, v.overhang_end));
    line("trim", format!("{}..{}", shown(v.trim.start), v.trim.end));
    line("cutoff", cutoff_text(v.trim_cutoff));
    line("identity", format!("{:.4}", v.identity));
    line("differences", v.diffs.len().to_string());
    line("verdict note", notes.join("; "));
    // S4-R46: the view says "after N" for the same insertion
    line(
        "positions",
        "1-based; a substitution's at is its reference base; an insertion's at is the reference base after the inserted bases (the LifeCraft view shows it as \"after <at-1>\"); a deletion runs at..end (end is empty for the other kinds)".to_string(),
    );
    out.push_str("kind\tat\tend\tref\tread\tqual\n");
    let rows = diffs_json(v, rec);
    for d in &rows {
        let cells: Vec<String> = ["kind", "at", "end", "ref", "read", "qual"].iter().map(|k| cell_of(&d[*k])).collect();
        out.push_str(&cells.join("\t"));
        out.push('\n');
    }
    (out, rows.len())
}

/// `sanger.export` with the writing supplied by the caller, as [`crate::save_via`] does for a save:
/// `write(path, bytes)` is the only thing that touches storage. The native command passes an
/// atomic host-file write; the automation sandbox a write below its write root.
pub fn export_via(s: &mut Session, p: &J, write: &mut dyn FnMut(&str, &[u8]) -> Result<()>) -> Result<J> {
    const CMD: &str = "sanger.export";
    let doc = s.doc(p)?;
    let (i, a) = current(CMD, doc, p)?;
    let path = need_text(CMD, p, "path")?.to_string();
    if path.trim().is_empty() {
        return Err(bad(CMD, "`path` is empty"));
    }
    // a report is not a save: it never writes over the file an open document saves to
    if let Some(owner) = s.docs.iter().find(|d| d.path.as_deref().is_some_and(|own| same_spelling(own, &path))) {
        return Err(owner_error(&path, owner));
    }
    let (text, rows) = report(i, a, &doc.record);
    write(&path, text.as_bytes())?;
    s.log(format!("Exported verification {} to {path}", shown(i)));
    Ok(json!({"path": path, "rows": rows}))
}

/// Two paths that name one file however they are written (`./a`, `a`, `x//a`), without the file
/// system: what a sandboxed caller's relative paths can be compared by
fn same_spelling(a: &str, b: &str) -> bool {
    use std::path::{Component, Path};
    let parts = |p: &str| Path::new(p).components().filter(|c| *c != Component::CurDir).map(|c| c.as_os_str().to_os_string()).collect::<Vec<_>>();
    parts(a) == parts(b)
}

fn owner_error(path: &str, owner: &Document) -> EngineError {
    EngineError::Other(format!(
        "{path} is where document {} ({}) saves; sanger.export does not write over it. Choose another path for the report",
        owner.id.0, owner.record.name
    ))
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;

    pub(super) fn read(_: &mut Session, p: &J) -> Result<J> {
        const CMD: &str = "sanger.read";
        cutoff(CMD, p)?;
        let path = need_text(CMD, p, "path")?;
        let t = read_trace(&host_bytes(CMD, path)?, basename(path))?;
        read_answer(CMD, &t, p)
    }

    pub(super) fn export(s: &mut Session, p: &J) -> Result<J> {
        const CMD: &str = "sanger.export";
        if let Some(path) = text(CMD, p, "path")?.filter(|t| !t.trim().is_empty()) {
            let target = std::path::Path::new(path);
            if target.is_dir() {
                return Err(bad(CMD, format!("`path` {path} is a folder; give a file name for the report, such as {}", target.join("report.tsv").display())));
            }
            // the same file under another spelling (a symlink, `..`, a relative path)
            if let Ok(real) = std::fs::canonicalize(target)
                && let Some(owner) = s.docs.iter().find(|d| d.path.as_deref().and_then(|own| std::fs::canonicalize(own).ok()).is_some_and(|own| own == real))
            {
                return Err(owner_error(path, owner));
            }
        }
        export_via(s, p, &mut |path, bytes| {
            bench_formats::write_atomic(std::path::Path::new(path), bytes)?;
            Ok(())
        })
    }
}

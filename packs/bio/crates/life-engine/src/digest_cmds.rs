//! Restriction digests (S3 spec §3.2, §3.8): which fragments a set of enzymes cuts a document
//! into, and opening one of them as a new document.
//!
//! A fragment's **footprint** is every base it covers on either strand, so it holds the
//! single-stranded bases of both its ends. `digest.run` opens that footprint, because it is the
//! only reading a later ligation can use, and writes the two ends into the new document's history
//! so they are not lost (see [`crate::history_cmds`]).

use bench_bio::{End, EndKind, Enzyme, Fragment, History, Placed, Step, StepKind, assembly_record, digest_with, index_of_in, join};
use bench_core::Record;
use bench_formats::Format;
use serde_json::{Value as J, json};

use crate::args::{ordinal, shown};
use crate::commands::{CommandSpec, always, bad};
use crate::history_cmds::{ENDS, Ends, FP, PARENT, recorded_ends, short, written_ends};
use crate::session::warning_json;
use crate::{EngineError, Result, Session, cmd};

/// Most enzyme names one digest takes. The cap on the answer is `bio`'s `MAX_FRAGMENTS`; this is
/// the cap on the question.
const MAX_ENZYMES: usize = 64;

/// The history key that holds the sites of the custom enzymes a digest used
pub(crate) const SITES: &str = "sites";

/// `name=SITE` for each enzyme of this cut that the session defined itself, for the history step.
/// Empty when every enzyme is a built-in one, whose site any later reader can look up.
pub(crate) fn custom_sites(table: &[Enzyme], which: &[usize]) -> String {
    let mut out: Vec<String> = Vec::new();
    for &i in which {
        if let Some(e) = table.get(i).filter(|e| e.custom) {
            let row = format!("{}={}", e.name, String::from_utf8_lossy(&e.site));
            if !out.contains(&row) {
                out.push(row);
            }
        }
    }
    out.join(",")
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "digest.fragments",
            "Digest fragments",
            [],
            None,
            "{doc?, enzymes: [name]} → {fragments: [{fragment, length, footprint_length, left, right, start, end, features}], notices}. 1-based. `length` is the double-stranded length (what a gel shows), `footprint_length` the span including both overhangs; start/end are the footprint on the parent, start > end across the origin. Each end is {kind: \"blunt\"|\"five_prime\"|\"three_prime\", bases, spoken, cut}; `cut` is false for an end of a linear record nobody cut. `features` is how many of the parent's features the fragment carries",
            always,
            fragments
        ),
        cmd!(
            "digest.run",
            "Open a fragment",
            [],
            None,
            "{doc?, enzymes: [name], fragment?} → {doc, length, warnings}. The fragment (1-based, as digest.fragments numbers them) opens as a new linear document, unsaved, and becomes active; `length` is its footprint, overhangs included. Several fragments and no `fragment` is an error listing them. The new document's history records the fragment's ends, so clone.plan can use it as a sticky-ended part",
            always,
            run
        ),
    ]
}

/// The enzymes a command names, as indices into `table` (the session's, so an enzyme
/// `enzyme.define` added counts) and as the text a history step records. An unknown name is an
/// error, never a skipped enzyme: a typo must not quietly change the cut.
pub(crate) fn enzyme_indices(cmd: &str, table: &[Enzyme], custom_count: usize, p: &J, key: &str) -> Result<Option<(Vec<usize>, String)>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let list = v.as_array().ok_or_else(|| bad(cmd, format!("`{key}` must be a list of enzyme names, not {v}")))?;
    if list.len() > MAX_ENZYMES {
        return Err(bad(cmd, format!("`{key}` names {} enzymes; at most {MAX_ENZYMES}", list.len())));
    }
    let mut which = Vec::with_capacity(list.len());
    let mut names = Vec::with_capacity(list.len());
    let mut unknown = Vec::new();
    for n in list {
        let name = n.as_str().ok_or_else(|| bad(cmd, format!("enzyme names are strings, not {n}")))?;
        match index_of_in(table, name) {
            Some(i) => {
                which.push(i);
                names.push(table.get(i).map_or_else(|| name.to_string(), |e| e.name.clone()));
            }
            None => unknown.push(name),
        }
    }
    if !unknown.is_empty() {
        return Err(unknown_enzymes(cmd, custom_count, &unknown));
    }
    Ok(Some((which, names.join(","))))
}

/// Most unknown names one error quotes, and the most characters it quotes of each
const QUOTED_NAMES: usize = 10;
const QUOTED_CHARS: usize = 40;

/// The error for enzyme names the table does not hold: every one is named (up to
/// [`QUOTED_NAMES`], then how many more), escaped so control characters cannot reach a terminal,
/// with what the table holds and how to list it. Never a shorter answer instead: a caller that does
/// not compare its question with the answer would report an unknown enzyme as one that never cuts.
pub(crate) fn unknown_enzymes(cmd: &str, custom_count: usize, unknown: &[&str]) -> EngineError {
    let quote = |n: &&str| {
        let mut q: String = n.chars().take(QUOTED_CHARS).collect();
        if n.chars().nth(QUOTED_CHARS).is_some() {
            q.push_str("...");
        }
        format!("{q:?}")
    };
    let mut list: Vec<String> = unknown.iter().take(QUOTED_NAMES).map(quote).collect();
    if unknown.len() > QUOTED_NAMES {
        list.push(format!("and {} more", unknown.len().saturating_sub(QUOTED_NAMES)));
    }
    let what = if unknown.len() == 1 { "no enzyme called".to_string() } else { format!("none of these {} names:", unknown.len()) };
    let defined = match custom_count {
        0 => String::new(),
        1 => "; this session has defined 1 enzyme of its own".to_string(),
        n => format!("; this session has defined {n} enzymes of its own"),
    };
    bad(
        cmd,
        format!(
            "LifeCraft's enzyme table has {what} {}. It holds {} type II restriction enzymes (homing endonucleases such as I-SceI are not in it: enzyme.define adds one for this session, I-SceI as {{name: \"I-SceI\", site: \"TAGGG_ATAA^CAGGGTAAT\"}}){defined}; enzyme.list shows every name",
            list.join(", "),
            bench_bio::enzymes().len()
        ),
    )
}

fn need_enzymes(cmd: &str, table: &[Enzyme], custom_count: usize, p: &J) -> Result<(Vec<usize>, String)> {
    let (which, names) = enzyme_indices(cmd, table, custom_count, p, "enzymes")?.ok_or_else(|| bad(cmd, "`enzymes` (a list of enzyme names) is required"))?;
    if which.is_empty() {
        return Err(bad(cmd, "`enzymes` must name at least one enzyme"));
    }
    Ok((which, names))
}

/// A `bio` refusal as this command's error
pub(crate) fn bio_err(cmd: &str, e: bench_bio::BioError) -> EngineError {
    bad(cmd, e.to_string())
}

/// Put the ends a document's history records back on the ends nobody cut here.
///
/// A fragment opened as a document is an ordinary linear record, so `digest` can only say that its
/// own ends are blunt (`cut: false`); the history is where the truth is, and this is the one place
/// it is put back. Every command that cuts a document goes through [`cut`], so what
/// `digest.fragments` shows, what `digest.run` writes down and what `clone.plan` joins are the same
/// molecule. Cutting such a fragment again keeps its ends on the outer pieces, which is what the
/// bench does too.
///
/// **A recorded end is checked against the bases before it is believed.** `join` trims a junction
/// by the length of the end's bases and never compares them to the footprint, so the invariant
/// `footprint.starts_with(left.bases)`, `footprint.ends_with(right.bases)` and
/// `left.len + right.len <= footprint.len` is what keeps a construct right. An `ends` key comes out
/// of a GenBank comment anyone may have edited, and even our own digest can break the invariant by
/// finding a site **inside** a recorded overhang — single-stranded at the bench, a plain linear
/// record to `digest` — leaving a piece shorter than the end it would inherit. A piece that fails
/// the check keeps its own uncut ends and the caller is told, because a wrongly trimmed sequence
/// with a junction annotated with bases the molecule does not hold is the worst answer here.
fn with_recorded_ends(rec: &Record, left: &End, right: &End, fragments: &mut [Fragment], notices: &mut Vec<String>) {
    let mut refused = 0usize;
    for f in fragments {
        let (take_left, take_right) = (!f.left.cut, !f.right.cut);
        if !take_left && !take_right {
            continue;
        }
        let ends_with =
            |bases: &[u8]| f.footprint.len().checked_sub(bases.len()).and_then(|at| f.footprint.get(at..)).is_some_and(|edge| edge.eq_ignore_ascii_case(bases));
        let l = if take_left { &left.bases } else { &f.left.bases };
        let r = if take_right { &right.bases } else { &f.right.bases };
        let fits = l.len().saturating_add(r.len()) <= f.footprint.len()
            && (!take_left || f.footprint.get(..l.len()).is_some_and(|edge| edge.eq_ignore_ascii_case(l)))
            && (!take_right || ends_with(r));
        if !fits {
            refused = refused.saturating_add(1);
            continue;
        }
        if take_left {
            f.left = left.clone();
        }
        if take_right {
            f.right = right.clone();
        }
    }
    if refused > 0 {
        notices.push(format!(
            "{}: the fragment ends its history records ({}) are not the bases at the edge of {refused} of its pieces, so those ends are taken as uncut",
            rec.name,
            crate::history_cmds::written_ends(left, right)
        ));
    }
}

/// Every fragment the enzymes cut a document into, as every command that cuts one sees them
pub(crate) struct Cut {
    pub fragments: Vec<Fragment>,
    pub notices: Vec<String>,
    /// This cut is what made the ends, so a history records it as a digest of the document
    pub cut_here: bool,
    /// What the document's history says about the ends this cut did not make
    pub ends: Ends,
}

impl Cut {
    /// A piece nobody can join: its ends were recorded once and an edit left them unknown, so
    /// joining it would mean guessing an overhang (§3.8, the controller's ruling on edits)
    pub fn unjoinable(&self, f: &Fragment) -> bool {
        self.ends == Ends::Unknown && (!f.left.cut || !f.right.cut)
    }

    /// Why that piece cannot be joined, in words
    pub fn why_unjoinable(name: &str) -> String {
        format!("{name} was edited after it was cut, so its sticky ends are no longer known; cut it again from its parent before you join it")
    }
}

pub(crate) fn cut(cmd: &str, table: &[Enzyme], rec: &Record, which: &[usize]) -> Result<Cut> {
    let (mut fragments, mut notices) = digest_with(table, rec, which).map_err(|e| bio_err(cmd, e))?;
    let cut_here = fragments.len() > 1 || fragments.iter().any(|f| f.left.cut || f.right.cut);
    let ends = recorded_ends(rec);
    if let Ends::Known(left, right) = &ends {
        with_recorded_ends(rec, left, right, &mut fragments, &mut notices);
    }
    Ok(Cut { fragments, notices, cut_here, ends })
}

/// A notice in a command's `warnings`: something the caller should hear that is not about one
/// feature. `pcr.run`'s `long_pcr` warning sets the shape.
pub(crate) fn notice_json(message: &str) -> J {
    json!({"feature": J::Null, "kind": "notice", "message": message})
}

/// One end as a result shows it
fn end_json(end: &End, left: bool) -> J {
    let kind = match end.kind {
        EndKind::Blunt => "blunt",
        EndKind::FivePrime => "five_prime",
        EndKind::ThreePrime => "three_prime",
    };
    json!({"kind": kind, "bases": String::from_utf8_lossy(&end.bases), "spoken": end.spoken(left), "cut": end.cut})
}

/// One fragment as a result shows it. `n` is the parent's length, so the last base of a footprint
/// that runs past the origin of a circle is reported where a researcher would read it.
fn fragment_json(i: usize, f: &Fragment, n: usize) -> J {
    let last = if n == 0 { 0 } else { (f.source.start.saturating_add(f.source.len).saturating_sub(1) % n).saturating_add(1) };
    json!({
        "fragment": shown(i),
        "length": f.top_strand().len(),
        "footprint_length": f.footprint.len(),
        "left": end_json(&f.left, true),
        "right": end_json(&f.right, false),
        "start": f.source.start.saturating_add(1),
        "end": last,
        "features": f.source.features.len(),
    })
}

fn fragments(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "digest.fragments";
    s.doc_id(p)?;
    let table = s.enzyme_table();
    let (which, _) = need_enzymes(CMD, &table, s.custom_enzymes.len(), p)?;
    let rec = &s.doc(p)?.record;
    let mut cut = cut(CMD, &table, rec, &which)?;
    if cut.fragments.iter().any(|f| cut.unjoinable(f)) {
        cut.notices.push(Cut::why_unjoinable(&rec.name));
    }
    let n = rec.seq.len();
    let rows: Vec<J> = cut.fragments.iter().enumerate().map(|(i, f)| fragment_json(i, f, n)).collect();
    Ok(json!({"fragments": rows, "notices": cut.notices}))
}

/// The fragments as an error lists them for a caller that has to choose one
fn listing(fragments: &[Fragment], n: usize) -> String {
    J::Array(fragments.iter().enumerate().map(|(i, f)| fragment_json(i, f, n)).collect()).to_string()
}

fn run(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "digest.run";
    s.doc_id(p)?;
    let pick = ordinal(CMD, p, "fragment")?;
    let table = s.enzyme_table();
    let (which, names) = need_enzymes(CMD, &table, s.custom_enzymes.len(), p)?;
    let custom_sites = custom_sites(&table, &which);
    let rec = s.doc(p)?.record.clone();
    let cut = cut(CMD, &table, &rec, &which)?;
    let fragments = &cut.fragments;
    let n = rec.seq.len();
    let at = match pick {
        None if fragments.len() == 1 => 0,
        None => {
            return Err(bad(
                CMD,
                format!("{names} cuts {} into {} fragments; choose one with `fragment` (1-based): {}", rec.name, fragments.len(), listing(fragments, n)),
            ));
        }
        Some(i) => i,
    };
    let Some(fragment) = fragments.get(at) else {
        return Err(bad(CMD, format!("there is no fragment {}; {names} gives {}: {}", shown(at), fragments.len(), listing(fragments, n))));
    };
    // a piece whose inherited ends nobody knows would be opened with a recorded `ends` key that is
    // a guess, which is the one thing this mechanism exists to prevent
    if cut.unjoinable(fragment) {
        return Err(bad(CMD, Cut::why_unjoinable(&rec.name)));
    }

    // the fragment on its own, as the one part of a linear assembly: `assembly_record` is the only
    // place a record is built around carried features, and it is the only place the `<`/`>` partial
    // marks the digest left become warnings somebody is told about
    let one = [fragment.clone()];
    let alone = join(&one, &[Placed { fragment: 0, reversed: false }], false).map_err(|e| bio_err(CMD, e))?;
    let name = format!("{} fragment {}", rec.name, shown(at));
    let step = digest_step(&rec.name, fragment, &names, &custom_sites, shown(at), fragments.len(), true);
    let (mut record, warnings) = assembly_record(&alone, &one, &name, &step).map_err(|e| bio_err(CMD, e))?;
    // the fuller block over the one `assembly_record` wrote: the parent's own steps come first, so
    // a fragment of a PCR product still says where those bases came from
    let mut history = History::default();
    let parent = History::of_record(&rec);
    let before = history.steps.len();
    history.adopt(&fragment.source.fingerprint, &parent);
    let mut step = step;
    step.refs = history.steps.len().checked_sub(1).filter(|_| history.steps.len() > before).into_iter().collect();
    history.push(step);
    history.write_to(&mut record).map_err(|e| bio_err(CMD, e))?;

    let length = record.seq.len();
    let mut out: Vec<J> = warnings.iter().map(warning_json).collect();
    out.extend(cut.notices.iter().map(|n| notice_json(n)));
    let id = s.add(record, Format::GenBank)?;
    if let Some(d) = s.get_mut(id) {
        d.dirty = true;
    }
    s.log(format!("{name}: {length} bp, document {}", id.0));
    s.log_warnings(&name, &warnings);
    for notice in &cut.notices {
        s.log(format!("{}{name}: {notice}", crate::WARNING_PREFIX));
    }
    Ok(json!({"doc": id.0, "length": length, "warnings": out}))
}

/// The history step that says a fragment was cut out of `rec`. `with_ends` writes the fragment's
/// two ends down, which only the step of the document that *is* that fragment may do (§3.8).
pub(crate) fn digest_step(parent: &str, f: &Fragment, enzymes: &str, custom_sites: &str, number: usize, of: usize, with_ends: bool) -> Step {
    let mut keys = vec![
        (PARENT.to_string(), short(parent)),
        (FP.to_string(), f.source.fingerprint.clone()),
        ("enzymes".to_string(), short(enzymes)),
        ("fragment".to_string(), number.to_string()),
        ("of".to_string(), of.to_string()),
    ];
    // an enzyme this session defined is in no table a later reader has, so the step says what its
    // site was: the file then still shows what cut it, with no session to ask
    if !custom_sites.is_empty() {
        keys.push((SITES.to_string(), short(custom_sites)));
    }
    if with_ends {
        keys.push((ENDS.to_string(), written_ends(&f.left, &f.right)));
    }
    Step { kind: StepKind::Digest, keys, refs: Vec::new() }
}

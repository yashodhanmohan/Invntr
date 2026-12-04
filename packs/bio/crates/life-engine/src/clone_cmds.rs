//! Cloning (S3 spec §3.3, §3.4, §3.8): every construct a set of documents makes, and opening one
//! of them as a new document.
//!
//! Three methods, one shape. `clone.plan` answers and never refuses because nothing assembled —
//! "no construct" is an answer, carried in `reason` — and `clone.run` makes the construct the
//! caller chose. More than one construct and no choice is an error that lists them, because
//! picking one silently is the mistake this command exists to avoid.
//!
//! One asymmetry on purpose: [`check`] holds a Golden Gate assembly to the rebuilt fragment list
//! before `clone.run` makes a record, and `clone.plan` does not run it. A plan is a reading, so the
//! cost of a drift there is a misreported part rather than a wrong construct; closing it properly
//! means `bio::golden_gate` handing its fragment list back, which is a later change.

use bench_bio::{
    Assembly, BioError, Fragment, GibsonParams, History, LigateOutcome, LigateParams, MAX_LIGATE_INPUT, OVERLAP_RANGE, Placed, Step, StepKind, assembly_record,
    digest_with, fragment_of_record, gibson, golden_gate_with, index_of_in, join, ligate,
};
use bench_core::{Record, Topology};
use bench_formats::Format;
use serde_json::{Value as J, json};

use crate::args::{index, ordinal, shown, text};
use crate::commands::{CommandSpec, always, bad};
use crate::digest_cmds::{Cut, bio_err, custom_sites, cut, digest_step, enzyme_indices, notice_json};
use crate::document::DocId;
use crate::feature_cmds::name_param;
use crate::history_cmds::{Ends, OUTER, short, written_ends};
use crate::session::warning_json;
use crate::{Result, Session, cmd};

/// Most constructs a plan lists before it says there may be more. Public so that a caller which
/// tells the user the list stopped at the cap names this number and not a copy of it.
pub const MAX_ASSEMBLIES: usize = 20;
/// Most overhangs a history step lists before it counts them instead; a step line may not outgrow
/// what a GenBank header line holds (§3.6).
///
/// It was 6 until the joining step also began recording the construct's own two outer ends
/// ([`outer_ends`]). The table's longest overhang is nine bases (`TspRI` and `TscAI`,
/// `CASTG(2/-7)`, both legal on the restriction path), and six of those listed plus two in `outer`
/// rendered 212 characters against `bio::MAX_LINE`'s 200 for a seven-part product. `bio`'s
/// `the_longest_joining_step_a_clone_can_write_still_fits_a_line` measures the budget against the
/// longest overhang the table actually holds, so a new enzyme moves the test rather than a
/// researcher's clone.
const MAX_LISTED_JUNCTIONS: usize = 4;
/// Most characters the listed junction bases may take on a joining step. A restriction overhang is
/// at most nine bases, so four listed take 39 characters and the count cap above was always the
/// binding one. A **designed** Gibson overlap is 15 to 80 bases (`clone.overlaps`), so two or three
/// of them listed in full overran [`bench_bio::MAX_LINE`] and `clone.run` refused to record an
/// ordinary three-part Gibson at all. Past this the step says how many junctions there were; the
/// bases are in the molecule and in the plan either way. It is above the longest restriction shape,
/// so that shape's line is exactly what `bio`'s
/// `the_longest_joining_step_a_clone_can_write_still_fits_a_line` measured.
const MAX_JUNCTION_CHARS: usize = 60;

/// The Type IIS enzyme Golden Gate uses when the caller names none. Public so that a caller which
/// shows the parts it is about to cut (the Clone window) cuts with the same enzyme this command
/// would, instead of keeping a second copy of the name.
pub const DEFAULT_IIS: &str = "BsaI";
/// Most earlier steps the joining step points at by number. A reference list is written in full
/// and a step line is never wrapped (§3.6), so past this the step says how many parts it used
/// instead of naming each one's step.
///
/// It was 12 until the joining step also began recording the construct's own two outer ends
/// ([`outer_ends`]), which cost that line about thirty characters once the overhangs are as long
/// as the enzyme table allows. A history holds up to `bio::MAX_STEPS` (500) steps, so a reference
/// is up to three digits, and a ten-part linear product with ten of them rendered 206 characters
/// against `bio::MAX_LINE`'s 200 — `clone.run` would have refused to write the history at all.
/// `bio`'s `the_longest_joining_step_a_clone_can_write_still_fits_a_line` holds the budget for
/// every shape this command can produce; the worst is now 186.
const MAX_STEP_REFS: usize = 8;

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "clone.plan",
            "Plan a clone",
            [],
            None,
            "{method: \"restriction\"|\"gibson\"|\"golden_gate\", docs?: [doc], enzymes?: [name], min_overlap?, circular?} \u{2192} {assemblies: [{assembly, circular, length, parts: [{doc, fragment, reversed, length}]}], notices, cut, warnings, more?, reason?}, 1-based. cut (and more) true means the search stopped at 20 constructs or at its step limit, so more may exist; warnings says so. docs defaults to the active document; enzymes is what cuts each document (restriction) or the one Type IIS enzyme (golden_gate, BsaI by default) and is not used by gibson; min_overlap is 10 to 80 (gibson, 20 by default); circular is restriction only and both by default. Nothing assembling is an answer, never an error: `assemblies` is empty and `reason` says what stopped it. `notices` says what was left out and why, and reports a document whose history records no fragment ends as blunt",
            always,
            plan
        ),
        cmd!(
            "clone.run",
            "Clone",
            [],
            None,
            "{the params of clone.plan, assembly?, name?} \u{2192} {doc, length, warnings}, 1-based. The construct opens as a new document, unsaved, and becomes active; its history records every step that made it. More than one assembly and no `assembly` is an error listing each one with its number, length and parts",
            always,
            run
        ),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Restriction,
    Gibson,
    GoldenGate,
}

impl Method {
    fn word(self) -> &'static str {
        match self {
            Method::Restriction => "restriction",
            Method::Gibson => "gibson",
            Method::GoldenGate => "golden_gate",
        }
    }
}

/// Where one input fragment came from
struct Origin {
    doc: DocId,
    /// The record's name, for the history
    record: String,
    /// Its 1-based number in that document's digest, and how many that digest gave
    number: usize,
    of: usize,
    /// This command cut the document, so the construct's history records the digest. False for a
    /// document used whole, whose own history already says how it was made.
    digested: bool,
}

/// What a method was given: the fragments, where each came from, and what the caller should hear
struct Inputs {
    fragments: Vec<Fragment>,
    origins: Vec<Origin>,
    notices: Vec<String>,
    /// The enzymes as a history step names them
    enzymes: String,
    /// `name=SITE` for each enzyme the session defined itself, for the history step
    custom_sites: String,
}

fn method_of(cmd: &str, p: &J) -> Result<Method> {
    match text(cmd, p, "method")? {
        Some("restriction") => Ok(Method::Restriction),
        Some("gibson") => Ok(Method::Gibson),
        Some("golden_gate") => Ok(Method::GoldenGate),
        Some(m) => Err(bad(cmd, format!("`method` must be \"restriction\", \"gibson\" or \"golden_gate\", not {m:?}"))),
        None => Err(bad(cmd, "`method` (\"restriction\", \"gibson\" or \"golden_gate\") is required")),
    }
}

/// The documents the plan is about: `docs` (1-based ids), or the one `doc` names
fn docs_of(cmd: &str, s: &Session, p: &J) -> Result<Vec<DocId>> {
    let Some(v) = p.get("docs").filter(|v| !v.is_null()) else { return Ok(vec![s.doc_id(p)?]) };
    let list = v.as_array().ok_or_else(|| bad(cmd, format!("`docs` must be a list of document ids, not {v}")))?;
    if list.is_empty() {
        return Err(bad(cmd, "`docs` must name at least one document"));
    }
    // the cap on the question: the search over fragments grows factorially, and a digest per
    // document is not free either
    if list.len() > MAX_LIGATE_INPUT {
        return Err(bad(cmd, format!("`docs` names {} documents; at most {MAX_LIGATE_INPUT} can be cloned at once", list.len())));
    }
    let mut out = Vec::with_capacity(list.len());
    for d in list {
        // the message says `doc`, and this param is `docs`, so it is said again here
        out.push(s.doc_id(&json!({"doc": d})).map_err(|e| bad(cmd, format!("`docs`: {}", e.to_string().replace("`doc`", "each entry"))))?);
    }
    Ok(out)
}

fn record_of(s: &Session, id: DocId) -> Result<Record> {
    s.get(id).map(|d| d.record.clone()).ok_or_else(|| crate::EngineError::Other(format!("no document {} is open", id.0)))
}

fn blunt_notice(rec: &Record) -> String {
    format!("{}: its history does not say where it was cut, so both of its ends are taken as blunt", rec.name)
}

/// A document's fragments as clone input: [`crate::digest_cmds::cut`] does the cutting, puts the
/// recorded ends back and checks them against the bases, and this adds what only a clone needs to
/// hear — §3.8's notice for a document that never recorded its ends, and a refusal for one whose
/// ends an edit left unknown. Blunt is not a safe default for a sticky end: it still joins other
/// blunt ends, so the app would build a construct the bench cannot make.
fn clone_input(cmd: &str, table: &[bench_bio::Enzyme], rec: &Record, which: &[usize], notices: &mut Vec<String>) -> Result<(Vec<Fragment>, bool)> {
    if which.is_empty() && rec.topology == Topology::Circular {
        return Err(bad(cmd, format!("`enzymes` is needed to cut {}: it is circular, and a circle has no ends to join", rec.name)));
    }
    let cut = cut(cmd, table, rec, which)?;
    notices.extend(cut.notices.iter().cloned());
    if cut.fragments.iter().any(|f| cut.unjoinable(f)) {
        return Err(bad(cmd, Cut::why_unjoinable(&rec.name)));
    }
    if cut.ends == Ends::Unrecorded && cut.fragments.iter().any(|f| !f.left.cut || !f.right.cut) {
        notices.push(blunt_notice(rec));
    }
    Ok((cut.fragments, cut.cut_here))
}

/// The one Type IIS enzyme Golden Gate uses
fn one_enzyme(cmd: &str, table: &[bench_bio::Enzyme], custom_count: usize, p: &J) -> Result<(usize, String)> {
    match enzyme_indices(cmd, table, custom_count, p, "enzymes")? {
        None => index_of_in(table, DEFAULT_IIS).map(|i| (i, DEFAULT_IIS.to_string())).ok_or_else(|| bad(cmd, format!("the enzyme table has no {DEFAULT_IIS}"))),
        Some((which, names)) => match which.as_slice() {
            [i] => Ok((*i, names)),
            _ => Err(bad(cmd, format!("the golden_gate method uses one enzyme; `enzymes` names {}", which.len()))),
        },
    }
}

fn unused(cmd: &str, p: &J, key: &str, method: Method) -> Result<()> {
    if p.get(key).is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, format!("`{key}` is not used by the {} method", method.word())));
    }
    Ok(())
}

/// Every method's answer: what it was given, and every construct it found
fn compute(cmd: &str, s: &Session, p: &J) -> Result<(Method, Inputs, LigateOutcome)> {
    // the documents first: a command that names one that is not open says so before anything else
    let docs = docs_of(cmd, s, p)?;
    let method = method_of(cmd, p)?;
    let table = s.enzyme_table();
    let custom_count = s.custom_enzymes.len();
    match method {
        Method::Restriction => {
            unused(cmd, p, "min_overlap", method)?;
            let (which, names) = enzyme_indices(cmd, &table, custom_count, p, "enzymes")?.unwrap_or_default();
            let mut inputs =
                Inputs { fragments: Vec::new(), origins: Vec::new(), notices: Vec::new(), enzymes: names, custom_sites: custom_sites(&table, &which) };
            for doc in docs {
                let rec = record_of(s, doc)?;
                let (fragments, digested) = clone_input(cmd, &table, &rec, &which, &mut inputs.notices)?;
                let of = fragments.len();
                for (i, f) in fragments.into_iter().enumerate() {
                    inputs.origins.push(Origin { doc, record: rec.name.clone(), number: shown(i), of, digested });
                    inputs.fragments.push(f);
                }
            }
            let want_circular = crate::args::flag(cmd, p, "circular")?;
            let params = LigateParams { want_circular, max_assemblies: MAX_ASSEMBLIES };
            let outcome = ligate(&inputs.fragments, &params).map_err(|e| bio_err(cmd, e))?;
            let outcome = with_notices(outcome, &inputs.notices);
            Ok((method, inputs, outcome))
        }
        Method::Gibson => {
            unused(cmd, p, "enzymes", method)?;
            only_circles(cmd, p, method)?;
            let mut inputs = Inputs { fragments: Vec::new(), origins: Vec::new(), notices: Vec::new(), enzymes: String::new(), custom_sites: String::new() };
            for doc in docs {
                let rec = record_of(s, doc)?;
                // a Gibson join is made of sequence, not of a cut, so nothing here reads or needs
                // the ends a history records
                inputs.fragments.push(fragment_of_record(&rec).map_err(|e| bio_err(cmd, e))?);
                inputs.origins.push(Origin { doc, record: rec.name.clone(), number: 1, of: 1, digested: false });
            }
            // the science clamps it; a doc that promises a range and a command that silently takes
            // 1 as 10 would be a promise the code does not keep
            let min_overlap = match index(cmd, p, "min_overlap")? {
                None => GibsonParams::default().min_overlap,
                Some(n) if OVERLAP_RANGE.contains(&n) => n,
                Some(n) => {
                    return Err(bad(cmd, format!("`min_overlap` {n} must be {} to {} bases", OVERLAP_RANGE.start(), OVERLAP_RANGE.end())));
                }
            };
            let params = GibsonParams { min_overlap, max_assemblies: MAX_ASSEMBLIES, conditions: s.tm_conditions.clone() };
            let outcome = answered(cmd, gibson(&inputs.fragments, &params))?;
            let outcome = with_notices(outcome, &inputs.notices);
            Ok((method, inputs, outcome))
        }
        Method::GoldenGate => {
            unused(cmd, p, "min_overlap", method)?;
            only_circles(cmd, p, method)?;
            let (enzyme, name) = one_enzyme(cmd, &table, custom_count, p)?;
            let mut records = Vec::with_capacity(docs.len());
            for doc in &docs {
                records.push(record_of(s, *doc)?);
            }
            let outcome = answered(cmd, golden_gate_with(&table, &records, enzyme, MAX_ASSEMBLIES))?;
            let inputs = iis_inputs(cmd, &table, &docs, &records, enzyme, name)?;
            // `golden_gate` already carries each document's digest notices and every fragment it
            // dropped for still holding the site, so `iis_inputs` must not collect them again
            let outcome = with_notices(outcome, &inputs.notices);
            Ok((method, inputs, outcome))
        }
    }
}

/// `circular: false` is a question the method cannot answer: a Gibson and a Golden Gate make
/// circles, and an open chain is the reaction having failed
fn only_circles(cmd: &str, p: &J, method: Method) -> Result<()> {
    if crate::args::flag(cmd, p, "circular")? == Some(false) {
        return Err(bad(cmd, format!("the {} method makes circular products only, so `circular` cannot be false", method.word())));
    }
    Ok(())
}

/// No construct is an answer, never an error (§3.8). `BioError::NoCircle` already holds the
/// sentence that says which fragment stopped it, so it is carried through word for word.
fn answered(cmd: &str, outcome: std::result::Result<LigateOutcome, BioError>) -> Result<LigateOutcome> {
    match outcome {
        Ok(o) => Ok(o),
        Err(BioError::NoCircle { fragment }) => Ok(LigateOutcome { assemblies: Vec::new(), more: false, reason: Some(fragment), notices: Vec::new() }),
        Err(e) => Err(bio_err(cmd, e)),
    }
}

/// What the inputs said comes before what the search said: a document taken as blunt is the first
/// thing a caller needs to know
fn with_notices(mut outcome: LigateOutcome, said: &[String]) -> LigateOutcome {
    let mut notices = said.to_vec();
    notices.append(&mut outcome.notices);
    outcome.notices = notices;
    outcome
}

/// Golden Gate's own fragment list, rebuilt so that a part can name the document it came from.
///
/// `golden_gate` keeps the fragments of each document that no longer hold the enzyme's recognition
/// sequence **and are sticky at both ends**, in document order, and the assemblies it returns index
/// into that list without handing it back (`crates/bio/src/golden_gate.rs`). Both tests are
/// repeated here, because a part number is an index into this list; this rebuilds it from the same
/// two public functions,
/// and [`check`] holds every assembly to it before it can become a construct, so a list that drifted
/// could never make a wrong record.
fn iis_inputs(cmd: &str, table: &[bench_bio::Enzyme], docs: &[DocId], records: &[Record], enzyme: usize, name: String) -> Result<Inputs> {
    let site = table.get(enzyme).map(|e| String::from_utf8_lossy(&e.site).to_string()).unwrap_or_default();
    let mut inputs = Inputs { fragments: Vec::new(), origins: Vec::new(), notices: Vec::new(), enzymes: name, custom_sites: custom_sites(table, &[enzyme]) };
    for (doc, rec) in docs.iter().zip(records) {
        let (fragments, _) = digest_with(table, rec, &[enzyme]).map_err(|e| bio_err(cmd, e))?;
        let of = fragments.len();
        for (i, f) in fragments.into_iter().enumerate() {
            let site_free = bench_bio::find_dna(&f.footprint, Topology::Linear, &site).map_err(|e| bio_err(cmd, e))?.is_empty();
            if site_free && !f.left.bases.is_empty() && !f.right.bases.is_empty() {
                inputs.origins.push(Origin { doc: *doc, record: rec.name.clone(), number: shown(i), of, digested: true });
                inputs.fragments.push(f);
            }
        }
    }
    Ok(inputs)
}

/// The assembly really is these fragments in this order. Only the Golden Gate path needs it, where
/// the fragment list is rebuilt rather than handed over; a mismatch is an error, never a record.
fn check(cmd: &str, method: Method, inputs: &Inputs, a: &Assembly) -> Result<()> {
    if method != Method::GoldenGate {
        return Ok(());
    }
    let built = join(&inputs.fragments, &a.parts, a.circular).map_err(|e| bio_err(cmd, e))?;
    if built.seq != a.seq {
        return Err(bad(cmd, "the Golden Gate fragments no longer match the construct the search found, so no record was made"));
    }
    Ok(())
}

// ---------- results ----------

fn part_json(inputs: &Inputs, placed: &Placed) -> J {
    let doc = inputs.origins.get(placed.fragment);
    let length = inputs.fragments.get(placed.fragment).map(|f| f.top_strand().len());
    json!({
        "doc": doc.map(|o| o.doc.0),
        "fragment": doc.map(|o| o.number),
        "reversed": placed.reversed,
        "length": length,
    })
}

fn assembly_json(i: usize, a: &Assembly, inputs: &Inputs) -> J {
    json!({
        "assembly": shown(i),
        "circular": a.circular,
        "length": a.seq.len(),
        "parts": a.parts.iter().map(|p| part_json(inputs, p)).collect::<Vec<_>>(),
    })
}

fn plan(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "clone.plan";
    let (_, inputs, outcome) = compute(CMD, s, p)?;
    let rows: Vec<J> = outcome.assemblies.iter().enumerate().map(|(i, a)| assembly_json(i, a, &inputs)).collect();
    let mut out = json!({"assemblies": rows, "notices": outcome.notices, "cut": outcome.more, "warnings": cut_warnings(outcome.more)});
    if outcome.more {
        out["more"] = json!(true);
    }
    if let Some(reason) = outcome.reason {
        out["reason"] = json!(reason);
    }
    Ok(out)
}

fn run(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "clone.run";
    let given = name_param(CMD, p)?.filter(|n| !n.is_empty());
    // the documents and the method first, so a command that names a document that is not open says
    // so before it complains about an assembly number
    let (method, inputs, outcome) = compute(CMD, s, p)?;
    let pick = ordinal(CMD, p, "assembly")?;
    if outcome.assemblies.is_empty() {
        return Err(bad(CMD, outcome.reason.unwrap_or_else(|| "these parts make no construct".to_string())));
    }
    let listing = || J::Array(outcome.assemblies.iter().enumerate().map(|(i, a)| assembly_json(i, a, &inputs)).collect()).to_string();
    let a = chosen(CMD, &outcome, pick, &listing)?;
    check(CMD, method, &inputs, a)?;

    let name = given.unwrap_or_else(|| construct_name(&inputs, a));
    let step = how_step(method, &inputs, a);
    let (mut record, warnings) = match assembly_record(a, &inputs.fragments, &name, &step) {
        Err(BioError::HistoryLineTooLong { .. }) => {
            assembly_record(a, &inputs.fragments, &name, &counted(step.clone(), method, a)).map_err(|e| bio_err(CMD, e))?
        }
        other => other.map_err(|e| bio_err(CMD, e))?,
    };
    write_history(CMD, s, &inputs, a, method, step, &mut record)?;

    let length = record.seq.len();
    let mut out: Vec<J> = warnings.iter().map(warning_json).collect();
    // what was left out and why reaches the command that makes the construct, not only the plan:
    // a dropped Golden Gate part or a document taken as blunt is news exactly here
    out.extend(outcome.notices.iter().map(|n| notice_json(n)));
    // the construct was chosen from a cut list: said here too, so the run log keeps it
    out.extend(cut_warnings(outcome.more).into_iter().map(|m| json!({"feature": J::Null, "kind": "list_cut", "message": m})));
    let id = s.add(record, Format::GenBank)?;
    if let Some(d) = s.get_mut(id) {
        d.dirty = true;
    }
    s.log(format!("{name}: {} bp {}, document {}", length, if a.circular { "circular" } else { "linear" }, id.0));
    s.log_warnings(&name, &warnings);
    for notice in &outcome.notices {
        s.log(format!("{}{name}: {notice}", crate::WARNING_PREFIX));
    }
    Ok(json!({"doc": id.0, "length": length, "warnings": out}))
}

/// The assembly `pick` (0-based) names, or the only one when none is named. Several, or one from a
/// cut list (more may exist), is an error that lists them: never chosen silently.
fn chosen<'a>(cmd: &str, outcome: &'a LigateOutcome, pick: Option<usize>, listing: &dyn Fn() -> String) -> Result<&'a Assembly> {
    let a = match pick {
        None if outcome.assemblies.len() == 1 && outcome.more => {
            return Err(bad(cmd, format!("{} The one listed is assembly 1; give `assembly`: 1 if it is the one you mean: {}", cut_why(), listing())));
        }
        None if outcome.assemblies.len() == 1 => outcome.assemblies.first(),
        None => {
            return Err(bad(cmd, format!("these parts make {} assemblies; choose one with `assembly` (1-based): {}", outcome.assemblies.len(), listing())));
        }
        Some(i) => outcome.assemblies.get(i),
    };
    a.ok_or_else(|| bad(cmd, format!("there is no assembly {}; there are {}: {}", pick.map_or(0, shown), outcome.assemblies.len(), listing())))
}

/// Why a construct list can be incomplete: the search stops at [`MAX_ASSEMBLIES`] constructs or
/// at `bio`'s step limit, whichever comes first (reaching either is the signal, S4-R53)
fn cut_why() -> String {
    format!(
        "the search stopped at {MAX_ASSEMBLIES} constructs or at its step limit ({} steps), so more constructs may exist; name fewer documents or enzymes, or give `circular`, to see them all.",
        bench_bio::MAX_LIGATE_STEPS
    )
}

/// [`cut_why`] as a `warnings` list: one message when the list was cut, none otherwise
fn cut_warnings(more: bool) -> Vec<String> {
    if more { vec![cut_why()] } else { Vec::new() }
}

/// The construct's name when the caller gave none: the records it is made of
fn construct_name(inputs: &Inputs, a: &Assembly) -> String {
    let mut names: Vec<String> = Vec::new();
    for placed in &a.parts {
        if let Some(o) = inputs.origins.get(placed.fragment)
            && !names.contains(&o.record)
        {
            names.push(o.record.clone());
        }
    }
    if names.is_empty() {
        return "construct".to_string();
    }
    short(&names.join("+"))
}

/// The one step that made this construct
fn how_step(method: Method, inputs: &Inputs, a: &Assembly) -> Step {
    let kind = match method {
        Method::Restriction => StepKind::Ligate,
        Method::Gibson => StepKind::Gibson,
        Method::GoldenGate => StepKind::GoldenGate,
    };
    let mut keys: Vec<(String, String)> = Vec::new();
    if method == Method::GoldenGate && !inputs.enzymes.is_empty() {
        keys.push(("enzyme".to_string(), inputs.enzymes.clone()));
    }
    keys.push((junction_key(method).to_string(), shared_bases(a)));
    keys.push(("result".to_string(), if a.circular { "circular" } else { "linear" }.to_string()));
    keys.push(("len".to_string(), a.seq.len().to_string()));
    Step { kind, keys, refs: Vec::new() }
}

/// The construct's **own** two ends, as the joining step records them under `outer`: the first
/// part's left end and the last part's right end, each flipped where that part went in backwards.
///
/// A linear restriction product really does have two sticky ends, and nothing else writes them
/// down: `ends` on this step holds the junction bases, and `recorded_ends` reads an `ends` key only
/// off a digest step. Without this the construct came back `Ends::Unrecorded` and the next clone
/// took a sticky end as blunt — the failure ruling S3-R37 named as the dangerous one.
///
/// A circle has no outer ends, so it records none.
fn outer_ends(inputs: &Inputs, a: &Assembly) -> Option<String> {
    if a.circular {
        return None;
    }
    let end = |placed: &Placed, left: bool| {
        let f = inputs.fragments.get(placed.fragment)?;
        Some(match (placed.reversed, left) {
            (false, true) => f.left.clone(),
            (false, false) => f.right.clone(),
            (true, true) => f.right.flipped(),
            (true, false) => f.left.flipped(),
        })
    };
    Some(written_ends(&end(a.parts.first()?, true)?, &end(a.parts.last()?, false)?))
}

/// What the joins held together, as a step records it. Past [`MAX_LISTED_JUNCTIONS`] it is a count:
/// a step line is never wrapped, so it may not grow with the number of parts.
fn shared_bases(a: &Assembly) -> String {
    if a.junctions.len() > MAX_LISTED_JUNCTIONS {
        return format!("{} junctions", a.junctions.len());
    }
    let listed = a
        .junctions
        .iter()
        .map(|j| if j.bases.is_empty() { "blunt".to_string() } else { String::from_utf8_lossy(&j.bases.to_ascii_uppercase()).to_string() })
        .collect::<Vec<_>>()
        .join(",");
    if listed.chars().count() > MAX_JUNCTION_CHARS { format!("{} junctions", a.junctions.len()) } else { listed }
}

/// The same step with its junctions counted instead of listed, for a line that does not fit
fn counted(mut step: Step, method: Method, a: &Assembly) -> Step {
    for (key, value) in step.keys.iter_mut() {
        if key == junction_key(method) {
            *value = format!("{} junctions", a.junctions.len());
        }
    }
    step
}

/// The construct's history: each parent's own steps, then the digest that cut each part out of it,
/// then the one step that joined them, pointing at the steps it used.
///
/// A parent's steps are copied in once, keyed on its fingerprint (`History::adopt`), so two
/// fragments of one plasmid do not bring its history in twice.
///
/// The joining step also records the construct's own two outer ends ([`outer_ends`]), so a linear
/// product can be cloned again without its sticky ends being taken as blunt.
/// The key [`how_step`] writes the junction bases under, per method
fn junction_key(method: Method) -> &'static str {
    if method == Method::Gibson { "overlaps" } else { "ends" }
}

/// Write the history, and when the one step does not fit a line, write it with the junctions
/// counted instead of listed.
///
/// A restriction overhang is at most nine bases, so [`MAX_LISTED_JUNCTIONS`] was always enough. A
/// **designed** Gibson overlap is 15 to 80 (`clone.overlaps`), so three of them listed in full
/// overran [`bench_bio::MAX_LINE`] and `clone.run` refused to make the construct at all — a
/// three-part Gibson, the ordinary case. The count is the honest shortening: the bases are in the
/// molecule and in the plan either way, and `write_to` checks every line before it changes the
/// record, so the first attempt leaves nothing behind.
fn write_history(cmd: &str, s: &Session, inputs: &Inputs, a: &Assembly, method: Method, how: Step, rec: &mut Record) -> Result<()> {
    let mut scratch = rec.clone();
    match build_history(s, inputs, a, how.clone(), &mut scratch) {
        Ok(()) => {
            *rec = scratch;
            Ok(())
        }
        Err(BioError::HistoryLineTooLong { .. }) => build_history(s, inputs, a, counted(how, method, a), rec).map_err(|e| bio_err(cmd, e)),
        Err(e) => Err(bio_err(cmd, e)),
    }
}

fn build_history(s: &Session, inputs: &Inputs, a: &Assembly, mut how: Step, rec: &mut Record) -> std::result::Result<(), BioError> {
    if let Some(outer) = outer_ends(inputs, a) {
        how.keys.push((OUTER.to_string(), outer));
    }
    let mut history = History::default();
    let mut refs: Vec<usize> = Vec::new();
    // the last step of each parent's adopted run, so a part made of a PCR product points at the PCR
    let mut adopted: Vec<(DocId, Option<usize>)> = Vec::new();
    for placed in &a.parts {
        let (Some(origin), Some(fragment)) = (inputs.origins.get(placed.fragment), inputs.fragments.get(placed.fragment)) else { continue };
        let parent = match adopted.iter().find(|(d, _)| *d == origin.doc) {
            Some((_, last)) => *last,
            None => {
                let steps = s.get(origin.doc).map(|d| History::of_record(&d.record)).unwrap_or_default();
                let before = history.steps.len();
                history.adopt(&fragment.source.fingerprint, &steps);
                let last = history.steps.len().checked_sub(1).filter(|_| history.steps.len() > before);
                adopted.push((origin.doc, last));
                last
            }
        };
        if origin.digested {
            let mut step = digest_step(&origin.record, fragment, &inputs.enzymes, &inputs.custom_sites, origin.number, origin.of, false);
            step.refs = parent.into_iter().collect();
            history.push(step);
            if let Some(last) = history.steps.len().checked_sub(1) {
                refs.push(last);
            }
        } else if let Some(last) = parent {
            refs.push(last);
        }
    }
    if refs.len() > MAX_STEP_REFS {
        how.keys.push(("used".to_string(), format!("{} earlier steps", refs.len())));
        refs.clear();
    }
    how.refs = refs;
    history.push(how);
    history.write_to(rec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_cmds::{FP, PARENT};

    /// Input sanity: one construct listed from a cut search was made without asking before; more
    /// may exist, so it is an error that says so unless `assembly` names it
    #[test]
    fn the_only_construct_of_a_cut_list_is_not_chosen_silently() {
        let one = Assembly { circular: true, parts: Vec::new(), seq: vec![b'A'; 10], features: Vec::new(), junctions: Vec::new(), warnings: Vec::new() };
        let cut = LigateOutcome { assemblies: vec![one.clone()], more: true, reason: None, notices: Vec::new() };
        let listing = || "[...]".to_string();
        let e = chosen("clone.run", &cut, None, &listing).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(&MAX_ASSEMBLIES.to_string()) && e.contains("`assembly`"), "{e}");
        assert!(chosen("clone.run", &cut, Some(0), &listing).is_ok(), "named, it is made");
        let whole = LigateOutcome { more: false, ..cut };
        assert!(chosen("clone.run", &whole, None, &listing).is_ok(), "the only construct of a whole list needs no choice");
    }

    #[test]
    fn a_step_line_never_grows_with_the_number_of_parts() {
        let junction = |bases: &[u8]| bench_bio::Junction { at: 0, bases: bases.to_vec(), up: 0, down: 0 };
        let a = |n: usize| Assembly {
            circular: true,
            parts: Vec::new(),
            seq: vec![b'A'; 100],
            features: Vec::new(),
            junctions: (0..n).map(|_| junction(b"AATT")).collect(),
            warnings: Vec::new(),
        };
        assert_eq!(shared_bases(&a(2)), "AATT,AATT");
        assert_eq!(shared_bases(&a(20)), "20 junctions");
        assert_eq!(shared_bases(&Assembly { junctions: vec![junction(b"")], ..a(0) }), "blunt");
    }

    #[test]
    fn the_keys_of_a_parent_step_say_which_fingerprint_to_check() {
        let step = digest_step("pUC19", &blunt(), "EcoRI", "", 2, 3, false);
        let key = |k: &str| crate::history_cmds::key_of(&step, k).map(str::to_string);
        assert_eq!(key(PARENT).as_deref(), Some("pUC19"));
        assert_eq!(key("fragment").as_deref(), Some("2"));
        assert_eq!(key("of").as_deref(), Some("3"));
        assert!(key(FP).is_some());
        assert!(key(crate::history_cmds::ENDS).is_none(), "only the document that is the fragment records its ends");
    }

    fn blunt() -> Fragment {
        let rec = Record { name: "x".into(), seq: b"ACGTACGT".to_vec(), topology: Topology::Linear, ..Record::default() };
        fragment_of_record(&rec).unwrap()
    }
}

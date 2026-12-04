//! `clone.overlaps`: design the homology a Gibson assembly needs (the UC-LIFE-01 gap).
//!
//! `clone.plan` with method `gibson` joins fragments that already share their ends. This command
//! designs those ends: for each junction of the fragments **in the order the caller gave**, it
//! writes the overlap, says where its bases come from, reports the Tm, the GC and what a researcher
//! should know before ordering anything, and gives the two tailed primers that add the arm by PCR.
//! The science is in [`bench_bio::design_overlaps`]; this file reads the params, makes the new
//! documents and writes their history.
//!
//! Orientation is the caller's choice, never guessed: `docs: [{doc, reverse: true}]` uses the
//! reverse complement of that fragment.
//!
//! With `apply: true` each fragment opens as a **new** document with its arms added, marked with a
//! `misc_feature` named `overlap`, and its history records the step and the document it came from.
//! No existing document is changed, which is the rule every clone command keeps.

use bench_bio::{
    History, MAX_LIGATE_INPUT, OVERLAP_DESIGN_RANGE, OverlapInput, OverlapJunction, OverlapParams, OverlapPlan, Split, Step, StepKind, TailedPrimer,
    conditions_said, design_overlaps,
};
use bench_core::edit::Range;
use bench_core::{Feature, Record, Strand, Topology};
use bench_formats::Format;
use serde_json::{Value as J, json};

use crate::args::{flag, index, shown, text};
use crate::commands::{CommandSpec, always, bad};
use crate::digest_cmds::bio_err;
use crate::document::DocId;
use crate::feature_cmds::{location, set_name};
use crate::history_cmds::{FP, PARENT, short};
use crate::primer_cmds::{conditions_json, round1};
use crate::session::warning_json;
use crate::{Result, Session, cmd};

const CMD: &str = "clone.overlaps";

/// The Tm model, stated with every Tm
const TM_MODEL: &str = "nearest-neighbour, SantaLucia 1998 (Allawi and SantaLucia 1997 table), salt correction Owczarzy 2008 (Na+, K+, Tris, Mg2+, dNTPs)";
/// The feature an added arm is marked with
const OVERLAP_FEATURE: &str = "overlap";

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "clone.overlaps",
        "Design Gibson overlaps",
        [],
        None,
        "{docs?: [doc] | [{doc, reverse?}], circular?: true, overlap?: 30, split?: \"half\"|\"left\", bind?, apply?: false} \u{2192} {overlap, split, circular, junctions: [{junction, up, down, bases, length, existing, from_up, from_down, source, tm, gc, warnings}], fragments: [{fragment, doc, name, reverse, length, new_length, left_arm, right_arm, primers: {forward: {oligo, length, tail, bind, tm_bind, tm_full, gc}, reverse: {\u{2026}}}}], conditions, notices, docs?}, 1-based. The fragments are the documents in the order given (linear molecules), `reverse` uses the reverse complement of one; `circular` (the default) joins the last to the first. Each junction gets an overlap of `overlap` bases (15 to 80, 30 by default), taken half from each side (`split: \"half\"`) or all from the upstream fragment's tail (`split: \"left\"`, carried by the downstream fragment). Ends that already share 15 bases or more are reported and nothing is added. An overlap that occurs more than twice is an error, as is one longer than a fragment. `bind` is how many bases of the fragment each tailed primer binds (18 to 30; chosen for a Tm of about 58 \u{b0}C by default). `apply: true` opens one new document per fragment with the arms added and the arms marked as `overlap` features, records each one's history, and returns their ids in `docs`; no open document is changed",
        always,
        overlaps
    )]
}

/// One fragment as the params named it
struct Given {
    doc: DocId,
    reverse: bool,
}

/// The documents and orientations: `docs` (ids or `{doc, reverse}`), or the active document
fn given_of(s: &Session, p: &J) -> Result<Vec<Given>> {
    let Some(v) = p.get("docs").filter(|v| !v.is_null()) else {
        return Ok(vec![Given { doc: s.doc_id(p)?, reverse: false }]);
    };
    let list = v.as_array().ok_or_else(|| bad(CMD, format!("`docs` must be a list of document ids or of {{doc, reverse}}, not {v}")))?;
    if list.is_empty() {
        return Err(bad(CMD, "`docs` must name at least one document"));
    }
    if list.len() > MAX_LIGATE_INPUT {
        return Err(bad(CMD, format!("`docs` names {} documents; at most {MAX_LIGATE_INPUT} can be designed at once", list.len())));
    }
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let (id, reverse) = match entry {
            J::Object(_) => {
                if entry.get("doc").filter(|v| !v.is_null()).is_none() {
                    return Err(bad(CMD, format!("`docs`: {entry} names no document; give {{doc, reverse?}}")));
                }
                (entry.clone(), flag(CMD, entry, "reverse")?.unwrap_or(false))
            }
            _ => (json!({"doc": entry}), false),
        };
        let doc = s.doc_id(&id).map_err(|e| bad(CMD, format!("`docs`: {}", e.to_string().replace("`doc`", "each entry"))))?;
        out.push(Given { doc, reverse });
    }
    Ok(out)
}

fn split_of(p: &J) -> Result<Split> {
    match text(CMD, p, "split")? {
        None | Some("half") => Ok(Split::Half),
        Some("left") => Ok(Split::Left),
        Some(o) => Err(bad(CMD, format!("`split` must be \"half\" or \"left\", not {o:?}"))),
    }
}

fn params_of(s: &Session, p: &J) -> Result<OverlapParams> {
    // the science refuses an overlap outside the range too; a command that silently took 1 as 15
    // would be a params doc the code does not keep (Ruling S3-R39)
    let overlap = match index(CMD, p, "overlap")? {
        None => bench_bio::DEFAULT_OVERLAP,
        Some(n) if OVERLAP_DESIGN_RANGE.contains(&n) => n,
        Some(n) => {
            return Err(bad(CMD, format!("`overlap` {n} must be {} to {} bases", OVERLAP_DESIGN_RANGE.start(), OVERLAP_DESIGN_RANGE.end())));
        }
    };
    let bind = match index(CMD, p, "bind")? {
        None => None,
        Some(n) if bench_bio::BIND_RANGE.contains(&n) => Some(n),
        Some(n) => {
            return Err(bad(CMD, format!("`bind` {n} must be {} to {} bases", bench_bio::BIND_RANGE.start(), bench_bio::BIND_RANGE.end())));
        }
    };
    Ok(OverlapParams { overlap, circular: flag(CMD, p, "circular")?.unwrap_or(true), split: split_of(p)?, conditions: s.tm_conditions.clone(), bind })
}

/// The fragments as the science takes them. A circular document is not a fragment: it has no ends to
/// join, so there is nothing to design an overlap onto.
fn inputs_of(s: &Session, given: &[Given]) -> Result<Vec<OverlapInput>> {
    let mut out = Vec::with_capacity(given.len());
    for (i, g) in given.iter().enumerate() {
        let rec = s.get(g.doc).map(|d| &d.record).ok_or_else(|| bad(CMD, format!("no document {} is open", g.doc.0)))?;
        if rec.topology == Topology::Circular {
            return Err(bad(
                CMD,
                format!(
                    "fragment {} ({}) is circular, and a circle has no ends to join; cut it first (digest.run opens one fragment as a document)",
                    shown(i),
                    rec.name
                ),
            ));
        }
        out.push(OverlapInput { name: rec.name.clone(), seq: rec.seq.clone(), reverse: g.reverse });
    }
    Ok(out)
}

fn bases_str(v: &[u8]) -> String {
    String::from_utf8_lossy(v).into_owned()
}

/// Where a junction's bases come from, in words
fn source_said(j: &OverlapJunction) -> String {
    let (up, down) = (shown(j.up), shown(j.down));
    if j.existing {
        return format!("already shared: the last {} bases of fragment {up} are the first {} of fragment {down}", j.from_up, j.from_up);
    }
    match (j.from_up, j.from_down) {
        (a, 0) => format!("the last {a} bases of fragment {up}, added to the start of fragment {down}"),
        (0, b) => format!("the first {b} bases of fragment {down}, added to the end of fragment {up}"),
        (a, b) => format!(
            "the last {a} bases of fragment {up} (added to the start of fragment {down}) and the first {b} bases of fragment {down} (added to the end of fragment {up})"
        ),
    }
}

fn junction_json(i: usize, j: &OverlapJunction) -> J {
    json!({
        "junction": shown(i),
        "up": shown(j.up),
        "down": shown(j.down),
        "bases": bases_str(&j.bases),
        "length": j.bases.len(),
        "existing": j.existing,
        "from_up": j.from_up,
        "from_down": j.from_down,
        "source": source_said(j),
        "tm": j.tm.map(round1),
        "gc": round1(j.gc),
        "warnings": j.warnings,
    })
}

fn primer_json(t: &TailedPrimer) -> J {
    json!({
        "oligo": bases_str(&t.oligo),
        "length": t.oligo.len(),
        "tail": bases_str(&t.tail),
        "tail_length": t.tail.len(),
        "bind": bases_str(&t.bind),
        "bind_length": t.bind.len(),
        "tm_bind": t.tm_bind.map(round1),
        "tm_full": t.tm_full.map(round1),
        "gc": round1(t.gc),
    })
}

fn overlaps(s: &mut Session, p: &J) -> Result<J> {
    // the documents first: a command that names one that is not open says so before anything else
    let given = given_of(s, p)?;
    let params = params_of(s, p)?;
    let apply = flag(CMD, p, "apply")?.unwrap_or(false);
    let inputs = inputs_of(s, &given)?;
    let plan = design_overlaps(&inputs, &params).map_err(|e| bio_err(CMD, e))?;

    let mut conditions = conditions_json(s);
    conditions["model"] = json!(TM_MODEL);
    conditions["said"] = json!(conditions_said(&params.conditions));
    let fragments: Vec<J> = plan
        .fragments
        .iter()
        .enumerate()
        .map(|(i, f)| {
            json!({
                "fragment": shown(i),
                "doc": given.get(i).map(|g| g.doc.0),
                "name": inputs.get(i).map(|x| x.name.clone()),
                "reverse": given.get(i).is_some_and(|g| g.reverse),
                "length": inputs.get(i).map(|x| x.seq.len()),
                "new_length": f.seq.len(),
                "left_arm": bases_str(&f.left),
                "right_arm": bases_str(&f.right),
                "primers": {"forward": primer_json(&f.forward), "reverse": primer_json(&f.reverse)},
            })
        })
        .collect();
    let mut out = json!({
        "overlap": params.overlap,
        "split": params.split.word(),
        "circular": params.circular,
        "junctions": plan.junctions.iter().enumerate().map(|(i, j)| junction_json(i, j)).collect::<Vec<_>>(),
        "fragments": fragments,
        "conditions": conditions,
        "notices": plan.notices,
    });
    for notice in &plan.notices {
        s.log(format!("{CMD}: {notice}"));
    }
    for j in &plan.junctions {
        for w in &j.warnings {
            s.log(format!("{}{CMD}: junction fragment {} to {}: {w}", crate::WARNING_PREFIX, shown(j.up), shown(j.down)));
        }
    }
    if apply {
        let (docs, warnings) = apply_arms(s, &given, &inputs, &plan, &params)?;
        out["docs"] = json!(docs);
        out["warnings"] = J::Array(warnings);
    }
    Ok(out)
}

/// One new document per fragment, with the arms added. Nothing already open is touched: a refusal
/// part way through leaves the documents it made, so each one is built completely before it is
/// added.
fn apply_arms(s: &mut Session, given: &[Given], inputs: &[OverlapInput], plan: &OverlapPlan, params: &OverlapParams) -> Result<(Vec<u32>, Vec<J>)> {
    let mut built: Vec<(Record, String)> = Vec::new();
    let mut warnings: Vec<J> = Vec::new();
    for (i, design) in plan.fragments.iter().enumerate() {
        let (Some(g), Some(input)) = (given.get(i), inputs.get(i)) else { continue };
        let parent = s.get(g.doc).map(|d| d.record.clone()).ok_or_else(|| bad(CMD, format!("no document {} is open", g.doc.0)))?;
        let mut rec = parent.clone();
        let mut said: Vec<J> = Vec::new();
        if g.reverse {
            // the whole sequence, which `reverse_complement` never refuses
            for w in bench_core::edit::reverse_complement(&mut rec, None).map_err(|e| bad(CMD, e.to_string()))? {
                said.push(warning_json(&w));
            }
        }
        // the right arm first, so the left one does not move it
        let at = rec.seq.len();
        for (where_, arm) in [(at, &design.right), (0, &design.left)] {
            if arm.is_empty() {
                continue;
            }
            for w in bench_core::edit::insert(&mut rec, where_, arm).map_err(|e| bad(CMD, e.to_string()))? {
                said.push(warning_json(&w));
            }
        }
        if rec.seq != design.seq {
            return Err(bad(CMD, format!("the arms could not be added to {}: the result is not the sequence the design computed", input.name)));
        }
        rec.topology = Topology::Linear;
        rec.name = short(&format!("{}+arms", input.name));
        // the arms, named, where they are cheap to mark: the two ends of the new sequence
        for (from, len) in [(0, design.left.len()), (design.seq.len().saturating_sub(design.right.len()), design.right.len())] {
            if len == 0 {
                continue;
            }
            let r = Range { start: from, end: from.saturating_add(len) };
            let mut f =
                Feature { kind: "misc_feature".to_string(), location: location(r, design.seq.len(), Strand::Forward, (false, false)), qualifiers: Vec::new() };
            set_name(&mut f, OVERLAP_FEATURE);
            rec.features.push(f);
        }
        write_history(s, g.doc, &parent, input, design, params, &mut rec)?;
        warnings.extend(said);
        built.push((rec, input.name.clone()));
    }
    let mut docs = Vec::with_capacity(built.len());
    for (rec, parent_name) in built {
        let (name, length) = (rec.name.clone(), rec.seq.len());
        let id = s.add(rec, Format::GenBank)?;
        if let Some(d) = s.get_mut(id) {
            d.dirty = true;
        }
        s.log(format!("{name}: {length} bp with Gibson arms from {parent_name}, document {}", id.0));
        docs.push(id.0);
    }
    Ok((docs, warnings))
}

/// The new document's history: the parent's own steps, then the one step that says what was added
/// and which document it came from.
fn write_history(
    s: &Session,
    doc: DocId,
    parent: &Record,
    input: &OverlapInput,
    design: &bench_bio::FragmentDesign,
    params: &OverlapParams,
    rec: &mut Record,
) -> Result<()> {
    let mut history = History::default();
    let steps = s.get(doc).map(|d| History::of_record(&d.record)).unwrap_or_default();
    let fp = bench_bio::fingerprint(&parent.seq, parent.topology);
    let before = history.steps.len();
    history.adopt(&fp, &steps);
    let refs: Vec<usize> = history.steps.len().checked_sub(1).filter(|_| history.steps.len() > before).into_iter().collect();
    let key = |k: &str, v: String| (k.to_string(), v);
    let mut keys = vec![
        key(PARENT, short(&input.name)),
        key(FP, fp.clone()),
        key("method", "gibson".to_string()),
        key("overlap", params.overlap.to_string()),
        key("split", params.split.word().to_string()),
    ];
    // the two arms as lengths, never as bases: a step line is never wrapped (§3.6) and a designed
    // overlap is up to 80 bases, so writing them out would refuse to record an ordinary design.
    // The bases themselves are in the new document, marked as `overlap` features.
    keys.push(key("arms", format!("{}+{}", design.left.len(), design.right.len())));
    if input.reverse {
        keys.push(key("reversed", "yes".to_string()));
    }
    keys.push(key("len", design.seq.len().to_string()));
    history.push(Step { kind: StepKind::Overlaps, keys, refs });
    history.write_to(rec).map_err(|e| bio_err(CMD, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_junction_says_where_its_bases_come_from() {
        let j = |existing, from_up, from_down| OverlapJunction {
            up: 0,
            down: 1,
            bases: b"ACGT".to_vec(),
            existing,
            from_up,
            from_down,
            tm: None,
            gc: 50.0,
            warnings: Vec::new(),
        };
        assert!(source_said(&j(true, 20, 0)).starts_with("already shared"));
        assert!(source_said(&j(false, 30, 0)).contains("the last 30 bases of fragment 1"));
        assert!(source_said(&j(false, 15, 15)).contains("the first 15 bases of fragment 2"));
    }
}

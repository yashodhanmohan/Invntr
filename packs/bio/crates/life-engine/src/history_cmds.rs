//! The construct history a document carries (S3 spec §3.6, §3.8): the steps that made it, and
//! whether the parents those steps name are still the records they were made from.
//!
//! This module also owns the one place a fragment's **ends** are written down and read back. A
//! fragment opened as a document (`digest.run`) is an ordinary linear record — `Record` gains no
//! field and no file format needs new handling — so its two sticky ends live in the `ends` key of
//! the digest step that made it (`ends="5:AATT,5:AGCT"`). `clone.plan` reads them back, which is
//! what stops a sticky end being mistaken for a blunt one.
//!
//! A **linear construct** has two sticky ends of its own, and they are written the same way on the
//! step that joined it, under `outer` (`ends` is taken there by the bases its junctions held
//! together, which say nothing about its edges). A circle has no outer ends and records none.
//!
//! **Only the last step counts.** A construct's history holds the digest steps of its parts, and
//! those describe the parts, not the construct; a document whose last step is not the digest that
//! made it has no recorded ends and is blunt where nobody cut it. An edit appends a step, so
//! editing a fragment loses its recorded ends too — which is the safe direction, because an edit
//! at the very end can change the overhang.

use bench_bio::{End, EndKind, History, Step, StepKind, fingerprint};
use bench_core::Record;
use serde_json::{Value as J, json};

use crate::args::shown;
use crate::commands::{CommandSpec, always};
use crate::{Result, Session, cmd};

/// The key a digest step records a fragment's two ends in
pub(crate) const ENDS: &str = "ends";
/// The key a joining step records the construct's **own** two outer ends in. It is not `ENDS`:
/// that key is taken on a joining step by the bases the junctions held together, which describe
/// the inside of the molecule and not its edges.
pub(crate) const OUTER: &str = "outer";
/// The key that names the record a step was made from
pub(crate) const PARENT: &str = "parent";
/// The key that holds that record's [`fingerprint`]
pub(crate) const FP: &str = "fp";
/// The key a step holding a line nobody could read keeps that line in
const RAW: &str = "raw";

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "history.list",
            "Construct history",
            [],
            None,
            "{doc?} → {steps: [{step, kind, text, refs}]}: how this construct was made, oldest first. step and refs are 1-based step numbers; refs are the earlier steps this one used. A file LifeCraft did not make has no steps",
            always,
            list
        ),
        cmd!(
            "history.check",
            "Check construct parents",
            [],
            None,
            "{doc?} → {parents: [{record, fingerprint, matches, open}]}: every parent the history names, whether a document of that name is open (`open`) and whether it still has that fingerprint (`matches`). The parent is looked for by name, and never among the bases of the document being checked. The fingerprint ignores where a plasmid's origin is and which way round it reads, so only changed bases make `matches` false",
            always,
            check
        ),
    ]
}

/// What a step says under `key`
pub(crate) fn key_of<'a>(step: &'a Step, key: &str) -> Option<&'a str> {
    step.keys.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The two ends of a fragment as a digest step records them: `5:AATT,5:AGCT`, with `blunt` for an
/// end nothing sticks out of. The bases are the single-stranded ones read along the top strand,
/// which is the reading `End::bases` holds and `ends_fit` compares, so what is written is what a
/// later ligation needs.
pub(crate) fn written_ends(left: &End, right: &End) -> String {
    format!("{},{}", one_end(left), one_end(right))
}

fn one_end(end: &End) -> String {
    let mark = match end.kind {
        EndKind::Blunt => return "blunt".to_string(),
        EndKind::FivePrime => '5',
        EndKind::ThreePrime => '3',
    };
    format!("{mark}:{}", String::from_utf8_lossy(&end.bases))
}

/// The value of the `ends` key on the edit step that says nobody knows the ends any more
pub(crate) const UNKNOWN: &str = "unknown";

/// What a document's history says about the ends of the molecule it is
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ends {
    /// Nobody wrote them down. §3.8: such a document is blunt where it was never cut.
    Unrecorded,
    /// They were written down once and then an edit changed the bases, so nobody knows them any
    /// more. Not the same as blunt: a sticky end taken as blunt still joins other blunt ends, so it
    /// would build a construct the bench cannot make, and §2 calls that an anti-goal. Clone input
    /// in this state is refused, and a refusal is recoverable.
    Unknown,
    Known(End, End),
}

/// What this document's history says about its own two ends.
///
/// The lookup walks back from the last step: the digest that made this document records them, and
/// an **edit that changed no bases** — adding a label, changing the topology — is walked past,
/// because annotating a part cannot have moved its overhangs. An edit that did change bases carries
/// `ends=unknown`, which stops the walk. A value nobody can read is [`Ends::Unrecorded`]: the
/// history parser never fails hard, and a hand-edited key must not become a guess about a molecule.
pub(crate) fn recorded_ends(rec: &Record) -> Ends {
    for step in History::of_record(rec).steps.iter().rev() {
        match step.kind {
            StepKind::Edit => {
                if key_of(step, ENDS) == Some(UNKNOWN) {
                    return Ends::Unknown;
                }
            }
            // a read checked against the molecule says nothing about its ends
            StepKind::Verify => {}
            StepKind::Digest => return two_ends(key_of(step, ENDS)),
            // a linear construct really has two sticky ends, and they are the assembly's outer
            // ones. Writing them down is what stops the next clone taking them as blunt.
            StepKind::Ligate | StepKind::Gibson | StepKind::GoldenGate => return two_ends(key_of(step, OUTER)),
            _ => return Ends::Unrecorded,
        }
    }
    Ends::Unrecorded
}

/// `5:AATT,3:GGTT` as the two ends it names, and [`Ends::Unrecorded`] for anything else
fn two_ends(text: Option<&str>) -> Ends {
    match text.and_then(|t| t.split_once(',')).and_then(|(l, r)| Some((read_end(l)?, read_end(r)?))) {
        Some((left, right)) => Ends::Known(left, right),
        None => Ends::Unrecorded,
    }
}

fn read_end(text: &str) -> Option<End> {
    if text == "blunt" {
        return Some(End::blunt());
    }
    let (mark, bases) = text.split_once(':')?;
    let kind = match mark {
        "5" => EndKind::FivePrime,
        "3" => EndKind::ThreePrime,
        _ => return None,
    };
    if bases.is_empty() || !bases.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some(End { kind, bases: bases.as_bytes().to_vec(), cut: true })
}

/// A value short enough that a step line cannot outgrow what a GenBank header line may hold
/// (`History::write_to` refuses a long line rather than wrapping it, §3.6)
pub(crate) fn short(text: &str) -> String {
    const MAX: usize = 40;
    if text.chars().count() <= MAX {
        return text.to_string();
    }
    let kept: String = text.chars().take(MAX).collect();
    format!("{kept}…")
}

/// Whether `name` is the record a step's `parent` key names. [`short`] cuts a long name with an
/// ellipsis, so a truncated parent matches by its beginning.
pub(crate) fn same_record(parent: &str, name: &str) -> bool {
    match parent.strip_suffix('\u{2026}') {
        Some(start) => !start.is_empty() && name.starts_with(start),
        None => name == parent,
    }
}

fn list(s: &mut Session, p: &J) -> Result<J> {
    let rec = &s.doc(p)?.record;
    let steps = History::of_record(rec).steps;
    let rows: Vec<J> = steps
        .iter()
        .enumerate()
        .map(|(i, step)| {
            // a reference to this step or to a later one is one nobody could follow, exactly as
            // the block's own renderer treats it
            let refs: Vec<usize> = step.refs.iter().filter(|&&r| r < i).map(|&r| shown(r)).collect();
            json!({"step": shown(i), "kind": step.kind.word(), "text": text_of(step), "refs": refs})
        })
        .collect();
    Ok(json!({"steps": rows}))
}

/// A step as one line a person can read: its keys, or the line itself when nobody could read it
fn text_of(step: &Step) -> String {
    if let Some(count) = step.dropped_count() {
        return format!("{count} earlier steps dropped");
    }
    if let Some(raw) = key_of(step, RAW).filter(|_| step.kind == StepKind::Unknown) {
        return raw.to_string();
    }
    step.keys.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")
}

/// Which open documents could be the parent a step names, and whether one of them still holds the
/// fingerprint it was made from.
///
/// A parent is looked for **by name**, not among every open fingerprint. A construct made by
/// cutting a circle once and religating it is a rotation of its parent, and [`fingerprint`] ignores
/// where a circle's origin is and which way round it reads, so a construct compared against the
/// whole session satisfies its own parent's fingerprint and `matches` would stay true however the
/// parent was edited. The document being checked is left out of the candidates for the same reason:
/// it carries its parent's name when nobody renamed it.
fn check(s: &mut Session, p: &J) -> Result<J> {
    let me = s.doc(p)?.id;
    let steps = History::of_record(&s.doc(p)?.record).steps;
    let others: Vec<(&str, String)> =
        s.docs.iter().filter(|d| d.id != me).map(|d| (d.record.name.as_str(), fingerprint(&d.record.seq, d.record.topology))).collect();
    let mut parents: Vec<J> = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    for step in &steps {
        let Some(fp) = key_of(step, FP) else { continue };
        let record = key_of(step, PARENT).unwrap_or_default();
        let key = (record.to_string(), fp.to_string());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let named: Vec<&String> = others.iter().filter(|(name, _)| same_record(record, name)).map(|(_, held)| held).collect();
        // `open` so that a caller can tell "the parent changed" from "the parent is not open",
        // which are a warning and nothing at all, without working it out from the session again
        parents.push(json!({"record": record, "fingerprint": fp, "matches": named.iter().any(|held| held.as_str() == fp), "open": !named.is_empty()}));
    }
    Ok(json!({"parents": parents}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_end_survives_being_written_down_and_read_back() {
        let sticky = End { kind: EndKind::FivePrime, bases: b"AATT".to_vec(), cut: true };
        let three = End { kind: EndKind::ThreePrime, bases: b"GGTT".to_vec(), cut: true };
        assert_eq!(written_ends(&sticky, &three), "5:AATT,3:GGTT");
        assert_eq!(written_ends(&End::blunt(), &sticky), "blunt,5:AATT");
        for (left, right) in [(&sticky, &three), (&End::blunt(), &sticky), (&three, &End::blunt())] {
            let text = written_ends(left, right);
            let (l, r) = text.split_once(',').unwrap_or_default();
            assert_eq!((read_end(l).as_ref(), read_end(r).as_ref()), (Some(left), Some(right)), "{text}");
        }
    }

    #[test]
    fn a_truncated_parent_name_still_names_its_document() {
        assert!(same_record("pUC19", "pUC19"));
        assert!(!same_record("pUC19", "pUC18"));
        assert!(same_record("a very long name that was cut\u{2026}", "a very long name that was cut here"));
        assert!(!same_record("\u{2026}", "anything"), "an ellipsis alone names nothing");
    }

    #[test]
    fn a_recorded_read_does_not_hide_a_fragments_ends() {
        let mut rec = Record::default();
        let mut h = History::default();
        let key = |k: &str, v: &str| (k.to_string(), v.to_string());
        h.push(Step { kind: StepKind::Digest, keys: vec![key(ENDS, "5:AATT,5:AGCT")], refs: Vec::new() });
        h.push(Step { kind: StepKind::Verify, keys: vec![key("read", "r.ab1"), key("diffs", "0")], refs: Vec::new() });
        h.write_to(&mut rec).unwrap();
        let sticky = |b: &[u8]| End { kind: EndKind::FivePrime, bases: b.to_vec(), cut: true };
        assert_eq!(recorded_ends(&rec), Ends::Known(sticky(b"AATT"), sticky(b"AGCT")));
        // and it reads back as a verify step, not an unknown one
        assert_eq!(History::of_record(&rec).steps[1].kind, StepKind::Verify);
    }

    #[test]
    fn an_ends_value_nobody_can_read_is_no_ends_at_all() {
        for text in ["", "5", "5:", "7:AATT", "5:AA TT", "5:AATT,", "BLUNT"] {
            assert!(read_end(text).is_none(), "{text:?}");
        }
    }
}

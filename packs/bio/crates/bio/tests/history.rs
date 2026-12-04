//! Construct history: the record of how a construct was made (S3 spec §3.6).
//!
//! The GenBank round trip — write the block, read the file back, parse it again — needs the
//! GenBank writer, so it lives in `crates/formats/tests/history_roundtrip.rs` (bio may not depend
//! on formats, Ruling R14).

use bench_bio::{BioError, HISTORY_HEADER, History, MAX_HISTORY_BYTES, MAX_LINE, MAX_STEPS, Step, StepKind, fingerprint, revcomp};
use bench_core::{Header, Record, Topology};

fn seq_of(len: usize) -> Vec<u8> {
    // a repeatable pseudo-random sequence, so a rotation is not also a shift of a repeat
    let bases = b"ACGT";
    let mut x: u32 = 12345;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            bases[(x >> 16) as usize % 4]
        })
        .collect()
}

fn rotate(seq: &[u8], by: usize) -> Vec<u8> {
    let by = by % seq.len().max(1);
    [&seq[by..], &seq[..by]].concat()
}

fn step(kind: StepKind, keys: &[(&str, &str)], refs: &[usize]) -> Step {
    Step { kind, keys: keys.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(), refs: refs.to_vec() }
}

fn record(seq: &[u8]) -> Record {
    Record { name: "t".into(), topology: Topology::Circular, seq: seq.to_vec(), features: Vec::new(), header: Header::default() }
}

#[test]
fn a_rotation_does_not_change_the_fingerprint() {
    let seq = seq_of(300);
    let fp = fingerprint(&seq, Topology::Circular);
    assert_eq!(fp.len(), 8, "a fingerprint is 8 hex digits");
    assert!(fp.bytes().all(|b| b.is_ascii_hexdigit()), "{fp} is not hex");
    assert_eq!(fingerprint(&rotate(&seq, 100), Topology::Circular), fp, "a rotation changed it");
    assert_eq!(fingerprint(&revcomp(&seq), Topology::Circular), fp, "the reverse complement changed it");
    assert_eq!(fingerprint(&rotate(&revcomp(&seq), 211), Topology::Circular), fp, "a rotated reverse complement changed it");
    let mut changed = seq.clone();
    changed[7] = if changed[7] == b'A' { b'C' } else { b'A' };
    assert_ne!(fingerprint(&changed, Topology::Circular), fp, "one changed base did not change it");
    assert_eq!(fingerprint(&seq.to_ascii_lowercase(), Topology::Circular), fp, "case changed it");
}

#[test]
fn a_linear_rotation_does_change_it() {
    let seq = seq_of(300);
    let fp = fingerprint(&seq, Topology::Linear);
    assert_ne!(fingerprint(&rotate(&seq, 100), Topology::Linear), fp);
}

#[test]
fn the_smallest_rotation_matches_a_brute_force_search() {
    // the fingerprint of a circle is the hash of the smallest rotation; a periodic sequence is
    // where a rotation algorithm goes wrong, so compare with every rotation spelled out
    fn brute(seq: &[u8]) -> String {
        let mut best: Option<Vec<u8>> = None;
        for i in 0..seq.len() {
            let rot = rotate(seq, i);
            let rc = rotate(&revcomp(seq), i);
            for cand in [rot, rc] {
                if best.as_ref().is_none_or(|b| &cand < b) {
                    best = Some(cand);
                }
            }
        }
        fingerprint(&best.unwrap_or_default(), Topology::Linear)
    }
    let mut cases: Vec<Vec<u8>> =
        ["A", "AA", "AAAA", "ACAC", "AAAC", "ACAAC", "CAAAC", "GATC", "TTTTTTA", "AAAAAAAAAG", "ACGTACGTACGT"].iter().map(|s| s.as_bytes().to_vec()).collect();
    let mut x: u32 = 7;
    for n in 1..=50usize {
        let bases = b"ACGT";
        cases.push(
            (0..n)
                .map(|_| {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    bases[(x >> 16) as usize % 2 + if n % 3 == 0 { 0 } else { 1 }]
                })
                .collect(),
        );
    }
    for case in cases {
        let shown = String::from_utf8_lossy(&case).to_string();
        assert_eq!(fingerprint(&case, Topology::Circular), brute(&case), "{shown}");
        for i in 0..case.len() {
            assert_eq!(fingerprint(&rotate(&case, i), Topology::Circular), brute(&case), "{shown} rotated by {i}");
        }
    }
}

#[test]
fn adopt_renumbers_references() {
    let mut parent = History::default();
    parent.push(step(StepKind::Digest, &[("parent", "pUC19"), ("fragment", "2")], &[]));
    parent.push(step(StepKind::Ligate, &[("ends", "AATT")], &[0]));

    let mut child = History::default();
    child.push(step(StepKind::Pcr, &[("parent", "pBR322")], &[]));
    child.adopt("2c26b46b", &parent);
    child.push(step(StepKind::Gibson, &[("len", "4000")], &[0, 2]));

    assert_eq!(child.steps.len(), 4);
    assert_eq!(child.steps[1].kind, StepKind::Digest);
    assert_eq!(child.steps[2].kind, StepKind::Ligate);
    // the parent's "step 1" still points at the digest, now the child's step 2
    assert_eq!(child.steps[2].refs, vec![1]);

    // and it says so in the block, and reads back the same
    let mut rec = record(b"ACGT");
    child.write_to(&mut rec).unwrap();
    let text = rec.header.block("COMMENT").unwrap();
    assert!(text.contains("3 ligate ends=\"AATT\" parts=\"step 2\""), "{text}");
    // the first copied step says which parent the run came from
    assert!(text.contains("2 digest parent=\"pUC19\" fragment=2 from=\"2c26b46b\""), "{text}");
    assert_eq!(History::of_record(&rec).steps, child.steps);
}

#[test]
fn adopt_copies_a_parent_once() {
    let mut parent = History::default();
    parent.push(step(StepKind::Digest, &[("parent", "pUC19"), ("fragment", "1")], &[]));
    parent.push(step(StepKind::Digest, &[("parent", "pUC19"), ("fragment", "2")], &[0]));

    // the child already has a step of its own, so the parent's steps land at index 1 and their
    // references are renumbered: the copy has to be recognised all the same
    let mut child = History::default();
    child.push(step(StepKind::Pcr, &[("parent", "pBR322")], &[]));
    child.adopt("2c26b46b", &parent);
    child.adopt("2c26b46b", &parent);
    assert_eq!(child.steps.len(), 3, "the same parent was copied twice");
    assert_eq!(child.steps[2].refs, vec![1]);

    // it reads back from a file knowing the same, so a second fragment of the same parent adopted
    // after a save and reopen still brings nothing new in
    let mut rec = record(b"ACGT");
    child.write_to(&mut rec).unwrap();
    let mut reopened = History::of_record(&rec);
    reopened.adopt("2c26b46b", &parent);
    assert_eq!(reopened.steps, child.steps, "a reopened history forgot its parent");

    // a different parent with the very same steps is a different parent
    let mut twin = History::default();
    twin.push(step(StepKind::Digest, &[("parent", "pUC19"), ("fragment", "1")], &[]));
    twin.push(step(StepKind::Digest, &[("parent", "pUC19"), ("fragment", "2")], &[0]));
    child.adopt("9f86d081", &twin);
    assert_eq!(child.steps.len(), 5, "a parent with the same history was taken for the first one");

    // nobody fingerprinted these, so they are not known to be the same parent
    let mut unknown = History::default();
    unknown.adopt("", &parent);
    unknown.adopt("", &parent);
    assert_eq!(unknown.steps.len(), 4, "an empty fingerprint matched");
    assert!(unknown.steps.iter().all(|s| s.keys.iter().all(|(k, _)| k != "from")), "an empty fingerprint was written");
}

#[test]
fn adopting_a_constructs_history_keeps_the_grandparents_tag() {
    // the ordinary cloning case: a construct built from a construct. The parent already carries
    // its own parent's tag on its first step, and overwriting it would let the grandparent's run
    // be copied in a second time.
    let mut grandparent = History::default();
    grandparent.push(step(StepKind::Digest, &[("parent", "pUC19")], &[]));

    let mut parent = History::default();
    parent.adopt("2c26b46b", &grandparent);
    parent.push(step(StepKind::Ligate, &[("ends", "AATT")], &[0]));

    let mut child = History::default();
    child.adopt("9f86d081", &parent);
    let tags: Vec<&str> = child.steps.iter().flat_map(|s| s.keys.iter().filter(|(k, _)| k == "from").map(|(_, v)| v.as_str())).collect();
    assert_eq!(tags, vec!["2c26b46b", "9f86d081"], "a tag was overwritten: {:#?}", child.steps);

    // so both parents are known, and neither run comes in twice
    let before = child.steps.len();
    child.adopt("9f86d081", &parent);
    child.adopt("2c26b46b", &grandparent);
    assert_eq!(child.steps.len(), before, "a run was copied in again: {:#?}", child.steps);
}

#[test]
fn an_unreadable_line_is_kept() {
    let mut rec = record(b"ACGT");
    rec.header.blocks.push(("COMMENT".to_string(), format!("{HISTORY_HEADER}\n1 pcr parent=\"x\"\n3 ???\n2 ligate what=\"a\"b\"")));
    let read = History::of_record(&rec);
    assert_eq!(read.steps.len(), 3);
    assert_eq!(read.steps[0].kind, StepKind::Pcr);
    assert_eq!(read.steps[1].kind, StepKind::Unknown);
    assert_eq!(read.steps[1].keys, vec![("raw".to_string(), "3 ???".to_string())]);
    assert_eq!(read.steps[2].kind, StepKind::Unknown, "a stray quote is kept, not read");
    assert!(read.steps[2].keys[0].1.contains("what="), "{:?}", read.steps[2].keys);

    // a line nobody can write is an error, never a wrap
    let mut long = History::default();
    long.push(step(StepKind::Pcr, &[("parent", &"x".repeat(300))], &[]));
    let mut rec = record(b"ACGT");
    match long.write_to(&mut rec) {
        Err(BioError::HistoryLineTooLong { len, max }) => {
            assert!(len > MAX_LINE, "{len} is not over the limit");
            assert_eq!(max, MAX_LINE);
        }
        other => panic!("expected HistoryLineTooLong, got {other:?}"),
    }
    assert!(rec.header.blocks.is_empty(), "a failed write left a block behind");

    // 600 steps cap at MAX_STEPS, the oldest replaced by one dropped-count line
    let mut many = History::default();
    for i in 0..600 {
        many.push(step(StepKind::Edit, &[("at", &i.to_string())], &[]));
    }
    assert_eq!(many.steps.len(), MAX_STEPS);
    assert_eq!(many.steps[0].dropped_count(), Some(101), "the dropped count is wrong");
    assert_eq!(many.steps.iter().filter(|s| s.dropped_count().is_some()).count(), 1);
    assert_eq!(many.steps[1].keys[0].1, "101", "the wrong steps were dropped");
    let mut rec = record(b"ACGT");
    many.write_to(&mut rec).unwrap();
    let text = rec.header.block("COMMENT").unwrap();
    assert!(text.contains("… 101 earlier steps dropped"), "{}", &text[..120.min(text.len())]);
}

#[test]
fn a_capped_history_survives_save_and_reopen() {
    let mut many = History::default();
    for i in 0..600 {
        many.push(step(StepKind::Edit, &[("at", &i.to_string())], &[]));
    }
    let mut rec = record(b"ACGT");
    many.write_to(&mut rec).unwrap();
    let mut again = History::of_record(&rec);
    assert_eq!(again.steps, many.steps, "a capped history did not read back");
    again.push(step(StepKind::Edit, &[("at", "999")], &[]));
    assert_eq!(again.steps.len(), MAX_STEPS);
    assert_eq!(again.steps.iter().filter(|s| s.dropped_count().is_some()).count(), 1, "a second dropped-count line");
    assert_eq!(again.steps[0].dropped_count(), Some(102));
}

#[test]
fn a_long_history_caps_on_bytes_before_steps() {
    // 500 lines of 190 characters would be 100 KiB of block, so the byte cap bites first
    let mut h = History::default();
    for i in 0..MAX_STEPS {
        h.push(step(StepKind::Digest, &[("parent", &format!("{i}{}", "p".repeat(150)))], &[]));
    }
    assert!(h.steps.len() < MAX_STEPS, "the byte cap did not bite: {} steps", h.steps.len());
    assert!(h.steps[0].dropped_count().is_some(), "no dropped-count line");
    let mut rec = record(b"ACGT");
    h.write_to(&mut rec).unwrap();
    let block = rec.header.block("COMMENT").unwrap();
    assert!(block.len() <= MAX_HISTORY_BYTES, "the block is {} bytes", block.len());
    assert_eq!(History::of_record(&rec).steps, h.steps);
}

#[test]
fn adopting_a_capped_parent_keeps_its_dropped_count() {
    let mut parent = History::default();
    for i in 0..600 {
        parent.push(step(StepKind::Edit, &[("at", &i.to_string())], &[]));
    }
    assert_eq!(parent.steps[0].dropped_count(), Some(101));

    let mut child = History::default();
    child.push(step(StepKind::Pcr, &[("parent", "pBR322")], &[]));
    child.adopt("2c26b46b", &parent);

    assert_eq!(child.steps.len(), MAX_STEPS);
    let markers: Vec<usize> = child.steps.iter().filter_map(Step::dropped_count).collect();
    // the child's own step and the parent's 101: a count that said 1 or 2 would be a lie
    assert_eq!(markers, vec![102], "the parent's dropped count was lost");
    assert!(child.steps[1..].iter().all(|s| s.dropped_count().is_none()), "a second dropped-count step");
    let mut rec = record(b"ACGT");
    child.write_to(&mut rec).unwrap();
    assert_eq!(History::of_record(&rec).steps, child.steps);

    // a parent that kept nothing but its count has no step to copy, and the count still arrives
    let lost = History { steps: vec![Step::dropped(7)] };
    let mut heir = History::default();
    heir.push(step(StepKind::Pcr, &[("parent", "pBR322")], &[]));
    heir.push(step(StepKind::Ligate, &[("len", "40")], &[0]));
    heir.adopt("9f86d081", &lost);
    assert_eq!(heir.steps.len(), 3);
    assert_eq!(heir.steps[0].dropped_count(), Some(7));
    assert_eq!(heir.steps[2].refs, vec![1], "a reference was not renumbered");
    assert_eq!(heir.steps[1].kind, StepKind::Pcr, "a step was lost to make room for the count");
}

#[test]
fn write_then_read_is_the_same_history() {
    let mut h = History::default();
    h.push(step(StepKind::Pcr, &[("parent", "pBR322"), ("fp", "9f86d081"), ("region", "86..1276"), ("fwd", "tetF"), ("rev", "tetR")], &[]));
    h.push(step(StepKind::Digest, &[("parent", "pUC19"), ("fp", "2c26b46b"), ("enzymes", "EcoRI,HindIII"), ("fragment", "2"), ("of", "3")], &[]));
    h.push(step(StepKind::Ligate, &[("ends", "AATT,AGCT"), ("result", "circular"), ("len", "3878")], &[1, 0]));
    h.push(step(StepKind::Gibson, &[("parts", "2")], &[]));
    h.push(step(StepKind::GoldenGate, &[("enzyme", "BsaI"), ("result", "circular")], &[3]));
    h.push(step(StepKind::Edit, &[("at", "1234"), ("kind", "insert"), ("len", "6")], &[]));
    h.push(Step::raw("7 ???"));
    h.push(step(StepKind::Unknown, &[("note", "kept")], &[]));

    let mut rec = record(b"ACGTACGT");
    assert!(!History::has_block(&rec));
    h.write_to(&mut rec).unwrap();
    assert!(History::has_block(&rec));
    let text = rec.header.block("COMMENT").unwrap().to_string();
    assert!(text.starts_with(HISTORY_HEADER), "{text}");
    assert_eq!(History::of_record(&rec).steps, h.steps, "{text}");

    // the worked example of the format in the spec (§3.6), spelled out, with `parts` written last
    // as its prose says
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[1], "1 pcr parent=\"pBR322\" fp=\"9f86d081\" region=86..1276 fwd=\"tetF\" rev=\"tetR\"");
    assert_eq!(lines[2], "2 digest parent=\"pUC19\" fp=\"2c26b46b\" enzymes=\"EcoRI,HindIII\" fragment=2 of=3");
    assert_eq!(lines[3], "3 ligate ends=\"AATT,AGCT\" result=circular len=3878 parts=\"step 2, step 1\"");
    assert_eq!(lines[6], "6 edit at=1234 kind=insert len=6");
    assert_eq!(lines[7], "7 ???");

    // writing again replaces the block it owns and leaves other comments alone
    rec.header.blocks.insert(0, ("COMMENT".to_string(), "Sequence from a depositor.".to_string()));
    h.write_to(&mut rec).unwrap();
    assert_eq!(rec.header.blocks.iter().filter(|(k, _)| k == "COMMENT").count(), 2, "{:?}", rec.header.blocks);
    assert_eq!(History::of_record(&rec).steps, h.steps);
    assert_eq!(rec.header.block("COMMENT"), Some("Sequence from a depositor."), "someone else's comment was taken over");
}

#[test]
fn a_record_without_a_history_block_has_none() {
    let mut rec = record(b"ACGT");
    rec.header.blocks.push(("COMMENT".to_string(), "Just a comment.".to_string()));
    assert!(!History::has_block(&rec));
    assert!(History::of_record(&rec).steps.is_empty());
}

/// A 4.6 Mb circle — the size of the E. coli genome in `tests/corpus-local/NC_000913.gb`, built
/// here because reading GenBank would need `crates/formats` (Ruling R14). Release only:
/// `cargo test -p lifecraft-bio --release --test history -- --ignored`
#[test]
#[ignore = "release performance test"]
fn a_megabase_fingerprint_is_fast() {
    for seq in [seq_of(4_641_652), vec![b'A'; 4_641_652]] {
        let t = std::time::Instant::now();
        let fp = fingerprint(&seq, Topology::Circular);
        let took = t.elapsed();
        assert_eq!(fp.len(), 8);
        assert!(took.as_secs_f64() < 2.0, "a 4.6 Mb fingerprint took {took:?}");
    }
}

/// The longest overhang the enzyme table can leave, and whether it sticks out on the 5′ or the 3′
/// strand. A digest's overhang length is the distance between the two cuts, so this is what the
/// table allows and not a number somebody typed: a new enzyme with a longer overhang moves the
/// budget below rather than a researcher's clone.
fn longest_overhang() -> (usize, char) {
    let mut found = (0usize, '5', String::new());
    for e in bench_bio::enzymes() {
        let span = usize::try_from(e.cut_top.abs_diff(e.cut_bottom)).unwrap_or(0);
        if span > found.0 {
            found = (span, if e.cut_top < e.cut_bottom { '5' } else { '3' }, e.name.clone());
        }
    }
    assert!(found.0 >= 4, "the table leaves no overhang at all: {found:?}");
    (found.0, found.1)
}

#[test]
fn the_longest_joining_step_a_clone_can_write_still_fits_a_line() {
    // `clone.run`'s joining step is the longest line LifeCraft writes: the junction bases or their
    // count, the shape, the length, the construct's own two outer ends, and the references it used
    // written out in full. A line is never wrapped, so this is a budget, not an estimate.
    //
    // The shapes below are the ones a linear restriction product really takes: `p` parts make
    // `p - 1` junctions, listed in full to `clone_cmds::MAX_LISTED_JUNCTIONS` (4) and counted past
    // it, and point at `p` earlier steps, listed to `MAX_STEP_REFS` (8) and counted past that.
    // Every overhang is the longest the enzyme table can leave, because that is what sets the
    // length of both the `ends` list and `outer`. The step numbers are three digits, the worst a
    // capped history can hand it.
    let (overhang, mark) = longest_overhang();
    let bases = "X".repeat(overhang);
    let outer = format!("{mark}:{bases},{mark}:{bases}");
    for parts in 2..=20usize {
        let junctions = parts.saturating_sub(1);
        let ends = if junctions > 4 { format!("{junctions} junctions") } else { vec![bases.clone(); junctions].join(",") };
        let mut keys: Vec<(&str, String)> = vec![("ends", ends), ("result", "linear".into()), ("len", "9999999".into()), ("outer", outer.clone())];
        let refs: Vec<usize> = if parts > 8 {
            keys.push(("used", format!("{parts} earlier steps")));
            Vec::new()
        } else {
            (100..100usize.saturating_add(parts)).collect()
        };
        let borrowed: Vec<(&str, &str)> = keys.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let mut steps: Vec<Step> =
            (0..200).map(|_| step(StepKind::Digest, &[("parent", "a plasmid with quite a long name"), ("fp", "0123abcd")], &[])).collect();
        steps.push(step(StepKind::Ligate, &borrowed, &refs));
        let mut rec = record(&seq_of(400));
        let written = History { steps }.write_to(&mut rec);
        assert!(written.is_ok(), "{parts} parts, {overhang} bp overhangs: {written:?}");
    }
}

#[test]
fn a_gibson_joining_step_with_designed_overlaps_fits_a_line() {
    // The same budget for the shape `clone.overlaps` makes possible: a Gibson overlap is 15 to 80
    // bases, not the nine a restriction overhang is at most, so `clone_cmds` lists them only while
    // the list is under 60 characters (`MAX_JUNCTION_CHARS`) and counts them past that. A Gibson
    // product is always circular, so it records no `outer`; the step numbers are three digits, the
    // worst a capped history can hand it.
    const MAX_JUNCTION_CHARS: usize = 60;
    for (parts, overlap) in [(2usize, 15usize), (2, 30), (2, 80), (3, 15), (3, 30), (3, 80), (9, 80), (20, 80)] {
        let junctions = parts;
        let listed = vec!["X".repeat(overlap); junctions].join(",");
        let overlaps = if junctions > 4 || listed.chars().count() > MAX_JUNCTION_CHARS { format!("{junctions} junctions") } else { listed };
        let mut keys: Vec<(&str, String)> = vec![("overlaps", overlaps), ("result", "circular".into()), ("len", "9999999".into())];
        let refs: Vec<usize> = if parts > 8 {
            keys.push(("used", format!("{parts} earlier steps")));
            Vec::new()
        } else {
            (100..100usize.saturating_add(parts)).collect()
        };
        let borrowed: Vec<(&str, &str)> = keys.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let mut steps: Vec<Step> =
            (0..200).map(|_| step(StepKind::Digest, &[("parent", "a plasmid with quite a long name"), ("fp", "0123abcd")], &[])).collect();
        steps.push(step(StepKind::Gibson, &borrowed, &refs));
        let mut rec = record(&seq_of(400));
        let written = History { steps }.write_to(&mut rec);
        assert!(written.is_ok(), "{parts} parts, {overlap} base overlaps: {written:?}");
    }
}

#[test]
fn the_step_that_adds_gibson_arms_fits_a_line() {
    // `clone.overlaps`' own step: the parent, its fingerprint, the method, the overlap, the split,
    // the two arms **as lengths** and the new length. The arms are never written out as bases for
    // exactly this reason: 80 of them on each side would not fit.
    let long = "a fragment with quite a long name indeed";
    let keys: Vec<(&str, &str)> = vec![
        ("parent", long),
        ("fp", "0123abcd"),
        ("method", "gibson"),
        ("overlap", "80"),
        ("split", "half"),
        ("arms", "80+80"),
        ("reversed", "yes"),
        ("len", "9999999"),
    ];
    let mut steps: Vec<Step> = (0..200).map(|_| step(StepKind::Digest, &[("parent", long), ("fp", "0123abcd")], &[])).collect();
    steps.push(step(StepKind::Overlaps, &keys, &[199]));
    let mut rec = record(&seq_of(400));
    assert!(History { steps }.write_to(&mut rec).is_ok());
}

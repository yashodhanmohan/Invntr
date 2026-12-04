//! `primer.mutagenesis` (SEQ-05) on real records: pBR322 (J01749), phage lambda's 945-base
//! orf-314 (NC_001416, CDS 21029..21973, transl_table 11) and the hand-made circles whose CDSs
//! cross the origin. The mutant is made independently with `seq.replace`, and both primers are
//! searched on it and on the wild type with `find_bindings`.

use std::path::Path;

use bench_life_engine::bio::{self, TmConditions};
use bench_life_engine::core::Topology;
use bench_life_engine::{DocId, Session, execute};
use serde_json::{Value, json};

fn open(file: &str) -> Session {
    let mut s = Session::new();
    let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus").join(file)).unwrap();
    s.open_bytes(file, &bytes).unwrap();
    s
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn err(s: &mut Session, id: &str, p: Value) -> String {
    match execute(s, id, &p) {
        Ok(v) => panic!("{id} {p} succeeded: {v}"),
        Err(e) => e.to_string(),
    }
}

fn mutate(s: &mut Session, p: Value) -> Value {
    run(s, "primer.mutagenesis", p)
}

fn seq_of(s: &Session, doc: u32) -> (Vec<u8>, Topology) {
    let d = s.get(DocId(doc)).unwrap();
    (d.record.seq.to_ascii_uppercase(), d.record.topology)
}

fn active(s: &Session) -> u32 {
    s.active.unwrap().0
}

/// The 1-based feature number of the CDS at `start..end`
fn cds(s: &mut Session, start: u64, end: u64) -> u64 {
    let list = run(s, "feature.list", json!({}));
    list.as_array().unwrap().iter().find(|f| f["type"] == "CDS" && f["start"] == start && f["end"] == end).unwrap_or_else(|| panic!("no CDS {start}..{end}"))["index"]
        .as_u64()
        .unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

/// The wild type and the mutant (the change applied with `seq.replace` in a copy of the session)
fn wt_and_mutant(sess: &Session, r: &Value) -> ((Vec<u8>, Topology), Vec<u8>) {
    let doc = active(sess);
    let wt = seq_of(sess, doc);
    let mut copy = sess.clone();
    let c = &r["change"];
    if c["at"].is_u64() {
        run(&mut copy, "seq.insert", json!({"at": c["at"], "bases": c["new"]}));
    } else {
        run(&mut copy, "seq.replace", json!({"start": c["start"], "end": c["end"], "bases": c["new"]}));
    }
    let (m, _) = seq_of(&copy, doc);
    (wt, m)
}

/// How often `oligo` binds `t` with its whole length (no tail)
fn full_sites(oligo: &str, t: &[u8], topo: Topology) -> usize {
    bio::find_bindings(oligo.as_bytes(), t, topo, 10).unwrap().iter().filter(|b| b.tail.is_empty() && b.anneal_len == oligo.len()).count()
}

/// The checks every design must pass: both primers match the mutant over their whole length,
/// neither matches the wild type in full unless it is the back-to-back reverse, and each binds the
/// wild type over its stated 3' annealing part
fn check_design(sess: &Session, r: &Value) {
    let ((wt, topo), m) = wt_and_mutant(sess, r);
    for side in ["forward", "reverse"] {
        let o = s(&r[side]["oligo"]);
        assert_eq!(full_sites(o, &m, topo), 1, "{side} on the mutant: {r}");
        let b = bio::find_bindings(o.as_bytes(), &wt, topo, 10).unwrap();
        let start0 = r[side]["anneal"]["start"].as_u64().unwrap() as usize - 1;
        let own: Vec<_> = b.iter().filter(|b| b.anneal_start == start0).collect();
        assert_eq!(own.len(), 1, "{side} on the wild type: {b:?} {r}");
        assert_eq!(own[0].anneal_len as u64, r[side]["anneal"]["length"].as_u64().unwrap(), "{side}: {r}");
        assert_eq!(s(&r[side]["tail"]).as_bytes(), &own[0].tail[..], "{side}: {r}");
        // Tm: the plain tm of the oligo under the session's conditions
        let want = bio::tm(o.as_bytes(), &TmConditions::default()).unwrap();
        assert!((r[side]["tm"].as_f64().unwrap() - want).abs() <= 0.051, "{side}: {r}");
        assert_eq!(r[side]["length"].as_u64().unwrap() as usize, o.len());
    }
}

#[test]
fn a_one_base_change_on_pbr322_gives_overlap_primers_with_conditions() {
    let mut sess = open("J01749.gb");
    let (wt, _) = seq_of(&sess, 1);
    let new = if wt[999] == b'A' { "C" } else { "A" };
    let r = mutate(&mut sess, json!({"start": 1000, "end": 1000, "bases": new}));
    assert_eq!(r["style"], "overlap");
    assert_eq!(r["change"]["start"], 1000);
    assert_eq!(r["change"]["new"], new);
    assert_eq!(r["change"]["old"], String::from_utf8(vec![wt[999]]).unwrap());
    assert_eq!(r["change"]["kind"], "substitution");
    check_design(&sess, &r);
    let (f, rv) = (s(&r["forward"]["oligo"]), s(&r["reverse"]["oligo"]));
    assert_eq!(rv.as_bytes(), &bio::revcomp(f.as_bytes())[..]);
    assert_eq!((r["forward"]["strand"].clone(), r["reverse"]["strand"].clone()), (json!("+"), json!("-")));
    // the footprint on the wild type: the oligo's length, the change inside with 10 or more each side
    let (fs, fe) = (r["forward"]["start"].as_u64().unwrap(), r["forward"]["end"].as_u64().unwrap());
    assert_eq!(fe - fs + 1, f.len() as u64);
    assert!(fs + 10 <= 1000 && 1000 + 10 <= fe, "{r}");
    assert_eq!(s(&r["mutant"]["bases"]), f);
    assert_eq!((r["mutant"]["start"].clone(), r["mutant"]["end"].clone()), (json!(fs), json!(fe)));
    // the conditions are stated with the numbers
    let c = &r["conditions"];
    for k in ["primer_nm", "na_mm", "k_mm", "tris_mm", "mg_mm", "dntps_mm"] {
        assert!(c[k].is_number(), "{k}: {c}");
    }
    assert!(s(&c["model"]).contains("SantaLucia") && s(&c["model"]).contains("Owczarzy"), "{c}");
    assert!(s(&r["tm_on"]).contains("mutant"), "{r}");
    assert!(r["forward"]["gc"].is_number() && r["forward"]["checks"].is_array() && r["warnings"].is_array());
    assert!(r.get("added").is_none(), "nothing is stored without add: true");
    assert!(run(&mut sess, "primer.list", json!({})).as_array().unwrap().is_empty());
}

#[test]
fn the_tm_follows_the_session_conditions() {
    let mut sess = open("J01749.gb");
    run(&mut sess, "primer.conditions", json!({"na_mm": 0, "k_mm": 50, "mg_mm": 2, "primer_nm": 500}));
    let (wt, _) = seq_of(&sess, 1);
    let new = if wt[1199] == b'T' { "G" } else { "T" };
    let r = mutate(&mut sess, json!({"start": 1200, "end": 1200, "bases": new, "flank": 14}));
    let c = TmConditions { na_mm: 0.0, k_mm: 50.0, mg_mm: 2.0, primer_nm: 500.0, ..TmConditions::default() };
    let want = bio::tm(s(&r["forward"]["oligo"]).as_bytes(), &c).unwrap();
    assert!((r["forward"]["tm"].as_f64().unwrap() - want).abs() <= 0.051, "{r}");
    assert_eq!(r["conditions"]["k_mm"], 50.0);
    assert_eq!(r["conditions"]["primer_nm"], 500.0);
}

#[test]
fn back_to_back_puts_the_change_at_the_forward_5_end() {
    let mut sess = open("J01749.gb");
    let r = mutate(&mut sess, json!({"start": 2000, "end": 2002, "bases": "GCTAGC", "style": "back_to_back"}));
    assert_eq!(r["style"], "back_to_back");
    check_design(&sess, &r);
    let core = s(&r["change"]["new_core"]);
    assert!(s(&r["forward"]["oligo"]).starts_with(core), "{r}");
    // the reverse ends just before the change and does not overlap the forward
    assert_eq!(r["reverse"]["end"].as_u64().unwrap() + 1, r["change"]["core_start"].as_u64().unwrap(), "{r}");
    assert!(r["reverse"]["end"].as_u64().unwrap() < r["forward"]["anneal"]["start"].as_u64().unwrap());
}

#[test]
fn deletion_and_insertion_at_dna_level() {
    let mut sess = open("J01749.gb");
    let del = mutate(&mut sess, json!({"start": 1500, "end": 1505, "bases": ""}));
    assert_eq!(del["change"]["kind"], "deletion");
    check_design(&sess, &del);
    let ins = mutate(&mut sess, json!({"at": 1500, "bases": "CACCATCACCAT"}));
    assert_eq!(ins["change"]["kind"], "insertion");
    assert_eq!(ins["change"]["at"], 1500);
    check_design(&sess, &ins);
    let e = err(&mut sess, "primer.mutagenesis", json!({"at": 1500, "bases": ""}));
    assert!(e.contains("nothing to insert"), "{e}");
}

// ---------- protein level on lambda orf-314 (945 bases, 314 residues, transl_table 11) ----------

fn lambda() -> (Session, u64) {
    let mut sess = open("NC_001416.gb");
    let f = cds(&mut sess, 21029, 21973);
    let p = run(&mut sess, "seq.translate", json!({"feature": f}));
    assert_eq!(s(&p["protein"]).len(), 315, "314 residues and the stop");
    (sess, f)
}

#[test]
fn lys_121_to_gln_is_cag_one_base() {
    let (mut sess, f) = lambda();
    let r = mutate(&mut sess, json!({"feature": f, "residue": 121, "to": "Q"}));
    let pr = &r["protein"];
    assert_eq!((pr["old_codon"].clone(), pr["new_codon"].clone()), (json!("AAG"), json!("CAG")), "{r}");
    assert_eq!((pr["old_aa"].clone(), pr["new_aa"].clone()), (json!("K"), json!("Q")));
    assert_eq!(pr["changed_positions"], json!([1]));
    assert_eq!(pr["base_changes"], 1);
    assert_eq!(pr["table"], 11);
    assert!(s(&pr["choice"]).contains("only"), "{pr}");
    // codon 121 starts at 21029 + 360
    assert_eq!((r["change"]["start"].clone(), r["change"]["end"].clone()), (json!(21389), json!(21391)), "the codon");
    assert_eq!((r["change"]["core_start"].clone(), r["change"]["core_end"].clone()), (json!(21389), json!(21389)), "the base that changes");
    check_design(&sess, &r);
    // the mutant reads Q at 121 and nothing else changed
    let mut copy = sess.clone();
    run(&mut copy, "seq.replace", json!({"start": 21389, "end": 21391, "bases": "CAG"}));
    let before = s(&run(&mut sess, "seq.translate", json!({"feature": f}))["protein"]).to_string();
    let after = s(&run(&mut copy, "seq.translate", json!({"feature": f}))["protein"]).to_string();
    let diffs: Vec<usize> = before.bytes().zip(after.bytes()).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i + 1).collect();
    assert_eq!(diffs, vec![121]);
    assert_eq!(after.as_bytes()[120], b'Q');
}

#[test]
fn lys_to_ala_uses_gcg_and_lists_the_candidates() {
    let (mut sess, f) = lambda();
    let r = mutate(&mut sess, json!({"feature": f, "residue": 121, "to": "A"}));
    assert_eq!(r["protein"]["new_codon"], "GCG");
    assert_eq!(r["protein"]["changed_positions"], json!([1, 2]));
    let cands = r["protein"]["candidates"].as_array().unwrap();
    assert_eq!(cands.len(), 4, "{r}");
    assert_eq!(cands[0], json!({"codon": "GCG", "changed_positions": [1, 2], "base_changes": 2}));
    assert_eq!(r["change"]["kind"], "substitution");
    assert_eq!((r["change"]["core_start"].clone(), r["change"]["core_end"].clone()), (json!(21389), json!(21390)));
    check_design(&sess, &r);
}

#[test]
fn a_tie_asks_for_the_codon_and_a_given_codon_is_used() {
    let (mut sess, f) = lambda();
    let e = err(&mut sess, "primer.mutagenesis", json!({"feature": f, "residue": 121, "to": "D"}));
    assert!(e.contains("GAC") && e.contains("GAT") && e.contains("`codon`"), "{e}");
    assert!(e.contains("1, 3") || e.contains("1 and 3"), "the changed positions: {e}");
    let r = mutate(&mut sess, json!({"feature": f, "residue": 121, "to": "D", "codon": "gat"}));
    assert_eq!(r["protein"]["new_codon"], "GAT");
    assert!(s(&r["protein"]["choice"]).contains("given"), "{r}");
    check_design(&sess, &r);
    let e = err(&mut sess, "primer.mutagenesis", json!({"feature": f, "residue": 121, "to": "D", "codon": "GAA"}));
    assert!(e.contains("GAA") && e.contains("E"), "a codon for another amino acid: {e}");
    let e = err(&mut sess, "primer.mutagenesis", json!({"feature": f, "residue": 121, "to": "D", "codon": "GA"}));
    assert!(e.contains("three"), "{e}");
}

#[test]
fn a_stop_request_works() {
    let (mut sess, f) = lambda();
    let r = mutate(&mut sess, json!({"feature": f, "residue": 121, "to": "*"}));
    assert_eq!((r["protein"]["new_codon"].clone(), r["protein"]["new_aa"].clone()), (json!("TAG"), json!("*")));
    check_design(&sess, &r);
}

#[test]
fn the_same_amino_acid_is_refused_unless_a_codon_is_given() {
    let (mut sess, f) = lambda();
    let e = err(&mut sess, "primer.mutagenesis", json!({"feature": f, "residue": 121, "to": "K"}));
    assert!(e.contains("already") && e.contains("`codon`"), "{e}");
    let r = mutate(&mut sess, json!({"feature": f, "residue": 121, "to": "K", "codon": "AAA"}));
    assert_eq!(r["protein"]["new_codon"], "AAA");
}

/// UC-LIFE-04 job 3: Lys132Gln, codon 132 AAG to CAG, in a 945-base reading frame of 314
/// residues. The card's enzyme record is not in the corpus, so this uses lambda orf-314 (the same
/// length) with codon 132 set to AAG by `seq.replace` first, as the replay's template had it.
#[test]
fn uc_life_04_lys132gln_in_a_945_base_orf() {
    let (mut sess, f) = lambda();
    let codon132 = 21029 + 131 * 3;
    run(&mut sess, "seq.replace", json!({"start": codon132, "end": codon132 + 2, "bases": "AAG"}));
    let p = run(&mut sess, "seq.translate", json!({"feature": f}));
    assert_eq!(s(&p["protein"]).as_bytes()[131], b'K');
    let r = mutate(&mut sess, json!({"feature": f, "residue": 132, "to": "Q"}));
    assert_eq!(
        (r["protein"]["old_codon"].clone(), r["protein"]["new_codon"].clone(), r["protein"]["base_changes"].clone()),
        (json!("AAG"), json!("CAG"), json!(1))
    );
    check_design(&sess, &r);
    // each primer covers codon 132 and carries the change, and no other change
    let (fs, fe) = (r["forward"]["start"].as_u64().unwrap(), r["forward"]["end"].as_u64().unwrap());
    assert!(fs <= codon132 && codon132 + 2 <= fe, "{r}");
    let (wt, _) = seq_of(&sess, active(&sess));
    let fwd = s(&r["forward"]["oligo"]).as_bytes();
    let foot = &wt[fs as usize - 1..fe as usize];
    let diffs: Vec<u64> = foot.iter().zip(fwd).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| fs + i as u64).collect();
    assert_eq!(diffs, vec![codon132]);
    let len = fwd.len();
    assert!((25..=45).contains(&len), "{len}");
    // stored with add: two primers named for what they do, in one undo step
    let r = mutate(&mut sess, json!({"feature": f, "residue": 132, "to": "Q", "add": true}));
    assert_eq!(r["added"].as_array().unwrap().len(), 2, "{r}");
    let list = run(&mut sess, "primer.list", json!({}));
    let names: Vec<&str> = list.as_array().unwrap().iter().map(|p| s(&p["name"])).collect();
    assert_eq!(names, ["K132Q_F", "K132Q_R"]);
    let oligos: Vec<&str> = list.as_array().unwrap().iter().map(|p| s(&p["oligo"])).collect();
    assert_eq!(oligos, [s(&r["forward"]["oligo"]), s(&r["reverse"]["oligo"])]);
    run(&mut sess, "edit.undo", json!({}));
    assert!(run(&mut sess, "primer.list", json!({})).as_array().unwrap().is_empty());
}

#[test]
fn a_reverse_strand_cds_mutates_on_the_bottom_strand() {
    // pBR322 bla, complement(3293..4153)
    let mut sess = open("J01749.gb");
    let f = cds(&mut sess, 3293, 4153);
    let before = s(&run(&mut sess, "seq.translate", json!({"feature": f}))["protein"]).to_string();
    let r = mutate(&mut sess, json!({"feature": f, "residue": 2, "to": "W", "codon": null}));
    assert_eq!(r["protein"]["old_aa"], before[1..2]);
    check_design(&sess, &r);
    let mut copy = sess.clone();
    let c = &r["change"];
    run(&mut copy, "seq.replace", json!({"start": c["start"], "end": c["end"], "bases": c["new"]}));
    let after = s(&run(&mut copy, "seq.translate", json!({"feature": f}))["protein"]).to_string();
    assert_eq!(&after[1..2], "W");
    assert_eq!(&after[2..], &before[2..]);
}

// ---------- across the origin ----------

#[test]
fn a_codon_across_the_origin_of_a_circle() {
    // wrap_origin.gb: 60 bp circle, CDS join(51..60,1..8) = MASKGE; codon 4 (K, AAG) is 60, 1, 2
    let mut sess = open("wrap_origin.gb");
    let f = 1 + cds_index_offset(&mut sess);
    let r = mutate(&mut sess, json!({"feature": f, "residue": 4, "to": "A"}));
    assert_eq!(r["protein"]["old_codon"], "AAG");
    assert_eq!(r["protein"]["new_codon"], "GCG");
    assert_eq!((r["change"]["core_start"].clone(), r["change"]["core_end"].clone()), (json!(60), json!(1)), "the change runs across the origin: {r}");
    check_design(&sess, &r);
    let r = mutate(&mut sess, json!({"start": 59, "end": 2, "bases": "TTTT"}));
    check_design(&sess, &r);
}

/// The 0-based place of the first CDS in the active document's feature list
fn cds_index_offset(sess: &mut Session) -> u64 {
    let list = run(sess, "feature.list", json!({}));
    list.as_array().unwrap().iter().position(|f| f["type"] == "CDS").unwrap() as u64
}

#[test]
fn a_minus_strand_codon_across_the_origin_and_a_tie() {
    // wrap_orf.gb record 2: complement(join(857..1001,1..101)); codon 34 (L, TTG) is at 2, 1, 1001
    let mut sess = open("wrap_orf.gb");
    let doc = 2;
    run(&mut sess, "doc.activate", json!({"doc": doc}));
    let f = 1 + cds_index_offset(&mut sess);
    let e = err(&mut sess, "primer.mutagenesis", json!({"feature": f, "residue": 34, "to": "F"}));
    assert!(e.contains("TTT") && e.contains("TTC"), "{e}");
    let r = mutate(&mut sess, json!({"feature": f, "residue": 34, "to": "Y", "codon": "TAT"}));
    assert_eq!(r["protein"]["old_codon"], "TTG");
    assert_eq!((r["change"]["core_start"].clone(), r["change"]["core_end"].clone()), (json!(1001), json!(1)), "{r}");
    check_design(&sess, &r);
}

// ---------- refusals ----------

#[test]
fn bad_inputs_say_why() {
    let (mut sess, f) = lambda();
    let cases: Vec<(Value, &str)> = vec![
        (json!({"feature": f, "residue": 0, "to": "Q"}), "1-based"),
        (json!({"feature": f, "residue": 316, "to": "Q"}), "315"),
        (json!({"feature": f, "residue": 10, "to": "B"}), "amino acid"),
        (json!({"feature": f, "residue": 10, "to": "QQ"}), "one letter"),
        (json!({"feature": f, "residue": 10}), "`to`"),
        (json!({"feature": f, "to": "Q"}), "`residue`"),
        (json!({"feature": 1, "residue": 10, "to": "Q"}), "not a CDS"),
        (json!({"feature": 0, "residue": 10, "to": "Q"}), "1-based"),
        (json!({"feature": 99999, "residue": 10, "to": "Q"}), "no feature"),
        (json!({"bases": ""}), "`start`"),
        (json!({"bases": "A"}), "`start`"),
        (json!({"start": 10, "end": 10}), "`bases`"),
        (json!({"start": 10, "end": 10, "bases": "N"}), "A, C, G or T"),
        (json!({"start": 10, "end": 10, "bases": "A", "at": 5}), "not both"),
        (json!({"start": 10, "end": 10, "bases": "A", "feature": f, "residue": 3, "to": "Q"}), "not both"),
        (json!({}), "`feature`"),
        (json!({"start": 100, "end": 100, "bases": "A", "style": "quikchange"}), "overlap"),
        (json!({"start": 100, "end": 100, "bases": "A", "flank": 5}), "10"),
        (json!({"start": 100, "end": 100, "bases": "A", "add": "yes"}), "true or false"),
        (json!({"start": 3, "end": 3, "bases": "A"}), "before"),
    ];
    for (p, want) in cases {
        let e = err(&mut sess, "primer.mutagenesis", p.clone());
        assert!(e.contains(want), "{p}: {e} (wanted {want:?})");
    }
    // no CDS at all: pUC19 has only a source feature
    let mut puc = open("L09137.gb");
    let e = err(&mut puc, "primer.mutagenesis", json!({"feature": 1, "residue": 1, "to": "Q"}));
    assert!(e.contains("source") && e.contains("not a CDS"), "{e}");
}

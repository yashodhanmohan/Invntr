//! Site-directed mutagenesis primers (SEQ-05): codon choice by fewest base changes, the mutant
//! sequence, overlap (QuikChange-style) and back-to-back (Q5-style) primer pairs, across the origin
//! of a circle. Checked independently: the primers are searched on the mutant and on the wild type
//! with `find_bindings`, and the Tm is the plain `tm` of the oligo (and a frozen Biopython value).

use bench_bio::{
    BioError, Change, MIN_ARM, MutagenesisParams, MutagenesisStyle, OVERLAP_LEN, STANDARD, TmConditions, apply_change, codons_for, design_mutagenesis,
    find_bindings, genetic_code, revcomp, tm,
};
use bench_core::{Strand, Topology};

const TM_ORACLE: &str = include_str!("../../../tests/oracle/expected/tm.json");

/// The sequence in a GenBank file's ORIGIN block, uppercased (test-only: bio cannot use formats).
fn origin(gb: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in gb.lines() {
        if line.starts_with("ORIGIN") {
            inside = true;
        } else if line.starts_with("//") {
            inside = false;
        } else if inside {
            out.extend(line.bytes().filter(u8::is_ascii_alphabetic).map(|b| b.to_ascii_uppercase()));
        }
    }
    out
}

fn pbr322() -> Vec<u8> {
    let t = origin(include_str!("../../../tests/corpus/J01749.gb"));
    assert_eq!(t.len(), 4361);
    t
}

fn params(style: MutagenesisStyle) -> MutagenesisParams {
    MutagenesisParams { style, ..MutagenesisParams::default() }
}

fn sub(start: usize, end: usize, bases: &[u8]) -> Change {
    Change { start, end, bases: bases.to_vec() }
}

/// Deterministic pseudo-random bases
fn random_bases(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 33) as usize % 4]
        })
        .collect()
}

/// A base other than `b`
fn other(b: u8) -> u8 {
    if b == b'A' { b'C' } else { b'A' }
}

fn codon(s: &str) -> [u8; 3] {
    s.as_bytes().try_into().unwrap()
}

// ---------- codons ----------

#[test]
fn lys_to_gln_is_one_base_cag() {
    let all = codons_for(STANDARD, codon("AAG"), b'Q').unwrap();
    let best: Vec<_> = all.iter().filter(|o| o.changed.len() == all[0].changed.len()).collect();
    assert_eq!(best.len(), 1, "{all:?}");
    assert_eq!((best[0].codon, best[0].changed.clone()), (codon("CAG"), vec![1]));
    // CAA is the other Gln codon, two changes away
    assert!(all.iter().any(|o| o.codon == codon("CAA") && o.changed == vec![1, 3]), "{all:?}");
}

#[test]
fn lys_to_ala_is_two_bases_gcg_and_lists_the_rest() {
    let all = codons_for(STANDARD, codon("AAG"), b'A').unwrap();
    assert_eq!(all.len(), 4, "every Ala codon is listed: {all:?}");
    assert_eq!((all[0].codon, all[0].changed.clone()), (codon("GCG"), vec![1, 2]));
    for o in &all[1..] {
        assert_eq!(o.changed, vec![1, 2, 3], "{o:?}");
    }
}

#[test]
fn lys_to_asp_is_a_tie_of_two_codons() {
    let all = codons_for(STANDARD, codon("AAG"), b'D').unwrap();
    let mut best: Vec<_> = all.iter().filter(|o| o.changed.len() == 2).map(|o| (o.codon, o.changed.clone())).collect();
    best.sort();
    assert_eq!(best, vec![(codon("GAC"), vec![1, 3]), (codon("GAT"), vec![1, 3])]);
}

#[test]
fn a_stop_is_a_target_and_the_table_counts() {
    let all = codons_for(STANDARD, codon("AAG"), b'*').unwrap();
    assert_eq!((all[0].codon, all[0].changed.clone()), (codon("TAG"), vec![1]));
    assert_eq!(all[1].changed.len(), 2, "TAA is next: {all:?}");
    // vertebrate mitochondrial: AGG is a stop too, one base from AAG
    let mito = codons_for(genetic_code(2).unwrap(), codon("AAG"), b'*').unwrap();
    let one: Vec<[u8; 3]> = mito.iter().filter(|o| o.changed.len() == 1).map(|o| o.codon).collect();
    assert_eq!(one, vec![codon("TAG"), codon("AGG")], "{mito:?}");
}

#[test]
fn unknown_amino_acids_and_bad_codons_are_errors() {
    for aa in [b'B', b'J', b'Z', b'X', b'1', b'q'] {
        let e = codons_for(STANDARD, codon("AAG"), aa).unwrap_err().to_string();
        assert!(e.contains("amino acid"), "{}: {e}", char::from(aa));
    }
    let e = codons_for(STANDARD, codon("ANG"), b'Q').unwrap_err().to_string();
    assert!(e.contains("A, C, G"), "{e}");
}

// ---------- the mutant ----------

#[test]
fn apply_change_substitutes_deletes_inserts_and_wraps() {
    let t = b"AAAACCCCGGGGTTTT";
    assert_eq!(apply_change(t, Topology::Linear, &sub(4, 6, b"TT")).unwrap(), b"AAAATTCCGGGGTTTT");
    assert_eq!(apply_change(t, Topology::Linear, &sub(4, 8, b"")).unwrap(), b"AAAAGGGGTTTT");
    assert_eq!(apply_change(t, Topology::Linear, &sub(4, 4, b"GA")).unwrap(), b"AAAAGACCCCGGGGTTTT");
    // across the origin: the circle comes back turned, starting with the new bases
    assert_eq!(apply_change(t, Topology::Circular, &sub(14, 2, b"CC")).unwrap(), b"CCAACCCCGGGGTT");
    assert!(apply_change(t, Topology::Linear, &sub(14, 2, b"CC")).is_err());
    assert!(apply_change(t, Topology::Linear, &sub(3, 17, b"")).is_err());
}

// ---------- overlap primers ----------

/// Where `oligo` binds `template` with its whole length matching (no tail)
fn full_sites(oligo: &[u8], template: &[u8], topology: Topology) -> usize {
    find_bindings(oligo, template, topology, 10).unwrap().iter().filter(|b| b.tail.is_empty() && b.anneal_len == oligo.len()).count()
}

#[test]
fn overlap_primers_match_the_mutant_and_mismatch_the_wild_type_only_at_the_change() {
    let t = pbr322();
    // tet codon 10 region: one-base change at 0-based 200
    let old = t[200];
    let new = if old == b'A' { b'C' } else { b'A' };
    let d = design_mutagenesis(&t, Topology::Circular, &sub(200, 201, &[new]), &params(MutagenesisStyle::Overlap)).unwrap();
    let (f, r) = (&d.forward, &d.reverse);
    assert_eq!(r.oligo, revcomp(&f.oligo), "overlap primers are fully complementary");
    assert!((OVERLAP_LEN.0..=OVERLAP_LEN.1).contains(&f.oligo.len()), "{}", f.oligo.len());
    assert_eq!((f.strand, r.strand), (Strand::Forward, Strand::Reverse));
    let mutant = apply_change(&t, Topology::Circular, &sub(200, 201, &[new])).unwrap();
    assert_eq!(full_sites(&f.oligo, &mutant, Topology::Circular), 1);
    assert_eq!(full_sites(&r.oligo, &mutant, Topology::Circular), 1);
    assert_eq!(full_sites(&f.oligo, &t, Topology::Circular), 0, "it does not match the wild type fully");
    // on the wild type, the footprint differs at exactly the changed base
    let wt = &t[f.start..f.end];
    let diffs: Vec<usize> = wt.iter().zip(&f.oligo).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| f.start + i).collect();
    assert_eq!(diffs, vec![200]);
    let (left, right) = (200 - f.start, f.end - 201);
    assert!(left >= MIN_ARM && right >= MIN_ARM, "{left} {right}");
    assert!(left.abs_diff(right) <= 4, "the change is in the middle: {left} {right}");
    // the 3' arm anneals to the wild type: find_bindings finds it with the change as the tail
    let b = find_bindings(&f.oligo, &t, Topology::Circular, 10).unwrap();
    let own: Vec<_> = b.iter().filter(|b| b.strand == Strand::Forward && b.anneal_start == 201).collect();
    assert_eq!(own.len(), 1, "{b:?}");
    assert_eq!((own[0].anneal_len, own[0].anneal_start, own[0].anneal_end), (right, f.anneal_start, f.anneal_end));
    assert_eq!(own[0].tail, f.tail);
    assert_eq!((r.anneal_start, r.anneal_end, r.anneal_len), (f.start, 200, left));
    // Tm: the plain tm of the oligo (it matches the mutant fully), the arm's on the wild type
    let c = TmConditions::default();
    assert_eq!(f.tm, tm(&f.oligo, &c).unwrap());
    assert_eq!(r.tm, tm(&r.oligo, &c).unwrap());
    assert_eq!(f.tm_anneal, Some(tm(&t[201..f.end], &c).unwrap()));
    assert!(f.tm >= 55.0, "{}", f.tm);
    assert_eq!(d.mutant, mutant[f.start..f.end].to_vec());
    assert_eq!((d.span_start, d.span_end), (f.start, f.end));
    assert_eq!((d.change.start, d.change.end, d.old.clone(), d.change.bases.clone()), (200, 201, vec![old], vec![new]));
    assert_eq!((f.mutant_sites, r.mutant_sites), (Some(1), Some(1)));
}

#[test]
fn ends_are_g_or_c_where_the_template_allows() {
    let t = pbr322();
    let mut gc_ends = 0;
    for at in (300..3000).step_by(97) {
        let new = if t[at] == b'A' { b'T' } else { b'A' };
        let d = design_mutagenesis(&t, Topology::Circular, &sub(at, at + 1, &[new]), &params(MutagenesisStyle::Overlap)).unwrap();
        let o = &d.forward.oligo;
        assert!((25..=45).contains(&o.len()));
        if matches!(o.last(), Some(b'G' | b'C')) && matches!(o.first(), Some(b'G' | b'C')) {
            gc_ends += 1;
        }
    }
    assert!(gc_ends >= 25, "most designs end in G or C at both 3' ends: {gc_ends} of 28");
}

#[test]
fn the_change_is_trimmed_to_the_bases_that_differ() {
    let t = pbr322();
    // AAG -> CAG style: replace three bases where only the first differs
    let old = t[500..503].to_vec();
    let mut new = old.clone();
    new[0] = if old[0] == b'A' { b'C' } else { b'A' };
    let d = design_mutagenesis(&t, Topology::Circular, &sub(500, 503, &new), &params(MutagenesisStyle::Overlap)).unwrap();
    assert_eq!((d.change.start, d.change.end), (500, 501));
    let same = design_mutagenesis(&t, Topology::Circular, &sub(500, 503, &old), &params(MutagenesisStyle::Overlap)).unwrap_err().to_string();
    assert!(same.contains("no base"), "{same}");
}

#[test]
fn deletions_and_insertions_have_overlap_primers() {
    let t = pbr322();
    let del = design_mutagenesis(&t, Topology::Circular, &sub(1000, 1006, b""), &params(MutagenesisStyle::Overlap)).unwrap();
    let mutant = apply_change(&t, Topology::Circular, &sub(1000, 1006, b"")).unwrap();
    assert_eq!(full_sites(&del.forward.oligo, &mutant, Topology::Circular), 1);
    let ins = design_mutagenesis(&t, Topology::Circular, &sub(1000, 1000, b"CATCATCAT"), &params(MutagenesisStyle::Overlap)).unwrap();
    let mutant = apply_change(&t, Topology::Circular, &sub(1000, 1000, b"CATCATCAT")).unwrap();
    assert_eq!(full_sites(&ins.forward.oligo, &mutant, Topology::Circular), 1);
    assert!(ins.forward.oligo.windows(9).any(|w| w == b"CATCATCAT"));
}

#[test]
fn a_given_flank_is_used_exactly_and_must_fit() {
    let t = pbr322();
    let g = [other(t[700])];
    let p = MutagenesisParams { flank: Some(15), ..params(MutagenesisStyle::Overlap) };
    let d = design_mutagenesis(&t, Topology::Circular, &sub(700, 701, &g), &p).unwrap();
    assert_eq!((d.forward.oligo.len(), d.forward.start, d.forward.end), (31, 685, 716));
    for (flank, why) in [(9, "at least 10"), (30, "25 to 45")] {
        let p = MutagenesisParams { flank: Some(flank), ..params(MutagenesisStyle::Overlap) };
        let e = design_mutagenesis(&t, Topology::Circular, &sub(700, 701, &g), &p).unwrap_err().to_string();
        assert!(e.contains(why), "{flank}: {e}");
    }
}

/// Reuses the frozen Biopython Tm oracle: a template built so that the overlap primer is exactly an
/// oracle oligo
#[test]
fn the_tm_is_the_biopython_value_for_an_oracle_oligo() {
    let rows: serde_json::Value = serde_json::from_str(TM_ORACLE).unwrap();
    let row = rows.as_array().unwrap().iter().find(|r| r.get("cond").is_none() && r["seq"].as_str().unwrap().len() == 25).unwrap();
    let s = row["seq"].as_str().unwrap().as_bytes().to_vec();
    let want = row["tm"].as_f64().unwrap();
    let mut wt = s.clone();
    wt[12] = if s[12] == b'A' { b'C' } else { b'A' };
    let mut t = random_bases(7, 40);
    t.extend_from_slice(&wt);
    t.extend(random_bases(8, 40));
    let p = MutagenesisParams { flank: Some(12), ..params(MutagenesisStyle::Overlap) };
    let d = design_mutagenesis(&t, Topology::Linear, &sub(52, 53, &s[12..13]), &p).unwrap();
    assert_eq!(d.forward.oligo, s);
    assert!((d.forward.tm - want).abs() <= 0.05, "{} vs Biopython {want}", d.forward.tm);
    assert!((d.reverse.tm - want).abs() <= 0.05, "the reverse complement is the same duplex: {}", d.reverse.tm);
}

// ---------- back-to-back primers ----------

#[test]
fn back_to_back_primers_start_at_the_change_and_do_not_overlap() {
    let t = pbr322();
    let new = b"GCTAGC"; // an NheI site in place of three bases
    let ch = sub(1500, 1503, new);
    let d = design_mutagenesis(&t, Topology::Circular, &ch, &params(MutagenesisStyle::BackToBack)).unwrap();
    let (f, r) = (&d.forward, &d.reverse);
    let core = &d.change.bases;
    assert!(f.oligo.starts_with(core), "the change is at the 5' end of the forward primer");
    assert_eq!(&f.oligo[core.len()..], &t[d.change.end..d.change.end + f.oligo.len() - core.len()]);
    assert_eq!(r.oligo, revcomp(&t[r.start..d.change.start]), "the reverse ends just before the change");
    assert_eq!(r.end, d.change.start);
    assert!(f.anneal_len >= MIN_ARM && r.anneal_len >= MIN_ARM);
    assert!(f.tm_anneal.unwrap() >= 55.0 && r.tm_anneal.unwrap() >= 55.0, "{:?} {:?}", f.tm_anneal, r.tm_anneal);
    let mutant = apply_change(&t, Topology::Circular, &ch).unwrap();
    assert_eq!(full_sites(&f.oligo, &mutant, Topology::Circular), 1);
    assert_eq!(full_sites(&r.oligo, &mutant, Topology::Circular), 1);
    assert_eq!(full_sites(&r.oligo, &t, Topology::Circular), 1, "the reverse matches the wild type too");
}

#[test]
fn a_big_deletion_works_back_to_back() {
    let t = pbr322();
    let d = design_mutagenesis(&t, Topology::Circular, &sub(1000, 1600, b""), &params(MutagenesisStyle::BackToBack)).unwrap();
    assert_eq!(&d.forward.oligo[..], &t[1600..1600 + d.forward.oligo.len()]);
    assert_eq!(d.reverse.end, 1000);
}

// ---------- circles ----------

#[test]
fn a_change_across_the_origin_works() {
    let t = pbr322();
    let n = t.len();
    // replace the last base and the first two
    let mut new = vec![t[n - 1], t[0], t[1]];
    for b in &mut new {
        *b = if *b == b'A' { b'C' } else { b'A' };
    }
    let ch = sub(n - 1, 2, &new);
    let mutant = apply_change(&t, Topology::Circular, &ch).unwrap();
    for style in [MutagenesisStyle::Overlap, MutagenesisStyle::BackToBack] {
        let d = design_mutagenesis(&t, Topology::Circular, &ch, &params(style)).unwrap();
        assert!(d.span_start > d.span_end, "the footprint runs across the origin: {} {}", d.span_start, d.span_end);
        assert_eq!(full_sites(&d.forward.oligo, &mutant, Topology::Circular), 1, "{style:?}");
        assert_eq!(full_sites(&d.reverse.oligo, &mutant, Topology::Circular), 1, "{style:?}");
    }
    // a primer footprint that crosses the origin while the change does not
    let d = design_mutagenesis(&t, Topology::Circular, &sub(3, 4, b"G"), &params(MutagenesisStyle::Overlap)).unwrap();
    assert!(d.forward.start > d.forward.end);
}

// ---------- refusals ----------

#[test]
fn no_room_on_a_linear_end_is_an_error_that_says_why() {
    let t = random_bases(3, 200);
    for style in [MutagenesisStyle::Overlap, MutagenesisStyle::BackToBack] {
        let e = design_mutagenesis(&t, Topology::Linear, &sub(4, 5, &[other(t[4])]), &params(style)).unwrap_err().to_string();
        assert!(e.contains("10") && e.contains("before"), "{style:?}: {e}");
        let e = design_mutagenesis(&t, Topology::Linear, &sub(196, 197, &[other(t[196])]), &params(style)).unwrap_err().to_string();
        assert!(e.contains("after"), "{style:?}: {e}");
    }
}

#[test]
fn an_n_next_to_the_change_is_an_error() {
    let mut t = random_bases(4, 200);
    for b in &mut t[95..105] {
        *b = b'N';
    }
    t[100] = b'A';
    let e = design_mutagenesis(&t, Topology::Linear, &sub(100, 101, b"C"), &params(MutagenesisStyle::Overlap)).unwrap_err();
    assert!(matches!(e, BioError::BadMutation(_)), "{e:?}");
    assert!(e.to_string().contains("A, C, G"), "{e}");
}

#[test]
fn too_long_an_insertion_for_overlap_primers_says_use_back_to_back() {
    let t = pbr322();
    let e = design_mutagenesis(&t, Topology::Circular, &sub(900, 900, &random_bases(5, 30)), &params(MutagenesisStyle::Overlap)).unwrap_err().to_string();
    assert!(e.contains("back_to_back"), "{e}");
}

#[test]
fn hostile_changes_never_panic() {
    let t = pbr322();
    let n = t.len();
    for ch in [sub(n, n + 1, b"A"), sub(usize::MAX, 0, b"A"), sub(0, usize::MAX, b""), sub(5, 5, b""), sub(0, n, b"A"), sub(10, 11, b"N"), sub(10, 11, &[0xFF])]
    {
        for style in [MutagenesisStyle::Overlap, MutagenesisStyle::BackToBack] {
            assert!(design_mutagenesis(&t, Topology::Circular, &ch, &params(style)).is_err(), "{ch:?}");
            let _ = apply_change(&t, Topology::Circular, &ch);
        }
    }
    for tiny in [&b""[..], b"A", b"ACGTACGTACGTACGTACGTACGT"] {
        for topo in [Topology::Linear, Topology::Circular] {
            assert!(design_mutagenesis(tiny, topo, &sub(0, 1, b"G"), &params(MutagenesisStyle::Overlap)).is_err());
        }
    }
}

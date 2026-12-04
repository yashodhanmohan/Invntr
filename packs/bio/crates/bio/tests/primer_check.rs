//! Primer checks: length, GC, GC clamp, runs, Tm range and the simple 3′ complementarity checks.

use bench_bio::{CheckKind, check_pair, check_primer, three_prime_pair_complement, three_prime_self_complement};

const GOOD: &[u8] = b"ATGAAATCTAACAATGCGCTCATCG"; // 25 nt, 40 % GC, ends in CG

fn kinds(p: &[u8], tm: f64) -> Vec<CheckKind> {
    check_primer(p, tm, (55.0, 65.0)).into_iter().map(|c| c.kind).collect()
}

#[test]
fn a_gcgc_3_prime_end_pairs_with_itself() {
    assert!(three_prime_self_complement(b"AAAAAAAAGCGC") >= 4);
    assert!(kinds(b"AAAAAAAAGCGC", 60.0).contains(&CheckKind::SelfComplement3));
}

#[test]
fn self_complement_is_the_longest_3_prime_stretch() {
    // last 6 = GAATTC, a palindrome; the 7th from the end (C) would need a G before... none.
    assert_eq!(three_prime_self_complement(b"CCCCCCCGAATTC"), 6);
    // all-A pairs with nothing in itself
    assert_eq!(three_prime_self_complement(b"AAAAAAAA"), 0);
    // 3' end TTT pairs with the AAA at the 5' end
    assert_eq!(three_prime_self_complement(b"AAACCCTTT"), 3);
    assert_eq!(three_prime_self_complement(b""), 0);
    // N never pairs
    assert_eq!(three_prime_self_complement(b"NNNN"), 0);
}

#[test]
fn a_pair_with_complementary_3_prime_ends_over_5_bp_is_found() {
    // a ends in ACGTT; its reverse complement AACGT is b's 3' end.
    let a = b"GGGGGGGGGGACGTT";
    let b = b"CCCCCCCCCCAACGT";
    assert!(three_prime_pair_complement(a, b) >= 5);
    assert!(three_prime_pair_complement(b, a) >= 5);
    assert!(check_pair(a, b).iter().any(|c| c.kind == CheckKind::PairComplement3));
    assert_eq!(three_prime_pair_complement(b"AAAAAA", b"CCCCCC"), 0);
    assert!(check_pair(b"AAAAAA", b"CCCCCC").is_empty());
}

#[test]
fn a_good_primer_has_no_checks() {
    assert_eq!(kinds(GOOD, 60.0), vec![]);
}

#[test]
fn a_17_mer_gets_a_length_check() {
    assert!(kinds(b"ATGAAATCTAACAATGC", 60.0).contains(&CheckKind::Length));
    assert!(kinds(&[b"ACGT".as_slice(); 8].concat(), 60.0).contains(&CheckKind::Length));
}

#[test]
fn gc_outside_40_60_gets_a_gc_check() {
    assert!(kinds(b"ATGAAATCTAACAATACTCATTG", 60.0).contains(&CheckKind::Gc));
    assert!(kinds(b"GCGGCCGCATGCGCGGCCGCATCG", 60.0).contains(&CheckKind::Gc));
}

#[test]
fn a_primer_ending_in_at_gets_a_gc_clamp_check() {
    assert!(kinds(b"ATGCAGTCTAGCAATGCGCTCAT", 60.0).contains(&CheckKind::GcClamp));
}

#[test]
fn a_run_of_aaaaa_gets_a_run_check() {
    let ks = kinds(b"ATGCAGTCAAAAAGCAATGCGCTCG", 60.0);
    assert!(ks.contains(&CheckKind::Run));
    assert!(!kinds(b"ATGCAGTCAAAGCAATGCGCTCG", 60.0).contains(&CheckKind::Run));
}

#[test]
fn tm_outside_the_range_gets_a_tm_check() {
    assert!(kinds(GOOD, 50.0).contains(&CheckKind::TmRange));
    assert!(kinds(GOOD, 70.0).contains(&CheckKind::TmRange));
    assert!(!kinds(GOOD, 55.0).contains(&CheckKind::TmRange));
}

#[test]
fn every_check_has_a_message() {
    for c in check_primer(b"aaaaat", 10.0, (55.0, 65.0)) {
        assert!(!c.message.is_empty(), "{:?}", c.kind);
    }
}

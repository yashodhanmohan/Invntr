//! Input sanity thresholds: values on the edge of plausible do not warn, values past it do.

use bench_bio::{PLAUSIBLE_GEL_BP, PLAUSIBLE_PRIMER_NM, Sample, TmConditions, condition_warnings, gel_size_warnings, letter_counts, letters_warning};

#[test]
fn the_edges_of_plausible_do_not_warn() {
    for primer_nm in [PLAUSIBLE_PRIMER_NM.0, PLAUSIBLE_PRIMER_NM.1] {
        let c = TmConditions { primer_nm, ..TmConditions::default() };
        assert_eq!(condition_warnings(&c), Vec::<String>::new(), "{primer_nm}");
    }
    assert!(condition_warnings(&TmConditions::default()).is_empty());
    assert_eq!(condition_warnings(&TmConditions { primer_nm: 0.99, ..TmConditions::default() }).len(), 1);
    assert_eq!(condition_warnings(&TmConditions { primer_nm: 10_001.0, ..TmConditions::default() }).len(), 1);
    // no Mg²⁺ at all is a real condition, not a slip
    assert!(condition_warnings(&TmConditions { mg_mm: 0.0, dntps_mm: 0.0, ..TmConditions::default() }).is_empty());

    let sample = |lengths: Vec<usize>| Sample { name: "s".into(), lengths };
    assert!(gel_size_warnings(&[sample(vec![PLAUSIBLE_GEL_BP.0, PLAUSIBLE_GEL_BP.1])]).is_empty());
    assert_eq!(gel_size_warnings(&[sample(vec![PLAUSIBLE_GEL_BP.0 - 1])]).len(), 1);
    assert_eq!(gel_size_warnings(&[sample(vec![PLAUSIBLE_GEL_BP.1 + 1])]).len(), 1);
}

#[test]
fn letters_are_counted_by_kind() {
    let c = letter_counts(b"acgtuNnRYswkmbdhvX-*");
    assert_eq!((c.ambiguous, c.other), (12, 3));
    assert_eq!(letters_warning("x", b"ACGTU"), None);
    assert!(letters_warning("x", b"ACGN").is_some_and(|m| m.contains("1 ambiguous base ")));
}

//! Nearest-neighbour Tm against Biopython 1.88's `MeltingTemp.Tm_NN` (tests/oracle/dump_tm.py).

use bench_bio::{BioError, TmConditions, tm};

const ORACLE: &str = include_str!("../../../tests/oracle/expected/tm.json");

#[test]
fn every_oracle_entry_is_within_0_05_c() {
    let rows: serde_json::Value = serde_json::from_str(ORACLE).unwrap();
    let rows = rows.as_array().unwrap();
    assert!(rows.len() >= 200, "only {} entries", rows.len());
    let c = TmConditions::default();
    let mut worst = 0.0f64;
    let mut with_cond = 0;
    for row in rows {
        let seq = row["seq"].as_str().unwrap();
        let want = row["tm"].as_f64().unwrap();
        let mut c = c.clone();
        if let Some(over) = row.get("cond") {
            c.na_mm = over["Na"].as_f64().unwrap();
            c.mg_mm = over["Mg"].as_f64().unwrap();
            c.dntps_mm = over["dNTPs"].as_f64().unwrap();
            with_cond += 1;
        }
        let got = tm(seq.as_bytes(), &c).unwrap_or_else(|e| panic!("{seq} {c:?}: {e}"));
        let err = (got - want).abs();
        assert!(err <= 0.05, "{seq} {c:?}: got {got}, Biopython {want}");
        worst = worst.max(err);
    }
    assert!(with_cond >= 50, "only {with_cond} entries with other conditions");
    eprintln!("worst error {worst:e} °C over {} entries ({with_cond} with other conditions)", rows.len());
}

#[test]
fn the_defaults_are_the_pcr_conditions() {
    let c = TmConditions::default();
    assert_eq!((c.primer_nm, c.template_nm, c.na_mm, c.k_mm, c.tris_mm, c.mg_mm, c.dntps_mm), (250.0, 0.0, 50.0, 0.0, 0.0, 1.5, 0.2));
}

/// Single-input changes from the defaults, probed black-box from Biopython 1.88
/// (`Tm_NN("TCAGCACGAAACTTGTTGGCCCAG", ..., saltcorr=7)`); they cover the other salt branches.
#[test]
fn other_conditions_match_biopython() {
    let seq = b"TCAGCACGAAACTTGTTGGCCCAG";
    let d = TmConditions::default();
    let cases: [(TmConditions, f64); 10] = [
        (d.clone(), 70.04269062899164),
        (TmConditions { template_nm: 250.0, ..d.clone() }, 69.19503497524397),
        (TmConditions { template_nm: 100.0, ..d.clone() }, 69.76934867223133),
        (TmConditions { mg_mm: 0.0, ..d.clone() }, 63.587460348480874),
        (TmConditions { na_mm: 0.0, ..d.clone() }, 70.19399071979035),
        (TmConditions { tris_mm: 20.0, ..d.clone() }, 70.27230542228165),
        (TmConditions { k_mm: 10.0, ..d.clone() }, 70.27230542228165),
        (TmConditions { dntps_mm: 2.0, ..d.clone() }, 63.587460348480874),
        (TmConditions { mg_mm: 10.0, ..d.clone() }, 72.69218307469623),
        (TmConditions { na_mm: 500.0, ..d.clone() }, 77.43398558005617),
    ];
    for (c, want) in cases {
        let got = tm(seq, &c).unwrap();
        assert!((got - want).abs() <= 0.05, "{c:?}: got {got}, Biopython {want}");
    }
}

#[test]
fn too_short_ambiguous_or_empty_is_an_error() {
    let c = TmConditions::default();
    assert!(tm(b"A", &c).is_err());
    assert!(tm(b"", &c).is_err());
    assert!(matches!(tm(b"ACGN", &c), Err(BioError::BadOligoLetter { ch: 'N', pos: 3 })));
}

#[test]
fn no_salt_or_no_primer_is_an_error_not_nan() {
    let d = TmConditions::default();
    assert!(tm(b"ACGTACGTAC", &TmConditions { na_mm: 0.0, mg_mm: 0.0, ..d.clone() }).is_err());
    assert!(tm(b"ACGTACGTAC", &TmConditions { primer_nm: 0.0, ..d.clone() }).is_err());
    assert!(tm(b"ACGTACGTAC", &TmConditions { template_nm: 600.0, ..d.clone() }).is_err());
    assert!(tm(b"ACGTACGTAC", &TmConditions { na_mm: f64::NAN, ..d.clone() }).is_err());
    assert!(tm(b"ACGTACGTAC", &TmConditions { mg_mm: -1.0, ..d }).is_err());
}

#[test]
fn lowercase_gives_the_same_tm() {
    let c = TmConditions::default();
    let up = tm(b"ATGAAATCTAACAATGCGCTCATCG", &c).unwrap();
    let low = tm(b"atgaaatctaacaatgcgctcatcg", &c).unwrap();
    assert_eq!(up, low);
}

#[test]
fn absurd_concentrations_are_an_error_not_a_tm() {
    let d = TmConditions::default();
    let seq = b"TCAGCACGAAACTTGTTGGCCCAG";
    for c in [
        TmConditions { mg_mm: 1e300, ..d.clone() },
        TmConditions { na_mm: 1e300, ..d.clone() },
        TmConditions { na_mm: 10_001.0, ..d.clone() },
        TmConditions { k_mm: 10_001.0, ..d.clone() },
        TmConditions { tris_mm: 10_001.0, ..d.clone() },
        TmConditions { dntps_mm: 10_001.0, ..d.clone() },
        TmConditions { primer_nm: 1e300, ..d.clone() },
        TmConditions { primer_nm: 2e9, template_nm: 2e9, ..d.clone() },
        TmConditions { na_mm: 1e-300, mg_mm: 0.0, ..d.clone() },
    ] {
        assert!(matches!(tm(seq, &c), Err(BioError::BadConditions(_))), "{c:?}: {:?}", tm(seq, &c));
    }
    // the caps themselves are accepted
    assert!(tm(seq, &TmConditions { na_mm: 10_000.0, ..d.clone() }).is_ok());
}

/// Across dNTPs = Mg²⁺ the Tm changes smoothly (no jump to the monovalent-only formula).
#[test]
fn no_cliff_where_dntps_reach_mg() {
    let d = TmConditions { na_mm: 1.0, ..TmConditions::default() };
    let seq = b"TCAGCACGAAACTTGTTGGCCCAG";
    let at = |x: f64| tm(seq, &TmConditions { dntps_mm: x, ..d.clone() }).unwrap();
    assert!((at(1.49) - at(1.51)).abs() < 1.0, "{} vs {}", at(1.49), at(1.51));
    assert!((at(1.5) - 66.48).abs() < 0.05, "{}", at(1.5));
}

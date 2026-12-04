//! Primer-pair design, every returned pair re-checked here from first principles.

use bench_bio::{BioError, TmConditions};
use bench_bio::{
    DesignOutcome, DesignParams, PrimerPair, design_pair, find_bindings, gc_percent, three_prime_pair_complement, three_prime_self_complement, tm,
};
use bench_core::{Strand, Topology};
use std::time::Instant;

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

fn has_clamp(p: &[u8]) -> bool {
    p[p.len() - 2..].iter().any(|b| matches!(b.to_ascii_uppercase(), b'G' | b'C'))
}

/// Distance going up the top strand from `a` to `b` on a circle of `n`
fn up(n: usize, a: usize, b: usize) -> usize {
    (b + n - a) % n
}

/// Re-check every hard constraint of `pair` without trusting any of its fields.
fn check_pair_independently(t: &[u8], topo: Topology, region: (usize, usize), pair: &PrimerPair) {
    let p = DesignParams::default();
    let n = t.len();
    let (f, r) = (&pair.forward, &pair.reverse);
    for o in [f, r] {
        assert!((18..=30).contains(&o.len()), "length {}", o.len());
        let g = gc_percent(o);
        assert!((40.0..=60.0).contains(&g), "GC {g}");
        assert!(has_clamp(o), "no GC clamp: {}", String::from_utf8_lossy(o));
        assert!(three_prime_self_complement(o) < 4);
        let t_o = tm(o, &p.conditions).unwrap();
        assert!((57.0..=63.0).contains(&t_o), "Tm {t_o}");
    }
    let (tf, tr) = (tm(f, &p.conditions).unwrap(), tm(r, &p.conditions).unwrap());
    assert!((tf - tr).abs() <= 2.0, "ΔTm {}", (tf - tr).abs());
    assert!(three_prime_pair_complement(f, r) < 4);

    let bf = find_bindings(f, t, topo, 15).unwrap();
    let br = find_bindings(r, t, topo, 15).unwrap();
    assert_eq!(bf.len(), 1, "forward binds {} times", bf.len());
    assert_eq!(br.len(), 1, "reverse binds {} times", br.len());
    let (bf, br) = (&bf[0], &br[0]);
    assert_eq!(bf.strand, Strand::Forward);
    assert_eq!(br.strand, Strand::Reverse);
    assert!(bf.tail.is_empty() && br.tail.is_empty());
    assert_eq!(bf.anneal_len, f.len());
    assert_eq!(br.anneal_len, r.len());

    // Forward starts at most 50 bp upstream; reverse ends at most 50 bp downstream.
    let upstream = up(n, bf.anneal_start, region.0);
    let downstream = up(n, region.1 % n, br.anneal_end % n);
    assert!(upstream <= 50, "forward starts {upstream} bp upstream");
    assert!(downstream <= 50, "reverse ends {downstream} bp downstream");

    // The fields agree with what was found.
    assert_eq!(pair.fwd_start, bf.anneal_start);
    assert_eq!(pair.rev_end, br.anneal_end);
    assert_eq!(pair.product_len, up(n, bf.anneal_start, br.anneal_end % n));
    assert!((pair.tm_f - tf).abs() < 1e-9 && (pair.tm_r - tr).abs() < 1e-9);
}

#[test]
fn tet_pairs_meet_every_hard_constraint() {
    let t = origin(include_str!("../../../tests/corpus/J01749.gb"));
    assert_eq!(t.len(), 4361);
    assert_eq!(&t[85..88], b"ATG");
    let region = (85, 1276);
    let out = design_pair(&t, Topology::Circular, region, &DesignParams::default()).unwrap();
    let DesignOutcome::Pairs(pairs) = out else { panic!("no pairs: {out:?}") };
    assert!(!pairs.is_empty() && pairs.len() <= 5, "{} pairs", pairs.len());
    for pair in &pairs {
        check_pair_independently(&t, Topology::Circular, region, pair);
    }
    for w in pairs.windows(2) {
        assert!(w[0].score <= w[1].score, "not sorted by score");
    }
    // Diversity: each pair differs from every earlier one by ≥ 3 bp in one primer's position.
    for (i, a) in pairs.iter().enumerate() {
        for b in &pairs[..i] {
            assert!(a.fwd_start.abs_diff(b.fwd_start) >= 3 || a.rev_end.abs_diff(b.rev_end) >= 3, "near-duplicate pairs");
        }
    }
}

#[test]
fn origin_spanning_region_on_a_circle() {
    let t = origin(include_str!("../../../tests/corpus/J01749.gb"));
    let region = (4200, 200);
    match design_pair(&t, Topology::Circular, region, &DesignParams::default()).unwrap() {
        DesignOutcome::Pairs(pairs) => {
            assert!(pairs.iter().all(|p| p.fwd_start > p.rev_end), "every product runs across the origin");
            for pair in &pairs {
                check_pair_independently(&t, Topology::Circular, region, pair);
            }
        }
        other => panic!("expected pairs across the origin, got {other:?}"),
    }
    assert!(design_pair(&t, Topology::Linear, region, &DesignParams::default()).is_err());
}

#[test]
fn all_at_template_gives_none() {
    let mut seed = 5u64;
    let t: Vec<u8> = (0..600)
        .map(|_| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            if seed >> 63 == 0 { b'A' } else { b'T' }
        })
        .collect();
    match design_pair(&t, Topology::Linear, (200, 400), &DesignParams::default()).unwrap() {
        DesignOutcome::None { most_failed, .. } => assert!(!most_failed.is_empty()),
        other => panic!("expected None, got {other:?}"),
    }
}

/// Review Focus 5: the binding-once check over a whole bacterial genome stays fast.
#[test]
#[ignore = "needs tests/corpus-local/NC_000913.gb; run in --release"]
fn design_on_a_genome_is_fast() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/corpus-local/NC_000913.gb");
    let Ok(gb) = std::fs::read_to_string(path) else {
        eprintln!("skipping: {path} is missing");
        return;
    };
    let t = origin(&gb);
    assert!(t.len() > 4_600_000);
    let region = (1_000_000, 1_001_000);
    let start = Instant::now();
    let out = design_pair(&t, Topology::Circular, region, &DesignParams::default()).unwrap();
    let took = start.elapsed();
    eprintln!("design on {} bp took {took:?}", t.len());
    assert!(took.as_secs_f64() < 2.0, "took {took:?}");
    if let DesignOutcome::Pairs(pairs) = &out {
        eprintln!("{} pairs", pairs.len());
        for pair in pairs {
            check_pair_independently(&t, Topology::Circular, region, pair);
        }
    } else {
        eprintln!("{out:?}");
    }
}

#[test]
fn bad_tm_conditions_are_a_conditions_error() {
    let t = origin(include_str!("../../../tests/corpus/J01749.gb"));
    let p = DesignParams { conditions: TmConditions { na_mm: -1.0, ..TmConditions::default() }, ..DesignParams::default() };
    assert!(matches!(design_pair(&t, Topology::Circular, (85, 1276), &p), Err(BioError::BadConditions(_))));
}

/// Wide parameters stay fast: the pairing is capped per side.
#[test]
#[ignore = "timing: run in --release"]
fn wide_parameters_are_fast() {
    let t = origin(include_str!("../../../tests/corpus/J01749.gb"));
    let p = DesignParams { flank: 500, len: (10, 60), gc: (0.0, 100.0), tm: (-1000.0, 1000.0), ..DesignParams::default() };
    let start = Instant::now();
    let out = design_pair(&t, Topology::Circular, (85, 1276), &p).unwrap();
    let took = start.elapsed();
    eprintln!("wide design on pBR322 took {took:?}");
    assert!(took.as_secs_f64() < 2.0, "took {took:?}");
    assert!(matches!(out, DesignOutcome::Pairs(_)), "{out:?}");
}

/// `DesignParams::min3` is the seed of the binds-once check: a second copy of a primer's 3′ 12 nt
/// elsewhere is a second site at min3 10, not at 15.
#[test]
fn min3_decides_what_counts_as_a_second_site() {
    let mut t = origin(include_str!("../../../tests/corpus/J01749.gb"));
    let region = (85, 1276);
    let DesignOutcome::Pairs(pairs) = design_pair(&t, Topology::Circular, region, &DesignParams::default()).unwrap() else { panic!("no pairs") };
    let f = pairs[0].forward.clone();
    let tail12 = f[f.len() - 12..].to_vec();
    t[3000..3012].copy_from_slice(&tail12);
    let DesignOutcome::Pairs(at15) = design_pair(&t, Topology::Circular, region, &DesignParams::default()).unwrap() else { panic!("no pairs at 15") };
    assert!(at15.iter().any(|p| p.forward == f), "min3 15 still allows it");
    let p10 = DesignParams { min3: 10, ..DesignParams::default() };
    let DesignOutcome::Pairs(at10) = design_pair(&t, Topology::Circular, region, &p10).unwrap() else { panic!("no pairs at 10") };
    assert!(at10.iter().all(|p| p.forward != f), "min3 10 sees the second site");
    assert_eq!(DesignParams::default().min3, 15);
}

/// S2-R9: with tails, every pair is split the way find_bindings splits tail + annealing part, on
/// a circle (across the origin too) and on a linear template, and Tm and ΔTm are the annealing
/// parts'.
#[test]
fn tailed_pairs_are_split_as_find_bindings_splits_them() {
    let t = origin(include_str!("../../../tests/corpus/J01749.gb"));
    let n = t.len();
    let mut absorbed = 0;
    for (topo, region) in [(Topology::Circular, (85, 1276)), (Topology::Circular, (4200, 200)), (Topology::Linear, (30, 400))] {
        for last in *b"ACGT" {
            let tails = ([b"GGATCC".as_slice(), &[last, last]].concat(), [b"AAGCTT".as_slice(), &[last]].concat());
            let p = DesignParams { tails: tails.clone(), ..DesignParams::default() };
            let DesignOutcome::Pairs(pairs) = design_pair(&t, topo, region, &p).unwrap() else { continue };
            for q in &pairs {
                for (tail, anneal, typed, strand) in
                    [(&q.fwd_tail, &q.forward, &tails.0, Strand::Forward), (&q.rev_tail, &q.reverse, &tails.1, Strand::Reverse)]
                {
                    assert!(typed.starts_with(tail), "tail {tail:?} not a prefix of {typed:?}");
                    absorbed += typed.len() - tail.len();
                    let oligo = [tail.as_slice(), anneal].concat();
                    let b = find_bindings(&oligo, &t, topo, 15).unwrap();
                    assert_eq!(b.len(), 1, "{}", String::from_utf8_lossy(&oligo));
                    assert_eq!((b[0].strand, &b[0].tail, b[0].anneal_len), (strand, tail, anneal.len()));
                    if strand == Strand::Forward {
                        assert_eq!(b[0].anneal_start, q.fwd_start);
                    } else {
                        assert_eq!(b[0].anneal_end, q.rev_end);
                    }
                }
                let (tf, tr) = (tm(&q.forward, &p.conditions).unwrap(), tm(&q.reverse, &p.conditions).unwrap());
                assert!((q.tm_f - tf).abs() < 1e-9 && (q.tm_r - tr).abs() < 1e-9);
                assert!((57.0..=63.0).contains(&tf) && (57.0..=63.0).contains(&tr) && (tf - tr).abs() <= 2.0);
                let len = up(n, q.fwd_start, q.rev_end % n);
                let len = if len == 0 { n } else { len };
                assert_eq!(q.product_len, len + q.fwd_tail.len() + q.rev_tail.len());
            }
        }
    }
    assert!(absorbed > 0, "no tail base was ever absorbed: the test checks nothing");
}

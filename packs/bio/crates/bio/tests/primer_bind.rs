//! Primer binding sites: exact 3′ match, both strands, across the origin of circular templates.

use bench_bio::{BioError, find_bindings, revcomp};
use bench_core::{Strand, Topology};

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
    assert_eq!(&t[85..88], b"ATG", "tet starts at 0-based 85");
    t
}

/// 20 nt from the start of tet (0-based 85..105)
fn tet_primer(t: &[u8]) -> Vec<u8> {
    t[85..105].to_vec()
}

#[test]
fn forward_primer_binds_once_on_plus() {
    let t = pbr322();
    let b = find_bindings(&tet_primer(&t), &t, Topology::Circular, 15).unwrap();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].strand, Strand::Forward);
    assert_eq!((b[0].anneal_start, b[0].anneal_end, b[0].anneal_len), (85, 105, 20));
    assert!(b[0].tail.is_empty());
}

#[test]
fn reverse_complement_binds_once_on_minus() {
    let t = pbr322();
    let b = find_bindings(&revcomp(&tet_primer(&t)), &t, Topology::Circular, 15).unwrap();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].strand, Strand::Reverse);
    assert_eq!((b[0].anneal_start, b[0].anneal_end, b[0].anneal_len), (85, 105, 20));
    assert!(b[0].tail.is_empty());
}

#[test]
fn tail_is_the_unmatched_five_prime_part() {
    let t = pbr322();
    let mut p = b"GGATCC".to_vec();
    p.extend_from_slice(&tet_primer(&t));
    let b = find_bindings(&p, &t, Topology::Circular, 15).unwrap();
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].tail, b"GGATCC");
    assert_eq!((b[0].anneal_start, b[0].anneal_end, b[0].anneal_len), (85, 105, 20));

    let mut r = b"GGATCC".to_vec();
    r.extend_from_slice(&revcomp(&tet_primer(&t)));
    let b = find_bindings(&r, &t, Topology::Circular, 15).unwrap();
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].strand, Strand::Reverse);
    assert_eq!(b[0].tail, b"GGATCC");
    assert_eq!((b[0].anneal_start, b[0].anneal_end, b[0].anneal_len), (85, 105, 20));
}

#[test]
fn primer_across_the_origin() {
    let t = pbr322();
    let mut p = t[4351..].to_vec();
    p.extend_from_slice(&t[..10]);
    let b = find_bindings(&p, &t, Topology::Circular, 15).unwrap();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].strand, Strand::Forward);
    assert!(b[0].anneal_start > b[0].anneal_end);
    assert_eq!((b[0].anneal_start, b[0].anneal_end, b[0].anneal_len), (4351, 10, 20));

    let b = find_bindings(&revcomp(&p), &t, Topology::Circular, 15).unwrap();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].strand, Strand::Reverse);
    assert_eq!((b[0].anneal_start, b[0].anneal_end, b[0].anneal_len), (4351, 10, 20));

    assert!(find_bindings(&p, &t, Topology::Linear, 15).unwrap().is_empty());
}

#[test]
fn lowercase_gives_the_same_result() {
    let t = pbr322();
    let p = tet_primer(&t);
    let upper = find_bindings(&p, &t, Topology::Circular, 15).unwrap();
    let lower = find_bindings(&p.to_ascii_lowercase(), &t.to_ascii_lowercase(), Topology::Circular, 15).unwrap();
    assert_eq!(upper, lower);
}

#[test]
fn ambiguity_in_the_three_prime_part_is_an_error() {
    let t = pbr322();
    let mut p = tet_primer(&t);
    p[15] = b'N'; // 5th base from the 3′ end
    assert!(matches!(find_bindings(&p, &t, Topology::Circular, 15), Err(BioError::BadOligoLetter { pos: 15, .. })));
    assert!(find_bindings(b"", &t, Topology::Circular, 15).is_err());
}

/// A deterministic A/C/G/T background
fn background(n: usize, mut seed: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            b"ACGT"[(seed >> 62) as usize]
        })
        .collect()
}

#[test]
fn min3_below_ten_is_treated_as_ten() {
    let p = b"GATTACAGCCTGACGTTAGC".to_vec();
    let mut t = background(2000, 11);
    t[100..120].copy_from_slice(&p);
    // The 3′ 9-mer again at 1000, preceded by a base that breaks the 3′ 10-mer.
    let nine = &p[11..];
    t[1000..1009].copy_from_slice(nine);
    t[999] = if p[10] == b'A' { b'C' } else { b'A' };
    let nine_count = t.windows(9).filter(|w| *w == nine).count();
    assert_eq!(nine_count, 2, "the test template must hold the 3′ 9-mer twice");
    let b = find_bindings(&p, &t, Topology::Linear, 9).unwrap();
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(b[0].anneal_start, 100);
}

#[test]
fn too_many_bindings_is_an_error() {
    let t = b"AC".repeat(200);
    assert!(matches!(find_bindings(b"ACACACACACAC", &t, Topology::Linear, 15), Err(BioError::TooManyBindings { max: 100 })));
}

//! The verdict rule (ruling S4-R35) as one table: every construct the Task 3 reviews raised (I1,
//! N1, N2, the floor boundary, the margin either side, the under-floor/placed pairs) and clean
//! reads, synthetic and real, that must stay `One`. It lives in `lifecraft-formats` because the
//! real-read rows need the `.ab1` reader (bio cannot read the corpus, R14).
//!
//! Synthetic mismatch blocks are a run of A in the read against a run of C in the copy, so no
//! shifted diagonal inside a block matches anything and a block costs exactly 2 per base.

mod common;

use bench_bio::{AlignParams, Trace, Verdict, revcomp, verify};
use bench_core::{Strand, Topology};
use bench_formats::read_trace;

const HI: u8 = 40;

/// The reviewer's generator (the I1/N1/N2 constructs are exactly the reported ones)
fn rnd(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_add(0x1234_5678_9ABC_DEF1);
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 62) as usize]
        })
        .collect()
}

/// The bio tests' generator (the margin and boundary constructs)
fn random_seq(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 62) as usize]
        })
        .collect()
}

fn trace(bases: &[u8]) -> Trace {
    Trace {
        name: "synthetic.ab1".into(),
        bases: bases.to_vec(),
        quality: vec![HI; bases.len()],
        peaks: Vec::new(),
        channels: Default::default(),
        order: *b"GATC",
        notices: Vec::new(),
    }
}

fn shift(b: u8) -> u8 {
    match b {
        b'A' => b'C',
        b'C' => b'G',
        b'G' => b'T',
        _ => b'A',
    }
}

#[derive(Debug)]
enum Expect {
    /// strand, reference start, identity
    One(Strand, usize, f64),
    /// (strand, reference start, diff count) of each member, in order; never cut
    Several(Vec<(Strand, usize, usize)>),
    Both {
        fwd: i32,
        rev: i32,
    },
}

struct Row {
    name: String,
    trace: Trace,
    reference: Vec<u8>,
    topology: Topology,
    expect: Expect,
}

fn row(name: &str, read: &[u8], reference: Vec<u8>, topology: Topology, expect: Expect) -> Row {
    Row { name: name.into(), trace: trace(read), reference, topology, expect }
}

/// N1: a 200-base read whose first 61 bases end a linear reference (the trim's first 60 match,
/// 138 hang off: score 60, placed) and a full-length copy at 500 with a `block`-base mismatch run
/// (198 − 2 × block, under the floor)
fn n1(block: usize) -> (Vec<u8>, Vec<u8>) {
    n1_with(block, true)
}

/// The lookalike under the floor, or (`junk` false) random bases of the same length in its place,
/// so every other coordinate is unchanged
fn junk_or_random(copy: Vec<u8>, junk: bool, seed: u64) -> Vec<u8> {
    if junk { copy } else { rnd(seed, copy.len()) }
}

fn n1_with(block: usize, junk: bool) -> (Vec<u8>, Vec<u8>) {
    let mut read = rnd(70, 200);
    read[80..80 + block].fill(b'A');
    let mut z = read.clone();
    z[80..80 + block].fill(b'C');
    let mut reference = rnd(71, 500);
    reference.extend(junk_or_random(z, junk, 900));
    reference.extend(rnd(72, 500));
    reference.extend_from_slice(&read[..61]);
    (read, reference)
}

/// N2: N1 (fwd 60 placed, 96 under) behind a reverse-strand full copy with a 50-base block
/// (rev 98, under the floor)
fn n2(junk: bool) -> (Vec<u8>, Vec<u8>) {
    let (read, n1_ref) = n1_with(51, junk);
    let mut zr = revcomp(&read); // the read's A run (80..131) is T at rc 69..120
    zr[70..120].fill(b'G');
    let mut reference = rnd(73, 300);
    reference.extend(junk_or_random(zr, junk, 901));
    reference.extend(rnd(74, 300));
    reference.extend(n1_ref);
    (read, reference)
}

/// I1: forward 100 bases at the very end of a linear reference (99, overhang 99, placed);
/// reverse full length with a 51-base block (96, under the floor)
fn i1(junk: bool) -> (Vec<u8>, Vec<u8>) {
    let mut rcr = rnd(10, 200);
    rcr[60..111].fill(b'A');
    let read = revcomp(&rcr);
    let mut z = rcr.clone();
    z[60..111].fill(b'C');
    let mut reference = rnd(11, 500);
    reference.extend(junk_or_random(z, junk, 902));
    reference.extend(rnd(12, 500));
    reference.extend_from_slice(&read[..100]);
    (read, reference)
}

/// The floor boundary, no overhang, L = 198: a forward copy with `fwd_block` mismatches (and,
/// when `ins`, one extra read base), a reverse copy with 50 (98, under the floor: 196 < 198)
fn boundary(fwd_block: usize, ins: bool) -> (Vec<u8>, Vec<u8>) {
    let mut read = random_seq(40, 200);
    read[21..21 + fwd_block].fill(b'A');
    read[121..171].fill(b'A');
    let t = read[1..199].to_vec();
    let mut f = t.clone();
    f[20..20 + fwd_block].fill(b'C');
    if ins {
        let at = (90..).find(|&i| t[i] != t[i - 1] && t[i] != t[i + 1]).unwrap();
        f.remove(at);
    }
    let mut r = t.clone();
    r[120..170].fill(b'C');
    let mut reference = random_seq(41, 400);
    reference.extend_from_slice(&f);
    reference.extend(random_seq(42, 400));
    reference.extend(revcomp(&r));
    reference.extend(random_seq(43, 400));
    (read, reference)
}

/// The margin: forward exact (198), reverse with `subs` single mismatches (198 − 2 × subs)
fn margin(subs: usize) -> (Vec<u8>, Vec<u8>) {
    let read = random_seq(50, 200);
    let mut r = read[1..199].to_vec();
    for at in [30, 70, 110, 150, 180].into_iter().take(subs) {
        r[at] = shift(r[at]);
    }
    let mut reference = random_seq(51, 400);
    reference.extend_from_slice(&read[1..199]);
    reference.extend(random_seq(52, 400));
    reference.extend(revcomp(&r));
    reference.extend(random_seq(53, 400));
    (read, reference)
}

/// Forward full length with a 50-base block (98, under the floor); reverse 60 bases at the very
/// end of a linear reference (60, overhang 138, placed)
fn fwd_under_rev_placed(junk: bool) -> (Vec<u8>, Vec<u8>) {
    let mut read = random_seq(60, 200);
    read[121..171].fill(b'A');
    let t = read[1..199].to_vec();
    let mut f = t.clone();
    f[120..170].fill(b'C');
    let mut reference = random_seq(61, 400);
    reference.extend(junk_or_random(f, junk, 903));
    reference.extend(random_seq(62, 400));
    reference.extend_from_slice(&revcomp(&t)[..60]);
    (read, reference)
}

/// N3: N1's forward pair (60 placed off the end, 96 under the floor) and a 59-base reverse
/// placement at the very start of the reference (the reverse read's last 59 bases, 139 hanging
/// off the start). `junk` false puts random bases where the 96 copy was.
fn n3(junk: bool) -> (Vec<u8>, Vec<u8>) {
    let (read, n1_ref) = n1_with(51, junk);
    let rv = revcomp(&read[1..199]);
    let mut reference = rv[139..198].to_vec();
    reference.extend(n1_ref);
    (read, reference)
}

/// N4: a 200-base read with an A run at 60..145. Forward: 60 bases placed at the very end of a
/// linear reference (138 off the end) and a full-length lookalike with a 50-base block (98, under
/// the floor; `junk` false puts random bases there). Reverse: a full-length copy with a
/// `rev_block`-base block (198 − 2 × rev_block, under the floor)
fn n4(rev_block: usize, junk: bool) -> (Vec<u8>, Vec<u8>) {
    let mut read = rnd(70, 200);
    read[60..145].fill(b'A');
    let mut zf = read.clone();
    zf[80..130].fill(b'C');
    let mut zr = revcomp(&read); // the A run is T at rc 55..140
    zr[60..60 + rev_block].fill(b'G');
    let mut reference = rnd(80, 400);
    reference.extend_from_slice(&zr);
    reference.extend(rnd(81, 400));
    reference.extend(rnd(82, 200));
    reference.extend(junk_or_random(zf, junk, 904));
    reference.extend(rnd(83, 200));
    reference.extend_from_slice(&read[..61]);
    (read, reference)
}

fn rows() -> Vec<Row> {
    use Expect::*;
    use Strand::{Forward as F, Reverse as R};
    use Topology::{Circular, Linear};
    let mut rows = Vec::new();

    let (read, reference) = n2(true);
    rows.push(row("N2: fwd 60 placed + 96 under, rev 98 under", &read, reference, Linear, Both { fwd: 96, rev: 98 }));
    let (read, reference) = n3(true);
    rows.push(row("N3: fwd 60 placed + 96 under, rev 59 placed", &read, reference, Linear, Both { fwd: 96, rev: 59 }));
    let (read, reference) = n3(false);
    rows.push(row("N3 control: fwd 60 placed, rev 59 placed, no junk", &read, reference, Linear, Both { fwd: 60, rev: 59 }));
    let (read, reference) = n4(70, true);
    rows.push(row("N4 A: fwd 60 placed + 98 under, rev 58 under", &read, reference, Linear, Both { fwd: 98, rev: 58 }));
    let (read, reference) = n4(70, false);
    rows.push(row("N4 A control: fwd 60 placed, rev 58 under, no junk", &read, reference, Linear, Both { fwd: 60, rev: 58 }));
    let (read, reference) = n4(53, true);
    rows.push(row("N4 B: fwd 60 placed + 98 under, rev 92 under", &read, reference, Linear, Both { fwd: 98, rev: 92 }));
    let (read, reference) = n1(51);
    rows.push(row("N1: fwd 60 placed + 96 under", &read, reference, Linear, Several(vec![(F, 501, 51), (F, 1201, 0)])));
    let (read, reference) = i1(true);
    rows.push(row("I1: fwd 99 placed (overhang), rev 96 under", &read, reference, Linear, Both { fwd: 99, rev: 96 }));
    let (read, reference) = boundary(49, false);
    rows.push(row("floor boundary: fwd 100 placed, rev 98 under", &read, reference, Linear, Both { fwd: 100, rev: 98 }));
    let (read, reference) = boundary(48, true);
    rows.push(row("floor boundary: fwd 99 placed, rev 98 under", &read, reference, Linear, Both { fwd: 99, rev: 98 }));
    let (read, reference) = n1(68);
    rows.push(row("62 under / 60 placed", &read, reference, Linear, Several(vec![(F, 501, 68), (F, 1201, 0)])));
    let (read, reference) = n1(70);
    rows.push(row("58 under / 60 placed, same strand (S4-R37: a near-tie, now shown)", &read, reference, Linear, Several(vec![(F, 1201, 0), (F, 501, 70)])));
    let (read, reference) = margin(4);
    rows.push(row("margin: 198 / 190", &read, reference, Linear, Both { fwd: 198, rev: 190 }));
    let (read, reference) = margin(5);
    rows.push(row("margin: 198 / 188", &read, reference, Linear, One(F, 400, 1.0)));
    let (read, reference) = fwd_under_rev_placed(true);
    rows.push(row("fwd 98 under, rev 60 placed", &read, reference, Linear, Both { fwd: 98, rev: 60 }));

    // clean exact reads in a 200 kb random reference: one answer, identity 1.0
    let genome = rnd(50, 200_000);
    for (s, len) in [(1_000usize, 60usize), (50_000, 150), (120_000, 900)] {
        let seg = &genome[s..s + len];
        for topo in [Linear, Circular] {
            rows.push(row(&format!("clean {len} fwd {topo:?}"), seg, genome.clone(), topo, One(F, s + 1, 1.0)));
            rows.push(row(&format!("clean {len} rev {topo:?}"), &revcomp(seg), genome.clone(), topo, One(R, s + 1, 1.0)));
        }
    }

    // the three committed reads: their own trimmed bases (and the reverse complement) in flanks
    for file in ["Sample_3_27F.ab1", "Sample_3_1492R.ab1", "Sample_9_27F.ab1"] {
        let bytes = std::fs::read(common::repo().join("tests/corpus/sanger").join(file)).unwrap();
        let t = read_trace(&bytes, file).unwrap();
        let own = t.bases[t.trim(0.05)].to_vec();
        for (strand, body) in [(F, own.clone()), (R, revcomp(&own))] {
            let mut reference = rnd(90, 5_000);
            reference.extend_from_slice(&body);
            reference.extend(rnd(91, 5_000));
            for topo in [Linear, Circular] {
                rows.push(Row {
                    name: format!("{file} {strand:?} {topo:?}"),
                    trace: t.clone(),
                    reference: reference.clone(),
                    topology: topo,
                    expect: One(strand, 5_000, 1.0),
                });
            }
        }
    }
    rows
}

#[test]
fn the_verdict_rule_on_every_construct() {
    let mut failures = Vec::new();
    let rows = rows();
    for r in &rows {
        let got = verify(&r.trace, &r.reference, r.topology, 1, 0.05, &AlignParams::default()).unwrap();
        let ok = match (&r.expect, &got) {
            (Expect::One(s, start, id), Verdict::One(v)) => v.strand == *s && v.ref_start == *start && v.identity == *id,
            (Expect::Several(want), Verdict::Several { members: list, cut: false }) => {
                list.iter().map(|v| (v.strand, v.ref_start, v.diffs.len())).collect::<Vec<_>>() == *want
            }
            (Expect::Both { fwd, rev }, Verdict::BothStrands { fwd: f, rev: b, .. }) => (fwd, rev) == (f, b),
            _ => false,
        };
        if !ok {
            let shown = match &got {
                Verdict::One(v) => format!("One({:?} {}..{} id {} diffs {})", v.strand, v.ref_start, v.ref_end, v.identity, v.diffs.len()),
                Verdict::Several { members: l, cut } => {
                    format!("Several(cut {cut}, {:?})", l.iter().map(|v| (v.strand, v.ref_start, v.diffs.len(), v.identity)).collect::<Vec<_>>())
                }
                other => format!("{other:?}"),
            };
            failures.push(format!("{}: expected {:?}, got {shown}", r.name, r.expect));
        }
    }
    assert!(failures.is_empty(), "{} of {} rows failed:\n{}", failures.len(), rows.len(), failures.join("\n"));
}

/// A construct builder: `junk` chooses the under-floor lookalike or random bases in its place;
/// returns (read, reference)
type Build = fn(bool) -> (Vec<u8>, Vec<u8>);

/// What an answer shows: the strands it covers, and its members as (strand, start, end) (`None`
/// for `BothStrands`, which lists scores, not members)
/// One shown answer, (strand, start, end)
type Member = (Strand, usize, usize);

fn shown(v: &Verdict) -> (Vec<Strand>, Option<Vec<Member>>) {
    let list = |l: &[&bench_bio::Verification]| l.iter().map(|x| (x.strand, x.ref_start, x.ref_end)).collect::<Vec<_>>();
    let (strands, members) = match v {
        Verdict::One(x) => (vec![x.strand], Some(list(&[x]))),
        Verdict::Several { members: l, .. } => (l.iter().map(|x| x.strand).collect(), Some(list(&l.iter().collect::<Vec<_>>()))),
        Verdict::BothStrands { .. } => (vec![Strand::Forward, Strand::Reverse], None),
        Verdict::NoMatch | Verdict::TooRepetitive { .. } => (Vec::new(), Some(Vec::new())),
    };
    let mut strands = strands;
    strands.sort_by_key(|s| *s == Strand::Reverse);
    strands.dedup();
    (strands, members)
}

#[test]
fn an_alignment_under_the_floor_never_removes_an_answer() {
    // each construct with its under-floor lookalike, and with random bases of the same length in
    // its place: the strands shown never shrink, and every member of the clean answer is still
    // shown (unless the answer became BothStrands, which names both strands)
    let constructs: Vec<(&str, Build)> = vec![
        ("N1", |j| n1_with(51, j)),
        ("62/60", |j| n1_with(68, j)),
        ("58/60", |j| n1_with(70, j)),
        ("N2", n2),
        ("N3", n3),
        ("N4 A", |j| n4(70, j)),
        ("N4 B", |j| n4(53, j)),
        ("I1", i1),
        ("fwd under, rev placed", fwd_under_rev_placed),
    ];
    let p = AlignParams::default();
    for (name, build) in constructs {
        let (read, clean_ref) = build(false);
        let (read2, junk_ref) = build(true);
        assert_eq!(read, read2, "{name}: the read must not depend on the junk");
        assert_eq!(clean_ref.len(), junk_ref.len(), "{name}: coordinates must not move");
        let t = trace(&read);
        let clean = verify(&t, &clean_ref, Topology::Linear, 1, 0.05, &p).unwrap();
        let junk = verify(&t, &junk_ref, Topology::Linear, 1, 0.05, &p).unwrap();
        let ((cs, cm), (js, jm)) = (shown(&clean), shown(&junk));
        for s in &cs {
            assert!(js.contains(s), "{name}: strand {s:?} shown without the junk ({clean:?}) is gone with it ({junk:?})");
        }
        if let (Some(c), Some(j)) = (cm, jm) {
            for m in &c {
                assert!(j.contains(m), "{name}: {m:?} shown without the junk ({clean:?}) is gone with it ({junk:?})");
            }
        }
    }
}

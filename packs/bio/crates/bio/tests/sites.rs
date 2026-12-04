//! Restriction enzymes and cut sites on literal sequences. Anything that needs a corpus record or
//! the Biopython answers is in `crates/formats/tests/sites_oracle.rs` (bio may not depend on formats).

use bench_bio::{BioError, CutSite, Enzyme, EnzymeFilter, choose, enzymes, find_sites, parse_enzymes};
use bench_core::{Strand, Topology};

const REQUIRED: [&str; 26] = [
    "EcoRI", "BamHI", "HindIII", "NotI", "XhoI", "NdeI", "NcoI", "XbaI", "SpeI", "PstI", "SalI", "KpnI", "SacI", "EcoRV", "SmaI", "BglII", "NheI", "AgeI",
    "MluI", "ApaI", "BsaI", "BsmBI", "Esp3I", "BbsI", "SapI", "PaqCI",
];

fn index(name: &str) -> usize {
    enzymes().iter().position(|e| e.name == name).unwrap_or_else(|| panic!("no enzyme {name}"))
}

fn sites_of(seq: &[u8], topology: Topology, name: &str) -> Vec<CutSite> {
    find_sites(seq, topology, &[index(name)]).unwrap()
}

#[test]
fn the_shipped_table_file_parses_without_error() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/data/enzymes.tsv")).unwrap();
    let parsed = parse_enzymes(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(parsed.as_slice(), enzymes());
}

#[test]
fn the_table_is_big_unique_and_has_the_required_enzymes() {
    let all = enzymes();
    assert!(all.len() >= 200, "only {} enzymes", all.len());
    let mut names: Vec<&str> = all.iter().map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(names.len(), before, "duplicate enzyme names");
    for name in REQUIRED {
        assert!(names.contains(&name), "{name} is missing");
    }
    for e in all {
        assert!(!e.site.is_empty() && e.site.iter().all(|b| b"ACGTRYSWKMBDHVN".contains(b)), "{}: site {:?}", e.name, e.site);
    }
}

#[test]
fn well_known_enzymes_have_the_right_cuts() {
    let get = |n: &str| -> &Enzyme { &enzymes()[index(n)] };
    let e = get("EcoRI");
    assert_eq!((e.site.as_slice(), e.cut_top, e.cut_bottom), (&b"GAATTC"[..], 1, 5));
    let e = get("SmaI");
    assert_eq!((e.cut_top, e.cut_bottom), (3, 3));
    let e = get("NotI");
    assert_eq!((e.cut_top, e.cut_bottom), (2, 6));
    let e = get("BsaI");
    assert_eq!((e.site.as_slice(), e.cut_top, e.cut_bottom), (&b"GGTCTC"[..], 7, 11));
    let e = get("PaqCI");
    assert_eq!((e.site.as_slice(), e.cut_top, e.cut_bottom), (&b"CACCTGC"[..], 11, 15));
}

#[test]
fn the_table_text_is_parsed_strictly() {
    let ok = parse_enzymes("# comment\n\nFooI\tG^AATTC\t1\nBarI\tGGTCTC(1/5)\t0\nBazI\tGC^NNNN_NNGC\t1\n").unwrap();
    assert_eq!(ok.len(), 3);
    assert_eq!((ok[0].cut_top, ok[0].cut_bottom, ok[0].commercial), (1, 5, true));
    assert_eq!((ok[1].cut_top, ok[1].cut_bottom, ok[1].commercial), (7, 11, false));
    assert_eq!((ok[2].site.as_slice(), ok[2].cut_top, ok[2].cut_bottom), (&b"GCNNNNNNGC"[..], 2, 6));
    // a site with a left-hand cut: counted from the 3' end of the site
    let left = parse_enzymes("TspX\tCASTG(2/-7)\t1\n").unwrap();
    assert_eq!((left[0].cut_top, left[0].cut_bottom), (7, -2));
    for bad in [
        "OnlyName\n",
        "X\tGAATTC\t1\n",                 // no cut marked
        "X\tG^AATTC\tmaybe\n",            // bad flag
        "X\tG^AATXC\t1\n",                // not an IUPAC letter
        "X\tG^^AATTC\t1\n",               // two cuts
        "X\t^\t1\n",                      // empty site
        "X\tGGTCTC(1/x)\t1\n",            // bad number
        "X\tGGTCTC(1/5\t1\n",             // unclosed
        "X\tGGTCTC(1/99999)\t1\n",        // absurd offset
        "X\tG^AATTC\t1\nX\tG^AATTC\t1\n", // duplicate name
        "X\tG^AATTC\t1\textra\n",         // too many columns
        "\tG^AATTC\t1\n",                 // empty name
    ] {
        assert!(matches!(parse_enzymes(bad), Err(BioError::BadEnzymeTable { .. })), "{bad:?}");
    }
}

#[test]
fn bsai_cuts_downstream_on_the_forward_strand() {
    let s = sites_of(b"AAGGTCTCAAAAAA", Topology::Linear, "BsaI");
    assert_eq!(s.len(), 1);
    assert_eq!((s[0].strand, s[0].site_start, s[0].cut_top, s[0].cut_bottom), (Strand::Forward, 2, 9, 13));
    assert_eq!(s[0].enzyme, index("BsaI"));
}

#[test]
fn bsai_on_the_reverse_strand_counts_its_cuts_leftwards() {
    let s = sites_of(b"TTTTTTGAGACCAA", Topology::Linear, "BsaI");
    assert_eq!(s.len(), 1);
    assert_eq!((s[0].strand, s[0].site_start, s[0].cut_top, s[0].cut_bottom), (Strand::Reverse, 6, 1, 5));
}

#[test]
fn a_palindromic_site_is_reported_once_and_overlapping_sites_each_count() {
    let s = sites_of(b"AAGAATTCAA", Topology::Linear, "EcoRI");
    assert_eq!(s.len(), 1);
    assert_eq!((s[0].strand, s[0].cut_top, s[0].cut_bottom), (Strand::Forward, 3, 7));
    // BccI CCATC(4/5) overlaps itself by one base: CCATCCATC has sites at 0 and 4
    let padded: Vec<u8> = [&b"AAAAAAAAAAAA"[..], b"CCATCCATC", b"AAAAAAAAAAAA"].concat();
    let s = sites_of(&padded, Topology::Linear, "BccI");
    assert_eq!(s.iter().map(|c| c.site_start).collect::<Vec<_>>(), vec![12, 16]);
    // a four-cutter site next to a copy of itself
    let s = sites_of(b"CCGGCCGG", Topology::Circular, "HpaII");
    assert_eq!(s.iter().map(|c| c.site_start).collect::<Vec<_>>(), vec![0, 4]);
}

#[test]
fn case_and_ambiguity_codes_in_the_sequence() {
    let upper = sites_of(b"TTGAATTCTT", Topology::Linear, "EcoRI");
    assert_eq!(sites_of(b"ttgaattctt", Topology::Linear, "EcoRI"), upper);
    assert_eq!(upper.len(), 1);
    // an N over the site hides it; so does any other ambiguity code over a fixed base
    assert!(sites_of(b"TTGAANTCTT", Topology::Linear, "EcoRI").is_empty());
    assert!(sites_of(b"TTGAARTCTT", Topology::Linear, "EcoRI").is_empty());
    // but a site written with N matches any base there (BglI: GCCNNNN^NGGC)
    assert_eq!(sites_of(b"AGCCACGTTGGCA", Topology::Linear, "BglI").len(), 1);
}

#[test]
fn a_site_across_the_origin_is_found_once_on_a_circle_and_not_on_a_line() {
    // EcoRI GAATTC split as ...GAA | TTC...: starts at 7 in a 10-base circle
    let seq = b"TTCAAAAGAA";
    let circ = sites_of(seq, Topology::Circular, "EcoRI");
    assert_eq!(circ.len(), 1);
    assert_eq!((circ[0].site_start, circ[0].strand, circ[0].cut_top, circ[0].cut_bottom), (7, Strand::Forward, 8, 2));
    assert!(sites_of(seq, Topology::Linear, "EcoRI").is_empty());
    // rotation invariance: the same circle started elsewhere finds the same site
    let rot = b"AAAAGAATTC";
    let r = sites_of(rot, Topology::Circular, "EcoRI");
    assert_eq!((r.len(), r[0].site_start, r[0].cut_top), (1, 4, 5));
    // a cut that lands exactly after the last base is 0 on a circle: G | AATTC across the origin
    let end = sites_of(b"AATTCAAAAG", Topology::Circular, "EcoRI");
    assert_eq!(end.len(), 1);
    assert_eq!((end[0].site_start, end[0].cut_top, end[0].cut_bottom), (9, 0, 4));
}

#[test]
fn cuts_that_fall_off_a_linear_sequence_are_not_cuts() {
    // BsaI GGTCTC(1/5): the top cut is 1 base past the site, the bottom cut 5, and both must fall
    // between two bases: the shortest sequence that works is the site, 5 bases, and one more
    for tail in 0..5 {
        let seq = [&b"AAGGTCTC"[..], &b"AAAAA"[..][..tail]].concat();
        assert!(sites_of(&seq, Topology::Linear, "BsaI").is_empty(), "{} bases after the site", tail);
    }
    assert_eq!(sites_of(b"AAGGTCTCAAAAAA", Topology::Linear, "BsaI").len(), 1);
    assert!(sites_of(b"AAGGTCTCAAAAA", Topology::Linear, "BsaI").is_empty());
    // on a circle the same cut wraps round to the start
    let c = sites_of(b"AAGGTCTC", Topology::Circular, "BsaI");
    assert_eq!(c.len(), 1);
    assert_eq!((c[0].cut_top, c[0].cut_bottom), (1, 5));
}

#[test]
fn degenerate_inputs_give_no_sites_and_no_panic() {
    assert!(find_sites(b"", Topology::Linear, &[0, 1, 2]).unwrap().is_empty());
    assert!(find_sites(b"", Topology::Circular, &[0]).unwrap().is_empty());
    assert!(find_sites(b"GAATTC", Topology::Linear, &[usize::MAX, 99_999]).unwrap().is_empty());
    assert!(find_sites(b"G", Topology::Circular, &[index("EcoRI")]).unwrap().is_empty());
    assert!(find_sites(b"GAATT", Topology::Circular, &[index("EcoRI")]).unwrap().is_empty());
    // an enzyme listed twice is searched once
    let i = index("EcoRI");
    assert_eq!(find_sites(b"TTGAATTCTT", Topology::Linear, &[i, i]).unwrap().len(), 1);
}

#[test]
fn choose_by_literal_sequence() {
    let seq = b"AAGAATTCAAGGATCCAAGAATTCAA"; // EcoRI x2, BamHI x1
    let t = Topology::Linear;
    let uniq = choose(seq, t, &EnzymeFilter::Unique);
    let two = choose(seq, t, &EnzymeFilter::TwoCutters);
    assert!(uniq.contains(&index("BamHI")) && !uniq.contains(&index("EcoRI")));
    assert!(two.contains(&index("EcoRI")) && !two.contains(&index("BamHI")));
    let named = choose(seq, t, &EnzymeFilter::Names(vec!["ecori".into(), "NoSuchI".into(), "HindIII".into()]));
    assert_eq!(named, vec![index("EcoRI"), index("HindIII")]); // table order, any case, cutting or not
    let comm = choose(seq, t, &EnzymeFilter::Commercial);
    assert!(comm.contains(&index("EcoRI")) && comm.contains(&index("BamHI")) && !comm.contains(&index("HindIII")));
    assert!(comm.windows(2).all(|w| w[0] < w[1]));
}

// ---- exactness on big sequences, the site cap, and the single pass checked against brute force ----

/// A repeatable stream of pseudo-random numbers
fn xorshift(seed: u64) -> impl FnMut() -> u64 {
    let mut x = seed;
    move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    }
}

fn random_seq(n: usize, alphabet: &[u8], seed: u64) -> Vec<u8> {
    let mut next = xorshift(seed);
    (0..n).map(|_| alphabet[((next() >> 20) % alphabet.len() as u64) as usize]).collect()
}

fn complement_base(b: u8) -> u8 {
    match b {
        b'A' => b'T',
        b'T' => b'A',
        b'C' => b'G',
        _ => b'C',
    }
}

/// 4.6 Mb with exactly one site of the last enzyme in the table, planted in a background that cannot
/// contain one. Everything before it in the table has plenty of sites (at least a million between them).
fn genome_with_the_last_enzymes_only_site() -> (Vec<u8>, usize) {
    let last = enzymes().len() - 1;
    let site = &enzymes()[last].site;
    // The background leaves out a base the site needs and its complement, so on neither strand can it hold the site.
    let needed = *site.iter().find(|b| b"ACGT".contains(b)).unwrap();
    let alphabet: Vec<u8> = b"ACGT".iter().copied().filter(|&b| b != needed && b != complement_base(needed)).collect();
    let mut seq = random_seq(4_600_000, &alphabet, 0x9E37_79B9_7F4A_7C15);
    let planted: Vec<u8> = site.iter().map(|&c| if b"ACGT".contains(&c) { c } else { b"ACGT"[(first_base_index(c)) as usize] }).collect();
    seq[2_000_000..2_000_000 + planted.len()].copy_from_slice(&planted);
    (seq, last)
}

/// The first base (as an index into ACGT) an IUPAC letter allows
fn first_base_index(c: u8) -> u8 {
    match c {
        b'C' | b'S' | b'M' | b'B' | b'Y' => 1,
        b'G' | b'K' => 2,
        b'T' => 3,
        _ => 0,
    }
}

#[test]
fn unique_is_exact_even_when_the_sites_of_the_earlier_enzymes_pass_the_cap() {
    let (seq, last) = genome_with_the_last_enzymes_only_site();
    assert_eq!(find_sites(&seq, Topology::Circular, &[last]).unwrap().len(), 1, "the plant must be the only site");
    // searching every enzyme at once is too much, and says so ...
    let all: Vec<usize> = (0..enzymes().len()).collect();
    assert!(matches!(find_sites(&seq, Topology::Circular, &all), Err(BioError::TooManySites { .. })));
    // ... but choosing is exact
    for topology in [Topology::Circular, Topology::Linear] {
        let unique = choose(&seq, topology, &EnzymeFilter::Unique);
        assert!(unique.contains(&last), "{topology:?}: the last enzyme cuts once");
        assert!(!choose(&seq, topology, &EnzymeFilter::TwoCutters).contains(&last));
        assert!(choose(&seq, topology, &EnzymeFilter::Commercial).contains(&last));
    }
}

#[test]
fn more_sites_than_the_cap_is_an_error_not_a_truncation() {
    let mboi = index("MboI");
    // MboI ^GATC: a run of r copies has r - 2 sites that cut between two bases of the line
    let at_cap = b"GATC".repeat(1_000_002);
    assert_eq!(find_sites(&at_cap, Topology::Linear, &[mboi]).unwrap().len(), 1_000_000);
    let over = b"GATC".repeat(1_000_003);
    let err = find_sites(&over, Topology::Linear, &[mboi]).unwrap_err();
    assert_eq!(err, BioError::TooManySites { max: bench_bio::MAX_SITES });
    assert_eq!(err.to_string(), "more than 1000000 sites; choose fewer enzymes");
    // choose has no cap to run into: MboI cuts a lot, so it is neither unique nor a two-cutter
    assert!(!choose(&over, Topology::Linear, &EnzymeFilter::Unique).contains(&mboi));
    assert!(choose(&over, Topology::Linear, &EnzymeFilter::Commercial).contains(&mboi));
}

#[test]
#[ignore = "timing: run with --release --ignored --nocapture"]
fn choose_unique_on_bacterial_sized_genomes_takes_under_two_seconds() {
    // Random A/C/G/T: nearly every enzyme has 3 sites early on, and the pass stops early.
    // Random A/C/G only: any enzyme whose site needs both A and T never matches, so it is never
    // retired and the pass must read the whole sequence. That is the slow case.
    for (name, alphabet, n) in
        [("ACGT 4.6 Mb", &b"ACGT"[..], 4_600_000), ("ACG 4.6 Mb, no early stop", b"ACG", 4_600_000), ("ACG 15 Mb, no early stop", b"ACG", 15_000_000)]
    {
        let seq = random_seq(n, alphabet, 88_172_645_463_325_252);
        let start = std::time::Instant::now();
        let unique = choose(&seq, Topology::Circular, &EnzymeFilter::Unique);
        let took = start.elapsed();
        println!("choose(Unique) on {name}: {} enzymes in {took:?}", unique.len());
        assert!(took.as_secs_f64() < 2.0, "{name}: took {took:?}");
    }
}

/// Letters an IUPAC code stands for
fn letters(c: u8) -> &'static [u8] {
    match c {
        b'A' => b"A",
        b'C' => b"C",
        b'G' => b"G",
        b'T' => b"T",
        b'R' => b"AG",
        b'Y' => b"CT",
        b'S' => b"CG",
        b'W' => b"AT",
        b'K' => b"GT",
        b'M' => b"AC",
        b'B' => b"CGT",
        b'D' => b"AGT",
        b'H' => b"ACT",
        b'V' => b"ACG",
        _ => b"ACGT",
    }
}

fn complement_code(c: u8) -> u8 {
    match c {
        b'A' => b'T',
        b'T' => b'A',
        b'C' => b'G',
        b'G' => b'C',
        b'R' => b'Y',
        b'Y' => b'R',
        b'K' => b'M',
        b'M' => b'K',
        b'B' => b'V',
        b'V' => b'B',
        b'D' => b'H',
        b'H' => b'D',
        other => other,
    }
}

/// Every site by the definition, one start and one strand at a time: (start, reverse, cut_top, cut_bottom)
fn brute_force(seq: &[u8], circular: bool, e: &Enzyme) -> std::collections::BTreeSet<(usize, bool, usize, usize)> {
    let (n, q) = (seq.len(), e.site.len());
    let reverse_site: Vec<u8> = e.site.iter().rev().map(|&c| complement_code(c)).collect();
    let mut out = std::collections::BTreeSet::new();
    if q > n {
        return out;
    }
    let strands: Vec<(bool, &Vec<u8>)> = if reverse_site == e.site { vec![(false, &e.site)] } else { vec![(false, &e.site), (true, &reverse_site)] };
    let starts = if circular { n } else { n - q + 1 };
    for s in 0..starts {
        for &(reverse, site) in &strands {
            let hit = site.iter().enumerate().all(|(j, &c)| {
                let b = seq[(s + j) % n].to_ascii_uppercase();
                if b"ACGT".contains(&b) { letters(c).contains(&b) } else { c == b'N' }
            });
            if !hit {
                continue;
            }
            let (top, bottom) = (i64::from(e.cut_top), i64::from(e.cut_bottom));
            let (s, q, n) = (s as i64, q as i64, n as i64);
            let (t, b) = if reverse { (s + q - bottom, s + q - top) } else { (s + top, s + bottom) };
            let fix = |p: i64| {
                if circular {
                    Some(p.rem_euclid(n) as usize)
                } else if (1..n).contains(&p) {
                    Some(p as usize)
                } else {
                    None
                }
            };
            if let (Some(t), Some(b)) = (fix(t), fix(b)) {
                out.insert((s as usize, reverse, t, b));
            }
        }
    }
    out
}

#[test]
fn the_single_pass_agrees_with_checking_every_start_one_enzyme_at_a_time() {
    // mostly bases, some N/R/Y, mixed case: ambiguity codes in the sequence only ever match a site N
    let alphabet = b"ACGTACGTACGTACGTACGTacgtNRYn";
    let all: Vec<usize> = (0..enzymes().len()).collect();
    let mut total = 0;
    for (n, seed) in [(6000usize, 1u64), (300, 2), (40, 3), (9, 4), (5, 5)] {
        let seq = random_seq(n, alphabet, 0xC0FFEE + seed);
        for topology in [Topology::Linear, Topology::Circular] {
            let circular = topology == Topology::Circular;
            let found = find_sites(&seq, topology, &all).unwrap();
            for (i, e) in enzymes().iter().enumerate() {
                let want = brute_force(&seq, circular, e);
                let got: std::collections::BTreeSet<_> =
                    found.iter().filter(|c| c.enzyme == i).map(|c| (c.site_start, c.strand == Strand::Reverse, c.cut_top, c.cut_bottom)).collect();
                assert_eq!(got.len(), found.iter().filter(|c| c.enzyme == i).count(), "{} twice", e.name);
                assert_eq!(got, want, "{} on {n} bases, {topology:?}", e.name);
                total += want.len();
            }
            // choose agrees with counting the brute-force sites
            let count = |i: usize| brute_force(&seq, circular, &enzymes()[i]).len();
            let by = |f: &dyn Fn(usize) -> bool| -> Vec<usize> { all.iter().copied().filter(|&i| f(i)).collect() };
            assert_eq!(choose(&seq, topology, &EnzymeFilter::Unique), by(&|i| count(i) == 1), "unique, {n} {topology:?}");
            assert_eq!(choose(&seq, topology, &EnzymeFilter::TwoCutters), by(&|i| count(i) == 2), "two, {n} {topology:?}");
            assert_eq!(choose(&seq, topology, &EnzymeFilter::Commercial), by(&|i| count(i) >= 1), "commercial, {n} {topology:?}");
        }
    }
    assert!(total > 5000, "only {total} sites compared");
}

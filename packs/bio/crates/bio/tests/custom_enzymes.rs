//! Enzymes a session defines itself: the notation, the cuts they make, and the fragments they
//! leave.
//!
//! The reference is Biopython, run as an oracle over the same two enzymes
//! (`tests/oracle/dump_custom.py`, frozen in `tests/oracle/expected/custom_enzymes.json`). It has
//! no I-SceI either, so the oracle builds a custom enzyme out of the site and the two cut
//! positions, and then computes the rest by itself: where the sites are on both strands, which gap
//! each strand is cut at, the fragment lengths, and the overhang's sign and length. Its
//! `elucidate()` writing `TAGGG_ATAA^CAGGGTAAT` back is a check of the notation, by code that has
//! never seen LifeCraft's parser.

use bench_bio::{
    BioError, CUSTOM_NAME_LEN, CUSTOM_SITE_LEN, EndKind, Enzyme, EnzymeFilter, choose_in, digest_with, find_sites_in, index_of_in, parse_custom, table_with,
};
use bench_core::{Record, Strand, Topology};
use serde_json::Value;

const ORACLE: &str = include_str!("../../../tests/oracle/expected/custom_enzymes.json");

/// I-SceI, the homing endonuclease UC-LIFE-01's plant vector carries two sites of
const I_SCE_I: (&str, &str) = ("I-SceI", "TAGGG_ATAA^CAGGGTAAT");
/// A lab's own site: not palindromic, a 5′ overhang of three bases
const LAB: (&str, &str) = ("Lab.ins1", "AT^GCA_GT");

fn oracle() -> Vec<Value> {
    serde_json::from_str::<Value>(ORACLE).expect("the oracle JSON parses").as_array().expect("a list of entries").clone()
}

fn defined(which: (&str, &str)) -> Enzyme {
    parse_custom(which.0, which.1).unwrap_or_else(|e| panic!("{} {}: {e}", which.0, which.1))
}

/// The table a session with these enzymes uses, and the index of each one in it
fn table(custom: &[Enzyme]) -> Vec<Enzyme> {
    table_with(custom).into_owned()
}

fn record(seq: &str, topology: Topology) -> Record {
    Record { name: "test".into(), topology, seq: seq.as_bytes().to_vec(), ..Default::default() }
}

#[test]
fn a_custom_enzyme_is_parsed_from_the_tables_own_notation() {
    let e = defined(I_SCE_I);
    assert_eq!(String::from_utf8_lossy(&e.site), "TAGGGATAACAGGGTAAT");
    assert_eq!((e.cut_top, e.cut_bottom), (9, 5), "the top strand is cut after base 9, the bottom after base 5");
    assert!(e.custom && !e.commercial, "it is nobody's product: {e:?}");
    assert_eq!(e.name, "I-SceI", "the name keeps the case it was given");
    let lab = defined(LAB);
    assert_eq!((String::from_utf8_lossy(&lab.site).to_string(), lab.cut_top, lab.cut_bottom), ("ATGCAGT".to_string(), 2, 5));
    // the Type IIS form of the notation works too: the cuts are counted from the 3' end of the site
    let iis = defined(("Lab.iis", "CACCTGC(4/8)"));
    assert_eq!((iis.cut_top, iis.cut_bottom), (11, 15));
    // and a palindrome needs one mark: the bottom cut is the mirror of the top one
    let mirror = defined(("Lab.pal", "G^AATTC"));
    assert_eq!((mirror.cut_top, mirror.cut_bottom), (1, 5));
}

#[test]
fn i_sce_i_leaves_the_four_base_three_prime_overhang_it_is_known_for() {
    // The standard description of I-SceI is a 4-nt 3' overhang. Both numbers are derived here from
    // the cut positions, the way `digest` derives an end: `bottom - top` is the overhang, negative
    // for a 3' one.
    let e = defined(I_SCE_I);
    let overhang = i64::from(e.cut_bottom) - i64::from(e.cut_top);
    assert_eq!(overhang, -4, "4 bases, sticking out on the 3' strand");
    // the bases of that overhang are the site's own, between the two cuts
    let bases = &e.site[5..9];
    assert_eq!(String::from_utf8_lossy(bases), "ATAA");
    // and the oracle, which was told only the site and the two cuts, says the same
    for entry in oracle().iter().filter(|e| e["enzyme"] == "I-SceI") {
        assert_eq!(entry["ovhg"], 4, "Biopython's sign is the opposite of ours: {entry}");
        assert_eq!(entry["overhang_kind"], "three_prime", "{entry}");
        assert_eq!(entry["overhang_bases"], "ATAA", "{entry}");
        assert_eq!(entry["notation"], I_SCE_I.1, "Biopython writes the notation back: {entry}");
    }
}

#[test]
fn a_name_or_a_site_outside_the_rules_is_refused() {
    // a name is 1 to 40 characters of letters, digits, "-", "_" and "."
    for name in ["", "I SceI", "I/SceI", "I;SceI", "eco\u{0}RI", "\u{1b}[31mred", "é-SceI", &"A".repeat(*CUSTOM_NAME_LEN.end() + 1)] {
        let e = parse_custom(name, I_SCE_I.1).expect_err(name);
        assert!(matches!(e, BioError::BadCustomEnzyme { .. }), "{name:?}: {e}");
        assert!(e.to_string().contains("enzyme name"), "{name:?}: {e}");
    }
    for name in ["I-SceI", "PI-PspI", "Lab.ins1", "x", "A_1", &"A".repeat(*CUSTOM_NAME_LEN.end())] {
        assert!(parse_custom(name, I_SCE_I.1).is_ok(), "{name:?} is a usable name");
    }
    // a site is 4 to 40 IUPAC letters with its cuts marked
    for site in ["", "G^A", "GAATTC", "G^AZTTC", "G^AATTC(1/5)", "GGTCTC(1/", "GGTCTC(x/5)", "G^AA^TTC", &format!("A^{}", "A".repeat(41))] {
        let e = parse_custom("Lab.x", site).expect_err(site);
        assert!(matches!(e, BioError::BadCustomEnzyme { .. }), "{site:?}: {e}");
    }
    // a cut before the first base of the site, or after its last, is legal notation: an enzyme
    // that cuts at the edge of its site exists (and `^GAATTC` is how the table writes it)
    assert_eq!(defined(("Lab.edge", "^GAATTC")).cut_top, 0);
    // IUPAC letters are allowed, exactly as the built-in table allows them
    let n = defined(("Lab.n", "GGN^NCC"));
    assert_eq!(String::from_utf8_lossy(&n.site), "GGNNCC");
    // the site is upper-cased, so a lower-case one means the same enzyme
    assert_eq!(defined(("Lab.lower", "g^aattc")).site, b"GAATTC".to_vec());
}

#[test]
fn the_session_table_is_the_built_in_table_and_then_the_custom_ones() {
    let built_in = bench_bio::enzymes();
    assert!(index_of_in(built_in, "I-SceI").is_none(), "the built-in table holds no homing endonuclease");
    let custom = vec![defined(I_SCE_I), defined(LAB)];
    let table = table(&custom);
    assert_eq!(table.len(), built_in.len() + 2);
    assert_eq!(index_of_in(&table, "i-scei"), Some(built_in.len()), "found whatever its case");
    assert_eq!(index_of_in(&table, "Lab.INS1"), Some(built_in.len() + 1));
    // a built-in enzyme keeps its index, so nothing that holds an index means another enzyme now
    assert_eq!(index_of_in(&table, "EcoRI"), index_of_in(built_in, "EcoRI"));
    // with no custom enzymes the table is the built-in one, not a copy of it
    assert!(matches!(table_with(&[]), std::borrow::Cow::Borrowed(_)));
}

/// Every oracle case: the sites are found where Biopython finds them, on both strands and across
/// the origin of a circle.
#[test]
fn the_cuts_are_where_the_oracle_says_they_are() {
    let mut checked = 0usize;
    for entry in oracle() {
        let name = entry["enzyme"].as_str().unwrap_or_default();
        let notation = entry["notation"].as_str().unwrap_or_default();
        let custom = vec![defined((name, notation))];
        let table = table(&custom);
        let index = index_of_in(&table, name).expect("the enzyme is in the session's table");
        let seq = entry["seq"].as_str().unwrap_or_default().as_bytes().to_vec();
        let circular = entry["topology"] == "circular";
        let topology = if circular { Topology::Circular } else { Topology::Linear };
        let want: Vec<usize> = entry["cuts"].as_array().cloned().unwrap_or_default().iter().filter_map(|c| c.as_u64().map(|v| v as usize)).collect();
        let found = find_sites_in(&table, &seq, topology, &[index]).unwrap_or_else(|e| panic!("{entry}: {e}"));
        let mut cuts: Vec<usize> = found.iter().map(|c| c.cut_top).collect();
        cuts.sort_unstable();
        assert_eq!(cuts, want, "{} on {}: {entry}", name, entry["case"]);
        // the overhang the ends keep, from the two cut positions of each site
        for site in &found {
            let span = i64::try_from(site.cut_bottom).unwrap_or(0) - i64::try_from(site.cut_top).unwrap_or(0);
            let kind = if span == 0 {
                "blunt"
            } else if span > 0 {
                "five_prime"
            } else {
                "three_prime"
            };
            // on a circle a cut can be reduced past the other one, so only the straight cases
            if !circular {
                assert_eq!(kind, entry["overhang_kind"].as_str().unwrap_or_default(), "{entry}");
            }
        }
        checked += 1;
    }
    assert_eq!(checked, 8, "every oracle case was checked");
}

#[test]
fn two_i_sce_i_sites_are_found_on_the_forward_strand_with_their_cuts() {
    let custom = vec![defined(I_SCE_I)];
    let table = table(&custom);
    let index = index_of_in(&table, "I-SceI").unwrap_or_default();
    let seq = "CCCCTAGGGATAACAGGGTAATGGGGGGGGGGTAGGGATAACAGGGTAATAAAA";
    let found = find_sites_in(&table, seq.as_bytes(), Topology::Linear, &[index]).unwrap_or_default();
    assert_eq!(found.len(), 2, "{found:?}");
    for (site, start) in found.iter().zip([4usize, 32]) {
        assert_eq!(site.site_start, start, "{site:?}");
        assert_eq!(site.strand, Strand::Forward);
        assert_eq!(site.cut_top, start + 9, "the top strand is cut after base 9 of the site");
        assert_eq!(site.cut_bottom, start + 5, "the bottom strand after base 5, which leaves a 3' overhang");
    }
}

#[test]
fn a_non_palindromic_site_is_found_on_the_reverse_strand_too() {
    let custom = vec![defined(I_SCE_I), defined(LAB)];
    let table = table(&custom);
    for (name, seq, start, top, bottom) in [
        // the reverse complement of the I-SceI site, at 0-based 4
        ("I-SceI", "TTTTATTACCCTGTTATCCCTACCCCCCCC", 4usize, 17usize, 13usize),
        // and of the lab's own site
        ("Lab.ins1", "TTTTACTGCATCCCCCCCC", 4, 6, 9),
    ] {
        let index = index_of_in(&table, name).unwrap_or_default();
        let found = find_sites_in(&table, seq.as_bytes(), Topology::Linear, &[index]).unwrap_or_default();
        assert_eq!(found.len(), 1, "{name}: {found:?}");
        let site = found.first().copied().unwrap_or_else(|| panic!("{name}"));
        // the enzyme's own top strand is our bottom strand, so its offsets count leftwards
        assert_eq!((site.site_start, site.strand, site.cut_top, site.cut_bottom), (start, Strand::Reverse, top, bottom), "{name}");
    }
}

#[test]
fn a_site_across_the_origin_of_a_circle_is_found_once() {
    let custom = vec![defined(I_SCE_I)];
    let table = table(&custom);
    let index = index_of_in(&table, "I-SceI").unwrap_or_default();
    // the last nine bases of the site end the sequence; its first nine begin it
    let seq = "CAGGGTAATGGGGGGGGGGGGGGGGTAGGGATAA";
    let found = find_sites_in(&table, seq.as_bytes(), Topology::Circular, &[index]).unwrap_or_default();
    assert_eq!(found.len(), 1, "{found:?}");
    let site = found.first().copied().unwrap_or_else(|| panic!("no site"));
    assert_eq!((site.site_start, site.cut_top), (25, 0), "the cut after base 9 of the site is the origin itself");
    // and on a line the same bases hold no site at all
    assert!(find_sites_in(&table, seq.as_bytes(), Topology::Linear, &[index]).unwrap_or_default().is_empty());
}

#[test]
fn the_fragments_and_their_overhangs_are_what_the_oracle_says() {
    for entry in oracle() {
        let Some(want) = entry["fragments"].as_array().cloned() else { continue };
        let name = entry["enzyme"].as_str().unwrap_or_default();
        let custom = vec![defined((name, entry["notation"].as_str().unwrap_or_default()))];
        let table = table(&custom);
        let index = index_of_in(&table, name).unwrap_or_default();
        let rec = record(entry["seq"].as_str().unwrap_or_default(), Topology::Linear);
        let (fragments, notices) = digest_with(&table, &rec, &[index]).unwrap_or_else(|e| panic!("{entry}: {e}"));
        assert!(notices.is_empty(), "{entry}: {notices:?}");
        // the oracle's pieces are top-strand lengths, which is what a gel shows
        let lengths: Vec<u64> = fragments.iter().map(|f| f.top_strand().len() as u64).collect();
        let wanted: Vec<u64> = want.iter().filter_map(Value::as_u64).collect();
        assert_eq!(lengths, wanted, "{} on {}: {entry}", name, entry["case"]);
        let kind = if entry["overhang_kind"] == "three_prime" { EndKind::ThreePrime } else { EndKind::FivePrime };
        // an end's bases are read along the top strand, so a site on the reverse strand shows the
        // reverse complement of the enzyme's own overhang
        let found = find_sites_in(&table, &rec.seq, Topology::Linear, &[index]).unwrap_or_default();
        let reverse = found.iter().any(|c| c.strand == Strand::Reverse);
        let own = entry["overhang_bases"].as_str().unwrap_or_default().as_bytes().to_vec();
        let bases = String::from_utf8_lossy(&if reverse { bench_bio::revcomp(&own) } else { own }).to_string();
        // every end a cut made is that overhang; the two outer ends were never cut
        for f in &fragments {
            for (end, outer) in [(&f.left, f.source.start == 0), (&f.right, f.source.start + f.source.len == rec.seq.len())] {
                if !end.cut {
                    assert!(outer, "only an outer end is uncut: {f:?}");
                    continue;
                }
                assert_eq!(end.kind, kind, "{entry}");
                assert_eq!(String::from_utf8_lossy(&end.bases), bases, "{entry}");
            }
        }
    }
}

#[test]
fn a_custom_enzyme_can_be_chosen_by_name_and_counted_like_any_other() {
    let custom = vec![defined(I_SCE_I)];
    let table = table(&custom);
    let seq = "CCCCTAGGGATAACAGGGTAATGGGGGGGGGGTAGGGATAACAGGGTAATAAAA".as_bytes().to_vec();
    let index = index_of_in(&table, "I-SceI").unwrap_or_default();
    assert_eq!(choose_in(&table, &seq, Topology::Linear, &EnzymeFilter::Names(vec!["i-scei".into()])), vec![index]);
    // and the filters that count sites find it: two sites, so it is a two-cutter and not unique
    assert!(choose_in(&table, &seq, Topology::Linear, &EnzymeFilter::TwoCutters).contains(&index));
    assert!(!choose_in(&table, &seq, Topology::Linear, &EnzymeFilter::Unique).contains(&index));
    // `Commercial` is about buying the enzyme, and nobody sells a session's own
    assert!(!choose_in(&table, &seq, Topology::Linear, &EnzymeFilter::Commercial).contains(&index));
}

#[test]
fn the_longest_and_shortest_sites_the_rules_allow_still_work() {
    let short = defined(("Lab.4", "AC^GT"));
    assert_eq!(short.site.len(), *CUSTOM_SITE_LEN.start());
    let long_site: String = "ACGT".repeat(10);
    let long = defined(("Lab.40", &format!("ACGTACGTAC^{}", &long_site[10..])));
    assert_eq!(long.site.len(), *CUSTOM_SITE_LEN.end());
    let custom = vec![short, long];
    let table = table(&custom);
    let rec = record(&format!("TTTT{long_site}TTTT"), Topology::Linear);
    let which: Vec<usize> = ["Lab.4", "Lab.40"].iter().filter_map(|n| index_of_in(&table, n)).collect();
    assert_eq!(which.len(), 2);
    // both cut, and nothing panics on a site as long as the rules allow
    let (fragments, _) = digest_with(&table, &rec, &which).unwrap_or_else(|e| panic!("{e}"));
    assert!(fragments.len() > 1, "{fragments:?}");
}

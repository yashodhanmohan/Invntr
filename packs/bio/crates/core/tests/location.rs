//! The GenBank location grammar: parse to 0-based half-open spans and write back the same text.

use bench_core::{Location, LocationOp, Strand};

const LEN: usize = 1000;

fn spans(loc: &Location) -> Vec<(usize, usize, Strand)> {
    loc.spans.iter().map(|s| (s.start, s.end, s.strand)).collect()
}

fn parse(s: &str) -> Location {
    Location::parse(s, LEN).unwrap_or_else(|e| panic!("{s}: {e}"))
}

#[test]
fn single_base() {
    let l = parse("10");
    assert_eq!(spans(&l), vec![(9, 10, Strand::Forward)]);
    assert_eq!(l.op, LocationOp::Single);
    assert_eq!(l.len(), 1);
}

#[test]
fn range() {
    let l = parse("10..20");
    assert_eq!(spans(&l), vec![(9, 20, Strand::Forward)]);
    assert_eq!(l.len(), 11);
}

#[test]
fn complement_range() {
    assert_eq!(spans(&parse("complement(10..20)")), vec![(9, 20, Strand::Reverse)]);
}

#[test]
fn partial_both_ends() {
    let l = parse("<10..>20");
    assert_eq!(spans(&l), vec![(9, 20, Strand::Forward)]);
    let s = &l.spans[0];
    assert!(s.partial_start && s.partial_end);
}

#[test]
fn join_two_spans() {
    let l = parse("join(1..5,10..20)");
    assert_eq!(spans(&l), vec![(0, 5, Strand::Forward), (9, 20, Strand::Forward)]);
    assert_eq!(l.op, LocationOp::Join);
    assert_eq!(l.len(), 16);
}

#[test]
fn complement_join_is_in_biological_order() {
    let l = parse("complement(join(1..5,10..20))");
    assert_eq!(spans(&l), vec![(9, 20, Strand::Reverse), (0, 5, Strand::Reverse)]);
    assert_eq!(l.op, LocationOp::Join);
}

#[test]
fn order() {
    let l = parse("order(1..5,10..20)");
    assert_eq!(l.op, LocationOp::Order);
    assert_eq!(spans(&l), vec![(0, 5, Strand::Forward), (9, 20, Strand::Forward)]);
}

#[test]
fn between() {
    let l = parse("5^6");
    assert_eq!(l.spans.len(), 1);
    assert!(l.spans[0].between);
    assert_eq!(l.len(), 0);
}

#[test]
fn remote_is_verbatim() {
    let l = parse("J00194.1:100..202");
    assert!(l.spans.is_empty());
    assert_eq!(l.verbatim.as_deref(), Some("J00194.1:100..202"));
}

#[test]
fn every_form_writes_back_as_read() {
    for s in [
        "10",
        "10..20",
        "complement(10..20)",
        "<10..>20",
        "join(1..5,10..20)",
        "complement(join(1..5,10..20))",
        "order(1..5,10..20)",
        "5^6",
        "J00194.1:100..202",
        // forms seen in the corpus
        "complement(<23231)",
        "21737..>21737",
        "<1..>499",
        "order(10..20,40..50,complement(70..80))",
        "complement(order(5..9,30..35))",
        "join(5191..5243,1..31)",
        "complement(join(5188..5243,1..16))",
    ] {
        let l = Location::parse(s, 100_000).unwrap_or_else(|e| panic!("{s}: {e}"));
        assert_eq!(l.to_genbank(), s, "{s}");
    }
}

#[test]
fn out_of_bounds_is_an_error() {
    assert!(Location::parse("join(1..5,10..200)", 100).is_err());
    assert!(Location::parse("101", 100).is_err());
    assert!(Location::parse("0..5", 100).is_err());
}

#[test]
fn garbage_is_an_error_not_a_panic() {
    for s in ["", "join(", "join(1..5,", "complement(", "..", "1..", "<", "99999999999999999999999", "join()", "1..5)", ")"] {
        assert!(Location::parse(s, LEN).is_err(), "{s:?}");
    }
}

#[test]
fn deep_nesting_is_an_error_not_a_stack_overflow() {
    let deep = format!("{}1..5{}", "complement(".repeat(100_000), ")".repeat(100_000));
    assert!(Location::parse(&deep, LEN).is_err());
    let deep = format!("{}1..5{}", "join(".repeat(40), ")".repeat(40));
    assert!(Location::parse(&deep, LEN).is_err());
}

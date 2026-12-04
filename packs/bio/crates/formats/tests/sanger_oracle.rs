//! The ABIF `.ab1` reader against Biopython's frozen answers (`expected/sanger.json`) for the
//! committed real files, and the synthetic files that drive the channel law, signed channels and
//! the length-disagreement rule. Hostile `.ab1` input lives in `hostile.rs`.

mod common;

use bench_formats::read_trace;
use serde_json::Value;

fn oracle() -> Value {
    let path = common::repo().join("tests/oracle/expected/sanger.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn ints(v: &Value) -> Vec<i64> {
    v.as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect()
}

#[test]
fn every_real_file_matches_biopython_byte_for_byte() {
    let oracle = oracle();
    let map = oracle.as_object().unwrap();
    assert!(!map.is_empty());
    for (name, exp) in map {
        let bytes = std::fs::read(common::repo().join("tests/corpus/sanger").join(name)).unwrap();
        let trace = read_trace(&bytes, name).unwrap_or_else(|e| panic!("{name}: {e}"));

        assert_eq!(trace.bases, exp["bases"].as_str().unwrap().as_bytes(), "{name}: bases (PBAS2)");
        let quality: Vec<i64> = trace.quality.iter().map(|&q| q as i64).collect();
        assert_eq!(quality, ints(&exp["quality"]), "{name}: quality (PCON2)");
        let peaks: Vec<i64> = trace.peaks.iter().map(|&p| p as i64).collect();
        assert_eq!(peaks, ints(&exp["peaks"]), "{name}: peaks (PLOC2)");
        assert_eq!(trace.order, exp["order"].as_str().unwrap().as_bytes(), "{name}: order (FWO_1)");

        for (i, tag) in ["DATA9", "DATA10", "DATA11", "DATA12"].iter().enumerate() {
            let got: Vec<i64> = trace.channels[i].iter().map(|&s| s as i64).collect();
            assert_eq!(got, ints(&exp["channels"][tag]), "{name}: {tag} (signed)");
        }

        let trim = ints(&exp["trim"]);
        assert_eq!(trace.trim(0.05), (trim[0] as usize)..(trim[1] as usize), "{name}: abi-trim range");
    }
}

fn synthetic(name: &str) -> bench_bio::Trace {
    let bytes = std::fs::read(common::repo().join("tests/corpus/sanger/synthetic").join(name)).unwrap();
    read_trace(&bytes, name).unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn acgt_file_reads_the_edited_tag_and_the_fwo_channel_order() {
    let t = synthetic("synth_acgt.ab1");
    // PBAS2 (edited), not PBAS1 (b"TTTTTTTT")
    assert_eq!(t.bases, b"ACGTAACG");
    assert_eq!(t.order, *b"ACGT");
    // channel_of(A) is the FIRST channel (DATA9), not the third as a hardcoded GATC map would give
    assert_eq!(t.channel_of(b'A'), Some(t.channels[0].as_slice()));
    assert_eq!(t.channel_of(b'C'), Some(t.channels[1].as_slice()));
    assert_ne!(t.channel_of(b'A'), t.channel_of(b'G'));
}

#[test]
fn channels_are_signed_int16_not_wrapped_to_65000() {
    let t = synthetic("synth_acgt.ab1");
    // DATA9 holds [100, -5, 200, 0, 32767, -32768]: the negative samples must read back negative,
    // not as ~65000 (what a u16 read would give).
    assert_eq!(t.channels[0], vec![100, -5, 200, 0, 32767, -32768]);
    assert!(t.channels[0].iter().any(|&s| s < 0), "a channel sample is negative");
}

#[test]
fn length_disagreement_truncates_to_the_shortest_and_never_pads() {
    let t = synthetic("synth_len_mismatch.ab1");
    // PBAS2 is 10, PCON2 is 8, PLOC2 is 9: all three truncate to 8, never padded.
    assert_eq!(t.bases.len(), 8);
    assert_eq!(t.quality.len(), 8);
    assert_eq!(t.peaks.len(), 8);
    assert_eq!(t.bases, b"ACGTACGT");
    assert!(t.notices.iter().any(|n| n.contains("8")), "a notice names the truncation: {:?}", t.notices);
}

#[test]
fn an_empty_read_is_read_without_error() {
    let t = synthetic("synth_empty.ab1");
    assert!(t.bases.is_empty());
    assert!(t.quality.is_empty());
    assert!(t.peaks.is_empty());
    assert_eq!(t.trim(0.05), 0..0);
    // the channels still parse
    assert!(!t.channels[0].is_empty());
    assert_eq!(t.channel_of(b'G'), Some(t.channels[0].as_slice()));
}

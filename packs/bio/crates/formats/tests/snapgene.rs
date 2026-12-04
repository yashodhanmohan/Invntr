//! SnapGene `.dna` reader: local real files against Biopython's frozen answers (when present),
//! synthetic files that always run, and hostile input.

mod common;

use std::collections::BTreeMap;

use bench_core::{LocationOp, Record, Strand, Topology};
use bench_formats::{Format, FormatError, Loaded, read};
use serde_json::Value;
use sha2::{Digest, Sha256};

// ---------------------------------------------------------------------------------------------
// Building files in memory: 1-byte type, 4-byte big-endian length, payload
// ---------------------------------------------------------------------------------------------

fn packet(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn cookie() -> Vec<u8> {
    packet(0x09, b"SnapGene\x00\x01\x00\x0e\x00\x10")
}

fn dna(seq: &str, circular: bool) -> Vec<u8> {
    let mut payload = vec![if circular { 3 } else { 2 }];
    payload.extend_from_slice(seq.as_bytes());
    packet(0x00, &payload)
}

fn xml(kind: u8, body: &str) -> Vec<u8> {
    packet(kind, format!("<?xml version=\"1.0\"?>{body}").as_bytes())
}

/// A file: cookie, sequence, then the given extra packets
fn file(seq: &str, circular: bool, extra: &[Vec<u8>]) -> Vec<u8> {
    let mut out = cookie();
    out.extend(dna(seq, circular));
    for p in extra {
        out.extend_from_slice(p);
    }
    out
}

fn feature(attrs: &str, body: &str) -> Vec<u8> {
    xml(0x0A, &format!("<Features nextValidID=\"1\"><Feature recentID=\"0\" {attrs}>{body}</Feature></Features>"))
}

fn spans(rec: &Record, i: usize) -> Vec<(usize, usize, Strand)> {
    rec.features[i].location.spans.iter().map(|s| (s.start, s.end, s.strand)).collect()
}

fn seq100() -> String {
    (0..100).map(|i| ["A", "C", "G", "T"][(i * 7 + i / 3) % 4]).collect()
}

fn load(bytes: &[u8]) -> Loaded {
    read(bytes, "t.dna").unwrap_or_else(|e| panic!("{e}"))
}

// ---------------------------------------------------------------------------------------------
// Real files, when this machine has them (tests/oracle/fetch_local_dna.sh)
// ---------------------------------------------------------------------------------------------

fn sha_upper(seq: &[u8]) -> String {
    let upper: Vec<u8> = seq.iter().map(u8::to_ascii_uppercase).collect();
    Sha256::digest(&upper).iter().map(|b| format!("{b:02x}")).collect()
}

fn grouped(q: &[bench_core::Qualifier]) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for q in q {
        map.entry(q.key.clone()).or_default().push(q.value.clone().unwrap_or_default());
    }
    map
}

fn json_qualifiers(f: &Value) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for q in f["qualifiers"].as_array().unwrap() {
        let v = match &q[1] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        map.entry(q[0].as_str().unwrap().to_string()).or_default().push(v);
    }
    map
}

/// `<Primer ` elements in the file's primer packets, counted straight from the bytes
fn primers_in_file(bytes: &[u8]) -> usize {
    let mut pos = 0;
    let mut count = 0;
    while let Some(head) = bytes.get(pos..pos + 5) {
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        let payload = &bytes[pos + 5..pos + 5 + len];
        if head[0] == 0x05 {
            count += String::from_utf8_lossy(payload).matches("<Primer ").count();
        }
        pos += 5 + len;
    }
    count
}

/// For each `<BindingSite>` that is not a `simplified` twin and not below the file's minimum
/// melting temperature, the primer's 5' tail: the letters of its `sequence` before the last (site
/// length) ones. Read straight from the bytes with string search, not the reader's XML parser.
fn primer_tails_in_file(bytes: &[u8], n: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(head) = bytes.get(pos..pos + 5) {
        let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
        let payload = String::from_utf8_lossy(&bytes[pos + 5..pos + 5 + len]).to_string();
        pos += 5 + len;
        if head[0] != 0x05 {
            continue;
        }
        let attr = |el: &str, key: &str| -> Option<String> {
            let at = el.find(&format!(" {key}=\""))? + key.len() + 3;
            Some(el[at..].split('"').next()?.to_string())
        };
        let min_tm: f64 = payload.split("<HybridizationParams").nth(1).and_then(|h| attr(h, "minMeltingTemperature")).map_or(f64::MIN, |v| v.parse().unwrap());
        for primer in payload.split("<Primer ").skip(1) {
            let primer = primer.split("</Primer>").next().unwrap();
            let seq: String = attr(primer, "sequence").unwrap_or_default().chars().filter(char::is_ascii_alphabetic).collect();
            for site in primer.split("<BindingSite ").skip(1) {
                let site = format!(" {}", site.split('>').next().unwrap());
                let tm: f64 = attr(&site, "meltingTemperature").map_or(f64::MAX, |v| v.parse().unwrap_or(f64::MAX));
                if attr(&site, "simplified").as_deref() == Some("1") || tm < min_tm {
                    continue;
                }
                let loc = attr(&site, "location").unwrap();
                let (a, b) = loc.split_once('-').unwrap();
                let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                let annealed = if a <= b { b - a + 1 } else { n - a + b + 1 };
                out.push(seq[..seq.len().saturating_sub(annealed)].to_string());
            }
        }
    }
    out
}

#[test]
fn every_local_real_file_matches_the_oracle() {
    let dir = common::repo().join("tests/corpus-local/snapgene");
    if !dir.is_dir() {
        eprintln!("skipped: no local .dna corpus");
        return;
    }
    let expected_dir = common::repo().join("tests/corpus-local/expected");
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "dna")).collect();
    files.sort();
    assert!(!files.is_empty(), "tests/corpus-local/snapgene has no .dna files; run tests/oracle/fetch_local_dna.sh");
    for path in &files {
        let file = path.file_name().unwrap().to_str().unwrap();
        let stem = path.file_stem().unwrap().to_str().unwrap();
        let json_path = expected_dir.join(format!("{stem}.json"));
        let text = std::fs::read_to_string(&json_path)
            .unwrap_or_else(|_| panic!("{file}: no {}; run dump.py --snapgene (tests/oracle/README.md)", json_path.display()));
        let exp: Value = serde_json::from_str(&text).unwrap();
        let bytes = std::fs::read(path).unwrap();
        let loaded = read(&bytes, file).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(loaded.format, Format::SnapGene, "{file}");
        eprintln!("{file}: {:?}", loaded.notices);
        assert_eq!(loaded.records.len(), 1, "{file}");
        let rec = &loaded.records[0];
        assert_eq!(rec.name, stem, "{file}: the record is named after the file");
        let topo = if rec.topology == Topology::Circular { "circular" } else { "linear" };
        assert_eq!(topo, exp["topology"].as_str().unwrap(), "{file}: topology");
        assert_eq!(rec.seq.len() as u64, exp["length"].as_u64().unwrap(), "{file}: length");
        assert_eq!(sha_upper(&rec.seq), exp["seq_sha256"].as_str().unwrap(), "{file}: sequence");
        let feats = exp["features"].as_array().unwrap();
        assert_eq!(rec.features.len(), feats.len(), "{file}: feature count");
        for (i, (f, e)) in rec.features.iter().zip(feats).enumerate() {
            let ctx = |what: &str| format!("{file} feature {i} ({}): {what}", f.kind);
            assert_eq!(f.kind, e["type"].as_str().unwrap(), "{}", ctx("type"));
            assert!(f.location.verbatim.is_none(), "{}", ctx("verbatim"));
            let got: Vec<(u64, u64, i64)> =
                f.location.spans.iter().map(|s| (s.start as u64, s.end as u64, if s.strand == Strand::Forward { 1 } else { -1 })).collect();
            let want: Vec<(u64, u64, i64)> =
                e["location"].as_array().unwrap().iter().map(|p| (p[0].as_u64().unwrap(), p[1].as_u64().unwrap(), p[2].as_i64().unwrap())).collect();
            assert_eq!(got, want, "{}", ctx("spans and strands"));
            let op = match f.location.op {
                LocationOp::Single => None,
                LocationOp::Join => Some("join"),
                LocationOp::Order => Some("order"),
            };
            assert_eq!(op, e["operator"].as_str(), "{}", ctx("operator"));
            let mut got_q = grouped(&f.qualifiers);
            let want_q = json_qualifiers(e);
            if f.kind == "primer_bind" {
                assert_eq!(got_q.remove("note"), Some(vec!["primer from SnapGene file".to_string()]), "{}", ctx("primer note"));
                // ours, not Biopython's: checked against the file in primer_tails_in_file
                got_q.remove("bench_tail");
            }
            assert_eq!(got_q, want_q, "{}", ctx("qualifiers"));
        }
        let tails: Vec<String> =
            rec.features.iter().filter(|f| f.kind == "primer_bind").map(|f| f.qualifier("bench_tail").unwrap_or("").to_string()).collect();
        assert_eq!(tails, primer_tails_in_file(&bytes, rec.seq.len()), "{file}: /bench_tail of each primer");
        assert!(!loaded.notices.iter().any(|m| m.contains("5' tail")), "{file}: {:?}", loaded.notices);
        let ours = rec.features.iter().filter(|f| f.kind == "primer_bind").count();
        assert_eq!(ours as u64, exp["primer_count"].as_u64().unwrap(), "{file}: primer_bind count against the oracle");
        assert_eq!(ours, primers_in_file(&bytes), "{file}: one primer_bind per <Primer> in the file");
        let text = bench_formats::genbank::write(rec);
        let again = read(text.as_bytes(), "again.gb").unwrap_or_else(|e| panic!("{file}: written GenBank does not read back: {e}"));
        assert_eq!(again.records, loaded.records, "{file}: GenBank round trip");
    }
    eprintln!("checked {} local .dna files against the oracle", files.len());
}

// ---------------------------------------------------------------------------------------------
// Synthetic files in tests/corpus (built by tests/oracle/make_handmade.py)
// ---------------------------------------------------------------------------------------------

fn synthetic(name: &str) -> Vec<u8> {
    std::fs::read(common::repo().join("tests/corpus").join(name)).unwrap()
}

#[test]
fn synthetic_valid_reads_exactly() {
    let loaded = read(&synthetic("synthetic_valid.dna"), "synthetic_valid.dna").unwrap();
    assert_eq!(loaded.format, Format::SnapGene);
    assert_eq!(loaded.records.len(), 1);
    let rec = &loaded.records[0];
    assert_eq!(rec.name, "synthetic_valid");
    assert_eq!(rec.header.locus_name, "synthetic_valid");
    assert_eq!(rec.topology, Topology::Circular);
    assert_eq!(rec.seq.len(), 240);
    use Strand::{Forward as F, Reverse as R};
    let kinds: Vec<&str> = rec.features.iter().map(|f| f.kind.as_str()).collect();
    assert_eq!(kinds, ["promoter", "CDS", "misc_feature", "misc_feature", "misc_feature", "primer_bind", "primer_bind"]);
    // 1-based inclusive "11-40" is [10, 40)
    assert_eq!(spans(rec, 0), [(10, 40, F)]);
    assert_eq!(rec.features[0].location.op, LocationOp::Single);
    assert_eq!(rec.features[0].label(), "Prom");
    assert_eq!(rec.features[0].qualifier("note"), Some("a bold and more"));
    // reverse strand, gap segment dropped, 5' to 3' order
    assert_eq!(spans(rec, 1), [(139, 160, R), (100, 130, R)]);
    assert_eq!(rec.features[1].location.op, LocationOp::Join);
    assert_eq!(rec.features[1].qualifier("parts"), Some("2:sp"));
    assert_eq!(rec.features[1].qualifier("codon_start"), Some("1"));
    assert_eq!(rec.features[1].qualifier("pseudo"), Some(""));
    assert!(rec.features[1].qualifiers.iter().any(|q| q.key == "pseudo" && q.value.is_none()));
    // a range that runs over the origin
    assert_eq!(spans(rec, 2), [(230, 240, F), (0, 10, F)]);
    assert_eq!(spans(rec, 3), [(0, 4, R), (235, 240, R)]);
    // an explicit label wins; the feature name is kept as `name`
    assert_eq!(rec.features[4].qualifier("label"), Some("Custom"));
    assert_eq!(rec.features[4].qualifier("name"), Some("ignored"));
    // primers: 0-based inclusive locations, the simplified twin and the weak site are dropped
    assert_eq!(spans(rec, 5), [(20, 40, F)]);
    assert_eq!(spans(rec, 6), [(60, 80, R)]);
    assert_eq!(rec.features[5].qualifier("label"), Some("Fwd1"));
    assert_eq!(rec.features[5].qualifier("note"), Some("primer from SnapGene file"));
}

#[test]
fn synthetic_valid_notices_name_the_skipped_packets() {
    let loaded = read(&synthetic("synthetic_valid.dna"), "synthetic_valid.dna").unwrap();
    let all = loaded.notices.join("\n");
    assert!(all.contains("Notes are not imported"), "{all}");
    assert!(all.contains("History is not imported"), "{all}");
    assert!(all.contains("0x23"), "{all}");
}

#[test]
fn synthetic_valid_survives_a_trip_through_genbank() {
    let rec = read(&synthetic("synthetic_valid.dna"), "synthetic_valid.dna").unwrap().records.remove(0);
    let text = bench_formats::genbank::write(&rec);
    let again = read(text.as_bytes(), "again.gb").unwrap();
    assert_eq!(again.records, vec![rec]);
}

#[test]
fn the_hostile_synthetics_do_not_panic() {
    let truncated = read(&synthetic("synthetic_truncated.dna"), "x.dna");
    assert!(matches!(truncated, Err(FormatError::Binary { .. })), "{truncated:?}");
    let past_end = read(&synthetic("synthetic_length_past_end.dna"), "x.dna");
    assert!(matches!(past_end, Err(FormatError::Binary { .. })), "{past_end:?}");
    let huge = read(&synthetic("synthetic_2gib.dna"), "x.dna");
    assert!(matches!(huge, Err(FormatError::Binary { .. })), "{huge:?}");
    let unknown = read(&synthetic("synthetic_unknown_packet.dna"), "x.dna").unwrap();
    assert!(unknown.notices.iter().any(|n| n.contains("0x7f")), "{:?}", unknown.notices);
    assert_eq!(unknown.records[0].features.len(), 1);
    let bad = read(&synthetic("synthetic_bad_utf8.dna"), "x.dna").unwrap();
    assert!(bad.notices.iter().any(|n| n.contains("UTF-8")), "{:?}", bad.notices);
    assert_eq!(bad.records[0].features.len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Edge cases built in memory
// ---------------------------------------------------------------------------------------------

const SEG: &str = r##"<Segment range="11-20" color="#fff" type="standard"/>"##;

#[test]
fn length_field_is_checked_before_anything_is_allocated() {
    // 4 GiB - 1 declared, 3 bytes present
    let mut bytes = cookie();
    bytes.extend_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x02, b'A', b'C']);
    assert!(matches!(read(&bytes, "x.dna"), Err(FormatError::Binary { .. })));
}

#[test]
fn a_cut_off_packet_after_the_sequence_keeps_the_sequence_with_a_notice() {
    let mut bytes = file(&seq100(), false, &[feature("name=\"a\" type=\"gene\"", SEG)]);
    bytes.truncate(bytes.len() - 20);
    let loaded = load(&bytes);
    assert_eq!(loaded.records[0].seq.len(), 100);
    assert!(loaded.records[0].features.is_empty());
    assert!(loaded.notices.iter().any(|n| n.contains("cut off")), "{:?}", loaded.notices);
}

#[test]
fn not_a_snapgene_file() {
    // by extension only: wrong bytes are an error about the file, not Unknown
    assert!(matches!(read(b"hello world, not snapgene", "a.dna"), Err(FormatError::Binary { .. })));
    // the cookie is not first
    let mut bytes = dna("ACGT", false);
    bytes.extend(cookie());
    assert!(matches!(read(&bytes, "a.dna"), Err(FormatError::Binary { .. })));
    // no sequence packet
    assert!(matches!(read(&cookie(), "a.dna"), Err(FormatError::Binary { .. })));
    // not DNA (file type 2)
    let protein = packet(0x09, b"SnapGene\x00\x02\x00\x01\x00\x01");
    assert!(matches!(read(&protein, "a.dna"), Err(FormatError::Binary { .. })));
}

#[test]
fn bad_sequence_packets_are_errors() {
    let empty = [cookie(), packet(0, &[2])].concat();
    assert!(matches!(read(&empty, "a.dna"), Err(FormatError::Binary { .. })));
    let none = [cookie(), packet(0, &[])].concat();
    assert!(matches!(read(&none, "a.dna"), Err(FormatError::Binary { .. })));
    let digits = file("ACG1T", false, &[]);
    assert!(matches!(read(&digits, "a.dna"), Err(FormatError::Binary { .. })));
    let twice = file("ACGT", false, &[dna("ACGT", false)]);
    assert!(matches!(read(&twice, "a.dna"), Err(FormatError::Binary { .. })));
}

#[test]
fn wrapped_range_on_a_linear_record_is_skipped_with_a_notice() {
    let f = feature("name=\"w\" type=\"gene\"", r#"<Segment range="90-10" type="standard"/>"#);
    let loaded = load(&file(&seq100(), false, std::slice::from_ref(&f)));
    assert!(loaded.records[0].features.is_empty());
    assert!(loaded.notices.iter().any(|n| n.contains("over the origin")), "{:?}", loaded.notices);
    let loaded = load(&file(&seq100(), true, &[f]));
    assert_eq!(spans(&loaded.records[0], 0), [(89, 100, Strand::Forward), (0, 10, Strand::Forward)]);
}

#[test]
fn ranges_outside_the_sequence_are_skipped_with_a_notice() {
    for range in ["0-5", "10-200", "5-x", "7", "", "-3"] {
        let f = feature("name=\"bad\" type=\"gene\"", &format!(r#"<Segment range="{range}" type="standard"/>"#));
        let loaded = load(&file(&seq100(), true, &[f]));
        assert!(loaded.records[0].features.is_empty(), "range {range:?}");
        assert!(loaded.notices.iter().any(|n| n.contains("bad")), "range {range:?}: {:?}", loaded.notices);
    }
}

#[test]
fn feature_without_segments_or_with_only_gaps_is_skipped() {
    let none = feature("name=\"n\" type=\"gene\"", "");
    let gaps = feature("name=\"g\" type=\"gene\"", r#"<Segment range="3-9" type="gap"/>"#);
    let loaded = load(&file(&seq100(), false, &[none, gaps]));
    assert!(loaded.records[0].features.is_empty());
}

#[test]
fn directionality_and_defaults() {
    for (attrs, strand) in [
        ("", Strand::Forward),
        ("directionality=\"0\"", Strand::Forward),
        ("directionality=\"1\"", Strand::Forward),
        ("directionality=\"2\"", Strand::Reverse),
        ("directionality=\"3\"", Strand::Forward),
    ] {
        let loaded = load(&file(&seq100(), false, &[feature(&format!("name=\"a\" {attrs}"), SEG)]));
        let f = &loaded.records[0].features[0];
        assert_eq!(f.kind, "misc_feature", "no type attribute");
        assert_eq!(f.location.spans[0].strand, strand, "{attrs}");
        assert_eq!((f.location.spans[0].start, f.location.spans[0].end), (10, 20));
    }
}

#[test]
fn text_values() {
    let q = |v: &str| format!(r#"<Q name="note"><V text="{v}"/></Q>"#);
    let cases = [
        // html: tags and comments go, entities decode, whitespace collapses
        ("&lt;html&gt;&lt;body&gt;hello &amp;amp; bye&lt;/body&gt;&lt;/html&gt;", "hello & bye"),
        ("&lt;html&gt;&lt;body&gt;&lt;!--StartFragment--&gt;x&lt;!--EndFragment--&gt;&#10;&#10;&lt;/body&gt;&lt;/html&gt;", "x"),
        ("&lt;html&gt;&lt;body&gt;a&#10;b&#10;&#10;c&lt;/body&gt;&lt;/html&gt;", "a b c"),
        ("&lt;html&gt;&lt;body&gt;a &amp;lt;b&amp;gt; c&lt;/body&gt;&lt;/html&gt;", "a <b> c"),
        // plain text is not html: a less-than sign is just text
        ("a &lt; b and c &gt; d", "a < b and c > d"),
        ("  padded  ", "padded"),
        ("caf\u{e9} \u{ae}", "caf\u{e9} \u{ae}"),
    ];
    for (raw, want) in cases {
        let loaded = load(&file(&seq100(), false, &[feature("name=\"a\" type=\"gene\"", &format!("{SEG}{}", q(raw)))]));
        assert_eq!(loaded.records[0].features[0].qualifier("note"), Some(want), "{raw}");
    }
}

#[test]
fn qualifier_shapes() {
    let body = format!(
        "{SEG}{}",
        r#"<Q name="note"><V text="one"/><V text="two"/></Q><Q name="pseudo"/><Q name="n"><V int="3"/></Q><Q name="x"><V predef="foo"/></Q><Q><V text="nameless"/></Q><Q name="bad key!"><V text="k"/></Q>"#
    );
    let loaded = load(&file(&seq100(), false, &[feature("name=\"a\" type=\"gene\"", &body)]));
    let f = &loaded.records[0].features[0];
    let got: Vec<(&str, Option<&str>)> = f.qualifiers.iter().map(|q| (q.key.as_str(), q.value.as_deref())).collect();
    assert_eq!(
        got,
        [("note", Some("one")), ("note", Some("two")), ("pseudo", None), ("n", Some("3")), ("x", Some("foo")), ("bad_key_", Some("k")), ("label", Some("a"))]
    );
}

#[test]
fn primer_rules() {
    let site = |loc: &str, strand: u8, tm: &str, simplified: bool| {
        let simplified = if simplified { "simplified=\"1\" " } else { "" };
        format!(r#"<BindingSite {simplified}location="{loc}" boundStrand="{strand}" meltingTemperature="{tm}"/>"#)
    };
    let primer =
        |name: &str, sites: String| if name.is_empty() { format!("<Primer>{sites}</Primer>") } else { format!(r#"<Primer name="{name}">{sites}</Primer>"#) };
    let primers = format!(
        r#"<Primers><HybridizationParams minMeltingTemperature="40"/>{}{}{}{}{}</Primers>"#,
        primer("both", site("10-19", 0, "50", false) + &site("10-19", 0, "50", true) + &site("50-59", 1, "60", false)),
        primer("weak", site("30-39", 0, "10", false)),
        primer("wrap", site("95-4", 0, "50", false)),
        primer("off", site("90-120", 0, "50", false)),
        primer("", site("70-79", 1, "NaN", false)),
    );
    let loaded = load(&file(&seq100(), true, &[xml(0x05, &primers)]));
    let rec = &loaded.records[0];
    let names: Vec<String> = rec.features.iter().map(|f| f.qualifier("label").unwrap_or("-").to_string()).collect();
    assert_eq!(names, ["both", "both", "wrap", "-"]);
    assert_eq!(spans(rec, 0), [(10, 20, Strand::Forward)]);
    assert_eq!(spans(rec, 1), [(50, 60, Strand::Reverse)]);
    // across the origin: 0-based inclusive 95..=4 on a circular 100 bp record
    assert_eq!(spans(rec, 2), [(95, 100, Strand::Forward), (0, 5, Strand::Forward)]);
    // a melting temperature that is not a number does not filter
    assert_eq!(spans(rec, 3), [(70, 80, Strand::Reverse)]);
    assert!(rec.features.iter().all(|f| f.kind == "primer_bind"));
    assert!(loaded.notices.iter().any(|n| n.contains("primer")), "{:?}", loaded.notices);
}

#[test]
fn xml_that_is_not_well_formed_is_a_notice_not_an_error() {
    for body in
        ["<Features><Feature>", "<Features></Wrong>", "no xml at all", "<!DOCTYPE x [<!ENTITY a 'b'>]><Features/>", "<a b=c/>", "<Features x=\"1\" x=\"2\""]
    {
        let loaded = load(&file(&seq100(), false, &[xml(0x0A, body)]));
        assert_eq!(loaded.records[0].seq.len(), 100);
        assert!(loaded.records[0].features.is_empty(), "{body}");
        assert!(loaded.notices.iter().any(|n| n.contains("not imported")), "{body}: {:?}", loaded.notices);
    }
}

#[test]
fn deeply_nested_xml_is_refused() {
    let deep = format!("{}{}", "<a>".repeat(10_000), "</a>".repeat(10_000));
    let loaded = load(&file(&seq100(), false, &[xml(0x0A, &deep)]));
    assert!(loaded.notices.iter().any(|n| n.contains("not imported")), "{:?}", loaded.notices);
}

#[test]
fn many_bad_features_give_a_bounded_number_of_notices() {
    let one = r#"<Feature name="x" type="gene"><Segment range="500-600" type="standard"/></Feature>"#;
    let body = format!("<Features>{}</Features>", one.repeat(5_000));
    let loaded = load(&file(&seq100(), false, &[xml(0x0A, &body)]));
    assert!(loaded.notices.len() < 30, "{} notices", loaded.notices.len());
    assert!(loaded.notices.iter().any(|n| n.contains("5000")), "{:?}", loaded.notices);
}

#[test]
fn record_name_comes_from_the_file_name() {
    for (hint, want) in
        [("pUC19.dna", "pUC19"), ("/tmp/some dir/my plasmid.v2.dna", "my_plasmid.v2"), ("C:\\x\\y.dna", "y"), (".dna", "untitled"), ("", "untitled")]
    {
        let loaded = read(&file(&seq100(), false, &[]), hint).unwrap();
        assert_eq!(loaded.records[0].name, want, "{hint:?}");
    }
}

#[test]
fn an_unclosed_angle_bracket_run_is_read_in_linear_time() {
    for filler in ["<", "<!--", "<a "] {
        let name = format!("<html{}", filler.repeat(1_000_000 / filler.len()));
        let f = feature(&format!("name=\"{name}\" type=\"gene\""), SEG);
        let bytes = file(&seq100(), false, &[f]);
        let start = std::time::Instant::now();
        let loaded = load(&bytes);
        assert_eq!(loaded.records[0].features.len(), 1);
        assert!(start.elapsed().as_secs_f64() < 1.0, "{filler:?}: {:?}", start.elapsed());
    }
}

#[test]
fn a_million_empty_packets_give_a_few_notices() {
    for kind in [0x0Au8, 0x05] {
        let mut bytes = file(&seq100(), false, &[]);
        let empty = packet(kind, &[]);
        for _ in 0..1_000_000 {
            bytes.extend_from_slice(&empty);
        }
        let start = std::time::Instant::now();
        let loaded = load(&bytes);
        assert!(loaded.notices.len() <= 5, "{} notices: {:?}", loaded.notices.len(), loaded.notices);
        assert!(loaded.notices.iter().any(|n| n.starts_with("999000 ")), "{:?}", loaded.notices);
        assert!(start.elapsed().as_secs_f64() < 5.0, "{:?}", start.elapsed());
    }
}

#[test]
fn notices_are_capped_at_one_hundred() {
    let extra: Vec<Vec<u8>> = (0x20u8..=0xFF).map(|kind| packet(kind, b"x")).collect();
    let loaded = load(&file(&seq100(), false, &extra));
    assert_eq!(loaded.notices.len(), 100, "{:?}", loaded.notices.last());
    assert!(loaded.notices.last().is_some_and(|n| n.contains("more notices")), "{:?}", loaded.notices.last());
}

#[test]
fn everything_not_imported_is_named_in_a_notice() {
    let loaded = read(&synthetic("synthetic_dropped.dna"), "synthetic_dropped.dna").unwrap();
    let n = &loaded.notices;
    let has = |text: &str| assert!(n.iter().any(|m| m.contains(text)), "no notice with {text:?} in {n:#?}");
    has("2 features: segment type 'gap' not imported");
    has("1 feature: direction other than forward or reverse read as forward (first: 3)");
    has("1 feature: segment type other than 'standard' or 'gap' read as standard");
    has("1 feature type: changed to fit GenBank (first: my feature!)");
    has("1 qualifier: without a name not imported");
    has("1 qualifier value: without text, int, predef or real not imported");
    has("1 qualifier name: changed to fit GenBank (first: bad key!)");
    // S2 (Ruling S2-R1): 5' tails are imported into /bench_tail, so no notice names them
    assert!(!n.iter().any(|m| m.contains("5' tail")), "a tail notice remains in {n:#?}");
    has("1 primer binding site: below the file's minimum melting temperature not imported");
    has("1 primer binding site: with an unreadable or out-of-range location not imported");
    has("1 primer: has no binding site on this sequence and is not shown");
    has("Feature and segment details not imported: color, readingFrame, recentID, translated");
    has("Primer details not imported: <Component>, dateAdded, minContinuousMatchLen, recentID");
    // S2-R11: the sequence is one repeated letter, so neither tailed primer matches its site
    has("primer Tailed: its binding site 11..20 has ");
    has("primer Tailed2: its binding site 31..40 has ");
    // what is imported is still imported
    let rec = &loaded.records[0];
    let kinds: Vec<&str> = rec.features.iter().map(|f| f.kind.as_str()).collect();
    assert_eq!(kinds, ["misc_feature", "misc_feature", "misc_feature", "my_feature_", "misc_feature", "primer_bind", "primer_bind"]);
    assert_eq!(spans(rec, 0), [(0, 10, Strand::Forward), (14, 20, Strand::Forward)]);
    // the tails: the oligo's 5' bases beyond the annealed site (20 nt over 10, 21 nt over 10)
    assert_eq!(rec.features[5].qualifier("label"), Some("Tailed"));
    assert_eq!(rec.features[5].qualifier("bench_tail"), Some("AAAAAAACGT"));
    assert_eq!(rec.features[6].qualifier("label"), Some("Tailed2"));
    assert_eq!(rec.features[6].qualifier("bench_tail"), Some("GGGGGGGACGT"));
}

/// S2-R11: a primer whose oligo 3' end (or annealedBases) differs from its site is kept at the
/// file's site, with a notice naming it; a matching one gets none
#[test]
fn synthetic_mismatch_names_primers_that_differ_from_their_site() {
    let loaded = read(&synthetic("synthetic_mismatch.dna"), "synthetic_mismatch.dna").unwrap();
    let n = &loaded.notices;
    let want =
        |name: &str, site: &str| format!("primer {name}: its binding site {site} has 1 mismatch with the oligo; LifeCraft shows the template's bases there");
    for (name, site) in [("mutF", "61..80"), ("mutR", "111..130")] {
        assert!(n.contains(&want(name, site)), "no notice for {name} in {n:#?}");
    }
    assert!(!n.iter().any(|m| m.contains("okF")), "a matching primer is named in {n:#?}");
    assert!(!n.iter().any(|m| m.contains("annealedBases")), "annealedBases is read now: {n:#?}");
    let rec = &loaded.records[0];
    let labels: Vec<&str> = rec.features.iter().map(|f| f.qualifier("label").unwrap_or_default()).collect();
    assert_eq!(labels, ["okF", "mutF", "mutR"]);
    assert_eq!(spans(rec, 0), [(20, 40, Strand::Forward)]);
    assert_eq!(spans(rec, 1), [(60, 80, Strand::Forward)]);
    assert_eq!(spans(rec, 2), [(110, 130, Strand::Reverse)]);
    assert_eq!(rec.features[0].qualifier("bench_tail"), Some("GGATCC"));
}

// ---------------------------------------------------------------------------------------------
// Random mutations over the synthetic files (the Task 4 pattern)
// ---------------------------------------------------------------------------------------------

struct XorShift(u64);
impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Mutate `original` `rounds` times; whatever the reader accepts must write to GenBank and read back unchanged.
/// Returns how many mutated files were accepted.
fn mutate_and_read(rng: &mut XorShift, name: &str, original: &[u8], rounds: usize) -> usize {
    let mut accepted = 0usize;
    for _ in 0..rounds {
        let mut bytes = original.to_vec();
        for _ in 0..1 + rng.below(4) {
            let at = rng.below(bytes.len());
            match rng.below(3) {
                0 => {
                    if let Some(b) = bytes.get_mut(at) {
                        *b ^= 1 << rng.below(8);
                    }
                }
                1 => bytes.insert(at, rng.next() as u8),
                _ => {
                    if at < bytes.len() {
                        bytes.remove(at);
                    }
                }
            }
        }
        if let Ok(loaded) = read(&bytes, name) {
            accepted += 1;
            for rec in &loaded.records {
                let text = bench_formats::genbank::write(rec);
                match read(text.as_bytes(), "again.gb") {
                    Ok(again) => assert_eq!(again.records, vec![rec.clone()], "{name}: mutated input {bytes:?}"),
                    Err(e) => panic!("{name}: written record does not read back: {e}\n{text}\ninput {bytes:?}"),
                }
            }
        }
    }
    accepted
}

#[test]
fn random_mutations_never_panic_and_whatever_is_accepted_writes_back() {
    let mut rng = XorShift(7);
    let files = common::corpus_files(&["dna"]);
    assert!(files.len() >= 7);
    let mut accepted = 0usize;
    for path in files {
        let original = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        accepted += mutate_and_read(&mut rng, name, &original, 10_000);
    }
    assert!(accepted > 1_000, "only {accepted} mutated files were accepted; the test is not reaching the parser");
}

#[test]
fn random_mutations_of_the_local_real_files_never_panic() {
    let dir = common::repo().join("tests/corpus-local/snapgene");
    if !dir.is_dir() {
        eprintln!("skipped: no local .dna corpus");
        return;
    }
    let mut rng = XorShift(99);
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "dna") {
            let original = std::fs::read(&path).unwrap();
            mutate_and_read(&mut rng, path.file_name().unwrap().to_str().unwrap(), &original, 2_000);
        }
    }
}

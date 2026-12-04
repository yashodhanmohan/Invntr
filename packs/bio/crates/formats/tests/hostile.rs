//! Hostile input: messy whitespace, random mutations, oversized buffers, truncation.

mod common;

use bench_formats::{FormatError, read};

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn messy_reads_to_the_same_record_as_l09137() {
    let messy = common::read_file(&common::repo().join("tests/corpus/messy.gb"));
    let clean = common::read_file(&common::repo().join("tests/corpus/L09137.gb"));
    assert_eq!(messy.records.len(), 1);
    let (m, c) = (&messy.records[0], &clean.records[0]);
    assert_eq!(m.name, c.name);
    assert_eq!(m.topology, c.topology);
    assert_eq!(m.seq, c.seq);
    assert_eq!(m.features, c.features);
    assert_eq!(m.header.locus_name, c.header.locus_name);
    assert_eq!(m.header.locus_rest, c.header.locus_rest);
    // messy.gb re-indents COMMENT lines and puts tabs inside them, so header text is equal up to
    // whitespace; it is kept raw so that real files keep their layout.
    let blocks = |r: &bench_core::Record| -> Vec<(String, String)> { r.header.blocks.iter().map(|(k, v)| (k.clone(), collapse(v))).collect() };
    assert_eq!(blocks(m), blocks(c));
}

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

#[test]
fn random_mutations_never_panic() {
    let mut rng = XorShift(1);
    for path in common::corpus_files(&["gb", "fasta"]) {
        let original = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        for _ in 0..10_000 {
            let mut bytes = original.clone();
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
                for rec in &loaded.records {
                    let _ = bench_formats::fasta::write(rec);
                    // whatever the reader accepts, the writer writes so that it reads back the same
                    let text = bench_formats::genbank::write(rec);
                    match read(text.as_bytes(), "again.gb") {
                        Ok(again) => assert_eq!(again.records, vec![rec.clone()], "{name}: mutated input {:?}", String::from_utf8_lossy(&bytes)),
                        Err(e) => panic!("{name}: written record does not read back: {e}\n{text}"),
                    }
                }
            }
        }
    }
}

#[test]
fn oversized_input_is_refused() {
    let big = vec![b'A'; 65 * 1024 * 1024];
    assert!(matches!(read(&big, "big.fasta"), Err(FormatError::TooLarge { .. })));
}

#[test]
fn truncated_mid_feature_reports_the_line() {
    let text = std::fs::read_to_string(common::repo().join("tests/corpus/J01749.gb")).unwrap();
    let at = text.find("/translation=").unwrap() + 40;
    let cut = &text[..at];
    let last_line = cut.lines().count();
    match read(cut.as_bytes(), "cut.gb") {
        Err(FormatError::Parse { line, msg }) => assert_eq!(line, last_line, "{msg}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn truncated_mid_sequence_is_an_error_not_a_shorter_sequence() {
    let text = std::fs::read_to_string(common::repo().join("tests/corpus/L09137.gb")).unwrap();
    let at = text.find("\nORIGIN").unwrap() + 500;
    assert!(matches!(read(&text.as_bytes()[..at], "cut.gb"), Err(FormatError::Parse { .. })));
}

#[test]
fn unknown_bytes_are_unknown() {
    assert!(matches!(read(b"\x00\x01\x02 hello", "x.bin"), Err(FormatError::Unknown)));
    assert!(matches!(read(b"", "x.bin"), Err(FormatError::Unknown)));
}

#[test]
fn bad_location_is_kept_verbatim_with_a_notice() {
    let text = std::fs::read_to_string(common::repo().join("tests/corpus/order.gb")).unwrap();
    let text = text.replace("misc_feature    order(10..20,", "misc_feature    order(10..2000,");
    let loaded = read(text.as_bytes(), "order.gb").unwrap();
    let f = &loaded.records[0].features[1];
    assert!(f.location.spans.is_empty());
    assert_eq!(f.location.verbatim.as_deref(), Some("order(10..2000,40..50,complement(70..80))"));
    assert!(!loaded.notices.is_empty());
    let out = bench_formats::genbank::write(&loaded.records[0]);
    assert!(out.contains("order(10..2000,40..50,complement(70..80))"));
}

#[test]
fn non_utf8_text_is_read_as_latin1_with_a_notice() {
    let text = std::fs::read(common::repo().join("tests/corpus/order.gb")).unwrap();
    let mut bytes = Vec::new();
    for line in text.split(|&b| b == b'\n') {
        bytes.extend_from_slice(line);
        if line.starts_with(b"KEYWORDS") {
            bytes.extend_from_slice(b" caf\xe9");
        }
        bytes.push(b'\n');
    }
    let loaded = read(&bytes, "order.gb").unwrap();
    assert!(!loaded.notices.is_empty());
    let kw = loaded.records[0].header.blocks.iter().find(|(k, _)| k == "KEYWORDS").unwrap();
    assert!(kw.1.ends_with("café"), "{:?}", kw.1);
}

#[test]
fn unindented_line_in_the_feature_table_gives_a_notice() {
    let text = std::fs::read_to_string(common::repo().join("tests/corpus/order.gb")).unwrap();
    let text = text.replace("     misc_feature    complement(order", "misc_feature    complement(order");
    let loaded = read(text.as_bytes(), "order.gb").unwrap();
    assert!(loaded.notices.iter().any(|n| n.contains("feature table")), "{:?}", loaded.notices);
}

fn order_gb() -> String {
    std::fs::read_to_string(common::repo().join("tests/corpus/order.gb")).unwrap()
}

#[test]
fn locus_unit_other_than_bp_is_refused() {
    let text = order_gb().replacen("120 bp", "120 aa", 1);
    match read(text.as_bytes(), "p.gb") {
        Err(FormatError::Parse { line: 1, msg }) => assert!(msg.contains("DNA records only") && msg.contains("aa"), "{msg}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn record_without_origin_is_refused() {
    let text = order_gb();
    let at = text.find("ORIGIN").unwrap();
    let cut = format!("{}//\n", &text[..at]);
    let slash = cut.lines().count();
    match read(cut.as_bytes(), "con.gb") {
        Err(FormatError::Parse { line, msg }) => {
            assert_eq!(line, slash, "{msg}");
            assert!(msg.contains("no sequence"), "{msg}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn unclosed_doubled_quote_does_not_swallow_the_next_feature() {
    let text = order_gb().replace("/note=\"three separate pieces, no stated linkage\"", "/note=\"three separate pieces, no stated linkage\"\"");
    let line = text.lines().position(|l| l.starts_with("     misc_feature    complement")).unwrap() + 1;
    match read(text.as_bytes(), "q.gb") {
        Err(FormatError::Parse { line: l, msg }) => assert_eq!(l, line, "{msg}"),
        Ok(loaded) => panic!("read with {} features: {:?}", loaded.records[0].features.len(), loaded.notices),
        Err(e) => panic!("{e:?}"),
    }
}

#[test]
fn control_character_in_a_qualifier_is_refused_with_its_line() {
    let text = order_gb().replace("order under complement", "order under\u{b}complement");
    let line = text.lines().position(|l| l.contains("order under\u{b}")).unwrap() + 1;
    match read(text.as_bytes(), "c.gb") {
        Err(FormatError::Parse { line: l, msg }) => assert_eq!(l, line, "{msg}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn fasta_header_without_a_name_is_refused() {
    // GenBank needs a LOCUS name; inventing one would change the record on the next read
    assert!(matches!(read(b">\nACGT\n", "x.fa"), Err(FormatError::Parse { line: 1, .. })));
    assert!(matches!(read(b">x\nACGT\n>  \nAC\n", "x.fa"), Err(FormatError::Parse { line: 3, .. })));
}

#[test]
fn qualifier_line_absorbed_into_an_open_quote_gives_a_notice() {
    let text =
        order_gb().replace("                     /note=\"order under complement\"", "                     /note=\"a\"\"\n                     /gene=\"\"x\"");
    let loaded = read(text.as_bytes(), "q.gb").unwrap();
    assert_eq!(loaded.records[0].features[2].qualifiers.len(), 1);
    assert!(loaded.notices.iter().any(|n| n.contains("quoted value")), "{:?}", loaded.notices);
}

// ---------------------------------------------------------------------------------------------
// ABIF (.ab1) Sanger traces: every malformed file is an error, never a panic
// ---------------------------------------------------------------------------------------------

use bench_formats::read_trace;

fn synthetic_ab1(name: &str) -> Vec<u8> {
    std::fs::read(common::repo().join("tests/corpus/sanger/synthetic").join(name)).unwrap()
}

fn bad_tag(tag: &str) -> FormatError {
    FormatError::AbifBadTag { tag: tag.to_string() }
}

/// The error `read_trace` gives, or a panic message if it reads.
fn trace_error(bytes: &[u8]) -> String {
    match read_trace(bytes, "x.ab1") {
        Ok(_) => panic!("expected an error"),
        Err(e) => format!("{e:?}"),
    }
}

/// One 28-byte ABIF directory entry
fn abif_entry(name: &[u8; 4], number: i32, nelem: i32, dsize: i32, offset_field: [u8; 4]) -> Vec<u8> {
    let mut out = name.to_vec();
    out.extend_from_slice(&number.to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]); // element type and size: the reader keys on name and number
    out.extend_from_slice(&nelem.to_be_bytes());
    out.extend_from_slice(&dsize.to_be_bytes());
    out.extend_from_slice(&offset_field);
    out.extend_from_slice(&0i32.to_be_bytes());
    out
}

/// An ABIF file in memory: the `tdir` entry at offset 6, the payloads from offset 128, then the
/// directory. Payloads of 4 bytes or fewer sit inline; a payload passed more than once (the same
/// slice) is laid out once and every entry points at it.
fn abif(tags: &[(&[u8; 4], i32, &[u8])]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut placed: Vec<(*const u8, usize, usize)> = Vec::new();
    let mut entries = Vec::new();
    for &(name, number, payload) in tags {
        let field = if payload.len() <= 4 {
            let mut f = [0u8; 4];
            f[..payload.len()].copy_from_slice(payload);
            f
        } else {
            let key = (payload.as_ptr(), payload.len());
            let at = match placed.iter().find(|p| (p.0, p.1) == key) {
                Some(p) => p.2,
                None => {
                    let at = 128 + data.len();
                    data.extend_from_slice(payload);
                    placed.push((key.0, key.1, at));
                    at
                }
            };
            (at as i32).to_be_bytes()
        };
        entries.extend(abif_entry(name, number, payload.len() as i32, payload.len() as i32, field));
    }
    let n = tags.len() as i32;
    let mut out = b"ABIF\x00\x65".to_vec();
    out.extend(abif_entry(b"tdir", 1, n, n * 28, ((128 + data.len()) as i32).to_be_bytes()));
    out.resize(128, 0);
    out.extend(data);
    out.extend(entries);
    out
}

/// Set the declared data size of directory entry `k` in a file built by `abif` with `n` entries
fn set_dsize(bytes: &mut [u8], n: usize, k: usize, dsize: i32) {
    let at = bytes.len() - (n - k) * 28 + 16;
    bytes[at..at + 4].copy_from_slice(&dsize.to_be_bytes());
}

const PEAKS: &[u8] = &[0, 1, 0, 2, 0, 3, 0, 4];
const POINTS: &[u8] = &[0, 10, 255, 251, 0, 30, 0, 40];

/// A small valid trace with the given PLOC2 and DATA9 payloads
fn small(ploc: &[u8], data9: &[u8]) -> Vec<u8> {
    abif(&[
        (b"PBAS", 2, b"ACGT"),
        (b"PCON", 2, &[30, 30, 30, 30]),
        (b"PLOC", 2, ploc),
        (b"FWO_", 1, b"GATC"),
        (b"DATA", 9, data9),
        (b"DATA", 10, POINTS),
        (b"DATA", 11, POINTS),
        (b"DATA", 12, POINTS),
    ])
}

#[test]
fn the_in_memory_builder_makes_a_file_the_reader_accepts() {
    let t = read_trace(&small(PEAKS, POINTS), "x.ab1").unwrap();
    assert_eq!(t.bases, b"ACGT");
    assert_eq!(t.peaks, vec![1, 2, 3, 4]);
    assert_eq!(t.channels[0], vec![10, -5, 30, 40]);
}

#[test]
fn the_hostile_ab1_synthetics_are_the_right_errors() {
    let err = |name: &str| format!("{:?}", read_trace(&synthetic_ab1(name), name).unwrap_err());
    assert_eq!(err("synth_truncated.ab1"), format!("{:?}", FormatError::AbifTruncated));
    assert_eq!(err("synth_offset_past_end.ab1"), format!("{:?}", bad_tag("DATA9")));
    assert_eq!(err("synth_huge_len.ab1"), format!("{:?}", bad_tag("DATA9")));
}

#[test]
fn garbage_bytes_do_not_read_as_a_trace() {
    assert_eq!(trace_error(b""), format!("{:?}", FormatError::NotAbif));
    assert_eq!(trace_error(b"not an abif file at all"), format!("{:?}", FormatError::NotAbif));
    // right magic, cut before the directory entry is complete
    assert_eq!(trace_error(b"ABIF"), format!("{:?}", FormatError::AbifTruncated));
    assert_eq!(trace_error(b"ABIF\x01\x01"), format!("{:?}", FormatError::AbifTruncated));
}

#[test]
fn a_2_gib_declared_length_is_a_bad_tag_and_allocates_nothing() {
    // DATA9 is entry 4 of 8; it now declares 0x7FFFFFFF bytes over a 4-byte region
    let mut bytes = small(PEAKS, POINTS);
    set_dsize(&mut bytes, 8, 4, 0x7FFF_FFFF);
    assert_eq!(trace_error(&bytes), format!("{:?}", bad_tag("DATA9")));
}

#[test]
fn an_odd_length_channel_or_peak_list_is_a_bad_tag() {
    // 7 bytes cannot be 2-byte values; dropping the last byte would hide the damage
    assert_eq!(trace_error(&small(PEAKS, &POINTS[..7])), format!("{:?}", bad_tag("DATA9")));
    assert_eq!(trace_error(&small(&PEAKS[..7], POINTS)), format!("{:?}", bad_tag("PLOC2")));
}

#[test]
fn a_negative_peak_position_is_a_bad_tag_not_zero() {
    let peaks: &[u8] = &[0, 1, 255, 255, 0, 3, 0, 4]; // the second peak is -1
    assert_eq!(trace_error(&small(peaks, POINTS)), format!("{:?}", bad_tag("PLOC2")));
}

#[test]
fn thousands_of_duplicate_entries_over_one_large_region_read_fast() {
    // 100,000 DATA9 entries all pointing at one 4 MB region. A reader that decodes every entry
    // does ~200 billion conversions and hangs; one that keeps slices and decodes once is instant.
    let big = vec![0u8; 4 * 1024 * 1024];
    let mut tags: Vec<(&[u8; 4], i32, &[u8])> = vec![
        (b"PBAS", 2, b"ACGT"),
        (b"PCON", 2, &[30, 30, 30, 30]),
        (b"PLOC", 2, PEAKS),
        (b"FWO_", 1, b"GATC"),
        (b"DATA", 10, POINTS),
        (b"DATA", 11, POINTS),
        (b"DATA", 12, POINTS),
    ];
    tags.extend(std::iter::repeat_n((b"DATA", 9, big.as_slice()), 100_000));
    let bytes = abif(&tags);
    let start = std::time::Instant::now();
    let t = read_trace(&bytes, "dup.ab1").unwrap();
    let took = start.elapsed();
    assert_eq!(t.channels[0].len(), 2 * 1024 * 1024);
    assert!(took < std::time::Duration::from_secs(5), "took {took:?}");
}

#[test]
fn random_mutations_of_a_real_ab1_never_panic() {
    let original = std::fs::read(common::repo().join("tests/corpus/sanger/Sample_9_27F.ab1")).unwrap();
    let mut rng = XorShift(0x5a52);
    for _ in 0..5_000 {
        let mut bytes = original.clone();
        for _ in 0..1 + rng.below(6) {
            let at = rng.below(bytes.len());
            match rng.below(3) {
                0 => {
                    if let Some(b) = bytes.get_mut(at) {
                        *b ^= 1 << rng.below(8);
                    }
                }
                1 => bytes.truncate(at),
                _ => {
                    if at < bytes.len() {
                        bytes.remove(at);
                    }
                }
            }
        }
        // whatever it does, it must not panic
        let _ = read_trace(&bytes, "mutated.ab1");
    }
}

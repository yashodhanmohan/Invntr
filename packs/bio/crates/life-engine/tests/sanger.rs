//! The `sanger.*` commands (design §3.1, §3.6, §3.7; rulings S4-R28, S4-R34, S4-R39, S4-R40):
//! verify a read against the active reference, read its differences, record it in the history,
//! export it, and refuse every one of those once the reference has moved on.
//!
//! Nothing in the corpus is the construct the committed reads came from, so the references here
//! are built to contain them: random flanks around a read's own trimmed bases. The verdict cases
//! (several, both strands, under the floor) use synthetic reads written by the in-memory ABIF
//! builder below, as the Task 3 constructs in `crates/formats/tests/verdict_table.rs` are built.

use base64::Engine as _;
use bench_life_engine::bio::{Trace, revcomp};
use bench_life_engine::formats::{Format, read_trace};
use bench_life_engine::{Session, execute};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const HI: u8 = 40;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sanger(name: &str) -> PathBuf {
    repo().join("tests/corpus/sanger").join(name)
}

fn trace_of(name: &str) -> Trace {
    read_trace(&std::fs::read(sanger(name)).unwrap(), name).unwrap()
}

/// The read's trimmed bases at the default cutoff, and where the trim starts
fn trimmed(t: &Trace) -> (Vec<u8>, usize) {
    let r = t.trim(0.05);
    (t.bases[r.clone()].to_vec(), r.start)
}

fn rnd(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_add(0x1234_5678_9ABC_DEF1);
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            b"ACGT"[(x >> 62) as usize]
        })
        .collect()
}

fn shift(b: u8) -> u8 {
    match b {
        b'A' => b'C',
        b'C' => b'G',
        b'G' => b'T',
        _ => b'A',
    }
}

/// One 28-byte ABIF directory entry
fn entry(name: &[u8; 4], number: i32, nelem: i32, offset_field: [u8; 4]) -> Vec<u8> {
    let mut out = name.to_vec();
    out.extend_from_slice(&number.to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&nelem.to_be_bytes());
    out.extend_from_slice(&nelem.to_be_bytes());
    out.extend_from_slice(&offset_field);
    out.extend_from_slice(&0i32.to_be_bytes());
    out
}

/// An `.ab1` file in memory holding `bases` with `quality` (the layout of `hostile.rs`'s builder)
fn abif(bases: &[u8], quality: &[u8]) -> Vec<u8> {
    let peaks: Vec<u8> = (0..bases.len()).flat_map(|i| ((i * 4) as i16).to_be_bytes()).collect();
    let points: Vec<u8> = (0..bases.len() * 4).flat_map(|i| ((i % 300) as i16).to_be_bytes()).collect();
    let tags: Vec<(&[u8; 4], i32, &[u8])> = vec![
        (b"PBAS", 2, bases),
        (b"PCON", 2, quality),
        (b"PLOC", 2, &peaks),
        (b"FWO_", 1, b"GATC"),
        (b"DATA", 9, &points),
        (b"DATA", 10, &points),
        (b"DATA", 11, &points),
        (b"DATA", 12, &points),
    ];
    let mut data = Vec::new();
    let mut entries = Vec::new();
    for (name, number, payload) in tags {
        let field = if payload.len() <= 4 {
            let mut f = [0u8; 4];
            f[..payload.len()].copy_from_slice(payload);
            f
        } else {
            let at = 128 + data.len();
            data.extend_from_slice(payload);
            (at as i32).to_be_bytes()
        };
        entries.extend(entry(name, number, payload.len() as i32, field));
    }
    let mut out = b"ABIF\x00\x65".to_vec();
    out.extend(entry(b"tdir", 1, 8, ((128 + data.len()) as i32).to_be_bytes()));
    out.resize(128, 0);
    out.extend(data);
    out.extend(entries);
    out
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    execute(s, id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn err(s: &mut Session, id: &str, p: Value) -> String {
    match execute(s, id, &p) {
        Ok(v) => panic!("{id}: expected an error, got {v}"),
        Err(e) => e.to_string(),
    }
}

/// A new linear (or circular) reference document holding `seq`
fn reference(s: &mut Session, seq: &[u8], topology: &str) -> u64 {
    run(s, "file.new", json!({"name": "ref", "topology": topology, "seq": String::from_utf8_lossy(seq)}))["doc"].as_u64().unwrap()
}

/// `sanger.verify` of a synthetic read held in memory
fn verify_bytes(s: &mut Session, doc: u64, name: &str, bases: &[u8], extra: Value) -> Value {
    let mut p = json!({"doc": doc, "name": name, "base64": b64(&abif(bases, &vec![HI; bases.len()]))});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    run(s, "sanger.verify", p)
}

/// Flanks around the 27F read's trimmed bases (one substitution planted 100 bases in) and around
/// the reverse complement of the 1492R read's: 27F lies forward at 601, 1492R reverse
fn two_reads(s: &mut Session) -> (u64, Vec<u8>, Vec<u8>) {
    let (f, _) = trimmed(&trace_of("Sample_3_27F.ab1"));
    let (r, _) = trimmed(&trace_of("Sample_3_1492R.ab1"));
    let mut fc = f.clone();
    fc[100] = shift(fc[100]);
    let mut seq = rnd(1, 600);
    seq.extend_from_slice(&fc);
    seq.extend(rnd(2, 600));
    seq.extend(revcomp(&r));
    seq.extend(rnd(3, 600));
    let doc = reference(s, &seq, "linear");
    (doc, f, r)
}

fn path(name: &str) -> String {
    sanger(name).display().to_string()
}

#[test]
fn verify_attaches_the_verification_and_names_the_strand() {
    let mut s = Session::new();
    let (doc, f, r) = two_reads(&mut s);
    let t27 = trace_of("Sample_3_27F.ab1");
    let (_, start27) = trimmed(&t27);

    let a = run(&mut s, "sanger.verify", json!({"doc": doc, "path": path("Sample_3_27F.ab1")}));
    assert_eq!(a["verdict"], "one", "{a}");
    assert_eq!(a["index"], 1);
    assert_eq!(a["strand"], "+");
    assert_eq!(a["name"], "Sample_3_27F.ab1");
    assert_eq!((a["ref_start"].as_u64(), a["ref_end"].as_u64()), (Some(601), Some(600 + f.len() as u64)), "1-based inclusive");
    assert_eq!(a["count"], 1);
    assert_eq!(a["below_floor"], false);
    assert_eq!(a["cutoff"], 0.05);
    let t = t27.trim(0.05);
    assert_eq!(a["trim"], json!({"start": t.start + 1, "end": t.end}));
    let d = &a["diffs"][0];
    assert_eq!(d["kind"], "sub");
    assert_eq!(d["at"], 701);
    assert_eq!(d["read"], String::from_utf8_lossy(&f[100..101]).as_ref());
    assert_eq!(d["ref"], String::from_utf8_lossy(&[shift(f[100])]).as_ref());
    assert_eq!(d["qual"], t27.quality[start27 + 100]);

    let b = run(&mut s, "sanger.verify", json!({"doc": doc, "path": path("Sample_3_1492R.ab1")}));
    assert_eq!(b["verdict"], "one", "{b}");
    assert_eq!(b["index"], 2, "a second verification is attached beside the first");
    assert_eq!(b["strand"], "-");
    let start = 600 + f.len() + 600;
    assert_eq!((b["ref_start"].as_u64(), b["ref_end"].as_u64()), (Some(start as u64 + 1), Some((start + r.len()) as u64)));
    assert_eq!(b["count"], 0);
    assert_eq!(s.docs[0].verifications.len(), 2);
    assert_eq!(bench_life_engine::inspect(&s)["docs"][0]["verifications"], 2);
    // verify is read-only: the reference did not change
    assert_eq!(s.docs[0].revision, 0);
}

#[test]
fn read_reports_the_trace_facts_without_a_document() {
    let mut s = Session::new();
    let t = trace_of("Sample_3_27F.ab1");
    let a = run(&mut s, "sanger.read", json!({"path": path("Sample_3_27F.ab1")}));
    let b = run(&mut s, "sanger.read_bytes", json!({"name": "Sample_3_27F.ab1", "base64": b64(&std::fs::read(sanger("Sample_3_27F.ab1")).unwrap())}));
    assert_eq!(a, b);
    assert_eq!(a["name"], "Sample_3_27F.ab1");
    assert_eq!(a["bases"], t.bases.len());
    assert_eq!(a["order"], "GATC");
    assert_eq!(a["qmin"], *t.quality.iter().min().unwrap());
    assert_eq!(a["qmax"], *t.quality.iter().max().unwrap());
    let tr = t.trim(0.05);
    assert_eq!(a["trim"], json!({"start": tr.start + 1, "end": tr.end}));
    assert!(s.docs.is_empty());
}

/// `points: true` hands over the trace a chromatogram view draws, each channel named by its base
/// through the file's channel order (`FWO_1`), never by its `DATA` number; without it the answer
/// is the facts alone
#[test]
fn read_with_points_gives_the_trace_by_base() {
    let mut s = Session::new();
    let t = trace_of("Sample_3_27F.ab1");
    let bytes = b64(&std::fs::read(sanger("Sample_3_27F.ab1")).unwrap());
    let plain = run(&mut s, "sanger.read_bytes", json!({"name": "Sample_3_27F.ab1", "base64": bytes}));
    assert!(plain.get("points").is_none(), "opt-in: {plain}");
    let a = run(&mut s, "sanger.read_bytes", json!({"name": "Sample_3_27F.ab1", "base64": bytes, "points": true}));
    let b = run(&mut s, "sanger.read", json!({"path": path("Sample_3_27F.ab1"), "points": true}));
    assert_eq!(a, b);
    let p = &a["points"];
    assert_eq!(p["calls"], String::from_utf8_lossy(&t.bases).as_ref());
    assert_eq!(p["quality"], json!(t.quality));
    assert_eq!(p["peaks"], json!(t.peaks));
    for base in *b"ACGT" {
        assert_eq!(p[char::from(base).to_string()], json!(t.channel_of(base).unwrap()), "{}", char::from(base));
    }
    // this file is GATC: G is DATA9, the first channel, and A the second (the ACGT case is
    // pinned on `Trace::channel_of` itself, which this answer uses)
    assert_eq!((&p["G"], &p["A"]), (&json!(t.channels[0]), &json!(t.channels[1])));
    assert_ne!(p["G"], p["A"]);
    let e = err(&mut s, "sanger.read_bytes", json!({"base64": bytes, "points": 1}));
    assert!(e.contains("true or false"), "{e}");
}

#[test]
fn file_open_on_an_ab1_is_never_a_document() {
    let mut s = Session::new();
    let e = err(&mut s, "file.open", json!({"path": path("Sample_3_27F.ab1")}));
    assert!(e.contains("open the reference first") && e.contains("sanger.verify"), "{e}");
    let bytes = b64(&std::fs::read(sanger("Sample_3_27F.ab1")).unwrap());
    let e = err(&mut s, "file.open_bytes", json!({"name": "Sample_3_27F.ab1", "base64": bytes}));
    assert!(e.contains("open the reference first"), "{e}");
    assert!(s.docs.is_empty());

    let (doc, _, _) = two_reads(&mut s);
    let a = run(&mut s, "file.open", json!({"path": path("Sample_3_27F.ab1")}));
    assert_eq!((a["verdict"].as_str(), a["index"].as_u64(), a["doc"].as_u64()), (Some("one"), Some(1), Some(doc)), "{a}");
    let b = run(&mut s, "file.open_bytes", json!({"name": "Sample_3_1492R.ab1", "base64": b64(&std::fs::read(sanger("Sample_3_1492R.ab1")).unwrap())}));
    assert_eq!((b["verdict"].as_str(), b["strand"].as_str()), (Some("one"), Some("-")), "{b}");
    assert_eq!(s.docs.len(), 1, "no document was opened for the read");
    assert_eq!(s.docs[0].verifications.len(), 2);
}

#[test]
fn a_verification_goes_stale_when_the_reference_changes() {
    let mut s = Session::new();
    let (doc, _, _) = two_reads(&mut s);
    run(&mut s, "sanger.verify", json!({"doc": doc, "path": path("Sample_3_27F.ab1")}));
    assert_eq!(run(&mut s, "sanger.diffs", json!({"doc": doc, "index": 1}))["count"], 1);
    run(&mut s, "seq.insert", json!({"doc": doc, "at": 1, "bases": "G"}));
    let out = std::env::temp_dir().join(format!("lc-sanger-stale-{}.tsv", std::process::id()));
    for (id, p) in [
        ("sanger.diffs", json!({"doc": doc, "index": 1})),
        ("sanger.record", json!({"doc": doc, "index": 1})),
        ("sanger.export", json!({"doc": doc, "index": 1, "path": out.display().to_string()})),
    ] {
        let e = err(&mut s, id, p);
        assert!(e.contains("reference changed") && e.contains("verify it again"), "{id}: {e}");
    }
    assert!(!out.exists(), "a stale verification is never written");
    // undoing the edit does not make it current again: the revision only moves forward
    run(&mut s, "edit.undo", json!({"doc": doc}));
    assert!(err(&mut s, "sanger.diffs", json!({"doc": doc, "index": 1})).contains("reference changed"));
}

/// The history block of the document, as GenBank writes it
fn history_lines(s: &Session) -> Vec<String> {
    let (bytes, _) = bench_life_engine::render(&s.docs[0].record, Format::GenBank).unwrap();
    String::from_utf8(bytes).unwrap().lines().filter(|l| l.contains(" verify ")).map(str::to_string).collect()
}

#[test]
fn record_writes_one_verify_step_and_creates_the_block() {
    let mut s = Session::new();
    let (doc, _, _) = two_reads(&mut s);
    assert!(run(&mut s, "history.list", json!({"doc": doc}))["steps"].as_array().unwrap().is_empty());
    let v = run(&mut s, "sanger.verify", json!({"doc": doc, "path": path("Sample_3_27F.ab1")}));
    let r = run(&mut s, "sanger.record", json!({"doc": doc, "index": 1}));
    assert_eq!(r["revision"], 1, "{r}");
    assert!(r["warnings"].as_array().unwrap().is_empty());
    let steps = run(&mut s, "history.list", json!({"doc": doc}))["steps"].clone();
    assert_eq!(steps.as_array().unwrap().len(), 1, "one verify step, and no edit step beside it: {steps}");
    assert_eq!(steps[0]["kind"], "verify");
    let t = &v["trim"];
    let want = format!("read=Sample_3_27F.ab1 strand=+ diffs=1 trim={}..{} cutoff=0.05", t["start"], t["end"]);
    assert_eq!(steps[0]["text"], want.as_str());
    let lines = history_lines(&s);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].trim_start().starts_with("1 verify read=\"Sample_3_27F.ab1\""), "{lines:?}");

    // recording wrote only the history: the bases did not move, so the verification stays current
    assert_eq!(run(&mut s, "sanger.diffs", json!({"doc": doc, "index": 1}))["count"], 1);

    // one undo step
    run(&mut s, "edit.undo", json!({"doc": doc}));
    assert!(run(&mut s, "history.list", json!({"doc": doc}))["steps"].as_array().unwrap().is_empty());
    assert!(!bench_life_engine::bio::History::has_block(&s.docs[0].record), "the block it created is gone with it");
    assert!(history_lines(&s).is_empty());
}

#[test]
fn record_appends_to_an_existing_block_and_survives_a_genbank_round_trip() {
    let mut s = Session::new();
    let (doc, _, _) = two_reads(&mut s);
    run(&mut s, "sanger.verify", json!({"doc": doc, "path": path("Sample_3_27F.ab1")}));
    run(&mut s, "sanger.verify", json!({"doc": doc, "path": path("Sample_3_1492R.ab1")}));
    run(&mut s, "sanger.record", json!({"doc": doc, "index": 1}));
    run(&mut s, "sanger.record", json!({"doc": doc, "index": 2}));
    let (bytes, _) = bench_life_engine::render(&s.docs[0].record, Format::GenBank).unwrap();
    let mut back = Session::new();
    run(&mut back, "file.open_bytes", json!({"name": "ref.gb", "base64": b64(&bytes)}));
    let steps = run(&mut back, "history.list", json!({}))["steps"].clone();
    assert_eq!(steps.as_array().unwrap().iter().map(|x| x["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["verify", "verify"]);
    assert!(steps[1]["text"].as_str().unwrap().starts_with("read=Sample_3_1492R.ab1 strand=- diffs=0"), "{steps}");
}

#[test]
fn the_recorded_read_name_is_a_capped_basename_within_the_line_budget() {
    let mut s = Session::new();
    let read = rnd(20, 400);
    let mut seq = rnd(21, 500);
    seq.extend_from_slice(&read);
    let doc = reference(&mut s, &seq, "linear");
    // a corpus-local style path: the basename alone is long, and the directories must go
    let long = format!("tests/corpus-local/sanger/run-2026-11-11/plate-07/{}_27F_premixed_BigDye_v3.1_POP7_50cm.ab1", "Sample_".repeat(12));
    // the longest cutoff text a person can type: it must not blow the budget either
    let v = verify_bytes(&mut s, doc, &long, &read, json!({"cutoff": 0.00012345678901234567}));
    assert_eq!(v["verdict"], "one", "{v}");
    run(&mut s, "sanger.record", json!({"doc": doc, "index": 1}));
    let lines = history_lines(&s);
    let line = &lines[0];
    assert!(!line.contains("corpus-local") && !line.contains('/'), "only the basename: {line}");
    assert!(line.contains('\u{2026}'), "capped: {line}");
    // room for a step number of three digits and every number at its largest (diffs=4000,
    // trim=4000..4000 — four more characters at most here)
    assert!(line.chars().count() + 2 + 8 <= bench_life_engine::bio::MAX_LINE, "{} chars: {line}", line.chars().count());
}

#[test]
fn the_four_verdicts_as_json() {
    let mut s = Session::new();
    let read = rnd(30, 300);
    // one
    let mut seq = rnd(31, 500);
    seq.extend_from_slice(&read);
    seq.extend(rnd(32, 500));
    let doc = reference(&mut s, &seq, "linear");
    let one = verify_bytes(&mut s, doc, "one.ab1", &read, json!({}));
    assert_eq!((one["verdict"].as_str(), one["index"].as_u64(), one["strand"].as_str()), (Some("one"), Some(1), Some("+")), "{one}");
    assert_eq!(one["ref_start"], 502, "the trim drops the read's first base");

    // several: two exact copies, best first, each its own 1-based index after the one already attached
    let mut seq = rnd(33, 400);
    seq.extend_from_slice(&read);
    seq.extend(rnd(34, 400));
    seq.extend_from_slice(&read);
    seq.extend(rnd(35, 400));
    let doc2 = reference(&mut s, &seq, "linear");
    let sev = verify_bytes(&mut s, doc2, "rep.ab1", &read, json!({}));
    assert_eq!(sev["verdict"], "several", "{sev}");
    let m = sev["members"].as_array().unwrap();
    assert_eq!(m.len(), 2);
    assert_eq!((m[0]["index"].as_u64(), m[1]["index"].as_u64()), (Some(1), Some(2)), "indices are per document");
    assert_eq!((m[0]["ref_start"].as_u64(), m[1]["ref_start"].as_u64()), (Some(402), Some(402 + 300 + 400)));
    assert!(m.iter().all(|x| x["strand"] == "+" && x["count"] == 0 && x["below_floor"] == false));
    assert!(sev["reason"].as_str().unwrap().contains("2 places"), "{sev}");
    assert_eq!(s.get(bench_life_engine::DocId(doc2 as u32)).unwrap().verifications.len(), 2, "every member is attached");

    // both strands: a forward and a reverse copy; nothing attached, the caller is asked for `strand`
    let mut seq = rnd(36, 400);
    seq.extend_from_slice(&read);
    seq.extend(rnd(37, 400));
    seq.extend(revcomp(&read));
    seq.extend(rnd(38, 400));
    let doc3 = reference(&mut s, &seq, "linear");
    let both = verify_bytes(&mut s, doc3, "both.ab1", &read, json!({}));
    assert_eq!(both["verdict"], "both_strands", "{both}");
    assert_eq!((both["fwd"].as_i64(), both["rev"].as_i64()), (Some(298), Some(298)));
    assert_eq!((both["fwd_below_floor"].as_bool(), both["rev_below_floor"].as_bool()), (Some(false), Some(false)));
    assert!(both["reason"].as_str().unwrap().contains("strand"), "{both}");
    assert!(both.get("index").is_none());
    assert!(s.get(bench_life_engine::DocId(doc3 as u32)).unwrap().verifications.is_empty());
    // choosing the strand settles it
    for (st, start) in [("+", 402u64), ("-", 402 + 300 + 400)] {
        let chosen = verify_bytes(&mut s, doc3, "both.ab1", &read, json!({"strand": st}));
        assert_eq!((chosen["verdict"].as_str(), chosen["strand"].as_str()), (Some("one"), Some(st)), "{chosen}");
        assert_eq!(chosen["ref_start"].as_u64(), Some(start));
    }

    // no match: not an error, nothing attached
    let doc4 = reference(&mut s, &rnd(39, 2000), "linear");
    let none = verify_bytes(&mut s, doc4, "none.ab1", &read, json!({}));
    assert_eq!(none["verdict"], "no_match", "{none}");
    assert!(none["reason"].as_str().unwrap().contains("does not match"), "{none}");
    assert!(s.get(bench_life_engine::DocId(doc4 as u32)).unwrap().verifications.is_empty());
}

/// The N1 construct of `verdict_table.rs`: the read's first 61 bases end a linear reference
/// (placed, 60) and a full-length copy with a 51-base mismatch block sits at 501 (96, under the
/// floor): `Several`, the lookalike first
#[test]
fn a_member_under_the_floor_is_labelled_and_cannot_be_recorded() {
    let mut read = rnd(70, 200);
    read[80..131].fill(b'A');
    let mut z = read.clone();
    z[80..131].fill(b'C');
    let mut seq = rnd(71, 500);
    seq.extend(z);
    seq.extend(rnd(72, 500));
    seq.extend_from_slice(&read[..61]);
    let mut s = Session::new();
    let doc = reference(&mut s, &seq, "linear");
    let sev = verify_bytes(&mut s, doc, "n1.ab1", &read, json!({}));
    assert_eq!(sev["verdict"], "several", "{sev}");
    let m = sev["members"].as_array().unwrap();
    assert_eq!((m[0]["below_floor"].as_bool(), m[1]["below_floor"].as_bool()), (Some(true), Some(false)), "{sev}");
    assert_eq!((m[0]["count"].as_u64(), m[1]["overhang"]["end"].as_u64()), (Some(51), Some(138)));
    let e = err(&mut s, "sanger.record", json!({"doc": doc, "index": 1}));
    assert!(e.contains("below") && e.contains("floor"), "{e}");
    assert!(!bench_life_engine::bio::History::has_block(&s.docs[0].record));
    run(&mut s, "sanger.record", json!({"doc": doc, "index": 2}));
    assert_eq!(run(&mut s, "history.list", json!({"doc": doc}))["steps"].as_array().unwrap().len(), 1);
}

#[test]
fn export_writes_the_diffs_as_a_tsv_report() {
    let mut s = Session::new();
    // a read with a substitution, an insertion and a deletion against its reference copy
    let read = rnd(40, 400);
    let mut copy = read.clone();
    copy[100] = shift(copy[100]);
    copy.insert(200, b'T');
    copy.insert(200, b'T');
    copy.remove(300 + 2);
    let mut seq = rnd(41, 500);
    seq.extend(copy);
    seq.extend(rnd(42, 500));
    let doc = reference(&mut s, &seq, "linear");
    let v = verify_bytes(&mut s, doc, "x.ab1", &read, json!({}));
    assert_eq!(v["verdict"], "one", "{v}");
    let diffs = run(&mut s, "sanger.diffs", json!({"doc": doc, "index": 1}));
    assert_eq!(diffs["diffs"], v["diffs"]);
    let kinds: Vec<&str> = diffs["diffs"].as_array().unwrap().iter().map(|d| d["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["sub", "del", "ins"], "{diffs}");

    let out = std::env::temp_dir().join(format!("lc-sanger-export-{}.tsv", std::process::id()));
    let r = run(&mut s, "sanger.export", json!({"doc": doc, "index": 1, "path": out.display().to_string()}));
    assert_eq!(r["rows"], 3);
    let text = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    for key in [
        "# read\tx.ab1",
        "# reference\tref",
        "# strand\t+",
        "# placed\t",
        "# trim\t",
        "# cutoff\t0.05",
        "# identity\t",
        "# verdict note\t",
        "# positions\t1-based",
        "after <at-1>",
    ] {
        assert!(text.contains(key), "{key}: {text}");
    }
    let rows: Vec<Vec<&str>> = text.lines().filter(|l| !l.starts_with('#')).skip(1).map(|l| l.split('\t').collect()).collect();
    assert!(text.lines().any(|l| l == "kind\tat\tend\tref\tread\tqual"), "{text}");
    let want: Vec<Vec<String>> = diffs["diffs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            ["kind", "at", "end", "ref", "read", "qual"]
                .iter()
                .map(|k| match &d[*k] {
                    Value::String(x) => x.clone(),
                    Value::Null => String::new(),
                    x => x.to_string(),
                })
                .collect()
        })
        .collect();
    assert_eq!(rows, want, "{text}");
    // export does not change the document
    assert_eq!(s.docs[0].revision, 0);
}

#[test]
fn a_read_too_poor_to_use_says_so_with_its_cutoff() {
    let mut s = Session::new();
    let doc = reference(&mut s, &rnd(50, 1000), "linear");
    let bases = rnd(51, 100);
    let p = json!({"doc": doc, "name": "poor.ab1", "base64": b64(&abif(&bases, &[2; 100]))});
    let e = err(&mut s, "sanger.verify", p);
    assert!(e.contains("too poor to use") && e.contains("quality") && e.contains("0.05"), "{e}");
    assert!(err(&mut s, "sanger.verify", json!({"doc": doc, "name": "poor.ab1", "base64": b64(&abif(&bases, &[2; 100])), "cutoff": 0.2})).contains("0.2"));
    // too long, by the file's base count
    let long = rnd(52, 4100);
    let e = err(&mut s, "sanger.verify", json!({"doc": doc, "name": "long.ab1", "base64": b64(&abif(&long, &vec![HI; 4100]))}));
    assert!(e.contains("4100") && e.contains("4000"), "{e}");
    // a tiny cutoff is named short, not as three hundred digits
    let e = err(&mut s, "sanger.verify", json!({"doc": doc, "name": "x.ab1", "base64": b64(&abif(&bases, &[HI; 100])), "cutoff": 1e-300}));
    assert!(e.contains("too poor") && e.contains("1e-300"), "{e}");
    // bad params by name
    for (p, word) in [
        (json!({"cutoff": -1}), "cutoff"),
        (json!({"cutoff": 2}), "cutoff"),
        (json!({"k": 0}), "k"),
        (json!({"k": 33}), "k"),
        (json!({"strand": "forward"}), "strand"),
    ] {
        let mut q = json!({"doc": doc, "name": "x.ab1", "base64": b64(&abif(&bases, &[HI; 100]))});
        for (k, v) in p.as_object().unwrap() {
            q[k] = v.clone();
        }
        let e = err(&mut s, "sanger.verify", q);
        assert!(e.contains(word), "{p}: {e}");
    }
    assert!(s.docs[0].verifications.is_empty());
}

#[test]
fn indices_are_one_based_and_checked() {
    let mut s = Session::new();
    let (doc, _, _) = two_reads(&mut s);
    run(&mut s, "sanger.verify", json!({"doc": doc, "path": path("Sample_3_27F.ab1")}));
    for id in ["sanger.diffs", "sanger.record"] {
        let e = err(&mut s, id, json!({"doc": doc, "index": 0}));
        assert!(e.contains("1-based") && e.contains("1 is the first verification"), "{id}: {e}");
        let e = err(&mut s, id, json!({"doc": doc, "index": 2}));
        assert!(e.contains("2") && e.contains("1 verification"), "{id}: {e}");
        assert!(err(&mut s, id, json!({"doc": doc})).contains("index"), "{id}");
    }
}

#[test]
fn clear_drops_the_attached_verifications() {
    let mut s = Session::new();
    let (doc, _, _) = two_reads(&mut s);
    run(&mut s, "sanger.verify", json!({"doc": doc, "path": path("Sample_3_27F.ab1")}));
    assert_eq!(run(&mut s, "sanger.clear", json!({"doc": doc}))["cleared"], 1);
    assert!(s.docs[0].verifications.is_empty());
    assert_eq!(s.docs[0].revision, 0, "clearing is not an edit");
}

/// Review Focus 4 at the command boundary: a read across the origin of a circular reference has
/// `ref_start > ref_end`, a substitution past the origin comes back at its own base, and a
/// deletion across the origin runs `at..end` with `at > end`
#[test]
fn a_read_across_the_origin_reports_wrapped_coordinates() {
    let read = rnd(60, 300);
    let filler = *b"ACGT".iter().find(|&&b| b != read[149] && b != read[150]).unwrap();
    // [filler] read[150..] flank read[..150] [filler]: the read wraps, and the two fillers are a
    // two-base deletion across the origin
    let mut tail = read[150..].to_vec();
    tail[50] = shift(tail[50]); // read base 200, reference base 1 + 50
    let mut seq = vec![filler];
    seq.extend(tail);
    seq.extend(rnd(61, 800));
    seq.extend_from_slice(&read[..150]);
    seq.push(filler);
    let mut s = Session::new();
    let doc = reference(&mut s, &seq, "circular");
    let v = verify_bytes(&mut s, doc, "wrap.ab1", &read, json!({}));
    assert_eq!(v["verdict"], "one", "{v}");
    let (start, end) = (v["ref_start"].as_u64().unwrap(), v["ref_end"].as_u64().unwrap());
    assert!(start > end, "across the origin: {v}");
    assert_eq!((start, end), (1 + 150 + 800 + 1 + 1, 1 + 149), "read base 1 at 952 (0-based), read base 298 at 149: {v}");
    assert_eq!(v["overhang"], json!({"start": 0, "end": 0}), "a circle has no overhang");
    let diffs = v["diffs"].as_array().unwrap();
    let del = diffs.iter().find(|d| d["kind"] == "del").unwrap_or_else(|| panic!("{v}"));
    let both = String::from_utf8(vec![filler, filler]).unwrap();
    assert_eq!((del["at"].as_u64(), del["end"].as_u64(), del["ref"].as_str()), (Some(seq.len() as u64), Some(1), Some(both.as_str())), "{v}");
    let sub = diffs.iter().find(|d| d["kind"] == "sub").unwrap_or_else(|| panic!("{v}"));
    assert_eq!((sub["at"].as_u64(), sub["read"].as_str()), (Some(1 + 50 + 1), Some(String::from_utf8_lossy(&read[200..201]).as_ref())), "{v}");
    assert_eq!(diffs.len(), 2, "{v}");
    // the export shows the same wrapped numbers
    let out = std::env::temp_dir().join(format!("lc-sanger-wrap-{}.tsv", std::process::id()));
    run(&mut s, "sanger.export", json!({"doc": doc, "index": 1, "path": out.display().to_string()}));
    let text = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    assert!(text.contains(&format!("# placed\t{start}..{end}")), "{text}");
    assert!(text.contains(&format!("del\t{}\t1\t{both}\t\t", seq.len())), "the deletion runs across the origin to base 1: {text}");
}

/// Review M1, M2: a report never writes over an open document's save file, under any spelling,
/// and a folder is named as a folder
#[test]
fn export_refuses_a_document_save_file_and_a_folder() {
    let dir = std::env::temp_dir().join(format!("lc-sanger-owner-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let mut s = Session::new();
    let (doc, _, _) = two_reads(&mut s);
    let gb = dir.join("ref.gb");
    run(&mut s, "file.save_as", json!({"doc": doc, "path": gb.display().to_string()}));
    let saved = std::fs::read(&gb).unwrap();
    run(&mut s, "sanger.verify", json!({"doc": doc, "path": path("Sample_3_27F.ab1")}));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&gb, dir.join("link.gb")).unwrap();
    let mut spellings = vec![gb.display().to_string(), dir.join("sub/../ref.gb").display().to_string(), format!("{}//ref.gb", dir.display())];
    #[cfg(unix)]
    spellings.push(dir.join("link.gb").display().to_string());
    for p in spellings {
        let e = err(&mut s, "sanger.export", json!({"doc": doc, "index": 1, "path": p}));
        assert!(e.contains("saves") && e.contains("another path"), "{p}: {e}");
    }
    assert_eq!(std::fs::read(&gb).unwrap(), saved, "the GenBank file is untouched");
    assert!(!s.docs[0].dirty);
    let e = err(&mut s, "sanger.export", json!({"doc": doc, "index": 1, "path": dir.display().to_string()}));
    assert!(e.contains("is a folder") && !e.contains(".tmp"), "{e}");
    // another file in the same folder is fine
    run(&mut s, "sanger.export", json!({"doc": doc, "index": 1, "path": dir.join("report.tsv").display().to_string()}));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Review M3: a read with no base good enough has no trim, said in a notice, never `1..0`;
/// a running sum that only touches 0 (q 10 at cutoff 0.1) gives a reversed range, the same
#[test]
fn a_read_with_no_usable_bases_has_no_trim() {
    let mut s = Session::new();
    let bases = rnd(80, 60);
    for (q, cutoff) in [(2u8, 0.05), (10, 0.1)] {
        let r = run(&mut s, "sanger.read_bytes", json!({"name": "poor.ab1", "base64": b64(&abif(&bases, &[q; 60])), "cutoff": cutoff}));
        assert!(r["trim"].is_null(), "q {q}: {r}");
        assert!(r["notices"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("too poor to use")), "{r}");
    }
    // and verify of the same read is ReadTooShort, not a placement with a reversed trim
    let doc = reference(&mut s, &bases, "linear");
    let e = err(&mut s, "sanger.verify", json!({"doc": doc, "name": "poor.ab1", "base64": b64(&abif(&bases, &[10; 60])), "cutoff": 0.1}));
    assert!(e.contains("too poor to use"), "{e}");
}

/// A 600-base unit as `copies` dispersed copies with unique spacers, each copy with `subs`
/// substitutions of its own in the read region; the read is unit bases 50..550 (the final
/// review's F1 and F2 inputs)
fn dispersed(copies: usize, subs: usize) -> (Vec<u8>, Vec<u8>) {
    let unit = rnd(90, 600);
    let read = unit[50..550].to_vec();
    let mut seq = rnd(91, 400);
    let mut x = 99u64;
    for c in 0..copies {
        let mut u = unit.clone();
        let mut done = std::collections::HashSet::new();
        while done.len() < subs {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let p = 50 + ((x >> 33) as usize % 500);
            if done.insert(p) {
                u[p] = shift(u[p]);
            }
        }
        seq.extend_from_slice(&u);
        seq.extend(rnd(1000 + c as u64, 300));
    }
    (read, seq)
}

#[test]
fn a_read_in_a_repeat_too_deep_to_place_is_too_repetitive_not_no_match() {
    let mut s = Session::new();
    let (read, seq) = dispersed(65, 0);
    let doc = reference(&mut s, &seq, "linear");
    let v = verify_bytes(&mut s, doc, "deep.ab1", &read, json!({}));
    assert_eq!(v["verdict"], "too_repetitive", "{v}");
    assert_eq!(v["limit"], 64, "{v}");
    let reason = v["reason"].as_str().unwrap();
    assert!(reason.contains("found in more than 64 places") && reason.contains("low-complexity") && reason.contains("not \"no match\""), "{reason}");
    assert!(s.get(bench_life_engine::DocId(doc as u32)).unwrap().verifications.is_empty(), "nothing attached");
}

#[test]
fn a_cut_list_says_at_least_in_the_json_and_the_report() {
    let mut s = Session::new();
    let (read, seq) = dispersed(100, 30);
    let doc = reference(&mut s, &seq, "linear");
    let v = verify_bytes(&mut s, doc, "cut.ab1", &read, json!({}));
    assert_eq!((v["verdict"].as_str(), v["cut"].as_bool()), (Some("several"), Some(true)), "{}", v["reason"]);
    let n = v["members"].as_array().unwrap().len();
    assert_eq!(v["at_least"].as_u64(), Some(n as u64));
    assert!(v["reason"].as_str().unwrap().contains(&format!("at least {n} places")), "{}", v["reason"]);
    let out = std::env::temp_dir().join(format!("lc-sanger-cut-{}.tsv", std::process::id()));
    run(&mut s, "sanger.export", json!({"doc": doc, "index": 1, "path": out.display().to_string()}));
    let text = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    let note = text.lines().find(|l| l.starts_with("# verdict note")).unwrap();
    assert!(note.contains(&format!("one of at least {n} places")) && note.contains("the list was cut"), "{note}");

    // a list that was not cut says so too
    let (read, seq) = dispersed(3, 0);
    let doc = reference(&mut s, &seq, "linear");
    let v = verify_bytes(&mut s, doc, "three.ab1", &read, json!({}));
    assert_eq!((v["verdict"].as_str(), v["cut"].as_bool()), (Some("several"), Some(false)), "{v}");
    assert!(v.get("at_least").is_none());
}

#[test]
fn an_empty_or_all_n_reference_and_a_circle_shorter_than_the_read_are_named_errors() {
    let mut s = Session::new();
    let read = rnd(95, 400);
    for (seq, topology) in [(Vec::new(), "linear"), (vec![b'N'; 3000], "linear"), (vec![b'N'; 3000], "circular")] {
        let doc = reference(&mut s, &seq, topology);
        let e = err(&mut s, "sanger.verify", json!({"doc": doc, "name": "r.ab1", "base64": b64(&abif(&read, &vec![HI; read.len()]))}));
        assert!(e.contains("no bases to align to"), "{topology}: {e}");
    }
    let doc = reference(&mut s, &read[..200], "circular");
    let e = err(&mut s, "sanger.verify", json!({"doc": doc, "name": "r.ab1", "base64": b64(&abif(&read, &vec![HI; read.len()]))}));
    assert!(e.contains("shorter than") && e.contains("circular"), "{e}");
}

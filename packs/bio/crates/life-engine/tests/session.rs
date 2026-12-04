//! Hostile parameters for every command: errors, never panics.

use std::path::Path;

use base64::Engine as _;

use bench_life_engine::{Session, command_specs, execute};
use serde_json::{Value, json};

/// Every parameter name a command reads
const KEYS: &[&str] = &[
    "doc",
    "at",
    "start",
    "end",
    "caret",
    "feature",
    "index",
    "bases",
    "circular",
    "path",
    "format",
    "name",
    "base64",
    "filter",
    "names",
    "query",
    "on",
    "min_aa",
    "frame",
    "topology",
    "seq",
    "type",
    "strand",
    "color",
    "table",
    "sequence",
    "tail",
    "flank",
    "tm_min",
    "tm_max",
    "tails",
    "pair",
    "forward",
    "reverse",
    "product",
    "min3",
    "primer_nm",
    "template_nm",
    "na_mm",
    "k_mm",
    "tris_mm",
    "mg_mm",
    "dntps_mm",
    "enzymes",
    "docs",
    "method",
    "fragment",
    "assembly",
    "min_overlap",
    "samples",
    "percent",
    "ladder",
    "lengths",
    "cutoff",
    "k",
    "points",
    "residue",
    "to",
    "codon",
    "style",
    "add",
    "site",
];

fn values() -> Vec<Value> {
    vec![
        json!(null),
        json!(-1),
        json!(-1.5),
        json!(0),
        json!(1),
        json!(i64::MIN),
        json!(u64::MAX),
        json!(1e300),
        json!(-1e300),
        json!(0.5),
        json!(true),
        json!("x"),
        json!(""),
        json!("é∆\u{0}"),
        json!([]),
        json!([1, "a", null]),
        json!({}),
        json!({"doc": 1}),
    ]
}

fn puc19() -> Session {
    let mut s = Session::new();
    let bytes = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/L09137.gb")).unwrap();
    // from bytes: no save path, so `file.save` can never write over the corpus
    s.open_bytes("L09137.gb", &bytes).unwrap();
    s
}

/// Parameter sets for one command: the whole-object shapes, then each key given each hostile value
/// (a string `path` points into a scratch directory so nothing lands in the source tree)
fn param_sets(scratch: &Path) -> Vec<Value> {
    let mut sets = vec![json!(null), json!({}), json!([]), json!("x"), json!(7), json!({"doc": 9999}), json!({"doc": -1}), json!({"doc": "1"})];
    for k in KEYS {
        for v in values() {
            let v = if *k == "path" && v.is_string() { json!(scratch.join("hunt.gb").display().to_string()) } else { v };
            sets.push(json!({ *k: v }));
        }
    }
    // the documented shapes with hostile numbers
    for n in [json!(-5), json!(0), json!(u64::MAX), json!(1e19), json!(2686), json!(2687), json!(2688)] {
        sets.push(json!({"start": n, "end": n, "bases": "ACGT"}));
        sets.push(json!({"start": 1, "end": n}));
        sets.push(json!({"start": n, "end": 1}));
        sets.push(json!({"at": n, "bases": "A"}));
        sets.push(json!({"start": n, "end": 10, "strand": "+", "type": "CDS", "name": "n"}));
        sets.push(json!({"index": n, "start": n, "end": n, "strand": "-", "name": "x", "type": "gene", "color": "#123"}));
        sets.push(json!({"on": true, "min_aa": n}));
        sets.push(json!({"start": 1, "end": n, "frame": n}));
        sets.push(json!({"filter": "names", "names": [n]}));
    }
    // enzyme.define: hostile names and sites, and the shapes that work
    for site in ["", "^", "G^AATTC", "TAGGG_ATAA^CAGGGTAAT", "A^", "ACGT(1/", "ACGT(99999999999999999999/5)", "N^NNN", "A".repeat(200).as_str()] {
        sets.push(json!({"name": "Lab.x", "site": site}));
        sets.push(json!({"name": "", "site": site}));
        sets.push(json!({"name": "EcoRI", "site": site}));
        sets.push(json!({"name": "\u{1b}[31m", "site": site}));
    }
    sets.push(json!({"bases": "ACGTNRY acgt\n"}));
    sets.push(json!({"at": 1, "bases": "N".repeat(100_000)}));
    sets.push(json!({"samples": [{"name": "x", "lengths": [0]}]}));
    sets.push(json!({"samples": [{"lengths": [u64::MAX, 1, 50, 30000]}], "percent": 1.0}));
    sets.push(json!({"samples": [{"lengths": [100]}], "percent": 0}));
    sets.push(json!({"samples": [{"lengths": [100]}], "percent": 100}));
    sets.push(json!({"samples": [{"lengths": [100]}], "percent": -1e300}));
    sets.push(json!({"samples": [{"lengths": [-5]}]}));
    sets.push(json!({"samples": [{"lengths": 5}]}));
    sets.push(json!({"samples": [], "ladder": "none"}));
    sets.push(json!({"query": "N"}));
    sets.push(json!({"query": "*"}));
    sets.push(json!({"query": "X".repeat(20_000)}));
    sets.push(json!({"filter": "names", "names": "EcoRI"}));
    sets.push(json!({"name": "x", "base64": "TE9DVVM="}));
    sets.push(json!({"name": "x.dna", "base64": "AAAAAA=="}));
    sets.push(json!({"start": 2686, "end": 1, "bases": "A"}));
    sets.push(json!({"start": 2600, "end": 10}));
    sets.push(json!({"feature": 1, "frame": -3}));
    sets.push(json!({"format": "snapgene", "path": scratch.join("x.dna").display().to_string()}));
    // primers and PCR: the documented shapes with hostile insides (pUC19 has only a source feature)
    let lac = "GTAAAACGACGGCCAGT"; // M13 forward, binds pUC19
    let lac_r = "CAGGAAACAGCTATGAC"; // M13 reverse
    for o in [json!(""), json!("  \n"), json!("acgtNNRY"), json!("é"), json!(lac), json!(lac.to_lowercase()), json!("A".repeat(100_000)), json!(5), json!(null)]
    {
        sets.push(json!({"sequence": o, "name": "p"}));
        sets.push(json!({"start": 1, "end": 20, "strand": "+", "name": "p", "tail": o}));
        sets.push(json!({"index": 1, "tail": o, "name": o}));
        sets.push(json!({"pair": {"forward_oligo": o, "reverse_oligo": lac_r, "names": {"forward": o}}}));
        sets.push(json!({"pair": {"forward_oligo": lac, "reverse_oligo": o, "names": o}}));
        sets.push(json!({"forward": {"sequence": o, "name": o}, "reverse": {"sequence": lac_r}}));
        sets.push(json!({"forward": {"sequence": lac}, "reverse": {"sequence": o}, "product": o}));
        sets.push(json!({"start": 100, "end": 300, "tails": {"forward": o, "reverse": o}}));
    }
    for n in [json!(-5), json!(0), json!(1), json!(2), json!(u64::MAX), json!(1e19), json!(501), json!(f64::MAX)] {
        sets.push(json!({"forward": n, "reverse": n, "product": n}));
        sets.push(json!({"forward": {"sequence": lac}, "reverse": {"sequence": lac_r}, "product": n}));
        sets.push(json!({"start": 1, "end": 2686, "flank": n, "tm_min": n, "tm_max": n}));
        sets.push(json!({"start": 2600, "end": 100, "flank": n}));
        sets.push(json!({"min3": n, "mg_mm": n, "primer_nm": n, "template_nm": n, "dntps_mm": n}));
    }
    sets.push(json!({"tails": "x", "start": 1, "end": 10}));
    // mutagenesis (SEQ-05): both ways to say the change, with hostile insides
    for n in [json!(-5), json!(0), json!(1), json!(2), json!(u64::MAX), json!(1e19), json!(2686), json!(2687)] {
        sets.push(json!({"start": n, "end": n, "bases": "G", "style": "back_to_back", "flank": n, "add": true}));
        sets.push(json!({"at": n, "bases": "CATCAT", "flank": n}));
        sets.push(json!({"start": 2680, "end": n, "bases": ""}));
        sets.push(json!({"feature": 1, "residue": n, "to": "Q", "codon": "CAG", "add": true}));
        sets.push(json!({"feature": n, "residue": 1, "to": "*"}));
    }
    for t in [json!("Q"), json!("*"), json!("q"), json!(""), json!("QQ"), json!("é"), json!(5)] {
        for c in [json!(null), json!("CAG"), json!("NNK"), json!(""), json!("ACGT"), json!(7)] {
            sets.push(json!({"feature": 1, "residue": 1, "to": t, "codon": c}));
        }
    }
    for st in [json!("overlap"), json!("back_to_back"), json!("x"), json!(3)] {
        sets.push(json!({"start": 2686, "end": 2, "bases": "ACGTACGT", "style": st}));
        sets.push(json!({"at": 2687, "bases": "A".repeat(600), "style": st}));
        sets.push(json!({"start": 1, "end": 2686, "bases": "A", "style": st}));
    }
    sets.push(json!({"pair": {"forward_oligo": null}}));
    sets.push(json!({"pair": "x"}));
    sets.push(json!({"forward": {"sequence": ""}, "reverse": 1}));
    sets.push(json!({"forward": [], "reverse": {}}));
    // digests, clones and histories: the documented shapes with hostile insides
    for e in [json!([]), json!(["EcoRI"]), json!(["EcoRI", "HindIII"]), json!(["BsaI"]), json!(["ecori", 5, null]), json!(["x".repeat(5000)]), json!("EcoRI")] {
        sets.push(json!({"enzymes": e}));
        sets.push(json!({"enzymes": e, "fragment": 1}));
        sets.push(json!({"enzymes": e, "fragment": 0}));
        sets.push(json!({"enzymes": e, "fragment": u64::MAX}));
        for m in [json!("restriction"), json!("gibson"), json!("golden_gate"), json!("Restriction"), json!(7)] {
            sets.push(json!({"method": m, "enzymes": e}));
            sets.push(json!({"method": m, "docs": [1], "enzymes": e, "circular": false}));
            sets.push(json!({"method": m, "docs": [1, 1, 9999], "enzymes": e, "assembly": 1}));
            sets.push(json!({"method": m, "docs": [], "enzymes": e, "min_overlap": 0}));
            sets.push(json!({"method": m, "docs": [1], "min_overlap": u64::MAX, "name": "x", "assembly": u64::MAX}));
        }
    }
    // overlap design (clone.overlaps): the documented shapes, and `docs` as objects
    for docs in [
        json!([1]),
        json!([1, 1]),
        json!([1, 1, 1]),
        json!([{"doc": 1, "reverse": true}, {"doc": 1}]),
        json!([{"reverse": true}]),
        json!([1, 9999]),
        json!("1"),
        json!({}),
    ] {
        for overlap in [json!(null), json!(0), json!(15), json!(30), json!(80), json!(u64::MAX)] {
            sets.push(json!({"docs": docs, "overlap": overlap}));
            sets.push(json!({"docs": docs, "overlap": overlap, "apply": true, "circular": false}));
            sets.push(json!({"docs": docs, "overlap": overlap, "split": "left", "bind": overlap, "apply": true}));
            sets.push(json!({"docs": docs, "split": 7, "circular": "yes"}));
        }
    }
    // §4's crash case: twenty fragments that all fit each other
    sets.push(json!({"method": "restriction", "docs": vec![1; 20], "circular": true}));
    sets.push(json!({"method": "restriction", "docs": vec![1; 21], "circular": true}));
    // Sanger reads (§4.7): a real read, a truncated one, a non-ABIF file, an empty file and one
    // over the size cap, by path (copies in the scratch directory, never the corpus: file.save_as
    // runs these too) and by bytes; with hostile strand, cutoff, k and index
    let real = std::fs::read(sanger_corpus().join("Sample_3_27F.ab1")).unwrap();
    for f in SANGER_FILES {
        let at = scratch.join(f).display().to_string();
        sets.push(json!({"path": at}));
        sets.push(json!({"path": at, "strand": "-", "cutoff": 0.5, "k": 32}));
        sets.push(json!({"doc": 1, "index": 1, "path": at}));
    }
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    for bytes in [real.clone(), real[..real.len() / 3].to_vec(), real[..200].to_vec(), Vec::new(), b"LOCUS x".to_vec(), b"ABIF".to_vec()] {
        for name in ["x.ab1", "", "a/b/c.ab1"] {
            sets.push(json!({"name": name, "base64": b64(&bytes)}));
            sets.push(json!({"name": name, "base64": b64(&bytes), "strand": "+", "cutoff": 0, "k": 1}));
            sets.push(json!({"name": name, "base64": b64(&bytes), "cutoff": 1e-300}));
            sets.push(json!({"name": name, "base64": b64(&bytes), "points": true}));
        }
    }
    sets.push(json!({"name": "x.ab1", "base64": "not base64!"}));
    for n in [json!(0), json!(1), json!(2), json!(3), json!(-1), json!(u64::MAX), json!(1.5), json!("1")] {
        sets.push(json!({"index": n}));
        sets.push(json!({"doc": 1, "index": n, "path": scratch.join("out.tsv").display().to_string()}));
    }
    sets
}

/// The Sanger fixtures panic_hunt puts in its scratch directory
const SANGER_FILES: [&str; 5] = ["read.ab1", "truncated.ab1", "not_abif.ab1", "empty.ab1", "huge.ab1"];

fn sanger_corpus() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/sanger")
}

/// (Re)write the Sanger fixtures: a command run before may have written over one (file.save_as,
/// sanger.export)
fn sanger_fixtures(scratch: &Path) {
    let real = std::fs::read(sanger_corpus().join("Sample_3_27F.ab1")).unwrap();
    std::fs::write(scratch.join("read.ab1"), &real).unwrap();
    std::fs::write(scratch.join("truncated.ab1"), &real[..real.len() / 2]).unwrap();
    std::fs::write(scratch.join("not_abif.ab1"), b"LOCUS       x 4 bp DNA\nORIGIN\n1 acgt\n//\n").unwrap();
    std::fs::write(scratch.join("empty.ab1"), b"").unwrap();
    // sparse: one byte over the input cap, refused by its size before anything is read
    let huge = std::fs::File::create(scratch.join("huge.ab1")).unwrap();
    huge.set_len(bench_life_engine::formats::MAX_INPUT_BYTES as u64 + 1).unwrap();
}

/// pUC19 with the 27F read's trimmed bases appended, verified twice (one current, one stale) so
/// sanger.diffs / record / export reach a real attached verification
fn verified() -> Session {
    let mut s = Session::new();
    let bytes = std::fs::read(sanger_corpus().join("Sample_3_27F.ab1")).unwrap();
    let t = bench_life_engine::formats::read_trace(&bytes, "r.ab1").unwrap();
    let mut seq = String::from_utf8_lossy(&puc19().docs[0].record.seq).into_owned();
    seq.push_str(&String::from_utf8_lossy(&t.bases[t.trim(0.05)]));
    execute(&mut s, "file.new", &json!({"name": "ref", "seq": seq})).unwrap();
    let p = json!({"name": "r.ab1", "base64": base64::engine::general_purpose::STANDARD.encode(&bytes)});
    assert_eq!(execute(&mut s, "sanger.verify", &p).unwrap()["verdict"], "one");
    execute(&mut s, "seq.insert", &json!({"at": 1, "bases": "A"})).unwrap();
    assert_eq!(execute(&mut s, "sanger.verify", &p).unwrap()["index"], 2);
    s
}

#[test]
fn panic_hunt() {
    let scratch = std::env::temp_dir().join(format!("lc-panic-hunt-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let sets = param_sets(&scratch);
    let base = puc19();
    let sanger = verified();
    let mut ran = 0usize;
    for spec in command_specs() {
        sanger_fixtures(&scratch);
        for p in &sets {
            for (what, mut s) in [("empty", Session::new()), ("pUC19", base.clone()), ("verified", sanger.clone())] {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| execute(&mut s, spec.id, p).map(|_| ())));
                assert!(r.is_ok(), "{} panicked on {what} with {p}", spec.id);
                ran += 1;
                let _ = bench_life_engine::inspect(&s);
            }
        }
    }
    assert!(ran > 1000, "{ran}");
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn every_document_command_takes_doc() {
    for spec in command_specs() {
        // primer.conditions is the session's, not a document's
        // gel.lanes reads no document: the caller brings the lengths
        // enzyme.list reads no document: it lists the enzyme table, and enzyme.define /
        // enzyme.undefine are the session's own enzymes, not a document's
        // clone.plan and clone.run take `docs`, a list, and fall back to `doc` when it is absent
        if spec.id.starts_with("app.")
            || [
                "file.new",
                "file.open",
                "file.open_bytes",
                "primer.conditions",
                "gel.lanes",
                "sanger.read",
                "sanger.read_bytes",
                "enzyme.list",
                "enzyme.define",
                "enzyme.undefine",
            ]
            .contains(&spec.id)
        {
            continue;
        }
        let mut s = puc19();
        let err = execute(&mut s, spec.id, &json!({"doc": 9999})).expect_err(spec.id).to_string();
        assert!(err.contains("9999"), "{}: {err}", spec.id);
    }
}

#[test]
fn every_brief_command_is_registered() {
    let ids = [
        "file.new",
        "file.open_bytes",
        "file.close",
        "doc.activate",
        "seq.select",
        "seq.insert",
        "seq.delete",
        "seq.replace",
        "seq.revcomp",
        "seq.topology",
        "seq.origin",
        "edit.undo",
        "edit.redo",
        "feature.list",
        "feature.add",
        "feature.edit",
        "feature.delete",
        "enzyme.choose",
        "enzyme.list",
        "enzyme.define",
        "enzyme.undefine",
        "enzyme.sites",
        "find.dna",
        "find.protein",
        "orf.show",
        "orf.list",
        "seq.translate",
        "seq.bases",
        "seq.info",
        "primer.list",
        "primer.add",
        "primer.add_sequence",
        "primer.edit",
        "primer.delete",
        "primer.info",
        "primer.sites",
        "primer.design",
        "primer.add_pair",
        "primer.conditions",
        "primer.mutagenesis",
        "pcr.run",
        "pcr.products",
        "digest.fragments",
        "digest.run",
        "gel.lanes",
        "clone.plan",
        "clone.run",
        "clone.overlaps",
        "history.list",
        "history.check",
        "sanger.read_bytes",
        "sanger.verify",
        "sanger.diffs",
        "sanger.record",
        "sanger.clear",
    ];
    for id in ids {
        assert!(bench_life_engine::find(id).is_some(), "{id}");
    }
    #[cfg(not(target_arch = "wasm32"))]
    for id in ["file.open", "file.save", "file.save_as", "sanger.read", "sanger.export"] {
        assert!(bench_life_engine::find(id).is_some(), "{id}");
    }
}

//! Structure lists: SD files with many records and their data fields.

use bench_chem::{Composition, read_molfile, read_sdf, write_sdf};

/// Methanol, ethanol (with a two-line field) and a record with a broken connection table, the
/// last without a closing `$$$$`.
const LIST: &str = "methanol
  hand-written

  2  1  0  0  0  0  0  0  0  0999 V2000
    0.0000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
    1.5000    0.0000    0.0000 O   0  0  0  0  0  0  0  0  0  0  0  0
  1  2  1  0  0  0  0
M  END
>  <ID>
CPD-1

> 25  <SUPPLIER> (catalogue)
Acme

$$$$
ethanol

\x20
  3  2  0  0  0  0  0  0  0  0999 V2000
    0.0000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
    1.5000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
    2.2500    1.2990    0.0000 O   0  0  0  0  0  0  0  0  0  0  0  0
  1  2  1  0  0  0  0
  2  3  1  0  0  0  0
M  END
> <ID>
CPD-2

> <NOTE>
first line
second line

$$$$
broken
\x20
\x20
 99  0  0  0  0  0  0  0  0  0999 V2000
M  END
> <ID>
CPD-3
";

#[test]
fn records_names_and_fields() {
    let list = read_sdf(LIST).unwrap();
    assert_eq!(list.len(), 3);
    let names: Vec<_> = list.iter().map(|r| r.name.clone()).collect();
    assert_eq!(names, ["methanol", "ethanol", "broken"]);
    let first = list.get(0).unwrap();
    assert_eq!(first.fields, vec![("ID".to_string(), "CPD-1".to_string()), ("SUPPLIER".to_string(), "Acme".to_string())]);
    assert_eq!(list.get(1).unwrap().field("NOTE"), Some("first line\nsecond line"));
    assert_eq!(list.get(2).unwrap().field("ID"), Some("CPD-3"));
    assert_eq!(list.field_names(), vec!["ID".to_string(), "SUPPLIER".to_string(), "NOTE".to_string()]);
}

#[test]
fn molecules_are_read_one_at_a_time() {
    let list = read_sdf(LIST).unwrap();
    let (m, _) = read_molfile(&list.get(1).unwrap().block).unwrap();
    assert_eq!(Composition::whole(&m).formula(), "C2H6O");
    // A bad record does not spoil the list; it fails only when drawn.
    assert!(read_molfile(&list.get(2).unwrap().block).is_err());
}

#[test]
fn windows_line_ends_and_round_trip() {
    let crlf = LIST.replace('\n', "\r\n");
    let list = read_sdf(&crlf).unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list.get(1).unwrap().field("NOTE"), Some("first line\nsecond line"));
    let again = read_sdf(&write_sdf(list.iter())).unwrap();
    assert_eq!(again.len(), 3);
    for (a, b) in list.iter().zip(again.iter()) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.fields, b.fields);
        assert_eq!(read_molfile(&a.block).ok().map(|m| m.0), read_molfile(&b.block).ok().map(|m| m.0));
    }
}

#[test]
fn not_a_list_is_an_error() {
    assert!(read_sdf("").is_err());
    assert!(read_sdf("hello\n").is_err());
    assert!(read_sdf("$$$$\n$$$$\n").is_err());
}

/// The panic hunt for lists: every cut length and flipped bytes read or refuse, never panic.
#[test]
fn damaged_lists_never_panic() {
    let bytes = LIST.as_bytes();
    for cut in 0..bytes.len() {
        if let Ok(text) = std::str::from_utf8(&bytes[..cut]) {
            let _ = read_sdf(text);
        }
    }
    for i in 0..bytes.len() {
        for flip in [0x01u8, 0x20, 0x7F] {
            let mut b = bytes.to_vec();
            b[i] ^= flip;
            if let Ok(text) = std::str::from_utf8(&b)
                && let Ok(list) = read_sdf(text)
            {
                for r in list.iter() {
                    let _ = read_molfile(&r.block);
                }
            }
        }
    }
    // Very many tiny records are refused, not slowly swallowed.
    let flood = "x\n\n\n  0  0  0  0  0  0  0  0  0  0999 V2000\nM  END\n$$$$\n".repeat(bench_chem::MAX_SDF_RECORDS + 1);
    assert!(read_sdf(&flood).is_err());
}

/// Opt-in real lists: every `.sdf` under `POTIONCRAFT_SDF_DATA` reads; with
/// `POTIONCRAFT_SDF_DUMP=<file>` each record's name, fields and formula are written out.
#[test]
fn sample_lists() {
    let Ok(dir) = std::env::var("POTIONCRAFT_SDF_DATA") else { return };
    let mut dump = serde_json::Map::new();
    let mut paths: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "sdf")).collect();
    paths.sort();
    for p in paths {
        let text = std::fs::read_to_string(&p).unwrap();
        let list = read_sdf(&text).unwrap();
        let records: Vec<_> = list
            .iter()
            .map(|r| {
                let fields: Vec<_> = r.fields.iter().map(|(n, _)| n.clone()).collect();
                match read_molfile(&r.block) {
                    Ok((m, _)) => serde_json::json!({"name": r.name, "fields": fields, "formula": Composition::whole(&m).formula()}),
                    Err(e) => serde_json::json!({"name": r.name, "fields": fields, "error": e.to_string()}),
                }
            })
            .collect();
        eprintln!("{}: {} records", p.display(), records.len());
        dump.insert(p.file_name().unwrap().to_string_lossy().into(), serde_json::json!({"records": records}));
    }
    if let Ok(out) = std::env::var("POTIONCRAFT_SDF_DUMP") {
        std::fs::write(out, serde_json::to_string_pretty(&dump).unwrap()).unwrap();
    }
}

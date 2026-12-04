//! Real instrument spectra, end to end: open, process, integrate, report. Opt-in, because the
//! files are not ours to ship: `scripts/fetch-nmr-test-data.sh <dir>`, then
//! `POTIONCRAFT_NMR_DATA=<dir> cargo test -p potioncraft-engine --test real_spectra`.
//! Without the variable this test does nothing. Expected reports were checked against the
//! instruments' own processing and published shifts (docs/nmr-test-data.md).

use bench_potion_engine::{Session, execute};
use serde_json::{Value as J, json};

fn open(dir: &str, path: &str) -> Session {
    let mut s = Session::default();
    execute(&mut s, "nmr.open", &json!({"path": format!("{dir}/{path}")})).unwrap_or_else(|e| panic!("{path}: {e}"));
    s
}

fn report(s: &mut Session) -> String {
    execute(s, "nmr.info", &json!({})).unwrap()["report"].as_str().unwrap_or_default().to_string()
}

#[test]
fn real_spectra_report_like_the_literature() {
    let Ok(dir) = std::env::var("POTIONCRAFT_NMR_DATA") else {
        eprintln!("POTIONCRAFT_NMR_DATA not set: skipping (see scripts/fetch-nmr-test-data.sh)");
        return;
    };
    let cases = [
        // Bruker UXNMR folders without GRPDLY (2005-06, BMRB)
        ("bruker-ethanol", "1H NMR (400 MHz, D2O) δ 3.64 (q, J = 7.1 Hz, 2H), 1.17 (t, J = 7.1 Hz, 3H)."),
        ("bruker-alanine", "1H NMR (400 MHz, D2O) δ 3.77 (q, J = 7.2 Hz, 1H), 1.47 (d, J = 7.3 Hz, 3H)."),
        // TopSpin JCAMP exports: Hz axes from the window edge, $OFFSET / .SHIFT REFERENCE
        ("ethylbenzene-1h/ethylbenzene-1h.jdx", "1H NMR (400 MHz, DMSO-d6) δ 7.23 (m, 5H), 2.60 (q, J = 7.6 Hz, 2H), 1.19 (t, J = 7.6 Hz, 3H)."),
        (
            "cytisine-1h/cytisine-1h.jdx",
            "1H NMR (600 MHz, CD2Cl2) δ 7.30 (dd, J = 9.0, 6.8 Hz, 1H), 6.34 (dd, J = 9.0, 1.4 Hz, 1H), 6.01 (d, J = 6.9 Hz, 1H), 4.04 (d, J = 15.5 Hz, 1H), 3.84 (dd, J = 15.5, 6.7 Hz, 1H), 3.00 (m, 5H), 2.33 (d, J = 1.4 Hz, 1H), 1.95 (m, 2H).",
        ),
        ("cytisine-13c-fid/cytisine-13c-fid.jdx", "13C NMR (151 MHz, CD2Cl2) δ 163.2, 151.6, 138.7, 116.1, 115.8, 104.5, 52.9, 49.7, 35.6, 30.6, 27.9, 26.2."),
        ("ipa-13c/ipa-13c.jdx", "13C NMR (101 MHz, CDCl3) δ 169.4, 66.5, 20.8, 20.3."),
    ];
    let mut wrong = Vec::new();
    for (path, want) in cases {
        let mut s = open(&dir, path);
        let got = report(&mut s);
        if got != want {
            wrong.push(format!("{path}\n  want {want}\n  got  {got}"));
        }
    }
    // A LINK file (FID block, then the processed spectrum): the FID is read, GRPDLY = -1 there.
    let mut s = open(&dir, "aspirin-1h/aspirin-1h.jdx");
    let r = report(&mut s);
    for part in ["7.53 (td, J = 7.9, 1.7 Hz, 1H)", "2.29 (s, 3H)"] {
        if !r.contains(part) {
            wrong.push(format!("aspirin: no `{part}` in {r}"));
        }
    }
    // Referencing to the solvent: isopropyl acetate's CDCl3 triplet sits 0.91 ppm low.
    let mut s = open(&dir, "ipa-13c/ipa-13c.jdx");
    let r: J = execute(&mut s, "nmr.referenceSolvent", &json!({})).unwrap();
    assert!((r["shift"].as_f64().unwrap() - 0.912).abs() < 0.01, "{r}");
    let after = report(&mut s);
    if after != "13C NMR (101 MHz, CDCl3) δ 170.4, 67.4, 21.7, 21.2." {
        wrong.push(format!("ipa after referencing: {after}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

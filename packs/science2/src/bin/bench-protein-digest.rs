#![forbid(unsafe_code)]
//! In-silico protease digestion of a protein sequence.
//!
//! The chain is cut at every bond the protease rule allows (after a residue of the "cut after" set,
//! unless the next residue is in the "not before" set). With up to m missed cleavages every run of
//! 1..=m+1 neighbouring pieces is a peptide, so n pieces give n + (n-1) + ... + (n-m) peptides.
//!
//! Masses come from element counts, never from a residue mass table: each residue is its molecular
//! formula minus one water, a peptide is the sum of its residues plus one water, and the mass is
//! the formula weighted with the element masses of `bench_science::iupac` (most abundant isotope
//! for the monoisotopic mass, standard atomic weight for the average mass). m/z at charge z is
//! (M + z m_p) / z with the CODATA proton mass.

use bench_protocol::{Request, done, fail, out};
use bench_science::iupac::{PROTON_MASS, element};
use bench_science::read_text_or_file;
use serde_json::{Value, json};
use std::fmt::Write as _;

/// The elements of a composition, already in Hill order.
const SYMS: [&str; 6] = ["C", "H", "N", "O", "S", "Se"];
type Comp = [i64; 6];

const WATER: Comp = [0, 2, 0, 1, 0, 0];
const MAX_RESIDUES: usize = 40_000;
const MAX_PEPTIDES: usize = 250_000;
const MAX_LISTED: usize = 200;

/// A residue in a chain: the amino acid's molecular formula minus H2O.
fn residue(aa: u8) -> Option<Comp> {
    Some(match aa {
        b'G' => [2, 3, 1, 1, 0, 0],
        b'A' => [3, 5, 1, 1, 0, 0],
        b'S' => [3, 5, 1, 2, 0, 0],
        b'P' => [5, 7, 1, 1, 0, 0],
        b'V' => [5, 9, 1, 1, 0, 0],
        b'T' => [4, 7, 1, 2, 0, 0],
        b'C' => [3, 5, 1, 1, 1, 0],
        b'L' | b'I' => [6, 11, 1, 1, 0, 0],
        b'N' => [4, 6, 2, 2, 0, 0],
        b'D' => [4, 5, 1, 3, 0, 0],
        b'Q' => [5, 8, 2, 2, 0, 0],
        b'K' => [6, 12, 2, 1, 0, 0],
        b'E' => [5, 7, 1, 3, 0, 0],
        b'M' => [5, 9, 1, 1, 1, 0],
        b'H' => [6, 7, 3, 1, 0, 0],
        b'F' => [9, 9, 1, 1, 0, 0],
        b'R' => [6, 12, 4, 1, 0, 0],
        b'Y' => [9, 9, 1, 2, 0, 0],
        b'W' => [11, 10, 2, 1, 0, 0],
        b'U' => [3, 5, 1, 1, 0, 1],   // selenocysteine
        b'O' => [12, 19, 3, 2, 0, 0], // pyrrolysine
        _ => return None,
    })
}

fn add(a: &Comp, b: &Comp, times: i64) -> Comp {
    let mut c = *a;
    for i in 0..6 {
        c[i] += times * b[i];
    }
    c
}

fn weigh(c: &Comp, table: &[f64; 6]) -> f64 {
    (0..6).map(|i| c[i] as f64 * table[i]).sum()
}

fn hill(c: &Comp) -> String {
    let mut s = String::new();
    for i in 0..6 {
        if c[i] > 0 {
            s.push_str(SYMS[i]);
            if c[i] > 1 {
                let _ = write!(s, "{}", c[i]);
            }
        }
    }
    s
}

/// One-letter sequence from plain text or one FASTA record: header and comment lines, white
/// space, digits and a final `*` are dropped; anything else must be a residue letter.
fn clean(raw: &str) -> Vec<u8> {
    let mut seq: Vec<u8> = Vec::new();
    let mut headers = 0;
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with('>') {
            headers += 1;
            if headers > 1 || !seq.is_empty() {
                fail("sequence holds more than one FASTA record", Some("give one protein per run: one header line at most, then the residues"));
            }
            continue;
        }
        if t.starts_with(';') {
            continue;
        }
        for ch in t.chars() {
            if ch.is_whitespace() || ch.is_ascii_digit() {
                continue;
            }
            let up = ch.to_ascii_uppercase();
            let pos = seq.len() + 1;
            if !up.is_ascii() {
                fail(&format!("sequence: '{ch}' at residue {pos} is not a one-letter amino-acid code"), Some("use the 20 standard letters ACDEFGHIKLMNPQRSTVWY (U and O are also read)"));
            }
            seq.push(up as u8);
        }
    }
    if seq.last() == Some(&b'*') {
        seq.pop();
    }
    for (i, &b) in seq.iter().enumerate() {
        if residue(b).is_none() {
            let pos = i + 1;
            let ch = b as char;
            if matches!(b, b'B' | b'J' | b'X' | b'Z') {
                fail(
                    &format!("sequence: '{ch}' at residue {pos} is an ambiguity code and has no single mass"),
                    Some("replace it with the residue you mean (B: D or N, Z: E or Q, J: L or I, X: any)"),
                );
            }
            fail(&format!("sequence: '{ch}' at residue {pos} is not a one-letter amino-acid code"), Some("use the 20 standard letters ACDEFGHIKLMNPQRSTVWY (U and O are also read)"));
        }
    }
    seq
}

/// The residue letters of a custom rule ("KR", "K,R" and "k r" all read the same).
fn letters(text: &str, key: &str) -> Vec<u8> {
    let mut v: Vec<u8> = Vec::new();
    for ch in text.chars() {
        if ch.is_whitespace() || ch == ',' {
            continue;
        }
        let up = ch.to_ascii_uppercase();
        if !up.is_ascii() || residue(up as u8).is_none() {
            fail(&format!("{key}: '{ch}' is not a one-letter amino-acid code"), Some(&format!("{key}=\"KR\" (letters from ACDEFGHIKLMNPQRSTVWYUO)")));
        }
        if !v.contains(&(up as u8)) {
            v.push(up as u8);
        }
    }
    v
}

fn spell(set: &[u8]) -> String {
    set.iter().map(|&b| (b as char).to_string()).collect::<Vec<_>>().join(", ")
}

fn whole(req: &Request, key: &str, default: i64, lo: i64, hi: i64) -> i64 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => {
            let hint = format!("{key}={default} (a whole number from {lo} to {hi})");
            let Some(x) = v.as_f64() else { fail(&format!("{key} must be a whole number"), Some(&hint)) };
            if x.fract() != 0.0 || x < lo as f64 || x > hi as f64 {
                fail(&format!("{key} = {x} is not a whole number from {lo} to {hi}"), Some(&hint));
            }
            x as i64
        }
    }
}

fn number(req: &Request, key: &str, default: f64) -> f64 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => x,
            _ => fail(&format!("{key} must be a finite number in Da"), Some(&format!("{key}={default}"))),
        },
    }
}

fn main() {
    let req = Request::read();

    // Element masses from the shared IUPAC table.
    let mut mono_t = [0.0_f64; 6];
    let mut avg_t = [0.0_f64; 6];
    for (i, s) in SYMS.iter().enumerate() {
        let Some(e) = element(s) else { fail(&format!("element {s} is missing from the shared element table"), None) };
        mono_t[i] = e.mono_mass;
        avg_t[i] = e.avg_mass;
    }

    let raw = read_text_or_file(&req, "sequence", "sequence_file")
        .unwrap_or_else(|e| fail(&e, Some("sequence=\"MAKRPGLK...\" in one-letter code, or sequence_file=\"@r0001/protein.fasta\"")));
    let seq = clean(&raw);
    let len = seq.len();
    if len == 0 {
        fail("sequence holds no residues", Some("sequence=\"MAKRPGLK...\" in one-letter code"));
    }
    if len > MAX_RESIDUES {
        fail(&format!("sequence has {len} residues; the limit is {MAX_RESIDUES}"), Some("digest one chain or one domain at a time"));
    }

    // The cleavage rule.
    let protease = req.str("protease").unwrap_or("trypsin");
    let custom_after = req.str("cut_after").unwrap_or("").trim().to_string();
    let custom_not = req.str("not_before").unwrap_or("").trim().to_string();
    if protease != "custom" && (!custom_after.is_empty() || !custom_not.is_empty()) {
        fail("cut_after and not_before are read only with protease = \"custom\"", Some("protease=\"custom\" cut_after=\"KR\" not_before=\"P\", or leave both empty"));
    }
    let (after, not_before): (Vec<u8>, Vec<u8>) = match protease {
        "trypsin" => (b"KR".to_vec(), b"P".to_vec()),
        "trypsin_p" => (b"KR".to_vec(), vec![]),
        "lys_c" => (b"K".to_vec(), vec![]),
        "chymotrypsin" => (b"FYWL".to_vec(), b"P".to_vec()),
        "chymotrypsin_high" => (b"FYW".to_vec(), b"P".to_vec()),
        "glu_c" => (b"E".to_vec(), b"P".to_vec()),
        "glu_c_de" => (b"DE".to_vec(), b"P".to_vec()),
        "cnbr" => (b"M".to_vec(), vec![]),
        "none" => (vec![], vec![]),
        "custom" => {
            let a = letters(&custom_after, "cut_after");
            if a.is_empty() {
                fail("protease = \"custom\" needs cut_after", Some("cut_after=\"KR\" not_before=\"P\"; for the intact chain use protease=\"none\""));
            }
            (a, letters(&custom_not, "not_before"))
        }
        other => fail(
            &format!("unknown protease '{other}'"),
            Some("one of trypsin, trypsin_p, lys_c, chymotrypsin, chymotrypsin_high, glu_c, glu_c_de, cnbr, none, custom"),
        ),
    };
    let rule = if after.is_empty() {
        "no cleavage: the intact chain".to_string()
    } else if not_before.is_empty() {
        format!("cuts after {}", spell(&after))
    } else {
        format!("cuts after {}, not when the next residue is {}", spell(&after), spell(&not_before))
    };

    let missed = whole(&req, "missed_cleavages", 0, 0, 5) as usize;
    let mass_min = number(&req, "mass_min_Da", 500.0);
    let mass_max = number(&req, "mass_max_Da", 5000.0);
    if mass_min < 0.0 || mass_max <= mass_min {
        fail(
            &format!("mass window {mass_min} to {mass_max} Da is empty or negative"),
            Some("mass_min_Da=500 mass_max_Da=5000 (0 <= mass_min_Da < mass_max_Da, monoisotopic neutral mass)"),
        );
    }

    // Fixed chemistry: Cys alkylation, and what CNBr leaves of the Met it cuts after.
    let cys = req.str("cys").unwrap_or("free");
    let cys_mod: Comp = match cys {
        "free" => [0; 6],
        "carbamidomethyl" => [2, 3, 1, 1, 0, 0], // + C2H3NO (iodoacetamide)
        "carboxymethyl" => [2, 2, 0, 2, 0, 0],   // + C2H2O2 (iodoacetic acid)
        other => fail(&format!("unknown cys '{other}'"), Some("one of free, carbamidomethyl, carboxymethyl")),
    };
    let cnbr_product = req.str("cnbr_product").unwrap_or("homoserine_lactone");
    let cnbr_delta: Comp = match cnbr_product {
        "homoserine_lactone" => [-1, -4, 0, 0, -1, 0], // Met -> homoserine lactone: - CH4S
        "homoserine" => [-1, -2, 0, 1, -1, 0],         // lactone opened by water: - CH4S + H2O
        "methionine" => [0; 6],
        other => fail(&format!("unknown cnbr_product '{other}'"), Some("one of homoserine_lactone, homoserine, methionine")),
    };
    let is_cnbr = protease == "cnbr";

    // Running element counts, so a peptide's formula is a difference of two sums.
    let mut pre: Vec<Comp> = Vec::with_capacity(len + 1);
    let mut pre_cys: Vec<i64> = Vec::with_capacity(len + 1);
    pre.push([0; 6]);
    pre_cys.push(0);
    for &b in &seq {
        let r = residue(b).unwrap_or([0; 6]);
        let last = pre[pre.len() - 1];
        pre.push(add(&last, &r, 1));
        pre_cys.push(pre_cys[pre_cys.len() - 1] + i64::from(b == b'C'));
    }
    let formula_of = |start: usize, end: usize| -> Comp {
        let mut c = add(&pre[end], &pre[start], -1);
        c = add(&c, &WATER, 1);
        c = add(&c, &cys_mod, pre_cys[end] - pre_cys[start]);
        if is_cnbr && end < len {
            c = add(&c, &cnbr_delta, 1);
        }
        c
    };

    // Cleavage sites: a site i means the bond between residue i and residue i + 1 (1-based).
    let mut sites: Vec<usize> = Vec::new();
    for i in 1..len {
        if after.contains(&seq[i - 1]) && !not_before.contains(&seq[i]) {
            sites.push(i);
        }
    }
    let mut bounds: Vec<usize> = Vec::with_capacity(sites.len() + 2);
    bounds.push(0);
    bounds.extend(&sites);
    bounds.push(len);
    let n = sites.len() + 1;
    let n_peptides: usize = (0..=missed.min(n - 1)).map(|k| n - k).sum();
    if n_peptides > MAX_PEPTIDES {
        fail(
            &format!("{n} pieces with {missed} missed cleavages make {n_peptides} peptides; the limit is {MAX_PEPTIDES}"),
            Some("lower missed_cleavages or digest a shorter sequence"),
        );
    }

    let protein = formula_of(0, len);
    let protein_mono = weigh(&protein, &mono_t);
    let protein_avg = weigh(&protein, &avg_t);
    let water_mono = weigh(&WATER, &mono_t);

    let text = |start: usize, end: usize| String::from_utf8_lossy(&seq[start..end]).into_owned();

    let mut csv = String::from("index,start,end,length,missed_cleavages,sequence,formula,mono_mass_Da,avg_mass_Da,mz1,mz2,mz3,in_window\n");
    let mut listed: Vec<Value> = Vec::new();
    let mut limit_peptides: Vec<String> = Vec::new();
    let mut depth_step = vec![0_i64; len + 1];
    let mut sum_limit_mono = 0.0;
    let mut sum_limit_avg = 0.0;
    let mut n_in_window = 0_usize;
    let mut longest = 0_usize;
    let mut index = 0_usize;
    for j in 0..n {
        for k in 0..=missed {
            if j + k >= n {
                break;
            }
            index += 1;
            let (start, end) = (bounds[j], bounds[j + k + 1]);
            let f = formula_of(start, end);
            let mono = weigh(&f, &mono_t);
            let avg = weigh(&f, &avg_t);
            let mz = |z: f64| (mono + z * PROTON_MASS) / z;
            let inside = mono >= mass_min && mono <= mass_max;
            if k == 0 {
                sum_limit_mono += mono;
                sum_limit_avg += avg;
                longest = longest.max(end - start);
                if limit_peptides.len() < MAX_LISTED {
                    limit_peptides.push(text(start, end));
                }
            }
            if inside {
                n_in_window += 1;
                depth_step[start] += 1;
                depth_step[end] -= 1;
            }
            let s = text(start, end);
            let fs = hill(&f);
            let _ = writeln!(
                csv,
                "{index},{},{end},{},{k},{s},{fs},{mono:.6},{avg:.4},{:.6},{:.6},{:.6},{}",
                start + 1,
                end - start,
                mz(1.0),
                mz(2.0),
                mz(3.0),
                u8::from(inside)
            );
            if listed.len() < MAX_LISTED {
                listed.push(json!({
                    "sequence": s,
                    "start": start + 1,
                    "end": end,
                    "length": end - start,
                    "missed_cleavages": k,
                    "formula": fs,
                    "mono_mass_Da": mono,
                    "avg_mass_Da": avg,
                    "mz1": mz(1.0),
                    "mz2": mz(2.0),
                    "mz3": mz(3.0),
                    "in_window": inside,
                }));
            }
        }
    }

    // Coverage: residues inside at least one peptide whose monoisotopic mass is in the window.
    let mut cov = String::from("position,residue,peptides_in_window,covered\n");
    let mut covered = 0_usize;
    let mut depth = 0_i64;
    for i in 0..len {
        depth += depth_step[i];
        if depth > 0 {
            covered += 1;
        }
        let _ = writeln!(cov, "{},{},{depth},{}", i + 1, seq[i] as char, u8::from(depth > 0));
    }
    let coverage_pct = 100.0 * covered as f64 / len as f64;

    // Mass balance: the pieces of a complete digest hold every atom of the chain, plus one water
    // per bond cut (and, for CNBr, the change at each Met cut after).
    let cut_delta = if is_cnbr { weigh(&cnbr_delta, &mono_t) } else { 0.0 };
    let expected_sum = protein_mono + (n as f64 - 1.0) * (water_mono + cut_delta);
    let residual = sum_limit_mono - expected_sum;
    let balance_ok = residual.abs() <= 1e-9 * protein_mono.max(1.0);

    for (name, body) in [("peptides.csv", &csv), ("coverage.csv", &cov)] {
        if let Err(e) = std::fs::write(out(name), body) {
            fail(&format!("cannot write out/{name}: {e}"), None);
        }
    }

    let mut warnings: Vec<String> = Vec::new();
    if !balance_ok {
        warnings.push(format!("the pieces do not sum to the chain plus (n - 1) water: residual {residual:.3e} Da"));
    }
    if n == 1 && protease != "none" {
        warnings.push(format!("{protease} has no cleavage site in this sequence: one piece, the intact chain"));
    }
    if n_in_window == 0 {
        warnings.push(format!("no peptide has a monoisotopic mass between {mass_min} and {mass_max} Da"));
    }
    if n_peptides > MAX_LISTED {
        warnings.push(format!("the readings list the first {MAX_LISTED} of {n_peptides} peptides; out/peptides.csv holds all of them"));
    }
    if is_cnbr && cnbr_product != "methionine" && n > 1 {
        warnings.push(format!("each Met cut after is counted as {}; a Met left uncut by a missed cleavage stays Met", cnbr_product.replace('_', " ")));
    }

    let fin = bench_science::finite_json;
    done(json!({
        "protease": protease,
        "rule": rule,
        "protein_length": len,
        "protein_formula": hill(&protein),
        "protein_mono_mass_Da": fin(protein_mono),
        "protein_avg_mass_Da": fin(protein_avg),
        "cleavage_sites": sites.len(),
        "n_pieces": n,
        "n_peptides": n_peptides,
        "longest_piece_length": longest,
        "limit_peptides": limit_peptides,
        "sum_limit_mono_mass_Da": fin(sum_limit_mono),
        "sum_limit_avg_mass_Da": fin(sum_limit_avg),
        "water_mono_mass_Da": fin(water_mono),
        "mass_balance_residual_Da": fin(residual),
        "balance_ok": balance_ok,
        "n_in_window": n_in_window,
        "covered_residues": covered,
        "coverage_pct": fin(coverage_pct),
        "peptides": listed,
        "peptides_listed": listed.len(),
        "warnings": warnings,
    }));
}

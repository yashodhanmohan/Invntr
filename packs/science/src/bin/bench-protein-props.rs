#![forbid(unsafe_code)]
//! ProtParam-style properties of a protein sequence. See instruments/protein_props/NOTES.md.

use bench_protocol::{Request, done, fail};
use bench_science::bio::clean_seq;
use serde_json::json;

/// Average residue masses (Da) as listed by ExPASy, https://web.expasy.org/findmod/findmod_masses.html
/// (read 11 December 2026), which Compute pI/Mw and ProtParam use.
fn residue_avg_mass(aa: char) -> Option<f64> {
    Some(match aa {
        'A' => 71.0788, 'R' => 156.1875, 'N' => 114.1038, 'D' => 115.0886,
        'C' => 103.1388, 'E' => 129.1155, 'Q' => 128.1307, 'G' => 57.0519,
        'H' => 137.1411, 'I' => 113.1594, 'L' => 113.1594, 'K' => 128.1741,
        'M' => 131.1926, 'F' => 147.1766, 'P' => 97.1167, 'S' => 87.0782,
        'T' => 101.1051, 'W' => 186.2132, 'Y' => 163.1760, 'V' => 99.1326,
        _ => return None,
    })
}

/// Kyte & Doolittle, J. Mol. Biol. 157 (1982) 105, as listed by ExPASy ProtScale
/// (https://web.expasy.org/protscale/pscale/Hphob.Doolittle.html, read 11 December 2026).
fn kd_hydropathy(aa: char) -> f64 {
    match aa {
        'I' => 4.5, 'V' => 4.2, 'L' => 3.8, 'F' => 2.8, 'C' => 2.5,
        'M' => 1.9, 'A' => 1.8, 'G' => -0.4, 'T' => -0.7, 'S' => -0.8,
        'W' => -0.9, 'Y' => -1.3, 'P' => -1.6, 'H' => -3.2, 'E' => -3.5,
        'Q' => -3.5, 'D' => -3.5, 'N' => -3.5, 'K' => -3.9, 'R' => -4.5,
        _ => 0.0,
    }
}

/// Net charge at a given pH with the pK values written below, attributed to Bjellqvist et al.,
/// Electrophoresis 14 (1993) 1023 and 15 (1994) 529. The table was not checked against those
/// papers for this version: ExPASy's documentation names them but does not print the values.
fn net_charge(seq: &[char], ph: f64) -> f64 {
    let pos = |pka: f64| 1.0 / (1.0 + 10_f64.powf(ph - pka));
    let neg = |pka: f64| -1.0 / (1.0 + 10_f64.powf(pka - ph));
    let n_term_pka = match seq.first().copied().unwrap_or('A') {
        'M' => 7.00, 'G' => 7.50, 'A' => 7.59, 'S' => 6.93, 'T' => 6.82,
        'V' => 7.44, 'P' => 8.36, 'E' => 7.70, 'D' => 7.50, _ => 7.50,
    };
    let c_term_pka = match seq.last().copied().unwrap_or('A') {
        'D' => 4.55, 'E' => 4.75, _ => 3.55,
    };
    let mut q = pos(n_term_pka) + neg(c_term_pka);
    for &aa in seq {
        q += match aa {
            'K' => pos(10.00),
            'R' => pos(12.00),
            'H' => pos(5.98),
            'D' => neg(4.05),
            'E' => neg(4.45),
            'C' => neg(9.00),
            'Y' => neg(10.00),
            _ => 0.0,
        };
    }
    q
}

/// The pH between 0 and 14 where the net charge is zero, by bisection; `None` when the charge
/// does not change sign between pH 0 and pH 14 (the root is outside the range).
fn isoelectric_point(seq: &[char]) -> Option<f64> {
    if !(net_charge(seq, 0.0) > 0.0 && net_charge(seq, 14.0) < 0.0) {
        return None;
    }
    let mut lo = 0.0_f64;
    let mut hi = 14.0_f64;
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if net_charge(seq, mid) > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

fn main() {
    let req = Request::read();
    let seq_str = clean_seq(
        req.str("sequence").unwrap_or_else(|| fail("missing required input 'sequence'", None)),
    );
    // One stop at the very end (as a translation writes it) is dropped; a stop inside is refused.
    let trimmed = seq_str.strip_suffix('*').unwrap_or(&seq_str);
    if trimmed.contains('*') {
        fail("the sequence has a stop (*) before its end", Some("give one protein; a stop is allowed only as the last letter"));
    }
    let seq: Vec<char> = trimmed.chars().collect();
    if seq.is_empty() {
        fail("empty protein sequence", None);
    }
    let ph = req.f64("ph").unwrap_or(7.4);
    if !(0.0..=14.0).contains(&ph) {
        fail(&format!("ph must be between 0 and 14, got {ph}"), None);
    }

    // Average mass of one water molecule, from the same ExPASy table.
    let mut mw = 18.01524_f64;
    let mut gravy_sum = 0.0;
    let mut n_w = 0usize;
    let mut n_y = 0usize;
    let mut n_c = 0usize;
    let mut n_arom = 0usize;
    let mut n_pos = 0usize;
    let mut n_neg = 0usize;

    for &aa in &seq {
        let m = residue_avg_mass(aa).unwrap_or_else(|| {
            fail(&format!("unknown amino acid '{aa}'"), Some("use standard 20 one-letter codes"))
        });
        mw += m;
        gravy_sum += kd_hydropathy(aa);
        match aa {
            'W' => { n_w += 1; n_arom += 1; }
            'Y' => { n_y += 1; n_arom += 1; }
            'F' => { n_arom += 1; }
            'C' => { n_c += 1; }
            'K' | 'R' => { n_pos += 1; }
            'D' | 'E' => { n_neg += 1; }
            _ => {}
        }
    }

    let n = seq.len();
    let pi = isoelectric_point(&seq);
    let mut warnings = Vec::new();
    if pi.is_none() {
        warnings.push("no isoelectric point between pH 0 and 14 with these pK values: the net charge keeps one sign over the whole range");
    }
    let q_ph = net_charge(&seq, ph);
    let ext_red = (n_w * 5500 + n_y * 1490) as f64;
    let ext_ox = ext_red + ((n_c / 2) * 125) as f64;
    let gravy = gravy_sum / n as f64;
    let aromaticity = n_arom as f64 / n as f64;

    done(json!({
        "length": n,
        "mw_Da": mw,
        "isoelectric_point": pi,
        "net_charge_at_ph": q_ph,
        "ph": ph,
        "extinction_280_reduced": ext_red,
        "extinction_280_oxidized": ext_ox,
        "gravy": gravy,
        "aromaticity": aromaticity,
        "positive_residues": n_pos,
        "negative_residues": n_neg,
        "warnings": warnings,
    }));
}

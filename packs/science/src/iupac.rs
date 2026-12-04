//! IUPAC monoisotopic & standard atomic weights, isotope distributions, and formula parsing.

use std::collections::BTreeMap;

pub const PROTON_MASS: f64 = 1.007276466621;
pub const ELECTRON_MASS: f64 = 0.000548579909;

#[derive(Clone, Copy, Debug)]
pub struct ElementInfo {
    pub symbol: &'static str,
    pub atomic_number: u8,
    pub mono_mass: f64,
    pub avg_mass: f64,
    pub valence: i32,
    /// Up to 4 major isotopes: (mass_offset_int, exact_mass, abundance_fraction)
    pub isotopes: &'static [(usize, f64, f64)],
}

pub const ELEMENTS: &[ElementInfo] = &[
    ElementInfo {
        symbol: "H",
        atomic_number: 1,
        mono_mass: 1.00782503223,
        avg_mass: 1.00794,
        valence: 1,
        isotopes: &[(0, 1.00782503223, 0.999885), (1, 2.01410177812, 0.000115)],
    },
    ElementInfo {
        symbol: "B",
        atomic_number: 5,
        mono_mass: 11.00930536,
        avg_mass: 10.811,
        valence: 3,
        isotopes: &[(0, 10.01293695, 0.199), (1, 11.00930536, 0.801)],
    },
    ElementInfo {
        symbol: "C",
        atomic_number: 6,
        mono_mass: 12.0,
        avg_mass: 12.0107,
        valence: 4,
        isotopes: &[(0, 12.0, 0.9893), (1, 13.00335483507, 0.0107)],
    },
    ElementInfo {
        symbol: "N",
        atomic_number: 7,
        mono_mass: 14.00307400443,
        avg_mass: 14.0067,
        valence: 3,
        isotopes: &[(0, 14.00307400443, 0.99636), (1, 15.00010889888, 0.00364)],
    },
    ElementInfo {
        symbol: "O",
        atomic_number: 8,
        mono_mass: 15.99491461957,
        avg_mass: 15.9994,
        valence: 2,
        isotopes: &[
            (0, 15.99491461957, 0.99757),
            (1, 16.99913175650, 0.00038),
            (2, 17.99915961286, 0.00205),
        ],
    },
    ElementInfo {
        symbol: "F",
        atomic_number: 9,
        mono_mass: 18.99840316273,
        avg_mass: 18.9984032,
        valence: 1,
        isotopes: &[(0, 18.99840316273, 1.0)],
    },
    ElementInfo {
        symbol: "Na",
        atomic_number: 11,
        mono_mass: 22.9897692820,
        avg_mass: 22.98976928,
        valence: 1,
        isotopes: &[(0, 22.9897692820, 1.0)],
    },
    ElementInfo {
        symbol: "Mg",
        atomic_number: 12,
        mono_mass: 23.985041697,
        avg_mass: 24.3050,
        valence: 2,
        isotopes: &[
            (0, 23.985041697, 0.7899),
            (1, 24.985836976, 0.1000),
            (2, 25.982592968, 0.1101),
        ],
    },
    ElementInfo {
        symbol: "Si",
        atomic_number: 14,
        mono_mass: 27.97692653465,
        avg_mass: 28.0855,
        valence: 4,
        isotopes: &[
            (0, 27.97692653465, 0.92223),
            (1, 28.97649466490, 0.04685),
            (2, 29.973770136, 0.03092),
        ],
    },
    ElementInfo {
        symbol: "P",
        atomic_number: 15,
        mono_mass: 30.97376199842,
        avg_mass: 30.973762,
        valence: 3,
        isotopes: &[(0, 30.97376199842, 1.0)],
    },
    ElementInfo {
        symbol: "S",
        atomic_number: 16,
        mono_mass: 31.9720711744,
        avg_mass: 32.065,
        valence: 2,
        isotopes: &[
            (0, 31.9720711744, 0.9499),
            (1, 32.9714589098, 0.0075),
            (2, 33.967867004, 0.0425),
        ],
    },
    ElementInfo {
        symbol: "Cl",
        atomic_number: 17,
        mono_mass: 34.968852682,
        avg_mass: 35.453,
        valence: 1,
        isotopes: &[(0, 34.968852682, 0.7576), (2, 36.965902602, 0.2424)],
    },
    ElementInfo {
        symbol: "K",
        atomic_number: 19,
        mono_mass: 38.9637064864,
        avg_mass: 39.0983,
        valence: 1,
        isotopes: &[(0, 38.9637064864, 0.932581), (2, 40.9618252579, 0.067302)],
    },
    ElementInfo {
        symbol: "Ca",
        atomic_number: 20,
        mono_mass: 39.962590863,
        avg_mass: 40.078,
        valence: 2,
        isotopes: &[(0, 39.962590863, 0.96941), (4, 43.95548156, 0.02086)],
    },
    ElementInfo {
        symbol: "Fe",
        atomic_number: 26,
        mono_mass: 55.9349375,
        avg_mass: 55.845,
        valence: 2,
        isotopes: &[(0, 53.9396105, 0.05845), (2, 55.9349375, 0.91754), (3, 56.9353940, 0.02119)],
    },
    ElementInfo {
        symbol: "Zn",
        atomic_number: 30,
        mono_mass: 63.9291422,
        avg_mass: 65.38,
        valence: 2,
        isotopes: &[(0, 63.9291422, 0.4917), (2, 65.9260334, 0.2773), (4, 67.9248442, 0.1845)],
    },
    ElementInfo {
        symbol: "Se",
        atomic_number: 34,
        mono_mass: 79.9165213,
        avg_mass: 78.96,
        valence: 2,
        isotopes: &[(0, 77.9173091, 0.2377), (2, 79.9165213, 0.4961), (4, 81.9166994, 0.0873)],
    },
    ElementInfo {
        symbol: "Br",
        atomic_number: 35,
        mono_mass: 78.9183376,
        avg_mass: 79.904,
        valence: 1,
        isotopes: &[(0, 78.9183376, 0.5069), (2, 80.9162897, 0.4931)],
    },
    ElementInfo {
        symbol: "I",
        atomic_number: 53,
        mono_mass: 126.9044719,
        avg_mass: 126.90447,
        valence: 1,
        isotopes: &[(0, 126.9044719, 1.0)],
    },
];

pub fn element(sym: &str) -> Option<&'static ElementInfo> {
    ELEMENTS.iter().find(|e| e.symbol == sym)
}

/// Parse a chemical formula such as `C9H8O4` or `C8H10N4O2` into element counts.
pub fn parse_formula(formula: &str) -> Result<BTreeMap<String, usize>, String> {
    let bytes = formula.trim().as_bytes();
    if bytes.is_empty() {
        return Err("empty formula".into());
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if !bytes[i].is_ascii_uppercase() {
            return Err(format!("unexpected character '{}' at position {i} in formula '{formula}'", bytes[i] as char));
        }
        let start = i;
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_lowercase() {
            i += 1;
        }
        let sym = std::str::from_utf8(&bytes[start..i]).unwrap();
        if element(sym).is_none() {
            return Err(format!("unknown element '{sym}' in formula '{formula}'"));
        }
        let num_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let n: usize = if num_start == i {
            1
        } else {
            std::str::from_utf8(&bytes[num_start..i])
                .unwrap()
                .parse()
                .map_err(|_| format!("invalid count after '{sym}'"))?
        };
        if n > 0 {
            *counts.entry(sym.to_string()).or_insert(0) += n;
        }
    }
    Ok(counts)
}

/// Hill-system canonical formula string (C first, then H, then alphabetical).
pub fn format_hill(counts: &BTreeMap<String, usize>) -> String {
    let mut out = String::new();
    let mut push = |sym: &str, n: usize| {
        if n == 0 {
            return;
        }
        out.push_str(sym);
        if n > 1 {
            out.push_str(&n.to_string());
        }
    };
    if let Some(&c) = counts.get("C") {
        push("C", c);
        if let Some(&h) = counts.get("H") {
            push("H", h);
        }
        for (k, &v) in counts {
            if k != "C" && k != "H" {
                push(k, v);
            }
        }
    } else {
        for (k, &v) in counts {
            push(k, v);
        }
    }
    out
}

pub fn formula_masses(counts: &BTreeMap<String, usize>) -> Result<(f64, f64), String> {
    let mut mono = 0.0;
    let mut avg = 0.0;
    for (sym, &n) in counts {
        let el = element(sym).ok_or_else(|| format!("unknown element '{sym}'"))?;
        mono += el.mono_mass * n as f64;
        avg += el.avg_mass * n as f64;
    }
    Ok((mono, avg))
}

/// Rings + double bond equivalents: C + Si - (H + F + Cl + Br + I)/2 + (N + P)/2 + 1.
pub fn rdbe(counts: &BTreeMap<String, usize>) -> f64 {
    let g = |s: &str| *counts.get(s).unwrap_or(&0) as f64;
    g("C") + g("Si") - 0.5 * (g("H") + g("F") + g("Cl") + g("Br") + g("I")) + 0.5 * (g("N") + g("P")) + 1.0
}

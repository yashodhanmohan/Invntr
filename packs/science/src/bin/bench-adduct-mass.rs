#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::iupac::{ELECTRON_MASS, PROTON_MASS, element};
use serde_json::json;

struct Adduct {
    name: &'static str,
    polarity: &'static str,
    charge: i32,
    mult: f64,
    mass_shift: f64,
}

fn adducts() -> Vec<Adduct> {
    let h = element("H").unwrap().mono_mass;
    let c = element("C").unwrap().mono_mass;
    let n = element("N").unwrap().mono_mass;
    let o = element("O").unwrap().mono_mass;
    let na = element("Na").unwrap().mono_mass;
    let k = element("K").unwrap().mono_mass;
    let cl = element("Cl").unwrap().mono_mass;
    let nh4 = n + 4.0 * h;
    let fa = c + 2.0 * h + 2.0 * o; // HCOOH
    let acn = 2.0 * c + 3.0 * h + n; // CH3CN
    let h2o = 2.0 * h + o;
    vec![
        Adduct { name: "[M+H]+", polarity: "positive", charge: 1, mult: 1.0, mass_shift: PROTON_MASS },
        Adduct { name: "[M+Na]+", polarity: "positive", charge: 1, mult: 1.0, mass_shift: na - ELECTRON_MASS },
        Adduct { name: "[M+K]+", polarity: "positive", charge: 1, mult: 1.0, mass_shift: k - ELECTRON_MASS },
        Adduct { name: "[M+NH4]+", polarity: "positive", charge: 1, mult: 1.0, mass_shift: nh4 - ELECTRON_MASS },
        Adduct { name: "[M+H-H2O]+", polarity: "positive", charge: 1, mult: 1.0, mass_shift: PROTON_MASS - h2o },
        Adduct { name: "[M+ACN+H]+", polarity: "positive", charge: 1, mult: 1.0, mass_shift: acn + PROTON_MASS },
        Adduct { name: "[2M+H]+", polarity: "positive", charge: 1, mult: 2.0, mass_shift: PROTON_MASS },
        Adduct { name: "[M+2H]2+", polarity: "positive", charge: 2, mult: 1.0, mass_shift: 2.0 * PROTON_MASS },
        Adduct { name: "[M-H]-", polarity: "negative", charge: -1, mult: 1.0, mass_shift: -PROTON_MASS },
        Adduct { name: "[M+Cl]-", polarity: "negative", charge: -1, mult: 1.0, mass_shift: cl + ELECTRON_MASS },
        Adduct { name: "[M+FA-H]-", polarity: "negative", charge: -1, mult: 1.0, mass_shift: fa - PROTON_MASS },
        Adduct { name: "[M-H2O-H]-", polarity: "negative", charge: -1, mult: 1.0, mass_shift: -h2o - PROTON_MASS },
        Adduct { name: "[2M-H]-", polarity: "negative", charge: -1, mult: 2.0, mass_shift: -PROTON_MASS },
        Adduct { name: "[M-2H]2-", polarity: "negative", charge: -2, mult: 1.0, mass_shift: -2.0 * PROTON_MASS },
    ]
}

fn main() {
    let req = Request::read();
    let adduct_str = req.str("adduct").unwrap_or("[M+H]+").trim();
    let list = adducts();
    let ad = list.iter().find(|a| a.name == adduct_str).unwrap_or_else(|| {
        let names: Vec<&str> = list.iter().map(|a| a.name).collect();
        fail(
            &format!("unknown adduct '{adduct_str}'"),
            Some(&format!("supported adducts: {}", names.join(", "))),
        )
    });

    let z = ad.charge.abs() as f64;
    let (precursor_mz, neutral_mass, direction) = match (req.f64("precursor_mz"), req.f64("neutral_mass")) {
        (Some(mz), None) => {
            if mz <= 0.0 {
                fail("precursor_mz must be positive", Some("provide a positive m/z value"));
            }
            let neutral = (mz * z - ad.mass_shift) / ad.mult;
            if neutral <= 0.0 {
                fail("computed neutral mass is non-positive", Some("check precursor_mz and adduct"));
            }
            (mz, neutral, "mz_to_neutral")
        }
        (None, Some(nm)) => {
            if nm <= 0.0 {
                fail("neutral_mass must be positive", Some("provide a positive neutral monoisotopic mass in Da"));
            }
            let mz = (ad.mult * nm + ad.mass_shift) / z;
            (mz, nm, "neutral_to_mz")
        }
        (Some(_), Some(_)) => fail(
            "provide only one of precursor_mz or neutral_mass",
            Some("omit one of the two inputs; use reference_mass if you want a ppm error"),
        ),
        (None, None) => fail(
            "neither precursor_mz nor neutral_mass provided",
            Some("set either precursor_mz (to get neutral_mass) or neutral_mass (to get precursor_mz)"),
        ),
    };

    let ppm_error = req.f64("reference_mass").map(|ref_m| {
        if ref_m.abs() > 0.0 {
            (neutral_mass - ref_m) / ref_m * 1e6
        } else {
            0.0
        }
    });

    done(json!({
        "adduct": ad.name,
        "direction": direction,
        "polarity": ad.polarity,
        "charge": ad.charge,
        "multimer": ad.mult,
        "mass_shift_Da": ad.mass_shift,
        "precursor_mz": precursor_mz,
        "neutral_mass_Da": neutral_mass,
        "ppm_error": ppm_error,
    }));
}

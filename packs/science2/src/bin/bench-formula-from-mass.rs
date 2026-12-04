#![forbid(unsafe_code)]
//! bench-formula-from-mass: candidate elemental formulas for an accurate mass.
//!
//! A measured monoisotopic neutral mass, or an m/z with its adduct, goes in. Every formula of
//! C, H, N, O, S, P, F, Cl, Br, I inside the element limits whose theoretical value lies within
//! the ppm tolerance comes out, ranked by absolute error, after three chemistry rules:
//!
//! * rings and double bonds, RDBE = C - (H + F + Cl + Br + I)/2 + (N + P)/2 + 1, with the lowest
//!   valences (N and P three, O and S two). For CHNO this is C - H/2 + N/2 + 1;
//! * the nitrogen rule for a closed-shell neutral molecule: nominal mass and nitrogen count are
//!   both odd or both even. For these ten elements it is the same statement as "RDBE is a whole
//!   number", since 12, 14, 16 and 32 are even and 1, 19, 31, 35, 79 and 127 are odd;
//! * H/C between two limits (inputs).
//!
//! Error convention: ppm = (measured - theoretical) / theoretical x 1e6, on the scale that was
//! measured (m/z for an ion, mass for a neutral). Ion m/z = (n M + adduct atoms - z m_e) / |z|.
//!
//! The search loops the heavy elements with mass bounds, then carbon, and solves hydrogen from
//! the mass left, so it is exhaustive inside the limits. Monoisotopic masses are the single IUPAC
//! values held in bench_science::iupac; carbon is 12 by definition of the dalton.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use bench_science::iupac::{ELECTRON_MASS, element, formula_masses, parse_formula};
use serde_json::{Map, Value, json};
use std::io::Write;

/// Search order: heavy and rare first (their mass bounds prune fastest), carbon and hydrogen last.
const SYM: [&str; 10] = ["I", "Br", "Cl", "S", "P", "F", "O", "N", "C", "H"];
const MAX_KEY: [&str; 10] = ["i_max", "br_max", "cl_max", "s_max", "p_max", "f_max", "o_max", "n_max", "c_max", "h_max"];
const MAX_DEFAULT: [u32; 10] = [0, 0, 0, 4, 3, 0, 20, 10, 100, 200];
const MAX_LIMIT: [u32; 10] = [20, 20, 30, 20, 20, 60, 100, 60, 300, 600];
const II: usize = 0;
const IBR: usize = 1;
const ICL: usize = 2;
const IP: usize = 4;
const IF: usize = 5;
const IN: usize = 7;
const IC: usize = 8;
const IH: usize = 9;
/// Columns of the csv and of "atoms": the usual CHNOSP-halogen order.
const SHOW: [usize; 10] = [8, 9, 7, 6, 3, 4, 5, 2, 1, 0];

const NODE_BUDGET: u64 = 40_000_000;
const HIT_CAP: usize = 400_000;

type Counts = [u32; 10];

struct Props {
    mass: f64,
    rdbe: f64,
    nominal: u64,
    nitrogen_ok: bool,
    h_per_c: Option<f64>,
}

fn props(c: &Counts, m: &[f64; 10], nom: &[u64; 10]) -> Props {
    let mut mass = 0.0;
    let mut nominal = 0u64;
    for i in 0..10 {
        mass += c[i] as f64 * m[i];
        nominal += c[i] as u64 * nom[i];
    }
    let monovalent = (c[IH] + c[IF] + c[ICL] + c[IBR] + c[II]) as f64;
    let trivalent = (c[IN] + c[IP]) as f64;
    let rdbe = c[IC] as f64 - 0.5 * monovalent + 0.5 * trivalent + 1.0;
    let h_per_c = if c[IC] > 0 { Some(c[IH] as f64 / c[IC] as f64) } else { None };
    Props { mass, rdbe, nominal, nitrogen_ok: nominal % 2 == (c[IN] as u64) % 2, h_per_c }
}

/// Hill order: C, H, then the rest alphabetically; without carbon, everything alphabetically.
fn hill(c: &Counts) -> String {
    let order: [usize; 10] = if c[IC] > 0 { [8, 9, 1, 2, 5, 0, 7, 6, 4, 3] } else { [1, 2, 8, 5, 9, 0, 7, 6, 4, 3] };
    let mut s = String::new();
    for i in order {
        if c[i] > 0 {
            s.push_str(SYM[i]);
            if c[i] > 1 {
                s.push_str(&c[i].to_string());
            }
        }
    }
    s
}

struct Adduct {
    text: String,
    /// Number of molecules M in the ion.
    n: u32,
    /// Signed charge; 0 for the neutral molecule.
    z: i32,
    /// Atoms added minus atoms lost, in Da.
    atoms: f64,
}

impl Adduct {
    fn neutral() -> Adduct {
        Adduct { text: "M".into(), n: 1, z: 0, atoms: 0.0 }
    }
    fn q(&self) -> f64 {
        self.z.unsigned_abs().max(1) as f64
    }
    /// What the ion adds to n M before the division by |z|: atoms and the electrons moved.
    fn shift(&self) -> f64 {
        self.atoms - self.z as f64 * ELECTRON_MASS
    }
    fn mz(&self, neutral: f64) -> f64 {
        (self.n as f64 * neutral + self.shift()) / self.q()
    }
}

/// Solvent and acid shorthands seen in adduct names, as formulas.
fn alias(tok: &str) -> Option<&'static str> {
    Some(match tok {
        "FA" => "CH2O2",
        "ACN" | "MeCN" => "C2H3N",
        "HAc" | "Hac" | "AcOH" => "C2H4O2",
        "MeOH" => "CH4O",
        "TFA" => "C2HF3O2",
        "DMSO" => "C2H6OS",
        _ => return None,
    })
}

/// `[M+H]+`, `[M-H]-`, `[M+Na]+`, `[M+NH4]+`, `[2M+H]+`, `[M+2H]2+`, `[M+FA-H]-`, `[M-H2O+H]+`, `[M]+`.
fn parse_adduct(raw: &str) -> Result<Adduct, String> {
    let s: String = raw.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '\u{2212}' { '-' } else { c }).collect();
    if s.is_empty() || s == "M" || s == "[M]" || s.eq_ignore_ascii_case("neutral") {
        return Ok(Adduct::neutral());
    }
    if !s.is_ascii() {
        return Err(format!("adduct '{raw}' has characters outside plain ASCII"));
    }
    let rest = s.strip_prefix('[').ok_or_else(|| format!("adduct '{raw}' does not start with '['"))?;
    let close = rest.find(']').ok_or_else(|| format!("adduct '{raw}' has no closing ']'"))?;
    let (inner, tail) = (&rest[..close], &rest[close + 1..]);
    let b = inner.as_bytes();
    let mut i = 0;
    let mut n = 0u32;
    while i < b.len() && b[i].is_ascii_digit() {
        n = n * 10 + (b[i] - b'0') as u32;
        i += 1;
        if n > 9 {
            return Err(format!("adduct '{raw}': at most 9 molecules per ion"));
        }
    }
    if i == 0 {
        n = 1;
    }
    if n == 0 || i >= b.len() || b[i] != b'M' {
        return Err(format!("adduct '{raw}': expected M (or 2M, 3M) right after '['"));
    }
    i += 1;
    let mut atoms = 0.0;
    while i < b.len() {
        let sign = match b[i] {
            b'+' => 1.0,
            b'-' => -1.0,
            other => return Err(format!("adduct '{raw}': expected + or - before '{}'", other as char)),
        };
        i += 1;
        let digits_from = i;
        let mut k = 0u32;
        while i < b.len() && b[i].is_ascii_digit() {
            k = k * 10 + (b[i] - b'0') as u32;
            i += 1;
            if k > 99 {
                return Err(format!("adduct '{raw}': a multiplier above 99"));
            }
        }
        if i == digits_from {
            k = 1;
        }
        let tok_from = i;
        while i < b.len() && b[i] != b'+' && b[i] != b'-' {
            i += 1;
        }
        let tok = &inner[tok_from..i];
        if tok.is_empty() || k == 0 {
            return Err(format!("adduct '{raw}': a + or - with nothing to add or remove"));
        }
        let counts = parse_formula(alias(tok).unwrap_or(tok)).map_err(|e| format!("adduct '{raw}': {e}"))?;
        let (mono, _) = formula_masses(&counts).map_err(|e| format!("adduct '{raw}': {e}"))?;
        atoms += sign * k as f64 * mono;
    }
    let z: i32 = match tail {
        "" => 0,
        "+" => 1,
        "-" => -1,
        t => {
            let (mag, sign) = t.split_at(t.len() - 1);
            let mag: i32 = mag.parse().ok().filter(|m| (1..=20).contains(m)).ok_or_else(|| format!("adduct '{raw}': charge '{t}' is not like +, -, 2+ or 3-"))?;
            match sign {
                "+" => mag,
                "-" => -mag,
                _ => return Err(format!("adduct '{raw}': charge '{t}' must end in + or -")),
            }
        }
    };
    if z == 0 {
        return Err(format!("adduct '{raw}' has no charge after ']'"));
    }
    Ok(Adduct { text: s, n, z, atoms })
}

struct Search<'a> {
    m: &'a [f64; 10],
    min: Counts,
    max: Counts,
    /// Mass of the minimum (maximum) counts of elements idx.. onward.
    suf_min: [f64; 11],
    suf_max: [f64; 11],
    lo: f64,
    hi: f64,
    nodes: u64,
    over: bool,
    hits: Vec<Counts>,
}

impl Search<'_> {
    fn tick(&mut self) -> bool {
        self.nodes += 1;
        if self.nodes > NODE_BUDGET || self.hits.len() > HIT_CAP {
            self.over = true;
        }
        !self.over
    }

    fn go(&mut self, idx: usize, used: f64, counts: &mut Counts) {
        if idx == IC {
            self.carbon_hydrogen(used, counts);
            return;
        }
        for k in self.min[idx]..=self.max[idx] {
            if !self.tick() {
                return;
            }
            let u = used + k as f64 * self.m[idx];
            if u + self.suf_min[idx + 1] > self.hi {
                break;
            }
            if u + self.suf_max[idx + 1] < self.lo {
                continue;
            }
            counts[idx] = k;
            self.go(idx + 1, u, counts);
        }
        counts[idx] = 0;
    }

    /// Carbon is looped over the few counts hydrogen can still complete; hydrogen is solved.
    fn carbon_hydrogen(&mut self, used: f64, counts: &mut Counts) {
        let (mc, mh) = (self.m[IC], self.m[IH]);
        let (rem_lo, rem_hi) = (self.lo - used, self.hi - used);
        let c_hi_f = ((rem_hi - self.min[IH] as f64 * mh) / mc).floor();
        if c_hi_f < self.min[IC] as f64 {
            return;
        }
        let c_lo = self.min[IC].max(((rem_lo - self.max[IH] as f64 * mh) / mc).ceil().max(0.0) as u32);
        let c_hi = self.max[IC].min(c_hi_f as u32);
        for c in c_lo..=c_hi {
            if !self.tick() {
                return;
            }
            let (r_lo, r_hi) = (rem_lo - c as f64 * mc, rem_hi - c as f64 * mc);
            let h_hi_f = (r_hi / mh).floor();
            if h_hi_f < self.min[IH] as f64 {
                break;
            }
            let h_lo = self.min[IH].max((r_lo / mh).ceil().max(0.0) as u32);
            let h_hi = self.max[IH].min(h_hi_f as u32);
            for h in h_lo..=h_hi {
                counts[IC] = c;
                counts[IH] = h;
                self.hits.push(*counts);
            }
        }
        counts[IC] = 0;
        counts[IH] = 0;
    }
}

struct Cand {
    counts: Counts,
    formula: String,
    p: Props,
    mz: f64,
    ppm: f64,
    mda: f64,
}

fn atoms_json(c: &Counts) -> Value {
    let mut o = Map::new();
    for i in SHOW {
        if c[i] > 0 {
            o.insert(SYM[i].to_string(), json!(c[i]));
        }
    }
    Value::Object(o)
}

fn row(c: &Cand) -> Value {
    json!({
        "name": c.formula,
        "formula": c.formula,
        "mass_Da": finite_json(c.p.mass),
        "mz": finite_json(c.mz),
        "error_ppm": finite_json(c.ppm),
        "error_mDa": finite_json(c.mda),
        "rdbe": finite_json(c.p.rdbe),
        "h_per_c": c.p.h_per_c.map(finite_json),
        "nominal_mass": c.p.nominal,
        "nitrogen_rule_ok": c.p.nitrogen_ok,
        "atoms": atoms_json(&c.counts),
    })
}

fn whole(req: &Request, key: &str, default: u32, hi: u32) -> u32 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_f64() {
            Some(x) if x.fract() == 0.0 && x >= 0.0 && x <= hi as f64 => x as u32,
            _ => fail(&format!("input '{key}' must be a whole number from 0 to {hi}, got {v}"), Some(&format!("write {key}={default}"))),
        },
    }
}

fn number(req: &Request, key: &str, default: f64, lo: f64, hi: f64) -> f64 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && x >= lo && x <= hi => x,
            _ => fail(&format!("input '{key}' must be a number from {lo} to {hi}, got {v}"), Some(&format!("write {key}={default}"))),
        },
    }
}

fn optional_mass(req: &Request, key: &str) -> Option<f64> {
    match req.inputs.get(key) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && (1.0..=3000.0).contains(&x) => Some(x),
            _ => fail(&format!("input '{key}' must be a number from 1 to 3000, got {v}"), Some(&format!("write {key}=180.06339"))),
        },
    }
}

fn main() {
    let req = Request::read();

    // Element data: monoisotopic mass (IUPAC, from the shared table) and its mass number.
    let mut m = [0.0f64; 10];
    let mut nom = [0u64; 10];
    for i in 0..10 {
        let e = element(SYM[i]).unwrap_or_else(|| fail(&format!("element {} is missing from the shared IUPAC table", SYM[i]), None));
        m[i] = e.mono_mass;
        nom[i] = e.mono_mass.round() as u64;
    }

    // What was measured.
    let neutral_in = optional_mass(&req, "neutral_mass");
    let mz_in = optional_mass(&req, "mz");
    let (measured, adduct) = match (neutral_in, mz_in) {
        (Some(_), Some(_)) => fail("both 'neutral_mass' and 'mz' were given; the instrument takes one measurement", Some("drop one: neutral_mass=180.06339, or mz=181.07066 adduct='\"[M+H]+\"'")),
        (None, None) => fail("no measurement: give 'neutral_mass' (Da) or 'mz' with its 'adduct'", Some("write neutral_mass=180.06339, or mz=195.08765 adduct='\"[M+H]+\"'")),
        (Some(x), None) => (x, Adduct::neutral()),
        (None, Some(x)) => {
            let text = req.str("adduct").unwrap_or("[M+H]+");
            let a = parse_adduct(text).unwrap_or_else(|e| fail(&e, Some("write the adduct like \"[M+H]+\", \"[M-H]-\", \"[M+Na]+\", \"[M+NH4]+\", \"[M+2H]2+\" or \"[2M+H]+\"")));
            if a.z == 0 {
                fail(&format!("adduct '{text}' is the neutral molecule, but 'mz' is an ion measurement"), Some("give the ion, e.g. adduct='\"[M+H]+\"', or pass the value as neutral_mass"));
            }
            (x, a)
        }
    };
    let (n, q, shift) = (adduct.n as f64, adduct.q(), adduct.shift());
    let neutral = (q * measured - shift) / n;
    if !(neutral.is_finite() && (1.0..=3000.0).contains(&neutral)) {
        fail(
            &format!("with adduct {} the neutral mass comes to {neutral:.5} Da, outside 1 to 3000 Da", adduct.text),
            Some("check the adduct and its charge against the measured m/z"),
        );
    }

    let tol = number(&req, "tolerance_ppm", 5.0, 1e-4, 1000.0);
    let rdbe_min = number(&req, "rdbe_min", 0.0, -50.0, 400.0);
    let rdbe_max = number(&req, "rdbe_max", 40.0, -50.0, 400.0);
    if rdbe_min > rdbe_max {
        fail(&format!("rdbe_min {rdbe_min} is above rdbe_max {rdbe_max}"), Some("write rdbe_min=0 rdbe_max=40"));
    }
    let hc_min = number(&req, "h_per_c_min", 0.2, 0.0, 1000.0);
    let hc_max = number(&req, "h_per_c_max", 3.1, 0.0, 1000.0);
    if hc_min > hc_max {
        fail(&format!("h_per_c_min {hc_min} is above h_per_c_max {hc_max}"), Some("write h_per_c_min=0.2 h_per_c_max=3.1"));
    }
    let nitrogen_rule = match req.inputs.get("nitrogen_rule") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(v) => fail(&format!("input 'nitrogen_rule' must be true or false, got {v}"), Some("write nitrogen_rule=true")),
    };
    let list_max = whole(&req, "max_candidates", 25, 500).max(1) as usize;

    let mut max: Counts = [0; 10];
    for i in 0..10 {
        max[i] = whole(&req, MAX_KEY[i], MAX_DEFAULT[i], MAX_LIMIT[i]);
    }
    let mut min: Counts = [0; 10];
    match req.inputs.get("min_atoms") {
        None | Some(Value::Null) => {}
        Some(Value::Object(o)) => {
            for (k, v) in o {
                let Some(i) = SYM.iter().position(|s| s == k) else {
                    fail(&format!("min_atoms names '{k}', which is not one of C, H, N, O, S, P, F, Cl, Br, I"), Some("write min_atoms='{\"Cl\": 1}'"));
                };
                match v.as_f64() {
                    Some(x) if x.fract() == 0.0 && x >= 0.0 && x <= max[i] as f64 => min[i] = x as u32,
                    _ => fail(
                        &format!("min_atoms.{k} must be a whole number from 0 to {} (its {}), got {v}", max[i], MAX_KEY[i]),
                        Some(&format!("raise {} or lower min_atoms.{k}", MAX_KEY[i])),
                    ),
                }
            }
        }
        Some(v) => fail(&format!("min_atoms must be an object of element: count, got {v}"), Some("write min_atoms='{\"Cl\": 1}'")),
    }

    // The window of theoretical neutral masses whose ion lies within the tolerance:
    // |measured - mz_calc| <= t mz_calc, so measured/(1+t) <= mz_calc <= measured/(1-t).
    let t = tol * 1e-6;
    let lo_exact = (q * measured / (1.0 + t) - shift) / n;
    let hi_exact = (q * measured / (1.0 - t) - shift) / n;
    // A hair wider for rounding in the running sums; the exact test is applied to every hit.
    let pad = 1e-9 * neutral.max(1.0);
    let mut suf_min = [0.0; 11];
    let mut suf_max = [0.0; 11];
    for i in (0..10).rev() {
        suf_min[i] = suf_min[i + 1] + min[i] as f64 * m[i];
        suf_max[i] = suf_max[i + 1] + max[i] as f64 * m[i];
    }
    let mut search = Search { m: &m, min, max, suf_min, suf_max, lo: lo_exact - pad, hi: hi_exact + pad, nodes: 0, over: false, hits: vec![] };
    let mut scratch: Counts = [0; 10];
    search.go(0, 0.0, &mut scratch);
    if search.over {
        fail(
            &format!("the search is too large: more than {NODE_BUDGET} combinations or {HIT_CAP} formulas in the window at {neutral:.4} Da within {tol} ppm"),
            Some("tighten tolerance_ppm, lower the element maxima, or set the halogen maxima back to 0"),
        );
    }

    // Exact tolerance test, then the chemistry rules.
    let (mut in_window, mut rej_rdbe, mut rej_nitrogen, mut rej_hc) = (0u64, 0u64, 0u64, 0u64);
    let mut cands: Vec<Cand> = vec![];
    for counts in &search.hits {
        let p = props(counts, &m, &nom);
        let mz = adduct.mz(p.mass);
        let ppm = (measured - mz) / mz * 1e6;
        if ppm.abs() > tol {
            continue;
        }
        in_window += 1;
        let bad_rdbe = p.rdbe < rdbe_min || p.rdbe > rdbe_max;
        let bad_nitrogen = nitrogen_rule && !p.nitrogen_ok;
        let bad_hc = p.h_per_c.is_some_and(|r| r < hc_min || r > hc_max);
        rej_rdbe += bad_rdbe as u64;
        rej_nitrogen += bad_nitrogen as u64;
        rej_hc += bad_hc as u64;
        if bad_rdbe || bad_nitrogen || bad_hc {
            continue;
        }
        cands.push(Cand { counts: *counts, formula: hill(counts), p, mz, ppm, mda: (measured - mz) * 1000.0 });
    }
    cands.sort_by(|a, b| a.ppm.abs().total_cmp(&b.ppm.abs()).then_with(|| a.formula.cmp(&b.formula)));

    let mut warnings: Vec<String> = vec![];
    let rejected_any = in_window - cands.len() as u64;
    match cands.len() {
        0 => warnings.push(format!(
            "no formula within {tol} ppm under these limits ({rejected_any} in the mass window were rejected by the chemistry rules); widen tolerance_ppm, raise element maxima or relax the rules"
        )),
        1 => {}
        k => warnings.push(format!(
            "{k} formulas fit within {tol} ppm, so the mass alone does not decide; the best two are {:.3} ppm apart: tighten tolerance_ppm, restrict the elements or compare isotope patterns",
            (cands[1].ppm - cands[0].ppm).abs()
        )),
    }

    // An expected formula, if one was named: where it stands and why.
    let mut target = json!({"formula": null, "mass_Da": null, "mz": null, "error_ppm": null, "error_mDa": null, "rdbe": null, "h_per_c": null, "nominal_mass": null, "nitrogen_rule_ok": null, "listed": null, "rank": null, "status": null});
    if let Some(text) = req.str("target_formula").filter(|s| !s.trim().is_empty()) {
        let parsed = parse_formula(text).unwrap_or_else(|e| fail(&format!("target_formula: {e}"), Some("write it like target_formula='\"C6H12O6\"' (no brackets, charges or isotopes)")));
        let mut c: Counts = [0; 10];
        for (sym, &k) in &parsed {
            let Some(i) = SYM.iter().position(|s| s == sym) else {
                fail(&format!("target_formula has {sym}, which this instrument does not search (C, H, N, O, S, P, F, Cl, Br, I only)"), Some("leave target_formula out, or name a formula of those ten elements"));
            };
            if k > 100_000 {
                fail(&format!("target_formula has {k} atoms of {sym}"), Some("write a molecular formula such as C6H12O6"));
            }
            c[i] = k as u32;
        }
        let p = props(&c, &m, &nom);
        let mz = adduct.mz(p.mass);
        let ppm = (measured - mz) / mz * 1e6;
        let formula = hill(&c);
        let rank = cands.iter().position(|x| x.counts == c).map(|i| i + 1);
        let outside = (0..10).find(|&i| c[i] < min[i] || c[i] > max[i]);
        let status = if rank.is_some() {
            "listed".to_string()
        } else if ppm.abs() > tol {
            format!("outside the tolerance: {ppm:.3} ppm against {tol} ppm")
        } else if let Some(i) = outside {
            format!("outside the element limits: {} {} is not in {} to {}", c[i], SYM[i], min[i], max[i])
        } else if p.rdbe < rdbe_min || p.rdbe > rdbe_max {
            format!("rejected by the RDBE limits: {} is not in {rdbe_min} to {rdbe_max}", p.rdbe)
        } else if nitrogen_rule && !p.nitrogen_ok {
            format!("rejected by the nitrogen rule: nominal mass {} with {} N", p.nominal, c[IN])
        } else {
            format!("rejected by the H/C limits: {:.3} is not in {hc_min} to {hc_max}", p.h_per_c.unwrap_or(0.0))
        };
        if rank.is_none() {
            warnings.push(format!("the expected formula {formula} is not among the candidates ({status})"));
        }
        target = json!({
            "formula": formula,
            "mass_Da": finite_json(p.mass),
            "mz": finite_json(mz),
            "error_ppm": finite_json(ppm),
            "error_mDa": finite_json((measured - mz) * 1000.0),
            "rdbe": finite_json(p.rdbe),
            "h_per_c": p.h_per_c.map(finite_json),
            "nominal_mass": p.nominal,
            "nitrogen_rule_ok": p.nitrogen_ok,
            "listed": rank.is_some(),
            "rank": rank,
            "status": status,
        });
    }

    // Every candidate, best first, as a table.
    let csv = (|| -> std::io::Result<()> {
        let mut f = std::io::BufWriter::new(std::fs::File::create(out("candidates.csv"))?);
        write!(f, "rank,formula,mass_Da,mz,error_ppm,error_mDa,rdbe,h_per_c,nominal_mass,nitrogen_rule_ok")?;
        for i in SHOW {
            write!(f, ",{}", SYM[i])?;
        }
        writeln!(f)?;
        for (r, c) in cands.iter().enumerate() {
            let hc = c.p.h_per_c.map(|x| format!("{x:.4}")).unwrap_or_default();
            write!(f, "{},{},{:.8},{:.8},{:.6},{:.6},{:.1},{},{},{}", r + 1, c.formula, c.p.mass, c.mz, c.ppm, c.mda, c.p.rdbe, hc, c.p.nominal, c.p.nitrogen_ok)?;
            for i in SHOW {
                write!(f, ",{}", c.counts[i])?;
            }
            writeln!(f)?;
        }
        f.flush()
    })();
    if let Err(e) = csv {
        fail(&format!("cannot write out/candidates.csv: {e}"), None);
    }

    let best = cands.first();
    let second = cands.get(1);
    let listed: Vec<Value> = cands.iter().take(list_max).map(row).collect();
    let limits: Map<String, Value> = SHOW.iter().map(|&i| (SYM[i].to_string(), json!([min[i], max[i]]))).collect();
    done(json!({
        "measured": finite_json(measured),
        "measured_kind": if adduct.z == 0 { "neutral mass" } else { "m/z" },
        "adduct": adduct.text,
        "charge": adduct.z,
        "molecules_per_ion": adduct.n,
        "neutral_mass_Da": finite_json(neutral),
        "tolerance_ppm": tol,
        "window_mDa": finite_json((hi_exact - lo_exact) * 500.0),
        "element_limits": limits,
        "in_window_count": in_window,
        "candidate_count": cands.len(),
        "listed_count": listed.len(),
        "truncated": cands.len() > listed.len(),
        "rejected": {"rdbe": rej_rdbe, "nitrogen_rule": rej_nitrogen, "h_per_c": rej_hc},
        "unique": cands.len() == 1,
        "best_formula": best.map(|c| c.formula.clone()),
        "best_mass_Da": best.map(|c| finite_json(c.p.mass)),
        "best_mz": best.map(|c| finite_json(c.mz)),
        "best_error_ppm": best.map(|c| finite_json(c.ppm)),
        "best_error_mDa": best.map(|c| finite_json(c.mda)),
        "best_rdbe": best.map(|c| finite_json(c.p.rdbe)),
        "best_h_per_c": best.and_then(|c| c.p.h_per_c).map(finite_json),
        "best_nominal_mass": best.map(|c| c.p.nominal),
        "second_formula": second.map(|c| c.formula.clone()),
        "second_error_ppm": second.map(|c| finite_json(c.ppm)),
        "target": target,
        "candidates": listed,
        "warnings": warnings,
        "search_nodes": search.nodes,
    }));
}

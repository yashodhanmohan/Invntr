//! Units: a small, exact table, a parser for the unit strings manifests write, the naming
//! convention for readings and inputs that declare no unit, and where a manifest declares one.
//!
//! A unit is a scale and the powers of seven base dimensions: metre, kilogram, second, ampere,
//! kelvin, mole and **angle** (the radian). Angle is kept as a dimension of its own, unlike SI,
//! so that hertz (1/s) and rad/s are different kinds: they differ by 2π and the kernel must never
//! pass one for the other at a factor of 1. The scale is kept as a mantissa and a power of ten,
//! so a conversion between decimal units (mm to m, MPa to Pa) divides or multiplies by an exact
//! power of ten: 0.6387 mm becomes 0.6387 / 1000 m, correctly rounded.
//!
//! **Unit strings** (a manifest's `"unit"`, and `"@run:key as <unit>"`): symbols from the table
//! with an optional SI prefix (p n u µ m c k M G), each with an optional power (`m^2`, `m2`,
//! `s^-1`), multiplied by spaces (`N m`, `N s/m`), with at most one `/` (everything after it is
//! divided: `kg/m^3`, `W/(m K)`). `1` is a plain number, `%` a hundredth.
//!
//! **The naming convention** (a reading or input with no declared unit): see `from_name`. It
//! reads only the end of a snake_case name, case-sensitively, and gives up (unknown) whenever the
//! end could be read two ways. Unknown is never a guess: the reference is recorded as unchecked.

use serde_json::Value;
use std::f64::consts::PI;

/// Base dimensions, in order: m, kg, s, A, K, mol, angle (rad).
pub type Dims = [i8; 7];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    pub mant: f64,
    pub exp10: i32,
    pub dims: Dims,
}

const fn u(mant: f64, exp10: i32, dims: Dims) -> Unit {
    Unit { mant, exp10, dims }
}

const ONE: Dims = [0, 0, 0, 0, 0, 0, 0];
const LEN: Dims = [1, 0, 0, 0, 0, 0, 0];
const MASS: Dims = [0, 1, 0, 0, 0, 0, 0];
const TIME: Dims = [0, 0, 1, 0, 0, 0, 0];
const CUR: Dims = [0, 0, 0, 1, 0, 0, 0];
const TEMP: Dims = [0, 0, 0, 0, 1, 0, 0];
const AMT: Dims = [0, 0, 0, 0, 0, 1, 0];
const ANG: Dims = [0, 0, 0, 0, 0, 0, 1];
const FREQ: Dims = [0, 0, -1, 0, 0, 0, 0];
const FORCE: Dims = [1, 1, -2, 0, 0, 0, 0];
const PRESS: Dims = [-1, 1, -2, 0, 0, 0, 0];
const ENERGY: Dims = [2, 1, -2, 0, 0, 0, 0];
const POWER: Dims = [2, 1, -3, 0, 0, 0, 0];
const VOLT: Dims = [2, 1, -3, -1, 0, 0, 0];
const OHM: Dims = [2, 1, -3, -2, 0, 0, 0];
const FARAD: Dims = [-2, -1, 4, 2, 0, 0, 0];
const COUL: Dims = [0, 0, 1, 1, 0, 0, 0];

/// 1 lbf/in² in Pa, exact by definition (4.4482216152605 N / 0.00064516 m²).
const PSI_MANT: f64 = 6.894757293168361;

/// Symbols looked up as written, before any prefix is tried.
fn symbol(s: &str) -> Option<Unit> {
    Some(match s {
        "1" => u(1.0, 0, ONE),
        "%" => u(1.0, -2, ONE),
        "m" => u(1.0, 0, LEN),
        "g" => u(1.0, -3, MASS),
        "s" => u(1.0, 0, TIME),
        "min" => u(6.0, 1, TIME),
        "h" => u(3.6, 3, TIME),
        "A" => u(1.0, 0, CUR),
        "K" => u(1.0, 0, TEMP),
        "mol" => u(1.0, 0, AMT),
        "rad" => u(1.0, 0, ANG),
        "deg" | "°" => u(PI / 180.0, 0, ANG),
        "rev" => u(2.0 * PI, 0, ANG),
        "rpm" => u(2.0 * PI / 60.0, 0, [0, 0, -1, 0, 0, 0, 1]),
        "Hz" => u(1.0, 0, FREQ),
        "N" => u(1.0, 0, FORCE),
        "Pa" => u(1.0, 0, PRESS),
        "bar" => u(1.0, 5, PRESS),
        "psi" => u(PSI_MANT, 3, PRESS),
        "ksi" => u(PSI_MANT, 6, PRESS),
        "lbf" => u(4.4482216152605, 0, FORCE),
        "in" => u(2.54, -2, LEN),
        "J" => u(1.0, 0, ENERGY),
        "cal" => u(4.184, 0, ENERGY),
        "kcal" => u(4.184, 3, ENERGY),
        "W" => u(1.0, 0, POWER),
        "V" => u(1.0, 0, VOLT),
        "ohm" | "Ω" => u(1.0, 0, OHM),
        "F" => u(1.0, 0, FARAD),
        "C" => u(1.0, 0, COUL),
        "L" => u(1.0, -3, [3, 0, 0, 0, 0, 0, 0]),
        // CODATA 2018 (not exact): the dalton, and the ångström.
        "Da" => u(1.66053906660, -27, MASS),
        "Å" | "Angstrom" => u(1.0, -10, LEN),
        _ => return None,
    })
}

/// Symbols that take an SI prefix.
const PREFIXABLE: &[&str] = &["m", "g", "s", "A", "K", "mol", "L", "rad", "Hz", "N", "Pa", "bar", "J", "W", "V", "ohm", "Ω", "F", "C", "Da"];

fn prefix(c: char) -> Option<i32> {
    Some(match c {
        'p' => -12,
        'n' => -9,
        'u' | 'µ' | 'μ' => -6,
        'm' => -3,
        'c' => -2,
        'k' => 3,
        'M' => 6,
        'G' => 9,
        _ => return None,
    })
}

impl Unit {
    fn mul(self, o: Unit) -> Unit {
        let mut d = self.dims;
        for (a, b) in d.iter_mut().zip(o.dims) {
            *a += b;
        }
        Unit { mant: self.mant * o.mant, exp10: self.exp10 + o.exp10, dims: d }
    }

    fn pow(self, n: i32) -> Unit {
        let mut d = self.dims;
        for a in d.iter_mut() {
            *a *= n as i8;
        }
        Unit { mant: self.mant.powi(n), exp10: self.exp10 * n, dims: d }
    }

    pub fn same_kind(&self, o: &Unit) -> bool {
        self.dims == o.dims
    }

    /// `x` in this unit, expressed in `to` (same kind assumed). A pure power of ten is applied
    /// by an exact multiply or divide by 10^k.
    pub fn convert(&self, x: f64, to: &Unit) -> f64 {
        let m = self.mant / to.mant;
        let e = self.exp10 - to.exp10;
        let y = if m == 1.0 { x } else { x * m };
        if e >= 0 {
            y * 10f64.powi(e)
        } else {
            y / 10f64.powi(-e)
        }
    }

    /// The factor a value in this unit is multiplied by to give it in `to`.
    pub fn factor(&self, to: &Unit) -> f64 {
        self.convert(1.0, to)
    }

    /// The same unit, whatever it was written as ("N m" and "J" are, so are "MPa" and "N/mm^2").
    pub fn identical(&self, o: &Unit) -> bool {
        self.same_kind(o) && (self.factor(o) - 1.0).abs() <= 1e-12
    }
}

/// What a quantity of these dimensions is called, for messages.
pub fn kind(d: &Dims) -> String {
    let named: &[(Dims, &str)] = &[
        (ONE, "a plain number (ratio)"),
        (LEN, "a length"),
        (MASS, "a mass"),
        (TIME, "a time"),
        (CUR, "a current"),
        (TEMP, "a temperature"),
        (AMT, "an amount of substance"),
        (ANG, "an angle"),
        (FREQ, "a frequency"),
        ([0, 0, -1, 0, 0, 0, 1], "an angular speed"),
        ([0, 0, -2, 0, 0, 0, 1], "an angular acceleration"),
        (FORCE, "a force"),
        (PRESS, "a stress, pressure or modulus"),
        (ENERGY, "an energy or a torque"),
        (POWER, "a power"),
        (VOLT, "a voltage"),
        (OHM, "a resistance"),
        (FARAD, "a capacitance"),
        (COUL, "a charge"),
        ([1, 0, -1, 0, 0, 0, 0], "a speed"),
        ([1, 0, -2, 0, 0, 0, 0], "an acceleration"),
        ([-3, 1, 0, 0, 0, 0, 0], "a density"),
        ([0, 1, -2, 0, 0, 0, 0], "a stiffness (force per length)"),
        ([-2, 1, -2, 0, 0, 0, 0], "a stress per length (or a force per volume)"),
        ([3, 1, -2, 0, 0, 0, 0], "a bending stiffness (force times length squared)"),
        ([2, 0, 0, 0, 0, 0, 0], "an area"),
        ([3, 0, 0, 0, 0, 0, 0], "a volume"),
        ([4, 0, 0, 0, 0, 0, 0], "a second moment of area"),
        ([0, 1, -1, 0, 0, 0, 0], "a damping coefficient (force per speed)"),
        ([-1, 0, 1, 1, 0, 0, 0], "a force per voltage"),
        ([2, 1, -2, 0, 0, -1, 0], "an energy per amount"),
        ([0, 1, 0, 0, 0, -1, 0], "a molar mass"),
    ];
    if let Some((_, n)) = named.iter().find(|(x, _)| x == d) {
        return n.to_string();
    }
    format!("a quantity in {}", si(d))
}

fn si(d: &Dims) -> String {
    let names = ["m", "kg", "s", "A", "K", "mol", "rad"];
    let parts: Vec<String> = names.iter().zip(d).filter(|(_, p)| **p != 0).map(|(n, p)| if *p == 1 { n.to_string() } else { format!("{n}^{p}") }).collect();
    if parts.is_empty() { "1".into() } else { parts.join(" ") }
}

fn factor_unit(f: &str) -> Result<Unit, String> {
    // A power: "m^2", "s^-1", or trailing digits "m2", "mm3" (not "1" alone, handled by symbol).
    let (base, power) = if let Some((b, p)) = f.split_once('^') {
        (b, p.parse::<i32>().map_err(|_| format!("'{f}': the power after ^ must be a whole number"))?)
    } else {
        let digits = f.chars().rev().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && digits < f.len() {
            let (b, p) = f.split_at(f.len() - digits);
            (b, p.parse::<i32>().unwrap())
        } else {
            (f, 1)
        }
    };
    if power == 0 || power.abs() > 6 {
        return Err(format!("'{f}': the power must be between -6 and 6 and not 0"));
    }
    let b = symbol(base).or_else(|| {
        let mut cs = base.chars();
        let p = prefix(cs.next()?)?;
        let rest = cs.as_str();
        if !PREFIXABLE.contains(&rest) {
            return None;
        }
        let s = symbol(rest)?;
        Some(Unit { exp10: s.exp10 + p, ..s })
    });
    let b = b.ok_or_else(|| format!("'{base}' is not in the kernel's unit table"))?;
    Ok(b.pow(power))
}

/// Parses a unit string. The error says what was not understood.
pub fn parse(s: &str) -> Result<Unit, String> {
    let t = s.trim().replace(['·', '*'], " ").replace('−', "-");
    if t.is_empty() {
        return Err("an empty unit".into());
    }
    let parts: Vec<&str> = t.split('/').collect();
    if parts.len() > 2 {
        return Err(format!("'{s}': write at most one '/' (everything after it is divided)"));
    }
    let mut out = u(1.0, 0, ONE);
    let num = parts[0].trim();
    for f in num.split_whitespace() {
        out = out.mul(factor_unit(f).map_err(|e| format!("unit '{s}': {e}"))?);
    }
    if num.is_empty() && parts.len() == 2 {
        return Err(format!("'{s}': nothing before '/' (write 1/s)"));
    }
    if let Some(den) = parts.get(1) {
        let den = den.trim().trim_start_matches('(').trim_end_matches(')');
        if den.trim().is_empty() {
            return Err(format!("'{s}': nothing after '/'"));
        }
        for f in den.split_whitespace() {
            out = out.mul(factor_unit(f).map_err(|e| format!("unit '{s}': {e}"))?.pow(-1));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// The naming convention.

/// Name tokens that are a unit when they end a name (case-sensitive), and the unit they mean.
/// Left out on purpose, because they are also ordinary words or letters: `g` (gram or g-force),
/// `min` (minute or minimum), `h`, `t`, `L`, `C`, `K`, `nm` (nanometre or newton metre), and the
/// single capitals `W`, `V`, `A`, `F`, `J` (width, volume, area, force and polar moment as often
/// as watt, volt, ampere, farad and joule: the main journal has a `strip_W` that is a width).
/// Prefixed forms (`uW`, `mV`, `mA`, `uF`, `mJ`) are kept. `m`, `s` and `N` are kept: in the
/// Bench they end a name as a unit hundreds of times.
fn name_token(t: &str) -> Option<&'static str> {
    Some(match t {
        "m" => "m",
        "mm" => "mm",
        "um" => "um",
        "cm" => "cm",
        "km" => "km",
        "kg" => "kg",
        "mg" => "mg",
        "s" => "s",
        "ms" => "ms",
        "us" => "us",
        "N" => "N",
        "kN" => "kN",
        "mN" => "mN",
        "Pa" => "Pa",
        "kPa" => "kPa",
        "MPa" => "MPa",
        "GPa" => "GPa",
        "ksi" => "ksi",
        "psi" => "psi",
        "Hz" => "Hz",
        "kHz" => "kHz",
        "rpm" => "rpm",
        "deg" => "deg",
        "rad" => "rad",
        "mJ" => "mJ",
        "uJ" => "uJ",
        "kJ" => "kJ",
        "mW" => "mW",
        "uW" => "uW",
        "nW" => "nW",
        "kW" => "kW",
        "mV" => "mV",
        "kV" => "kV",
        "mA" => "mA",
        "uA" => "uA",
        "ohm" => "ohm",
        "kohm" => "kohm",
        "Mohm" => "Mohm",
        "uF" => "uF",
        "nF" => "nF",
        "pF" => "pF",
        "pct" | "percent" => "%",
        // Glued compounds.
        "Nm" => "N m",
        "Nmm" => "N mm",
        "kNm" => "kN m",
        "Nm2" => "N m^2",
        "Nmm2" => "N mm^2",
        "Ns" => "N s",
        "mps" => "m/s",
        "mmps" => "mm/s",
        "mps2" => "m/s^2",
        // Areas, volumes, second moments: a length token with its power.
        "m2" => "m^2",
        "m3" => "m^3",
        "m4" => "m^4",
        "mm2" => "mm^2",
        "mm3" => "mm^3",
        "mm4" => "mm^4",
        "cm2" => "cm^2",
        "cm3" => "cm^3",
        "cm4" => "cm^4",
        _ => return None,
    })
}

/// Two-token endings read as a quotient. Only these: `N_m` alone could be N m or N/m.
fn name_pair(a: &str, b: &str) -> Option<&'static str> {
    Some(match (a, b) {
        ("kg", "m3") => "kg/m^3",
        ("g", "cm3") => "g/cm^3",
        ("deg", "s") => "deg/s",
        ("deg", "s2") => "deg/s^2",
        ("rad", "s") => "rad/s",
        ("rad", "s2") => "rad/s^2",
        ("m", "s") => "m/s",
        ("mm", "s") => "mm/s",
        ("m", "s2") => "m/s^2",
        ("kcal", "mol") => "kcal/mol",
        ("g", "mol") => "g/mol",
        _ => return None,
    })
}

/// Tokens that look like a unit symbol even when not a name token: a unit-like token just before
/// the last one makes the ending ambiguous ("density_g_cm3" is not cm^3), so the name gives none.
fn unit_like(t: &str) -> bool {
    name_token(t).is_some() || parse(t).is_ok() || matches!(t, "t" | "ft" | "lb" | "nm" | "per" | "over")
}

/// The unit a snake_case name carries at its end, or why it carries none. The rules, in order:
///   1. A name needs a stem: `swing_mm` is mm, `mm` alone is nothing.
///   2. `<stem>_<N>_per_<D>` is N/D (`stiffness_N_per_m`, `damping_Ns_per_m`), and
///      `<stem>_per_<D>_<N>` is N/D (`stress_per_mm_MPa`). `per` or `over` anywhere else: unknown
///      (`curvature_per_deflection`, `d_over_L`).
///   3. A listed two-token ending is a quotient (`density_kg_m3`, `accel_deg_s2`, `energy_kcal_mol`).
///   4. Otherwise the last token, if it is a name token (`E_Pa`, `EI_Nm2`, `power_uW`, `I_m4`),
///      unless the token before it is unit-like too (`density_g_cm3`, `force_N_m`): unknown.
///   5. Anything else: unknown (`margin`, `push_up_snap_force`, `x_m_min`).
pub fn from_name(name: &str) -> Result<&'static str, String> {
    let t: Vec<&str> = name.split('_').collect();
    let n = t.len();
    if n < 2 || t.iter().any(|x| x.is_empty()) {
        return Err(format!("the name '{name}' has no unit ending"));
    }
    let has_per = t.iter().any(|x| *x == "per" || *x == "over");
    if has_per {
        if n >= 4 && t[n - 2] == "per" && t[..n - 2].iter().all(|x| *x != "per" && *x != "over") {
            if let (Some(a), Some(b)) = (name_token(t[n - 3]), name_token(t[n - 1])) {
                if n >= 4 && !unit_like(t[n - 4]) {
                    return Ok(leak(format!("{a}/{}", paren(b))));
                }
            }
        }
        if n >= 4 && t[n - 3] == "per" && t[..n - 3].iter().all(|x| *x != "per" && *x != "over") {
            if let (Some(d), Some(a)) = (name_token(t[n - 2]), name_token(t[n - 1])) {
                return Ok(leak(format!("{a}/{}", paren(d))));
            }
        }
        return Err(format!("the name '{name}' has 'per' or 'over' where the convention cannot read it"));
    }
    if n >= 3 {
        if let Some(q) = name_pair(t[n - 2], t[n - 1]) {
            return Ok(q);
        }
    }
    match name_token(t[n - 1]) {
        Some(_) if unit_like(t[n - 2]) => Err(format!("the ending of '{name}' could be read more than one way")),
        Some(x) => Ok(x),
        None => Err(format!("the name '{name}' carries no unit")),
    }
}

/// A denominator with a space in it needs parentheses ("N/(m s)"); "N/m^3" does not.
fn paren(d: &str) -> String {
    if d.contains(' ') || d.contains('/') { format!("({d})") } else { d.to_string() }
}

/// Compound name units are few and fixed; leaking them keeps `from_name` returning &'static str.
fn leak(s: String) -> &'static str {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static CACHE: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if let Some(v) = m.get(&s) {
        return v;
    }
    let v: &'static str = Box::leak(s.clone().into_boxed_str());
    m.insert(s, v);
    v
}

// ---------------------------------------------------------------------------------------------
// Where units are declared.

/// One side of a reference: the unit, if known, and where it came from (or why it is unknown).
#[derive(Clone, Debug)]
pub struct Side {
    pub unit: Option<String>,
    pub source: String,
    /// A declared unit that disagrees with the unit the name carries.
    pub warning: Option<String>,
}

impl Side {
    fn known(unit: String, source: String) -> Side {
        Side { unit: Some(unit), source, warning: None }
    }
    fn unknown(why: String) -> Side {
        Side { unit: None, source: why, warning: None }
    }
}

static NULL: Value = Value::Null;

fn is_index(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// The longest pattern in a `units` map that matches the start of `rest`. `*` stands for one
/// segment; a pattern covers the node it names and everything inside it.
/// The value is a unit string, or (inputs only) `{"unit_from": "<input>"}`.
fn match_units<'a>(units: &'a Value, rest: &[&str]) -> Option<(&'a str, &'a Value)> {
    let mut best: Option<(usize, &str, &Value)> = None;
    for (pat, unit) in units.as_object().into_iter().flatten() {
        if !unit.is_string() && !unit["unit_from"].is_string() {
            continue;
        }
        let segs: Vec<&str> = pat.split('.').collect();
        if segs.len() > rest.len() || !segs.iter().zip(rest).all(|(p, r)| *p == "*" || p == r) {
            continue;
        }
        if best.is_none_or(|(n, _, _)| segs.len() > n) {
            best = Some((segs.len(), pat.as_str(), unit));
        }
    }
    best.map(|(_, p, u)| (p, u))
}

fn with_name_check(mut side: Side, name: Option<&str>) -> Side {
    if let (Some(u), Some(n)) = (&side.unit, name) {
        if let (Ok(nu), Ok(du)) = (from_name(n), parse(u)) {
            if let Ok(nu_p) = parse(nu) {
                if !nu_p.identical(&du) {
                    side.warning = Some(format!("declared {u}, but the name '{n}' says {nu}"));
                }
            }
        }
    }
    side
}

/// The unit of reading `path` (a dotted key, split) of a run of an instrument with `manifest`:
/// `outputs.<top>.units` (a pattern map relative to the top reading), then `outputs.<top>.unit`
/// (the reading and every number inside it), then the name of the last segment that is not a
/// list index.
///
/// `unit_from` (on the output entry, or as a `units` value `{"unit_from": "<input>"}`) takes the
/// unit from the value of one of the run's own inputs (`run_inputs`, after defaults), for readings
/// whose unit the caller chose (fea3d's stresses in `stress_unit`).
pub fn reading_unit(inst: &str, manifest: Option<&Value>, run_inputs: &Value, path: &[&str]) -> Side {
    let last = path.iter().rev().find(|s| !is_index(s)).copied();
    let from_input = |from: &str, where_: String| -> Side {
        let props = manifest.map(|m| &m["inputs"]["properties"]);
        let v = run_inputs.get(from).or_else(|| props.and_then(|p| p[from].get("default")));
        match v.and_then(Value::as_str) {
            Some(u) => Side::known(u.into(), format!("declared in {inst}'s manifest ({where_}: the run's input '{from}' is \"{u}\")")),
            None => Side::unknown(format!("{inst}'s manifest takes the unit of '{}' from input '{from}', which the run does not have", path.join("."))),
        }
    };
    if let Some(top) = manifest.map(|m| &m["outputs"][path[0]]).filter(|t| t.is_object()) {
        if let Some((pat, u)) = match_units(&top["units"], &path[1..]) {
            let w = format!("outputs.{}.units \"{pat}\"", path[0]);
            return with_name_check(match u.as_str() {
                Some(u) => Side::known(u.into(), format!("declared in {inst}'s manifest ({w})")),
                None => from_input(u["unit_from"].as_str().unwrap_or(""), format!("{w} unit_from")),
            }, last);
        }
        if let Some(u) = top["unit"].as_str() {
            return with_name_check(Side::known(u.into(), format!("declared in {inst}'s manifest (outputs.{}.unit)", path[0])), last);
        }
        if let Some(f) = top["unit_from"].as_str() {
            return with_name_check(from_input(f, format!("outputs.{}.unit_from", path[0])), last);
        }
    }
    let Some(name) = last else { return Side::unknown("the path names no reading".into()) };
    match from_name(name) {
        Ok(u) => Side::known(u.into(), format!("from its name '{name}'")),
        Err(e) => Side::unknown(format!("{inst}'s manifest declares no unit for '{}', and {e}", path.join("."))),
    }
}

/// The unit an input expects at `path` (the input's name, then dotted segments into it).
///
/// Declarations, the deepest winning: a schema node's `"unit"` (that node and every number inside
/// it: a list's unit is its items'), `"unit_from": "<input>"` (the unit is that input's value,
/// e.g. `stress_unit`), and `"units": {pattern: unit}` relative to the node. Nodes are followed
/// through `properties`, `items` and list indices. Without a declaration, the name of the last
/// segment that the instrument itself named (a schema property, or a key of the schema's
/// `default`) is read by the convention. A key the caller chose (a field of an object passed whole)
/// gives nothing: matching a field's name against itself would prove nothing.
pub fn input_unit(inst: &str, manifest: &Value, inputs: &Value, path: &[&str]) -> Side {
    let props = &manifest["inputs"]["properties"];
    let mut node = &props[path[0]];
    let mut dflt = node.get("default");
    let mut named: Option<&str> = Some(path[0]);
    let mut declared: Option<(String, String)> = None;
    let mut where_ = format!("inputs.{}", path[0]);
    let from_input = |from: &str, where_: String| -> Option<(String, String)> {
        let v = inputs.get(from).or(props[from].get("default"));
        v.and_then(Value::as_str).filter(|s| !s.starts_with('@')).map(|u| (u.to_string(), format!("declared in {inst}'s manifest ({where_}: input '{from}' is \"{u}\")")))
    };
    let declare = |node: &Value, rest: &[&str], where_: &str, declared: &mut Option<(String, String)>| {
        if let Some((pat, u)) = match_units(&node["units"], rest) {
            *declared = match u.as_str() {
                Some(u) => Some((u.to_string(), format!("declared in {inst}'s manifest ({where_}.units \"{pat}\")"))),
                None => from_input(u["unit_from"].as_str().unwrap_or(""), format!("{where_}.units \"{pat}\" unit_from")),
            };
        } else if let Some(u) = node["unit"].as_str() {
            *declared = Some((u.to_string(), format!("declared in {inst}'s manifest ({where_}.unit)")));
        } else if let Some(from) = node["unit_from"].as_str() {
            *declared = from_input(from, format!("{where_}.unit_from"));
        }
    };
    declare(node, &path[1..], &where_, &mut declared);
    for (i, seg) in path.iter().enumerate().skip(1) {
        let idx = is_index(seg);
        let next_dflt = dflt.and_then(|d| if idx { d.get(seg.parse::<usize>().unwrap()).or_else(|| d.get(0)) } else { d.get(*seg) });
        if idx && node.get("items").is_some() {
            node = &node["items"];
            where_ = format!("{where_}.items");
        } else if !idx && node["properties"].get(*seg).is_some() {
            node = &node["properties"][*seg];
            where_ = format!("{where_}.properties.{seg}");
            named = Some(seg);
        } else {
            node = &NULL;
            if !idx {
                // Named by the instrument only if its default shows that key; else the caller's.
                named = if next_dflt.is_some() || dflt.is_some_and(|d| d.as_array().is_some_and(|a| a.iter().any(|x| x.get(*seg).is_some()))) { Some(seg) } else { None };
            }
        }
        dflt = next_dflt.or_else(|| dflt.and_then(|d| d.as_array()).and_then(|a| a.iter().find_map(|x| x.get(*seg))));
        if !node.is_null() {
            declare(node, &path[i + 1..], &where_, &mut declared);
        }
    }
    if let Some((u, src)) = declared {
        return with_name_check(Side::known(u, src), named);
    }
    match named {
        Some(n) => match from_name(n) {
            Ok(u) => Side::known(u.into(), format!("from its name '{n}'")),
            Err(e) => Side::unknown(format!("{inst} declares no unit for input '{}', and {e}", path.join("."))),
        },
        None => Side::unknown(format!("{inst} declares no unit for '{}' (a field the caller chose inside input '{}')", path.join("."), path[0])),
    }
}

/// What the kernel reads from one manifest: every input (and named field inside one, from the
/// schema and its defaults) and every declared output, with its unit and where it came from, and
/// the problems an author should fix: declared units not in the table, declared units the name
/// contradicts.
pub fn audit(name: &str, manifest: &Value) -> Value {
    let mut inputs = vec![];
    let mut problems = vec![];
    let note = |path: String, side: Side, problems: &mut Vec<String>| {
        if let Some(u) = &side.unit {
            if let Err(e) = parse(u) {
                problems.push(format!("{path}: {e}"));
            }
        }
        if let Some(w) = &side.warning {
            problems.push(format!("{path}: {w}"));
        }
        serde_json::json!({"path": path, "unit": side.unit, "source": side.source})
    };
    fn paths(v: &Value, schema: &Value, pre: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        // Numbers in the schema's properties and in its default.
        if schema["type"] == "number" || schema["type"] == "integer" || v.is_number() || (v.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_number))) {
            out.push(pre.clone());
            return;
        }
        let mut keys: Vec<String> = schema["properties"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        if let Some(o) = v.as_object() {
            keys.extend(o.keys().filter(|k| !keys.contains(k)).cloned().collect::<Vec<_>>());
        }
        for k in keys {
            pre.push(k.clone());
            paths(&v[k.as_str()], &schema["properties"][k.as_str()], pre, out);
            pre.pop();
        }
        if let Some(a) = v.as_array().filter(|a| !a.is_empty()) {
            pre.push("0".into());
            paths(&a[0], &schema["items"], pre, out);
            pre.pop();
        } else if schema["items"].is_object() {
            pre.push("0".into());
            paths(&Value::Null, &schema["items"], pre, out);
            pre.pop();
        }
    }
    for (k, sch) in manifest["inputs"]["properties"].as_object().into_iter().flatten() {
        let mut ps = vec![];
        paths(sch.get("default").unwrap_or(&Value::Null), sch, &mut vec![k.clone()], &mut ps);
        for p in ps {
            let segs: Vec<&str> = p.iter().map(String::as_str).collect();
            let side = input_unit(name, manifest, &Value::Null, &segs);
            inputs.push(note(p.join("."), side, &mut problems));
        }
    }
    let mut outputs = vec![];
    for (k, o) in manifest["outputs"].as_object().into_iter().flatten() {
        if o["unit"].is_string() || o["unit_from"].is_string() || !o["units"].is_object() {
            outputs.push(note(k.clone(), reading_unit(name, Some(manifest), &Value::Null, &[k.as_str()]), &mut problems));
        }
        for pat in o["units"].as_object().into_iter().flatten().map(|(p, _)| p) {
            let mut segs = vec![k.as_str()];
            segs.extend(pat.split('.'));
            outputs.push(note(format!("{k}.{pat}"), reading_unit(name, Some(manifest), &Value::Null, &segs), &mut problems));
        }
    }
    serde_json::json!({"instrument": name, "inputs": inputs, "outputs": outputs, "problems": problems})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(a: &str, b: &str) -> f64 {
        parse(a).unwrap().factor(&parse(b).unwrap())
    }

    #[test]
    fn table() {
        assert_eq!(f("mm", "m"), 1e-3);
        assert_eq!(parse("mm").unwrap().convert(0.6387, &parse("m").unwrap()), 0.6387 / 1000.0);
        assert_eq!(f("MPa", "Pa"), 1e6);
        assert_eq!(f("GPa", "Pa"), 1e9);
        assert!(parse("MPa").unwrap().identical(&parse("N/mm^2").unwrap()));
        assert!(parse("N m").unwrap().identical(&parse("J").unwrap()));
        assert!(parse("kg/m^3").unwrap().same_kind(&parse("g/cm^3").unwrap()));
        assert_eq!(f("g/cm^3", "kg/m^3"), 1000.0);
        assert!((f("deg", "rad") - PI / 180.0).abs() < 1e-18);
        assert!(!parse("Hz").unwrap().same_kind(&parse("rad/s").unwrap()));
        assert!((f("rpm", "rad/s") - 2.0 * PI / 60.0).abs() < 1e-15);
        assert_eq!(f("%", "1"), 0.01);
        assert_eq!(f("µW", "W"), 1e-6);
        assert_eq!(f("uW", "µW"), 1.0);
        assert!((f("ksi", "MPa") - 6.894757293168361).abs() < 1e-14);
        assert_eq!(f("mm/s", "m/s"), 1e-3);
        assert_eq!(f("MPa/mm", "Pa/m"), 1e9);
        assert_eq!(f("N m^2", "N mm^2"), 1e6);
        assert_eq!(f("N s/m", "kg/s"), 1.0);
        assert!(parse("N/m").unwrap().same_kind(&parse("kg/s^2").unwrap()));
        assert_eq!(f("kohm", "ohm"), 1e3);
        assert_eq!(f("nF", "F"), 1e-9);
        assert_eq!(f("mm^4", "m^4"), 1e-12);
        assert_eq!(f("min", "s"), 60.0);
        assert_eq!(f("mmol/L", "mol/m^3"), 1.0);
        assert!(parse("W/(m K)").is_ok());
        for bad in ["cells", "model length", "", "m/s/s", "N^x", "x"] {
            assert!(parse(bad).is_err(), "{bad} should not parse");
        }
    }

    #[test]
    fn names() {
        let cases = [
            ("swing_mm", Some("mm")),
            ("E_Pa", Some("Pa")),
            ("E_GPa", Some("GPa")),
            ("natural_frequency_Hz", Some("Hz")),
            ("stress_per_mm_MPa", Some("MPa/mm")),
            ("alternating_per_mm_MPa", Some("MPa/mm")),
            ("mass_kg", Some("kg")),
            ("EI_Nm2", Some("N m^2")),
            ("d_over_L", None),
            ("stiffness_N_per_m", Some("N/m")),
            ("cubic_N_per_m3", Some("N/m^3")),
            ("damping_Ns_per_m", Some("N s/m")),
            ("theta_N_per_V", None),
            ("density_kg_m3", Some("kg/m^3")),
            ("density_g_cm3", Some("g/cm^3")),
            ("accel_deg_s2", Some("deg/s^2")),
            ("energy_kcal_mol", Some("kcal/mol")),
            ("velocity_rms_mmps", Some("mm/s")),
            ("accel_rms_mps2", Some("m/s^2")),
            ("power_uW", Some("uW")),
            ("upper_arm_I_m4", Some("m^4")),
            ("M_in_lim_Nmm", Some("N mm")),
            ("required_Nm", Some("N m")),
            ("detune_pct", Some("%")),
            ("rest_stress_MPa", Some("MPa")),
            ("com_x_mm", Some("mm")),
            ("total_mass_g", None),
            ("x_m_min", None),
            ("swing_min_mm", None),
            ("force_N_m", None),
            ("curvature_per_deflection", None),
            ("push_up_snap_force", None),
            ("energy_barrier_from_lower", None),
            ("axial_force", None),
            ("margin", None),
            ("mm", None),
            ("dl_5mm", None),
            ("coupling_k2", None),
            ("z_R", None),
            ("speed_rpm", Some("rpm")),
            ("printed_MN_m2", None),
            ("strip_W", None),
            ("capacitance_F", None),
            ("voltage_rms_V", None),
            ("power_mW", Some("mW")),
            ("curvature_N_per_m2", Some("N/m^2")),
            ("theta_in_deg", None),
        ];
        for (n, want) in cases {
            assert_eq!(from_name(n).ok(), want, "{n}");
            if let Some(w) = want {
                assert!(parse(w).is_ok(), "{n}: {w} parses");
            }
        }
    }

    #[test]
    fn declared() {
        let m: Value = serde_json::json!({"outputs": {"swing_mm": {"unit": "mm"}, "peak": {"unit_from": "stress_unit"}, "cases": {"units": {"*.rest_stress_MPa": "MPa", "*.states": "1"}}},
            "inputs": {"properties": {"ultimate": {"type": "number", "unit_from": "stress_unit"}, "stress_unit": {"type": "string", "default": "MPa"},
                "precompressions_m": {"type": "array", "unit": "m"}, "material": {"type": "object", "default": {"E_Pa": 1}},
                "test": {"type": "object"}, "test2": {"type": "object", "units": {"amplitude_MPa": "MPa", "amplitude": {"unit_from": "stress_unit"}}}, "links": {"type": "array", "default": [{"length_m": 1}]}}}});
        assert_eq!(reading_unit("x", Some(&m), &Value::Null, &["swing_mm"]).unit.as_deref(), Some("mm"));
        assert_eq!(reading_unit("x", Some(&m), &Value::Null, &["cases", "dl_1pct", "rest_stress_MPa"]).unit.as_deref(), Some("MPa"));
        assert_eq!(reading_unit("x", Some(&m), &Value::Null, &["cases", "dl_1pct", "states", "0", "energy"]).unit.as_deref(), Some("1"));
        assert_eq!(reading_unit("x", Some(&m), &Value::Null, &["cases", "dl_1pct", "push_up_snap_force"]).unit, None);
        assert_eq!(reading_unit("x", Some(&m), &serde_json::json!({"stress_unit": "ksi"}), &["peak"]).unit.as_deref(), Some("ksi"));
        assert_eq!(reading_unit("x", Some(&m), &Value::Null, &["peak"]).unit.as_deref(), Some("MPa"));
        let i = serde_json::json!({});
        assert_eq!(input_unit("x", &m, &i, &["ultimate"]).unit.as_deref(), Some("MPa"));
        assert_eq!(input_unit("x", &m, &serde_json::json!({"stress_unit": "ksi"}), &["ultimate"]).unit.as_deref(), Some("ksi"));
        assert_eq!(input_unit("x", &m, &i, &["precompressions_m", "0"]).unit.as_deref(), Some("m"));
        assert_eq!(input_unit("x", &m, &i, &["material", "E_Pa"]).unit.as_deref(), Some("Pa"));
        assert_eq!(input_unit("x", &m, &i, &["test", "amplitude_MPa"]).unit, None);
        assert_eq!(input_unit("x", &m, &i, &["links", "3", "length_m"]).unit.as_deref(), Some("m"));
        assert_eq!(input_unit("x", &m, &i, &["test2", "amplitude_MPa"]).unit.as_deref(), Some("MPa"));
        assert_eq!(input_unit("x", &m, &serde_json::json!({"stress_unit": "ksi"}), &["test2", "amplitude"]).unit.as_deref(), Some("ksi"));
    }
}

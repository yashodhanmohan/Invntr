//! Melting temperature (Tm) of a short DNA oligo by the nearest-neighbour model.
//!
//! Sources (published data and formulas, implemented from the papers):
//! - Nearest-neighbour ΔH° and ΔS° and the initiation terms: H. T. Allawi and J. SantaLucia Jr.,
//!   "Thermodynamics and NMR of internal G·T mismatches in DNA", Biochemistry 36:10581-10594
//!   (1997), the Watson-Crick table (the same values as SantaLucia, PNAS 95:1460, 1998).
//! - Two-state Tm with one strand in excess: SantaLucia, PNAS 95:1460-1465 (1998).
//! - Salt correction for Na⁺, K⁺, Tris⁺ and Mg²⁺, and Mg²⁺ bound by dNTPs: R. Owczarzy,
//!   B. G. Moreira, Y. You, M. A. Behlke and J. A. Walder, "Predicting stability of DNA duplexes in
//!   solutions containing magnesium and monovalent cations", Biochemistry 47:5336-5353 (2008); for
//!   the monovalent-only branch, Owczarzy et al., Biochemistry 43:3537-3554 (2004).
//!
//! The oracle is Biopython 1.88's `MeltingTemp.Tm_NN` with its default table and `saltcorr=7`
//! (tests/oracle/dump_tm.py); Biopython's code was not read or ported.
//!
//! The model:
//! ```text
//! ΔH° = Σ ΔH°(NN pairs) + ΔH°init(5′ end) + ΔH°init(3′ end)       kcal/mol
//! ΔS° = Σ ΔS°(NN pairs) + ΔS°init(5′ end) + ΔS°init(3′ end)       cal/(K·mol)
//! Tm₀ = 1000·ΔH° / (ΔS° + R·ln(C))                               K, R = 1.987 cal/(K·mol)
//!   C = (primer − template/2) · 10⁻⁹ M                            (non-self-complementary)
//! ```
//! Then Owczarzy 2008, with [Mon⁺] = [Na⁺] + [K⁺] + [Tris]/2 and free [Mg²⁺] (both in M), f = GC
//! fraction, N = length, and ratio = √[Mg²⁺] / [Mon⁺]:
//! ```text
//! no free Mg²⁺, or ratio < 0.22 (monovalent ions dominate; Owczarzy 2004, eq. 22):
//!   1/Tm = 1/Tm₀ + (4.29·f − 3.95)·10⁻⁵·ln[Mon⁺] + 9.40·10⁻⁶·ln²[Mon⁺]
//! otherwise (eq. 16):
//!   1/Tm = 1/Tm₀ + a + b·ln[Mg²⁺] + f·(c + d·ln[Mg²⁺])
//!               + (e + f'·ln[Mg²⁺] + g·ln²[Mg²⁺]) / (2(N − 1))
//!   a = 3.92e-5, b = −9.11e-6, c = 6.26e-5, d = 1.42e-5, e = −4.82e-4, f' = 5.25e-4, g = 8.31e-5
//!   and when 0.22 ≤ ratio < 6 (both ions matter; eqs. 18-20), with [Mon⁺] in M:
//!   a = 3.92e-5 · (0.843 − 0.352·√[Mon⁺]·ln[Mon⁺])
//!   d = 1.42e-5 · (1.279 − 4.03e-3·ln[Mon⁺] − 8.03e-3·ln²[Mon⁺])
//!   g = 8.31e-5 · (0.486 − 0.258·ln[Mon⁺] + 5.25e-3·ln³[Mon⁺])
//! ```
//! Free Mg²⁺ (Owczarzy 2008, dNTPs bind Mg²⁺ 1:1 with Ka = 3·10⁴ M⁻¹):
//! ```text
//! b = Ka·[dNTP] − Ka·[Mg] + 1;   [Mg²⁺]free = (−b + √(b² + 4·Ka·[Mg])) / (2·Ka)
//! ```
//! for any [dNTP], including [dNTP] ≥ [Mg] (then little Mg²⁺ is left free, but not none). The
//! symmetry term for self-complementary
//! duplexes is not applied: a primer binds a template, not a copy of itself.

use crate::BioError;

/// Gas constant, cal/(K·mol).
const R: f64 = 1.987;
/// 0 °C in kelvin.
const KELVIN: f64 = 273.15;
/// Mg²⁺·dNTP association constant, M⁻¹ (Owczarzy 2008).
const KA_MG_DNTP: f64 = 3.0e4;
/// Largest accepted oligo concentration, nM (1 M).
const MAX_OLIGO_NM: f64 = 1e9;
/// Largest accepted ion or dNTP concentration, mM (10 M).
const MAX_ION_MM: f64 = 10_000.0;
/// A Tm outside this range (°C) means the conditions make no physical sense.
const TM_RANGE: (f64, f64) = (-50.0, 150.0);

/// The ten Watson-Crick nearest-neighbour pairs (5′→3′ top strand / 3′→5′ bottom), ΔH° kcal/mol
/// and ΔS° cal/(K·mol), Allawi & SantaLucia 1997. Any other dinucleotide is the reverse
/// complement of one of these.
const NN: [(&[u8; 2], f64, f64); 10] = [
    (b"AA", -7.9, -22.2),
    (b"AT", -7.2, -20.4),
    (b"TA", -7.2, -21.3),
    (b"CA", -8.5, -22.7),
    (b"GT", -8.4, -22.4),
    (b"CT", -7.8, -21.0),
    (b"GA", -8.2, -22.2),
    (b"CG", -10.6, -27.2),
    (b"GC", -9.8, -24.4),
    (b"GG", -8.0, -19.9),
];
/// Initiation, per duplex end, by the terminal base pair: (ΔH°, ΔS°).
const INIT_AT: (f64, f64) = (2.3, 4.1);
const INIT_GC: (f64, f64) = (0.1, -2.8);

/// Reaction conditions for [`tm`]. Concentrations are nM for the oligos and mM for the ions.
#[derive(Debug, Clone, PartialEq)]
pub struct TmConditions {
    /// The primer (the strand in excess), nM.
    pub primer_nm: f64,
    /// The template strand, nM; `0` means negligible next to the primer.
    pub template_nm: f64,
    pub na_mm: f64,
    pub k_mm: f64,
    pub tris_mm: f64,
    pub mg_mm: f64,
    pub dntps_mm: f64,
}

impl Default for TmConditions {
    /// Typical Taq PCR: 250 nM primer, negligible template, 50 mM Na⁺, 1.5 mM Mg²⁺, 0.2 mM dNTPs.
    fn default() -> Self {
        Self { primer_nm: 250.0, template_nm: 0.0, na_mm: 50.0, k_mm: 0.0, tris_mm: 0.0, mg_mm: 1.5, dntps_mm: 0.2 }
    }
}

/// Plausible primer concentration, nM. PCR uses 50-1000 nM and qPCR probes go lower; under 1 nM
/// is almost always µM typed as nM (0.25 for 250 nM), over 10 µM is nM typed as pM or a stock.
pub const PLAUSIBLE_PRIMER_NM: (f64, f64) = (1.0, 10_000.0);
/// Plausible template strand concentration, nM: above 1 µM it is no longer a template in a PCR.
pub const PLAUSIBLE_TEMPLATE_NM: f64 = 1_000.0;
/// Plausible monovalent ion concentration (Na⁺, K⁺, Tris each), mM. 1 M Na⁺ is the reference
/// condition of the nearest-neighbour tables, so up to 1000 mM is legitimate; a value between 0
/// and 1 mM is almost always molar typed as millimolar (0.05 for 50 mM).
pub const PLAUSIBLE_MONOVALENT_MM: (f64, f64) = (1.0, 1_000.0);
/// Plausible Mg²⁺, mM. PCR uses 1-6 mM; over 20 mM is a slip, and between 0 and 0.1 mM it is
/// molar typed as millimolar (0.0015 for 1.5 mM). 0 (no Mg²⁺) is legitimate.
pub const PLAUSIBLE_MG_MM: (f64, f64) = (0.1, 20.0);
/// Plausible total dNTPs, mM. PCR uses 0.2-0.8 mM total (50-200 µM each); over 10 mM is a slip.
pub const PLAUSIBLE_DNTPS_MM: f64 = 10.0;

/// What looks like a slip in `c`, one message per value, naming the parameter as the commands
/// name it (`primer_nm`, `na_mm`, ...). Empty for ordinary conditions. These are warnings, not
/// errors: an unusual value can be right, and [`tm`] still refuses the impossible (negative, not
/// finite, no ions at all).
pub fn condition_warnings(c: &TmConditions) -> Vec<String> {
    let mut out = Vec::new();
    let (lo, hi) = PLAUSIBLE_PRIMER_NM;
    if c.primer_nm > 0.0 && c.primer_nm < lo {
        out.push(format!("primer_nm {} nM is under {lo} nM: was it µM? (0.25 µM is 250 nM)", c.primer_nm));
    } else if c.primer_nm > hi {
        out.push(format!("primer_nm {} nM is over {hi} nM (10 µM); a PCR uses 50 to 1000 nM", c.primer_nm));
    }
    if c.template_nm > PLAUSIBLE_TEMPLATE_NM {
        out.push(format!("template_nm {} nM is over {PLAUSIBLE_TEMPLATE_NM} nM; a PCR template is usually far below the primer", c.template_nm));
    }
    let (lo, hi) = PLAUSIBLE_MONOVALENT_MM;
    for (key, v) in [("na_mm", c.na_mm), ("k_mm", c.k_mm), ("tris_mm", c.tris_mm)] {
        if v > 0.0 && v < lo {
            out.push(format!("{key} {v} mM is under {lo} mM: was it molar? (0.05 M is 50 mM)"));
        } else if v > hi {
            out.push(format!("{key} {v} mM is over {hi} mM (1 M)"));
        }
    }
    let (lo, hi) = PLAUSIBLE_MG_MM;
    if c.mg_mm > 0.0 && c.mg_mm < lo {
        out.push(format!("mg_mm {} mM is under {lo} mM: was it molar? (0.0015 M is 1.5 mM)", c.mg_mm));
    } else if c.mg_mm > hi {
        out.push(format!("mg_mm {} mM is over {hi} mM; a PCR uses 1 to 6 mM", c.mg_mm));
    }
    if c.dntps_mm > PLAUSIBLE_DNTPS_MM {
        out.push(format!("dntps_mm {} mM is over {PLAUSIBLE_DNTPS_MM} mM; a PCR uses 0.2 to 0.8 mM in total", c.dntps_mm));
    }
    out
}

fn complement(b: u8) -> u8 {
    match b {
        b'A' => b'T',
        b'T' => b'A',
        b'C' => b'G',
        _ => b'C',
    }
}

/// ΔH°, ΔS° of the dinucleotide `x y` (uppercase A/C/G/T).
fn nn(x: u8, y: u8) -> (f64, f64) {
    let rc = [complement(y), complement(x)];
    for (pair, dh, ds) in NN {
        if *pair == [x, y] || *pair == rc {
            return (dh, ds);
        }
    }
    (0.0, 0.0) // not reached: the ten pairs and their reverse complements cover all 16
}

fn init(end: u8) -> (f64, f64) {
    if matches!(end, b'A' | b'T') { INIT_AT } else { INIT_GC }
}

/// Nearest-neighbour Tm in °C of `seq` (A, C, G, T in either case, at least 2 nt) binding its
/// perfect complement, with the Owczarzy 2008 salt correction. Any other letter is an error.
pub fn tm(seq: &[u8], c: &TmConditions) -> Result<f64, BioError> {
    let mut s = Vec::with_capacity(seq.len());
    for (pos, &b) in seq.iter().enumerate() {
        let u = b.to_ascii_uppercase();
        if !matches!(u, b'A' | b'C' | b'G' | b'T') {
            return Err(BioError::BadOligoLetter { ch: char::from(b), pos });
        }
        s.push(u);
    }
    let (Some(&first), Some(&last)) = (s.first(), s.last()) else {
        return Err(BioError::OligoTooShort { len: 0 });
    };
    if s.len() < 2 {
        return Err(BioError::OligoTooShort { len: s.len() });
    }
    let all = [c.primer_nm, c.template_nm, c.na_mm, c.k_mm, c.tris_mm, c.mg_mm, c.dntps_mm];
    if all.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return Err(bad("every concentration must be a finite number, zero or more"));
    }
    if c.primer_nm > MAX_OLIGO_NM || c.template_nm > MAX_OLIGO_NM {
        return Err(bad("oligo concentrations must be at most 1e9 nM (1 M)"));
    }
    if [c.na_mm, c.k_mm, c.tris_mm, c.mg_mm, c.dntps_mm].iter().any(|v| *v > MAX_ION_MM) {
        return Err(bad("ion and dNTP concentrations must be at most 10000 mM (10 M)"));
    }

    let (mut dh, mut ds) = (0.0, 0.0);
    for (h, e) in [init(first), init(last)] {
        dh += h;
        ds += e;
    }
    for w in s.windows(2) {
        if let [x, y] = *w {
            let (h, e) = nn(x, y);
            dh += h;
            ds += e;
        }
    }

    let strands = (c.primer_nm - c.template_nm / 2.0) * 1e-9;
    if strands <= 0.0 {
        return Err(bad("the primer must be above half the template concentration"));
    }
    let tm0 = 1000.0 * dh / (ds + R * strands.ln());

    let gc = s.iter().filter(|b| matches!(b, b'G' | b'C')).count() as f64 / s.len() as f64;
    let n = s.len() as f64;
    let mon = (c.na_mm + c.k_mm + c.tris_mm / 2.0) * 1e-3;
    let mg = free_mg(c.mg_mm * 1e-3, c.dntps_mm * 1e-3);

    let inv = if mg <= 0.0 || (mon > 0.0 && mg.sqrt() / mon < 0.22) {
        if mon <= 0.0 {
            return Err(bad("there must be some Na⁺, K⁺, Tris or free Mg²⁺"));
        }
        let lm = mon.ln();
        1.0 / tm0 + (4.29 * gc - 3.95) * 1e-5 * lm + 9.40e-6 * lm * lm
    } else {
        let (mut a, b, cc, mut d, e, f, mut g) = (3.92e-5, -9.11e-6, 6.26e-5, 1.42e-5, -4.82e-4, 5.25e-4, 8.31e-5);
        if mon > 0.0 && mg.sqrt() / mon < 6.0 {
            let lm = mon.ln();
            a = 3.92e-5 * (0.843 - 0.352 * mon.sqrt() * lm);
            d = 1.42e-5 * (1.279 - 4.03e-3 * lm - 8.03e-3 * lm * lm);
            g = 8.31e-5 * (0.486 - 0.258 * lm + 5.25e-3 * lm * lm * lm);
        }
        let l = mg.ln();
        1.0 / tm0 + a + b * l + gc * (cc + d * l) + (e + f * l + g * l * l) / (2.0 * (n - 1.0))
    };
    let t = 1.0 / inv - KELVIN;
    if t.is_finite() && (TM_RANGE.0..=TM_RANGE.1).contains(&t) { Ok(t) } else { Err(bad("the Tm comes out outside -50..150 °C; check the conditions")) }
}

/// Free Mg²⁺ (M) from total Mg²⁺ and dNTPs (M): 1:1 binding with Ka = 3·10⁴ M⁻¹.
fn free_mg(mg: f64, dntps: f64) -> f64 {
    if mg <= 0.0 {
        return 0.0;
    }
    if dntps <= 0.0 {
        return mg;
    }
    // b ≤ 1 + Ka·[dNTP], and b² + 4·Ka·[Mg] > b², so the root is positive and finite for the
    // capped inputs.
    let b = KA_MG_DNTP * dntps - KA_MG_DNTP * mg + 1.0;
    (-b + (b * b + 4.0 * KA_MG_DNTP * mg).sqrt()) / (2.0 * KA_MG_DNTP)
}

fn bad(why: &str) -> BioError {
    BioError::BadConditions(why.to_string())
}

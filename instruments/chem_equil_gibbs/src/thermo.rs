//! NASA-9 polynomial thermodynamic library and species catalog.
//!
//! Equations follow NASA TP-2002-211556 (McBride, Zehe & Gordon, 2002) and
//! NASA RP-1311 Part I (Gordon & McBride, 1994), using the NASA CEA2 universal
//! gas constant $R = 8.31451\,\mathrm{J/(mol\cdot K)}$ and standard-state
//! pressure $P^\circ = 1\,\mathrm{bar} = 10^5\,\mathrm{Pa}$.

use std::collections::HashMap;

/// Universal gas constant in J/(mol·K), matching NASA RP-1311 / CEA2 (Cohen & Taylor, 1987).
pub const R_MOL: f64 = 8.31451;

/// Universal gas constant in J/(kmol·K).
pub const R_KMOL: f64 = 8314.51;

/// Standard-state reference pressure in Pa (1 bar).
pub const P_STD_PA: f64 = 1.0e5;

/// Embedded verbatim C/H/O/N/Ar/He/S/Cl subset of NASA Glenn `thermo.inp`.
const NASA9_RAW: &str = include_str!("nasa9_data.inp");

/// One temperature interval of NASA-9 coefficients.
#[derive(Debug, Clone)]
pub struct Nasa9Interval {
    pub t_low: f64,
    pub t_high: f64,
    /// Seven $C_p^\circ/R$ coefficients $(a_1,\dots,a_7)$ for powers $T^{-2},\dots,T^4$.
    pub a: [f64; 7],
    /// Integration constants $b_1$ (enthalpy) and $b_2$ (entropy).
    pub b: [f64; 2],
}

/// A species entry parsed from the NASA-9 database.
#[derive(Debug, Clone)]
pub struct Species {
    pub name: String,
    /// Stoichiometry as `(ELEMENT_UPPER, count)` pairs.
    pub formula: Vec<(String, f64)>,
    /// Phase code: 0 = ideal gas, > 0 = condensed phase (1, 2, 3, ...).
    pub phase: i32,
    /// True if usable as an equilibrium product; false if reactant-only.
    pub is_product: bool,
    /// Molecular weight in g/mol (kg/kmol).
    pub molar_mass: f64,
    /// Assigned enthalpy of formation / reference enthalpy in J/mol at `t_ref`.
    pub hf_j_per_mol: f64,
    /// Reference temperature in K for zero-interval reactant entries (usually 298.15 K or boiling point).
    pub t_ref: f64,
    /// Temperature intervals (empty for fixed-temperature reactant-only species).
    pub intervals: Vec<Nasa9Interval>,
}

/// Dimensionless standard-state thermodynamic functions at temperature `T`.
#[derive(Debug, Clone, Copy)]
pub struct ThermoProps {
    /// $C_p^\circ(T) / R$
    pub cp_r: f64,
    /// $H^\circ(T) / (R T)$
    pub h_rt: f64,
    /// $S^\circ(T) / R$
    pub s_r: f64,
    /// $G^\circ(T) / (R T) = H^\circ/(RT) - S^\circ/R$
    pub g_rt: f64,
    /// $U^\circ(T) / (R T)$ ($H^\circ/(RT) - 1$ for gas; $H^\circ/(RT)$ for condensed)
    pub u_rt: f64,
    /// $C_v^\circ(T) / R$ ($C_p^\circ/R - 1$ for gas; $C_p^\circ/R$ for condensed)
    pub cv_r: f64,
    /// True if `T` fell outside `[t_min, t_max]` and was extrapolated.
    pub extrapolated: bool,
}

impl Species {
    pub fn is_gas(&self) -> bool {
        self.phase == 0
    }

    pub fn is_condensed(&self) -> bool {
        self.phase != 0
    }

    pub fn t_bounds(&self) -> Option<(f64, f64)> {
        let first = self.intervals.first()?;
        let last = self.intervals.last()?;
        Some((first.t_low, last.t_high))
    }

    /// Canonical chemical-formula key used to group polymorphs/phases of the same condensed substance
    /// (e.g., `H2O(cr)` and `H2O(L)`, or `S(a)`, `S(b)`, `S(L)`).
    pub fn formula_key(&self) -> String {
        let mut pairs: Vec<(&str, i64)> = self
            .formula
            .iter()
            .map(|(e, c)| (e.as_str(), (*c * 10000.0).round() as i64))
            .collect();
        pairs.sort_by_key(|(e, _)| *e);
        let mut s = String::new();
        for (e, c) in pairs {
            s.push_str(e);
            s.push(':');
            s.push_str(&c.to_string());
            s.push(';');
        }
        s
    }

    /// Compute dimensionless standard-state thermodynamic properties at temperature `t_k`.
    pub fn standard_props(&self, t_k: f64) -> Result<ThermoProps, String> {
        if self.intervals.is_empty() {
            return Err(format!(
                "species '{}' has no NASA-9 polynomial intervals (reactant-only fixed enthalpy at {:.2} K)",
                self.name, self.t_ref
            ));
        }
        let mut chosen = &self.intervals[0];
        let mut extrapolated = false;
        if t_k < self.intervals[0].t_low {
            chosen = &self.intervals[0];
            if t_k < self.intervals[0].t_low - 1e-6 {
                extrapolated = true;
            }
        } else if t_k > self.intervals[self.intervals.len() - 1].t_high {
            chosen = &self.intervals[self.intervals.len() - 1];
            if t_k > chosen.t_high + 1e-6 {
                extrapolated = true;
            }
        } else {
            for iv in &self.intervals {
                if t_k >= iv.t_low - 1e-9 && t_k <= iv.t_high + 1e-9 {
                    chosen = iv;
                    break;
                }
            }
        }

        let a = &chosen.a;
        let b = &chosen.b;
        let t = t_k;
        let inv_t = 1.0 / t;
        let inv_t2 = inv_t * inv_t;
        let t2 = t * t;
        let t3 = t2 * t;
        let t4 = t2 * t2;
        let ln_t = libm::log(t);

        // NASA TP-2002-211556 Eqs. (1)-(3)
        let cp_r = a[0] * inv_t2
            + a[1] * inv_t
            + a[2]
            + a[3] * t
            + a[4] * t2
            + a[5] * t3
            + a[6] * t4;

        let h_rt = -a[0] * inv_t2
            + a[1] * inv_t * ln_t
            + a[2]
            + 0.5 * a[3] * t
            + (1.0 / 3.0) * a[4] * t2
            + 0.25 * a[5] * t3
            + 0.2 * a[6] * t4
            + b[0] * inv_t;

        let s_r = -0.5 * a[0] * inv_t2
            - a[1] * inv_t
            + a[2] * ln_t
            + a[3] * t
            + 0.5 * a[4] * t2
            + (1.0 / 3.0) * a[5] * t3
            + 0.25 * a[6] * t4
            + b[1];

        let g_rt = h_rt - s_r;
        let (u_rt, cv_r) = if self.is_gas() {
            (h_rt - 1.0, cp_r - 1.0)
        } else {
            (h_rt, cp_r)
        };

        Ok(ThermoProps {
            cp_r,
            h_rt,
            s_r,
            g_rt,
            u_rt,
            cv_r,
            extrapolated,
        })
    }

    /// Compute reactant molar enthalpy in J/mol at `t_k` (if polynomial intervals exist)
    /// or return the assigned reference enthalpy if zero-interval reactant at `t_ref`.
    pub fn reactant_enthalpy_j_per_mol(&self, t_k: Option<f64>) -> Result<(f64, Option<String>), String> {
        if self.intervals.is_empty() {
            let mut warn = None;
            if let Some(t) = t_k {
                if (t - self.t_ref).abs() > 0.5 {
                    warn = Some(format!(
                        "Reactant '{}' only has fixed assigned enthalpy at {:.2} K (requested {:.2} K); using assigned enthalpy {:.1} J/mol.",
                        self.name, self.t_ref, t, self.hf_j_per_mol
                    ));
                }
            }
            return Ok((self.hf_j_per_mol, warn));
        }

        let t = t_k.unwrap_or(298.15);
        let props = self.standard_props(t)?;
        let h_j = props.h_rt * R_MOL * t;
        let warn = if props.extrapolated {
            let (tl, th) = self.t_bounds().unwrap_or((0.0, 0.0));
            Some(format!(
                "Reactant '{}' enthalpy extrapolated at {:.2} K outside fitted NASA-9 range [{:.2}, {:.2}] K.",
                self.name, t, tl, th
            ))
        } else {
            None
        };
        Ok((h_j, warn))
    }

    /// Compute reactant molar internal energy in J/mol at `t_k`.
    /// For ideal-gas reactants $U = H - R T$; for condensed reactants $U = H$ (RP-1311 Sec. 2.4).
    pub fn reactant_internal_energy_j_per_mol(&self, t_k: Option<f64>) -> Result<(f64, Option<String>), String> {
        let (h_j, warn) = self.reactant_enthalpy_j_per_mol(t_k)?;
        if self.is_gas() {
            let t = t_k.unwrap_or(if self.intervals.is_empty() { self.t_ref } else { 298.15 });
            Ok((h_j - R_MOL * t, warn))
        } else {
            Ok((h_j, warn))
        }
    }
}

/// Complete catalog parsed from the embedded NASA-9 library.
pub struct Catalog {
    pub species: Vec<Species>,
    by_name: HashMap<String, usize>,
    by_lower: HashMap<String, usize>,
}

impl Catalog {
    pub fn load() -> Result<Self, String> {
        let species = parse_nasa9(NASA9_RAW)?;
        let mut by_name = HashMap::with_capacity(species.len());
        let mut by_lower = HashMap::with_capacity(species.len());
        for (idx, sp) in species.iter().enumerate() {
            by_name.insert(sp.name.clone(), idx);
            by_lower.entry(sp.name.to_ascii_lowercase()).or_insert(idx);
        }
        Ok(Self {
            species,
            by_name,
            by_lower,
        })
    }

    /// Look up a species by exact name first, then case-insensitive fallback.
    pub fn find(&self, name: &str) -> Option<&Species> {
        let trimmed = name.trim();
        if let Some(&i) = self.by_name.get(trimmed) {
            return Some(&self.species[i]);
        }
        self.by_lower
            .get(&trimmed.to_ascii_lowercase())
            .map(|&i| &self.species[i])
    }

    /// Select product species (gases and optionally condensed) whose elements are a subset of `elements`.
    pub fn select_products(
        &self,
        elements: &[String],
        include_condensed: bool,
        only: Option<&[String]>,
        omit: Option<&[String]>,
    ) -> Result<(Vec<&Species>, Vec<&Species>), String> {
        let only_set: Option<HashMap<String, ()>> = if let Some(list) = only {
            let mut m = HashMap::new();
            for raw in list {
                let sp = self.find(raw).ok_or_else(|| {
                    format!("Unknown species '{}' in product_species list.", raw)
                })?;
                if !sp.is_product {
                    return Err(format!(
                        "Species '{}' is a reactant-only entry without product equilibrium data.",
                        sp.name
                    ));
                }
                m.insert(sp.name.clone(), ());
            }
            Some(m)
        } else {
            None
        };

        let omit_set: HashMap<String, ()> = if let Some(list) = omit {
            let mut m = HashMap::new();
            for raw in list {
                if let Some(sp) = self.find(raw) {
                    m.insert(sp.name.clone(), ());
                } else {
                    m.insert(raw.trim().to_string(), ());
                }
            }
            m
        } else {
            HashMap::new()
        };

        let mut gases = Vec::new();
        let mut condensed = Vec::new();
        for sp in &self.species {
            if !sp.is_product {
                continue;
            }
            if sp.is_condensed() && !include_condensed {
                continue;
            }
            if let Some(ref only_m) = only_set {
                if !only_m.contains_key(&sp.name) {
                    continue;
                }
            }
            if omit_set.contains_key(&sp.name) {
                continue;
            }
            // All elements of species must be present in system
            if sp
                .formula
                .iter()
                .all(|(el, _)| elements.iter().any(|sys_el| sys_el == el))
            {
                if sp.is_gas() {
                    gases.push(sp);
                } else {
                    condensed.push(sp);
                }
            }
        }
        Ok((gases, condensed))
    }
}

fn parse_fortran_f64(slice: &str) -> Result<f64, String> {
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return Ok(0.0);
    }
    let normalized = trimmed.replace('D', "E").replace('d', "e");
    normalized
        .parse::<f64>()
        .map_err(|e| format!("failed to parse float '{}': {}", slice, e))
}

fn slice_cols(line: &str, start: usize, end: usize) -> &str {
    let bytes = line.as_bytes();
    if start >= bytes.len() {
        return "";
    }
    let hi = end.min(bytes.len());
    std::str::from_utf8(&bytes[start..hi]).unwrap_or("")
}

fn parse_nasa9(raw: &str) -> Result<Vec<Species>, String> {
    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0usize;
    while i < lines.len() && !lines[i].starts_with("thermo") {
        i += 1;
    }
    i += 2; // skip `thermo` header and global default range line

    let mut in_products = true;
    let mut out = Vec::new();

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('!') {
            i += 1;
            continue;
        }
        if trimmed.starts_with("END PRODUCTS") {
            in_products = false;
            i += 1;
            continue;
        }
        if trimmed.starts_with("END REACTANTS") {
            break;
        }

        let name = slice_cols(line, 0, 18).trim().to_string();
        if i + 1 >= lines.len() {
            return Err(format!("truncated record for species '{}'", name));
        }
        let rec2 = lines[i + 1];
        let n_int: usize = slice_cols(rec2, 0, 2)
            .trim()
            .parse()
            .map_err(|e| format!("bad interval count for '{}': {}", name, e))?;

        let mut formula = Vec::new();
        for k in 0..5 {
            let sym = slice_cols(rec2, 10 + k * 8, 12 + k * 8)
                .trim()
                .to_ascii_uppercase();
            let cnt_str = slice_cols(rec2, 12 + k * 8, 18 + k * 8).trim();
            if !sym.is_empty() && !cnt_str.is_empty() {
                let cnt = parse_fortran_f64(cnt_str)?;
                if cnt != 0.0 {
                    formula.push((sym, cnt));
                }
            }
        }
        // NASA CEA Air comment specifies Mole%: N2 78.084, O2 20.9476, Ar 0.9365, CO2 0.0319,
        // which yields N=1.56168, O=0.41959, Ar=0.009365, C=0.000319 (fixed 6-char columns in thermo.inp round to 4-5 decimals).
        if name == "Air" {
            for (el, cnt) in &mut formula {
                match el.as_str() {
                    "N" if (*cnt - 1.5617).abs() < 1e-6 => *cnt = 1.56168,
                    "AR" if (*cnt - 0.00937).abs() < 1e-6 => *cnt = 0.009365,
                    "C" if (*cnt - 0.00032).abs() < 1e-6 => *cnt = 0.000319,
                    _ => {}
                }
            }
        }

        let phase: i32 = slice_cols(rec2, 50, 52)
            .trim()
            .parse()
            .map_err(|e| format!("bad phase for '{}': {}", name, e))?;
        let molar_mass = parse_fortran_f64(slice_cols(rec2, 52, 65))?;
        let hf_j_per_mol = parse_fortran_f64(slice_cols(rec2, 65, 80))?;

        let mut intervals = Vec::with_capacity(n_int);
        let mut t_ref = 298.15;

        if n_int == 0 {
            if i + 2 >= lines.len() {
                return Err(format!("truncated reactant record for '{}'", name));
            }
            let rec3 = lines[i + 2];
            let tr = parse_fortran_f64(slice_cols(rec3, 0, 11))?;
            if tr > 0.0 {
                t_ref = tr;
            }
            i += 3;
        } else {
            if i + 2 + 3 * n_int > lines.len() {
                return Err(format!("truncated intervals for '{}'", name));
            }
            for k in 0..n_int {
                let r_hdr = lines[i + 2 + 3 * k];
                let r_c1 = lines[i + 3 + 3 * k];
                let r_c2 = lines[i + 4 + 3 * k];

                let t_low = parse_fortran_f64(slice_cols(r_hdr, 0, 11))?;
                let t_high = parse_fortran_f64(slice_cols(r_hdr, 11, 22))?;

                let a = [
                    parse_fortran_f64(slice_cols(r_c1, 0, 16))?,
                    parse_fortran_f64(slice_cols(r_c1, 16, 32))?,
                    parse_fortran_f64(slice_cols(r_c1, 32, 48))?,
                    parse_fortran_f64(slice_cols(r_c1, 48, 64))?,
                    parse_fortran_f64(slice_cols(r_c1, 64, 80))?,
                    parse_fortran_f64(slice_cols(r_c2, 0, 16))?,
                    parse_fortran_f64(slice_cols(r_c2, 16, 32))?,
                ];
                let b = [
                    parse_fortran_f64(slice_cols(r_c2, 48, 64))?,
                    parse_fortran_f64(slice_cols(r_c2, 64, 80))?,
                ];

                intervals.push(Nasa9Interval { t_low, t_high, a, b });
            }
            i += 2 + 3 * n_int;
        }

        out.push(Species {
            name,
            formula,
            phase,
            is_product: in_products,
            molar_mass,
            hf_j_per_mol,
            t_ref,
            intervals,
        });
    }

    Ok(out)
}

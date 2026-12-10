//! Turner 2004 nearest-neighbor RNA thermodynamic parameters and temperature scaling.
//!
//! The parameters are read from this package's own tables in `src/tables/*.tsv`
//! (format `KEY<TAB>dG37<TAB>dH`), which were transcribed from the Nearest Neighbor
//! Database (NNDB, Turner & Mathews 2010) and the papers it cites; each table block names
//! its source. Every parameter is scaled to temperature `T` via
//! `dG(T) = dH - (T / T_0) * (dH - dG_37)` with `T_0 = 310.15 K`.

/// Reference temperature in kelvin (37.0 C) for Turner 2004 free energies.
pub const T_REF_K: f64 = 310.15;

/// Molar gas constant in kcal / (mol * K) (CODATA 2018: 8.31446261815324 / 4184.0).
pub const R_KCAL_MOL_K: f64 = 8.314_462_618_153_24 / 4_184.0;

/// Large sentinel value for forbidden / infinite loop energies (kcal/mol).
pub const INF_ENERGY: f64 = 1.0e12;

/// RNA nucleotide base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Base {
    A = 0,
    C = 1,
    G = 2,
    U = 3,
}

impl Base {
    #[inline]
    pub fn from_char(c: char) -> Option<Self> {
        match c {
            'A' => Some(Base::A),
            'C' => Some(Base::C),
            'G' => Some(Base::G),
            'U' => Some(Base::U),
            _ => None,
        }
    }

    #[inline]
    pub fn idx(self) -> usize {
        self as usize
    }
}

/// Canonical RNA base pair (Watson-Crick AU/UA/CG/GC and wobble GU/UG).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Pair {
    Au = 0,
    Cg = 1,
    Gc = 2,
    Gu = 3,
    Ua = 4,
    Ug = 5,
}

impl Pair {
    #[inline]
    pub fn from_bases(b5: Base, b3: Base) -> Option<Self> {
        match (b5, b3) {
            (Base::A, Base::U) => Some(Pair::Au),
            (Base::C, Base::G) => Some(Pair::Cg),
            (Base::G, Base::C) => Some(Pair::Gc),
            (Base::G, Base::U) => Some(Pair::Gu),
            (Base::U, Base::A) => Some(Pair::Ua),
            (Base::U, Base::G) => Some(Pair::Ug),
            _ => None,
        }
    }

    #[inline]
    pub fn idx(self) -> usize {
        self as usize
    }

    #[inline]
    pub fn flip(self) -> Self {
        match self {
            Pair::Au => Pair::Ua,
            Pair::Ua => Pair::Au,
            Pair::Cg => Pair::Gc,
            Pair::Gc => Pair::Cg,
            Pair::Gu => Pair::Ug,
            Pair::Ug => Pair::Gu,
        }
    }
}

/// Dangling-end energy convention for exterior and multibranch loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DangleMode {
    /// Both 5' and 3' dangling-end contributions applied symmetrically at helix ends.
    D2,
    /// Dangling ends disabled (only terminal AU/GU penalties apply).
    D0,
}


/// One parsed parameter table: `KEY<TAB>dG37<TAB>dH` rows from a `src/tables/*.tsv` file.
///
/// Every key must be consumed exactly once by the loader; [`Table::finish`] panics on any
/// row the loader did not use, so a typo in a table can never be silently ignored.
struct Table {
    name: &'static str,
    rows: std::collections::BTreeMap<String, (f64, f64)>,
}

impl Table {
    fn parse(name: &'static str, raw: &str) -> Self {
        let mut rows = std::collections::BTreeMap::new();
        for (lineno, line) in raw.lines().enumerate() {
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(fields.len(), 3, "{name}:{}: expected KEY<TAB>dG37<TAB>dH", lineno + 1);
            let dg: f64 = fields[1]
                .parse()
                .unwrap_or_else(|_| panic!("{name}:{}: bad dG37 {:?}", lineno + 1, fields[1]));
            let dh: f64 = fields[2]
                .parse()
                .unwrap_or_else(|_| panic!("{name}:{}: bad dH {:?}", lineno + 1, fields[2]));
            let prev = rows.insert(fields[0].to_string(), (dg, dh));
            assert!(prev.is_none(), "{name}: duplicate key {:?}", fields[0]);
        }
        Self { name, rows }
    }

    /// Remove and return `(dG37, dH)` for `key`.
    fn take(&mut self, key: &str) -> (f64, f64) {
        self.rows
            .remove(key)
            .unwrap_or_else(|| panic!("{}: missing key {key:?}", self.name))
    }

    /// Remove `key` and scale it to temperature `t_k`.
    fn take_at(&mut self, key: &str, t_k: f64) -> f64 {
        let (dg, dh) = self.take(key);
        scale(dg, dh, t_k)
    }

    /// Remove every key that starts with `prefix` (sorted), returning `(suffix, dG37, dH)`.
    fn take_prefixed(&mut self, prefix: &str) -> Vec<(String, f64, f64)> {
        let keys: Vec<String> = self
            .rows
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect();
        keys.into_iter()
            .map(|k| {
                let (dg, dh) = self.rows.remove(&k).unwrap();
                (k[prefix.len()..].to_string(), dg, dh)
            })
            .collect()
    }

    fn finish(self) {
        assert!(
            self.rows.is_empty(),
            "{}: unused rows {:?}",
            self.name,
            self.rows.keys().collect::<Vec<_>>()
        );
    }
}

/// Temperature-scaled Turner 2004 nearest-neighbor parameter set (kcal/mol).
///
/// AU/GU convention (as published by NNDB, see NOTES.md):
/// * `helix_end` (0.45 kcal/mol per AU or GU pair, 0 for GC/CG) is added at every helix end
///   that closes a hairpin loop, a bulge of more than one nucleotide, an exterior loop or a
///   multibranch loop.
/// * Internal loops never receive `helix_end`. The 1x1, 1x2 and 2x2 tables already contain the
///   AU/GU closure term; generic internal loops add `internal_closure` (0.7 kcal/mol per AU or
///   GU closing pair) instead.
pub struct Params {
    pub rt: f64,
    /// `stack[pair(i,j)][seq[i+1]][seq[j-1]]` for adjacent pairs `(i,j)`, `(i+1,j-1)`.
    pub stack: [[[f64; 4]; 4]; 6],
    /// Per AU/GU helix end ("Per AU end" / "Per GU end"); zero for CG and GC.
    pub helix_end: [f64; 6],
    /// `terminal_mismatch[pair(i,j)][seq[i+1]][seq[j-1]]` (published values, no bonuses folded in).
    pub terminal_mismatch: [[[f64; 4]; 4]; 6],
    pub hp_bonus_uu_ga: f64,
    pub hp_bonus_gg: f64,
    pub hp_bonus_special_gu: f64,
    pub hp_penalty_c3: f64,
    pub hp_penalty_all_c_a: f64,
    pub hp_penalty_all_c_b: f64,
    /// Special hairpins (closing pair included), with their total loop free energy.
    pub special_hairpins: Vec<(Vec<Base>, f64)>,
    hairpin_init: [f64; 10],
    hairpin_extrap: f64,
    bulge_init: [f64; 7],
    bulge_extrap: f64,
    pub c_bulge_bonus: f64,
    internal_init: [f64; 7],
    internal_extrap: f64,
    /// Initiation for loop sizes 0..=30, precomputed from the functions below so the
    /// recursions avoid a `log` call per loop; entry-for-entry identical to the formula.
    hairpin_init_cache: [f64; INIT_CACHE],
    bulge_init_cache: [f64; INIT_CACHE],
    internal_init_cache: [f64; INIT_CACHE],
    pub internal_asym: f64,
    /// AU/GU closure term for generic internal loops (0 for CG/GC).
    pub internal_closure: [f64; 6],
    /// First-mismatch terms, indexed `[pair seen from the loop][3' neighbour of its 5' base][5' neighbour of its 3' base]`.
    pub mismatch_1xn: [[[f64; 4]; 4]; 6],
    pub mismatch_2x3: [[[f64; 4]; 4]; 6],
    pub mismatch_other: [[[f64; 4]; 4]; 6],
    pub dangle3: [[f64; 4]; 6],
    pub dangle5: [[f64; 4]; 6],
    /// Indexed as `[outer_pair][inner_pair][x][y]` (key `AXB/CYD`).
    pub int11: [[[[f64; 4]; 4]; 6]; 6],
    /// Indexed as `[outer_pair][inner_pair][z][x][y]` (key `AXB/CYZD`).
    pub int21: [[[[[f64; 4]; 4]; 4]; 6]; 6],
    /// Indexed as `[outer_pair][inner_pair][x*4 + w][y*4 + z]` (key `AXYB/CWZD`).
    pub int22: Box<[[[[f64; 16]; 16]; 6]; 6]>,
    pub ml_a: f64,
    pub ml_b: f64,
    pub ml_c: f64,
    #[cfg(test)]
    pub intermol_init: f64,
}

/// Loop sizes with a precomputed initiation term.
const INIT_CACHE: usize = 31;

#[inline]
fn scale(dg37: f64, dh: f64, t_k: f64) -> f64 {
    if !dg37.is_finite() || dg37 >= INF_ENERGY * 0.5 {
        return INF_ENERGY;
    }
    if (t_k - T_REF_K).abs() == 0.0 {
        return dg37;
    }
    dh - (t_k / T_REF_K) * (dh - dg37)
}

fn base(c: char) -> Base {
    Base::from_char(c).unwrap_or_else(|| panic!("invalid base {c:?} in parameter key"))
}

fn pair_of(b5: char, b3: char) -> Pair {
    Pair::from_bases(base(b5), base(b3))
        .unwrap_or_else(|| panic!("non-canonical pair {b5}{b3} in parameter key"))
}

/// Split a duplex key `TOP/BOTTOM` into its two strands as char vectors.
fn strands(key: &str, top_len: usize, bot_len: usize) -> (Vec<char>, Vec<char>) {
    let (t, b) = key.split_once('/').unwrap_or_else(|| panic!("bad duplex key {key:?}"));
    let t: Vec<char> = t.chars().collect();
    let b: Vec<char> = b.chars().collect();
    assert!(t.len() == top_len && b.len() == bot_len, "bad duplex key {key:?}");
    (t, b)
}

fn is_purine(b: Base) -> bool {
    matches!(b, Base::A | Base::G)
}

impl Params {
    /// Hairpin initiation for `m >= 3` unpaired nucleotides (NNDB: extrapolated beyond 9).
    #[inline]
    pub fn hairpin_init(&self, m: usize) -> f64 {
        if m < INIT_CACHE {
            self.hairpin_init_cache[m]
        } else {
            self.hairpin_init_formula(m)
        }
    }

    /// Bulge initiation for `n >= 1` unpaired nucleotides (NNDB: extrapolated beyond 6).
    #[inline]
    pub fn bulge_init(&self, n: usize) -> f64 {
        if n < INIT_CACHE {
            self.bulge_init_cache[n]
        } else {
            self.bulge_init_formula(n)
        }
    }

    /// Generic internal loop initiation for `n >= 4` unpaired nucleotides (extrapolated beyond 6).
    #[inline]
    pub fn internal_init(&self, n: usize) -> f64 {
        debug_assert!(n >= 4);
        if n < INIT_CACHE {
            self.internal_init_cache[n]
        } else {
            self.internal_init_formula(n)
        }
    }

    fn hairpin_init_formula(&self, m: usize) -> f64 {
        if m <= 9 {
            self.hairpin_init[m]
        } else {
            self.hairpin_init[9] + self.hairpin_extrap * libm::log((m as f64) / 9.0)
        }
    }

    fn bulge_init_formula(&self, n: usize) -> f64 {
        if n <= 6 {
            self.bulge_init[n]
        } else {
            self.bulge_init[6] + self.bulge_extrap * libm::log((n as f64) / 6.0)
        }
    }

    fn internal_init_formula(&self, n: usize) -> f64 {
        if n <= 6 {
            self.internal_init[n]
        } else {
            self.internal_init[6] + self.internal_extrap * libm::log((n as f64) / 6.0)
        }
    }

    /// Load the Turner 2004 tables from `src/tables/` and scale them to `temperature_k` (kelvin).
    pub fn at_temperature(temperature_k: f64) -> Self {
        let t = temperature_k;
        let rt = R_KCAL_MOL_K * t;
        let inf3 = [[[INF_ENERGY; 4]; 4]; 6];

        // ---- helix.tsv: stacks, helix-end penalty, bimolecular initiation
        let mut tab = Table::parse("helix.tsv", include_str!("tables/helix.tsv"));
        let mut stack = inf3;
        for (k, dg, dh) in tab.take_prefixed("stack ") {
            let (top, bot) = strands(&k, 2, 2);
            let v = scale(dg, dh, t);
            // 5'WX/3'ZY: pair W-Z followed by X-Y; rotated by 180 degrees it is 5'YZ/3'XW.
            stack[pair_of(top[0], bot[0]).idx()][base(top[1]).idx()][base(bot[1]).idx()] = v;
            stack[pair_of(bot[1], top[1]).idx()][base(bot[0]).idx()][base(top[0]).idx()] = v;
        }
        let end_pen = tab.take_at("end_penalty AU_GU", t);
        #[cfg(test)]
        let intermol_init = tab.take_at("intermolecular_init", t);
        #[cfg(not(test))]
        let _ = tab.take("intermolecular_init");
        tab.finish();
        for p in [Pair::Au, Pair::Cg, Pair::Gc, Pair::Gu, Pair::Ua, Pair::Ug] {
            for (b5, b3) in [(0, 3), (1, 2), (2, 1), (2, 3), (3, 0), (3, 2)] {
                assert!(stack[p.idx()][b5][b3] < INF_ENERGY, "helix.tsv: missing stack for {p:?}");
            }
        }
        let mut helix_end = [0.0; 6];
        let mut internal_closure = [0.0; 6];

        // ---- dangles.tsv
        let mut tab = Table::parse("dangles.tsv", include_str!("tables/dangles.tsv"));
        let mut dangle3 = [[INF_ENERGY; 4]; 6];
        let mut dangle5 = [[INF_ENERGY; 4]; 6];
        for (side, target) in [("dangle3 ", &mut dangle3), ("dangle5 ", &mut dangle5)] {
            let rows = tab.take_prefixed(side);
            assert_eq!(rows.len(), 24, "dangles.tsv: {side}rows");
            for (k, dg, dh) in rows {
                let c: Vec<char> = k.chars().collect();
                assert!(c.len() == 4 && c[2] == ' ', "dangles.tsv: bad key {k:?}");
                target[pair_of(c[0], c[1]).idx()][base(c[3]).idx()] = scale(dg, dh, t);
            }
        }
        tab.finish();

        // ---- terminal_mismatch.tsv
        let mut tab = Table::parse("terminal_mismatch.tsv", include_str!("tables/terminal_mismatch.tsv"));
        let mut terminal_mismatch = inf3;
        let rows = tab.take_prefixed("tm ");
        assert_eq!(rows.len(), 96, "terminal_mismatch.tsv rows");
        for (k, dg, dh) in rows {
            let c: Vec<char> = k.chars().collect();
            assert!(c.len() == 6 && c[2] == ' ' && c[4] == ' ', "terminal_mismatch.tsv: bad key {k:?}");
            terminal_mismatch[pair_of(c[0], c[1]).idx()][base(c[3]).idx()][base(c[5]).idx()] =
                scale(dg, dh, t);
        }
        tab.finish();

        // ---- hairpin.tsv
        let mut tab = Table::parse("hairpin.tsv", include_str!("tables/hairpin.tsv"));
        let mut hairpin_init = [INF_ENERGY; 10];
        for (n, v) in hairpin_init.iter_mut().enumerate().skip(3) {
            *v = tab.take_at(&format!("init {n}"), t);
        }
        let (factor, factor_dh) = tab.take("extrapolation_rt_factor");
        assert_eq!(factor_dh, 0.0, "hairpin extrapolation is entropic (dH column must be 0)");
        let hairpin_extrap = factor * rt;
        let hp_bonus_uu_ga = tab.take_at("bonus_uu_ga_first_mismatch", t);
        let hp_bonus_gg = tab.take_at("bonus_gg_first_mismatch", t);
        let hp_bonus_special_gu = tab.take_at("bonus_special_gu_closure", t);
        let hp_penalty_c3 = tab.take_at("penalty_c3_loop", t);
        let hp_penalty_all_c_a = tab.take_at("penalty_all_c_slope_a", t);
        let hp_penalty_all_c_b = tab.take_at("penalty_all_c_intercept_b", t);
        let mut special_hairpins = Vec::new();
        for (k, dg, dh) in tab.take_prefixed("special ") {
            let s: Vec<Base> = k.chars().map(|c| base(c.to_ascii_uppercase())).collect();
            assert!(matches!(s.len(), 5 | 6 | 8), "hairpin.tsv: special loop {k:?} must have 3, 4 or 6 unpaired");
            assert!(Pair::from_bases(s[0], s[s.len() - 1]).is_some(), "hairpin.tsv: {k:?} closing pair");
            special_hairpins.push((s, scale(dg, dh, t)));
        }
        assert_eq!(special_hairpins.len(), 22, "hairpin.tsv special loops");
        tab.finish();

        // ---- bulge.tsv
        let mut tab = Table::parse("bulge.tsv", include_str!("tables/bulge.tsv"));
        let mut bulge_init = [INF_ENERGY; 7];
        for (n, v) in bulge_init.iter_mut().enumerate().skip(1) {
            *v = tab.take_at(&format!("init {n}"), t);
        }
        let (factor, factor_dh) = tab.take("extrapolation_rt_factor");
        assert_eq!(factor_dh, 0.0, "bulge extrapolation is entropic (dH column must be 0)");
        let bulge_extrap = factor * rt;
        let c_bulge_bonus = tab.take_at("bonus_special_c_bulge", t);
        tab.finish();

        // ---- internal.tsv (generic internal loops)
        let mut tab = Table::parse("internal.tsv", include_str!("tables/internal.tsv"));
        let mut internal_init = [INF_ENERGY; 7];
        for (n, v) in internal_init.iter_mut().enumerate().skip(4) {
            *v = tab.take_at(&format!("init {n}"), t);
        }
        let (coef, coef_dh) = tab.take("extrapolation_coefficient");
        assert_eq!(coef_dh, 0.0, "internal extrapolation is entropic (dH column must be 0)");
        let internal_extrap = scale(coef, coef_dh, t);
        let internal_asym = tab.take_at("asymmetry_per_nt", t);
        let closure = tab.take_at("closure_au_gu", t);
        let mm_1xn = tab.take_at("mismatch_1xn", t);
        let m23_ra_yg = tab.take_at("mismatch_2x3 RA/YG", t);
        let m23_ya_rg = tab.take_at("mismatch_2x3 YA/RG", t);
        let m23_rg_ya = tab.take_at("mismatch_2x3 RG/YA", t);
        let m23_yg_ra = tab.take_at("mismatch_2x3 YG/RA", t);
        let m23_gg = tab.take_at("mismatch_2x3 GG", t);
        let m23_uu = tab.take_at("mismatch_2x3 UU", t);
        let mo_ag = tab.take_at("mismatch_other AG", t);
        let mo_ga = tab.take_at("mismatch_other GA", t);
        let mo_gg = tab.take_at("mismatch_other GG", t);
        let mo_uu = tab.take_at("mismatch_other UU", t);
        tab.finish();

        let mut mismatch_1xn = inf3;
        let mut mismatch_2x3 = inf3;
        let mut mismatch_other = inf3;
        for p in [Pair::Au, Pair::Cg, Pair::Gc, Pair::Gu, Pair::Ua, Pair::Ug] {
            let (b5, _) = match p {
                Pair::Au => (Base::A, Base::U),
                Pair::Cg => (Base::C, Base::G),
                Pair::Gc => (Base::G, Base::C),
                Pair::Gu => (Base::G, Base::U),
                Pair::Ua => (Base::U, Base::A),
                Pair::Ug => (Base::U, Base::G),
            };
            let au_gu = !matches!(p, Pair::Cg | Pair::Gc);
            helix_end[p.idx()] = if au_gu { end_pen } else { 0.0 };
            internal_closure[p.idx()] = if au_gu { closure } else { 0.0 };
            for x in [Base::A, Base::C, Base::G, Base::U] {
                for y in [Base::A, Base::C, Base::G, Base::U] {
                    mismatch_1xn[p.idx()][x.idx()][y.idx()] = mm_1xn;
                    let v23 = match (x, y) {
                        (Base::A, Base::G) => if is_purine(b5) { m23_ra_yg } else { m23_ya_rg },
                        (Base::G, Base::A) => if is_purine(b5) { m23_rg_ya } else { m23_yg_ra },
                        (Base::G, Base::G) => m23_gg,
                        (Base::U, Base::U) => m23_uu,
                        _ => 0.0,
                    };
                    mismatch_2x3[p.idx()][x.idx()][y.idx()] = v23;
                    let vo = match (x, y) {
                        (Base::A, Base::G) => mo_ag,
                        (Base::G, Base::A) => mo_ga,
                        (Base::G, Base::G) => mo_gg,
                        (Base::U, Base::U) => mo_uu,
                        _ => 0.0,
                    };
                    mismatch_other[p.idx()][x.idx()][y.idx()] = vo;
                }
            }
        }

        // ---- int11.tsv: key AXB/CYD
        let mut tab = Table::parse("int11.tsv", include_str!("tables/int11.tsv"));
        let mut int11 = [[[[INF_ENERGY; 4]; 4]; 6]; 6];
        let rows = tab.take_prefixed("");
        assert_eq!(rows.len(), 36 * 16, "int11.tsv rows");
        for (k, dg, dh) in rows {
            let (tp, bt) = strands(&k, 3, 3);
            int11[pair_of(tp[0], bt[0]).idx()][pair_of(tp[2], bt[2]).idx()][base(tp[1]).idx()]
                [base(bt[1]).idx()] = scale(dg, dh, t);
        }
        tab.finish();

        // ---- int21.tsv: key AXB/CYZD
        let mut tab = Table::parse("int21.tsv", include_str!("tables/int21.tsv"));
        let mut int21 = [[[[[INF_ENERGY; 4]; 4]; 4]; 6]; 6];
        let rows = tab.take_prefixed("");
        assert_eq!(rows.len(), 36 * 64, "int21.tsv rows");
        for (k, dg, dh) in rows {
            let (tp, bt) = strands(&k, 3, 4);
            int21[pair_of(tp[0], bt[0]).idx()][pair_of(tp[2], bt[3]).idx()][base(bt[2]).idx()]
                [base(tp[1]).idx()][base(bt[1]).idx()] = scale(dg, dh, t);
        }
        tab.finish();

        // ---- int22.tsv: key AXYB/CWZD
        let mut tab = Table::parse("int22.tsv", include_str!("tables/int22.tsv"));
        let mut int22 = Box::new([[[[INF_ENERGY; 16]; 16]; 6]; 6]);
        let rows = tab.take_prefixed("");
        assert_eq!(rows.len(), 36 * 256, "int22.tsv rows");
        for (k, dg, dh) in rows {
            let (tp, bt) = strands(&k, 4, 4);
            let row = base(tp[1]).idx() * 4 + base(bt[1]).idx();
            let col = base(tp[2]).idx() * 4 + base(bt[2]).idx();
            int22[pair_of(tp[0], bt[0]).idx()][pair_of(tp[3], bt[3]).idx()][row][col] =
                scale(dg, dh, t);
        }
        tab.finish();

        // ---- multibranch.tsv
        let mut tab = Table::parse("multibranch.tsv", include_str!("tables/multibranch.tsv"));
        let ml_a = tab.take_at("a_initiation", t);
        let ml_b = tab.take_at("b_per_unpaired", t);
        let ml_c = tab.take_at("c_per_helix", t);
        tab.finish();

        let mut out = Self {
            rt,
            stack,
            helix_end,
            terminal_mismatch,
            hp_bonus_uu_ga,
            hp_bonus_gg,
            hp_bonus_special_gu,
            hp_penalty_c3,
            hp_penalty_all_c_a,
            hp_penalty_all_c_b,
            special_hairpins,
            hairpin_init,
            hairpin_extrap,
            bulge_init,
            bulge_extrap,
            c_bulge_bonus,
            internal_init,
            internal_extrap,
            hairpin_init_cache: [INF_ENERGY; INIT_CACHE],
            bulge_init_cache: [INF_ENERGY; INIT_CACHE],
            internal_init_cache: [INF_ENERGY; INIT_CACHE],
            internal_asym,
            internal_closure,
            mismatch_1xn,
            mismatch_2x3,
            mismatch_other,
            dangle3,
            dangle5,
            int11,
            int21,
            int22,
            ml_a,
            ml_b,
            ml_c,
            #[cfg(test)]
            intermol_init,
        };
        for n in 0..INIT_CACHE {
            if n >= 3 {
                out.hairpin_init_cache[n] = out.hairpin_init_formula(n);
            }
            if n >= 1 {
                out.bulge_init_cache[n] = out.bulge_init_formula(n);
            }
            if n >= 4 {
                out.internal_init_cache[n] = out.internal_init_formula(n);
            }
        }
        out
    }
}

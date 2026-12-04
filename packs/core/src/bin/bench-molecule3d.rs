#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail, out};
use bench_scene::{Mesh, Rgb, Scene, cylinder, sphere};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, VecDeque};

// ============================================================================
// Deterministic PRNG (Xorshift64)
// ============================================================================

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        let s = seed ^ 0x9E37_79B9_7F4A_7C15;
        Self { state: if s == 0 { 0xA076_1D64_78BD_642F } else { s } }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    /// Uniform in [0, 1)
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / ((1u64 << 53) as f64))
    }

    /// Uniform in [-1, 1)
    fn next_signed(&mut self) -> f64 {
        self.next_f64() * 2.0 - 1.0
    }
}

// ============================================================================
// 3D Vector Math Helpers
// ============================================================================

#[inline]
fn vadd(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
fn vsub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn vscale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
fn vdot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn vcross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn vnorm(a: [f64; 3]) -> f64 {
    vdot(a, a).sqrt()
}

#[inline]
fn vunit(a: [f64; 3]) -> [f64; 3] {
    let n = vnorm(a);
    if n > 1e-12 {
        [a[0] / n, a[1] / n, a[2] / n]
    } else {
        [1.0, 0.0, 0.0]
    }
}

fn ortho_basis(u: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let u = vunit(u);
    let helper = if u[0].abs() < 0.85 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let v = vunit(vcross(u, helper));
    let w = vcross(u, v);
    (v, w)
}

// ============================================================================
// Molecular Graph & SMILES Parser
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hyb {
    S,
    Sp,
    Sp2,
    Sp3,
}

#[derive(Clone, Debug)]
struct Atom {
    symbol: String,
    atomic_num: u8,
    aromatic: bool,
    charge: i8,
    explicit_h: Option<u8>,
    hyb: Hyb,
}

#[derive(Clone, Debug)]
struct Bond {
    i: usize,
    j: usize,
    order: f64, // 1.0, 1.5, 2.0, 3.0
    in_ring: bool,
}

#[derive(Clone, Debug)]
struct Molecule {
    atoms: Vec<Atom>,
    bonds: Vec<Bond>,
    adj: Vec<Vec<(usize, usize)>>, // atom -> Vec<(neighbor, bond_idx)>
    rings: Vec<Vec<usize>>,        // small rings (3..=7)
}

fn atomic_number(sym: &str) -> u8 {
    match sym {
        "H" => 1,
        "He" => 2,
        "Li" => 3,
        "Be" => 4,
        "B" => 5,
        "C" => 6,
        "N" => 7,
        "O" => 8,
        "F" => 9,
        "Ne" => 10,
        "Na" => 11,
        "Mg" => 12,
        "Al" => 13,
        "Si" => 14,
        "P" => 15,
        "S" => 16,
        "Cl" => 17,
        "Ar" => 18,
        "K" => 19,
        "Ca" => 20,
        "Fe" => 26,
        "Cu" => 29,
        "Zn" => 30,
        "As" => 33,
        "Se" => 34,
        "Br" => 35,
        "I" => 53,
        _ => 6,
    }
}

fn cpk_color(sym: &str) -> Rgb {
    match sym {
        "H" => [235, 235, 235],
        "C" => [70, 72, 76],
        "N" => [48, 80, 248],
        "O" => [230, 30, 30],
        "S" => [225, 200, 40],
        "P" => [255, 128, 0],
        "F" => [80, 200, 80],
        "Cl" => [40, 190, 40],
        "Br" => [150, 35, 30],
        "I" => [120, 20, 160],
        "B" => [255, 170, 170],
        "Si" => [200, 170, 130],
        _ => [200, 120, 200],
    }
}

fn sphere_radius(sym: &str) -> f32 {
    if sym == "H" { 0.24 } else { 0.38 }
}

fn parse_bracket_atom(bytes: &[u8], pos: &mut usize) -> Result<Atom, String> {
    // Current byte is '['
    *pos += 1;
    let len = bytes.len();
    // Optional isotope
    while *pos < len && bytes[*pos].is_ascii_digit() {
        *pos += 1;
    }
    if *pos >= len {
        return Err("unclosed '[' in SMILES".into());
    }
    // Element symbol
    let first = bytes[*pos] as char;
    let (symbol, aromatic) = if first == '*' {
        *pos += 1;
        ("C".to_string(), false)
    } else if first.is_ascii_uppercase() {
        *pos += 1;
        let mut s = String::new();
        s.push(first);
        if *pos < len && (bytes[*pos] as char).is_ascii_lowercase() {
            let second = bytes[*pos] as char;
            // Check valid two-letter element (don't swallow 'h' if not valid, though bracket H is uppercase)
            let cand = format!("{first}{second}");
            if matches!(
                cand.as_str(),
                "He" | "Li" | "Be" | "Ne" | "Na" | "Mg" | "Al" | "Si" | "Cl" | "Ar" | "Ca"
                    | "Sc" | "Ti" | "Cr" | "Mn" | "Fe" | "Co" | "Ni" | "Cu" | "Zn" | "Ga" | "Ge"
                    | "As" | "Se" | "Br" | "Kr" | "Rb" | "Sr" | "Ag" | "Cd" | "In" | "Sn" | "Sb"
                    | "Te" | "Xe" | "Cs" | "Ba" | "Pt" | "Au" | "Hg" | "Tl" | "Pb" | "Bi"
            ) {
                s.push(second);
                *pos += 1;
            }
        }
        (s, false)
    } else if first.is_ascii_lowercase() {
        *pos += 1;
        let mut s = String::new();
        s.push(first.to_ascii_uppercase());
        if *pos < len && (bytes[*pos] as char).is_ascii_lowercase() {
            let second = bytes[*pos] as char;
            let cand = format!("{}{second}", first.to_ascii_uppercase());
            if matches!(cand.as_str(), "Se" | "As" | "Te") {
                s.push(second);
                *pos += 1;
            }
        }
        (s, true)
    } else {
        return Err(format!("unexpected character '{first}' inside bracket atom"));
    };

    // Optional chirality '@' or '@@' (or @TH1, etc.)
    while *pos < len && bytes[*pos] == b'@' {
        *pos += 1;
    }

    // Optional explicit H count
    let mut explicit_h: u8 = 0;
    if *pos < len && bytes[*pos] == b'H' {
        *pos += 1;
        if *pos < len && bytes[*pos].is_ascii_digit() {
            let mut val: u8 = 0;
            while *pos < len && bytes[*pos].is_ascii_digit() {
                val = val.saturating_mul(10).saturating_add(bytes[*pos] - b'0');
                *pos += 1;
            }
            explicit_h = val;
        } else {
            explicit_h = 1;
        }
    }

    // Optional formal charge
    let mut charge: i8 = 0;
    if *pos < len && (bytes[*pos] == b'+' || bytes[*pos] == b'-') {
        let sign: i8 = if bytes[*pos] == b'+' { 1 } else { -1 };
        let ch = bytes[*pos];
        *pos += 1;
        if *pos < len && bytes[*pos].is_ascii_digit() {
            let mut mag: i8 = 0;
            while *pos < len && bytes[*pos].is_ascii_digit() {
                mag = mag.saturating_mul(10).saturating_add((bytes[*pos] - b'0') as i8);
                *pos += 1;
            }
            charge = sign.saturating_mul(mag);
        } else {
            let mut count: i8 = 1;
            while *pos < len && bytes[*pos] == ch {
                count = count.saturating_add(1);
                *pos += 1;
            }
            charge = sign.saturating_mul(count);
        }
    }

    // Optional atom class ':digits'
    if *pos < len && bytes[*pos] == b':' {
        *pos += 1;
        while *pos < len && bytes[*pos].is_ascii_digit() {
            *pos += 1;
        }
    }

    if *pos >= len || bytes[*pos] != b']' {
        return Err("expected ']' to close bracket atom".into());
    }
    *pos += 1;

    let atomic_num = atomic_number(&symbol);
    Ok(Atom {
        symbol,
        atomic_num,
        aromatic,
        charge,
        explicit_h: Some(explicit_h),
        hyb: Hyb::Sp3,
    })
}

fn parse_smiles(smi: &str) -> Result<Molecule, String> {
    let bytes = smi.as_bytes();
    let len = bytes.len();
    if len == 0 {
        return Err("empty SMILES".into());
    }

    let mut atoms: Vec<Atom> = Vec::new();
    let mut bonds: Vec<Bond> = Vec::new();
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut prev: Option<usize> = None;
    let mut pending_bond: Option<f64> = None;
    let mut ring_open: Vec<Option<(usize, Option<f64>)>> = vec![None; 100];

    let mut pos = 0;
    while pos < len {
        let b = bytes[pos];
        match b {
            b'(' => {
                if pending_bond.is_some() {
                    return Err("bond symbol directly before '('".into());
                }
                stack.push(prev);
                pos += 1;
            }
            b')' => {
                prev = stack.pop().ok_or_else(|| "unmatched ')' in SMILES".to_string())?;
                pending_bond = None;
                pos += 1;
            }
            b'.' => {
                prev = None;
                pending_bond = None;
                pos += 1;
            }
            b'-' | b'/' | b'\\' => {
                pending_bond = Some(1.0);
                pos += 1;
            }
            b'=' => {
                pending_bond = Some(2.0);
                pos += 1;
            }
            b'#' => {
                pending_bond = Some(3.0);
                pos += 1;
            }
            b'$' => {
                pending_bond = Some(4.0);
                pos += 1;
            }
            b':' => {
                pending_bond = Some(1.5);
                pos += 1;
            }
            b'0'..=b'9' | b'%' => {
                let rnum: usize = if b == b'%' {
                    if pos + 2 >= len
                        || !bytes[pos + 1].is_ascii_digit()
                        || !bytes[pos + 2].is_ascii_digit()
                    {
                        return Err("invalid %NN ring closure".into());
                    }
                    let v = ((bytes[pos + 1] - b'0') * 10 + (bytes[pos + 2] - b'0')) as usize;
                    pos += 3;
                    v
                } else {
                    let v = (b - b'0') as usize;
                    pos += 1;
                    v
                };
                let cur = prev.ok_or_else(|| "ring closure with no preceding atom".to_string())?;
                if let Some((open_atom, open_bo)) = ring_open[rnum].take() {
                    if open_atom == cur {
                        return Err("self-loop ring closure".into());
                    }
                    let order = match (open_bo, pending_bond.take()) {
                        (Some(o1), Some(o2)) if (o1 - o2).abs() > 1e-6 => {
                            return Err("conflicting bond orders on ring closure".into());
                        }
                        (Some(o), _) | (_, Some(o)) => o,
                        (None, None) => {
                            if atoms[open_atom].aromatic && atoms[cur].aromatic {
                                1.5
                            } else {
                                1.0
                            }
                        }
                    };
                    bonds.push(Bond { i: open_atom, j: cur, order, in_ring: false });
                } else {
                    ring_open[rnum] = Some((cur, pending_bond.take()));
                }
            }
            b'[' => {
                let atom = parse_bracket_atom(bytes, &mut pos)?;
                let idx = atoms.len();
                atoms.push(atom);
                if let Some(p) = prev {
                    let order = pending_bond.take().unwrap_or_else(|| {
                        if atoms[p].aromatic && atoms[idx].aromatic { 1.5 } else { 1.0 }
                    });
                    bonds.push(Bond { i: p, j: idx, order, in_ring: false });
                } else {
                    pending_bond = None;
                }
                prev = Some(idx);
            }
            _ => {
                // Organic subset unbracketed atom
                let (sym, aromatic) = if pos + 1 < len && b == b'C' && bytes[pos + 1] == b'l' {
                    pos += 2;
                    ("Cl", false)
                } else if pos + 1 < len && b == b'B' && bytes[pos + 1] == b'r' {
                    pos += 2;
                    ("Br", false)
                } else {
                    pos += 1;
                    match b {
                        b'B' => ("B", false),
                        b'C' => ("C", false),
                        b'N' => ("N", false),
                        b'O' => ("O", false),
                        b'P' => ("P", false),
                        b'S' => ("S", false),
                        b'F' => ("F", false),
                        b'I' => ("I", false),
                        b'b' => ("B", true),
                        b'c' => ("C", true),
                        b'n' => ("N", true),
                        b'o' => ("O", true),
                        b'p' => ("P", true),
                        b's' => ("S", true),
                        _ => {
                            return Err(format!(
                                "unexpected token '{}' at position {}",
                                b as char,
                                pos - 1
                            ));
                        }
                    }
                };
                let idx = atoms.len();
                atoms.push(Atom {
                    symbol: sym.to_string(),
                    atomic_num: atomic_number(sym),
                    aromatic,
                    charge: 0,
                    explicit_h: None,
                    hyb: Hyb::Sp3,
                });
                if let Some(p) = prev {
                    let order = pending_bond.take().unwrap_or_else(|| {
                        if atoms[p].aromatic && atoms[idx].aromatic { 1.5 } else { 1.0 }
                    });
                    bonds.push(Bond { i: p, j: idx, order, in_ring: false });
                } else {
                    pending_bond = None;
                }
                prev = Some(idx);
            }
        }
    }

    if !stack.is_empty() {
        return Err("unclosed '(' in SMILES".into());
    }
    if ring_open.iter().any(Option::is_some) {
        return Err("unclosed ring closure in SMILES".into());
    }
    if atoms.is_empty() {
        return Err("no atoms parsed from SMILES".into());
    }

    let mut mol = Molecule {
        adj: vec![Vec::new(); atoms.len()],
        atoms,
        bonds,
        rings: Vec::new(),
    };
    mol.rebuild_adj();
    mol.detect_rings_and_fix_aromatic_bridges();
    mol.add_explicit_hydrogens();
    mol.assign_hybridization();
    Ok(mol)
}

impl Molecule {
    fn rebuild_adj(&mut self) {
        self.adj = vec![Vec::new(); self.atoms.len()];
        for (bi, b) in self.bonds.iter().enumerate() {
            self.adj[b.i].push((b.j, bi));
            self.adj[b.j].push((b.i, bi));
        }
    }

    fn detect_rings_and_fix_aromatic_bridges(&mut self) {
        let n = self.atoms.len();
        let mut seen_rings: BTreeSet<Vec<usize>> = BTreeSet::new();
        let mut rings: Vec<Vec<usize>> = Vec::new();

        for bi in 0..self.bonds.len() {
            let u = self.bonds[bi].i;
            let v = self.bonds[bi].j;
            // Shortest path from u to v avoiding bond bi
            let mut parent = vec![usize::MAX; n];
            let mut dist = vec![usize::MAX; n];
            let mut q = VecDeque::new();
            dist[u] = 0;
            q.push_back(u);
            while let Some(x) = q.pop_front() {
                if x == v {
                    break;
                }
                if dist[x] >= 6 {
                    continue;
                }
                for &(y, e) in &self.adj[x] {
                    if e == bi {
                        continue;
                    }
                    if dist[y] == usize::MAX {
                        dist[y] = dist[x] + 1;
                        parent[y] = x;
                        q.push_back(y);
                    }
                }
            }
            if dist[v] != usize::MAX && dist[v] + 1 <= 7 {
                self.bonds[bi].in_ring = true;
                let mut cycle = Vec::new();
                let mut cur = v;
                while cur != usize::MAX {
                    cycle.push(cur);
                    cur = parent[cur];
                }
                // Canonical key for deduplication
                let mut key = cycle.clone();
                key.sort_unstable();
                if seen_rings.insert(key) {
                    rings.push(cycle);
                }
            }
        }

        // If an implicit aromatic bond (1.5) is NOT in any ring (e.g. biphenyl bridge), it's single (1.0).
        for b in &mut self.bonds {
            if (b.order - 1.5).abs() < 1e-6 && !b.in_ring {
                b.order = 1.0;
            }
        }
        self.rings = rings;
    }

    fn add_explicit_hydrogens(&mut self) {
        let n_heavy = self.atoms.len();
        let mut to_add: Vec<(usize, u8)> = Vec::new();

        for i in 0..n_heavy {
            let h_count = if let Some(eh) = self.atoms[i].explicit_h {
                eh
            } else {
                let mut bo_sum = 0.0_f64;
                for &(_, bi) in &self.adj[i] {
                    bo_sum += self.bonds[bi].order;
                }
                let bo_used = bo_sum.ceil() as i32;
                let valences: &[i32] = match self.atoms[i].symbol.as_str() {
                    "B" => &[3],
                    "C" => &[4],
                    "N" => {
                        if self.atoms[i].aromatic { &[3] } else { &[3, 5] }
                    }
                    "O" => &[2],
                    "P" => &[3, 5],
                    "S" => {
                        if self.atoms[i].aromatic { &[2] } else { &[2, 4, 6] }
                    }
                    "F" | "Cl" | "Br" | "I" => &[1],
                    _ => &[0],
                };
                let mut target = 0;
                for &v in valences {
                    if v >= bo_used {
                        target = v;
                        break;
                    }
                }
                (target - bo_used).max(0) as u8
            };
            if h_count > 0 {
                to_add.push((i, h_count));
            }
        }

        for (parent, count) in to_add {
            for _ in 0..count {
                let h_idx = self.atoms.len();
                self.atoms.push(Atom {
                    symbol: "H".to_string(),
                    atomic_num: 1,
                    aromatic: false,
                    charge: 0,
                    explicit_h: Some(0),
                    hyb: Hyb::S,
                });
                self.bonds.push(Bond { i: parent, j: h_idx, order: 1.0, in_ring: false });
            }
        }
        self.rebuild_adj();
    }

    fn assign_hybridization(&mut self) {
        let n = self.atoms.len();
        for i in 0..n {
            if self.atoms[i].atomic_num == 1 {
                self.atoms[i].hyb = Hyb::S;
                continue;
            }
            let mut n_double = 0;
            let mut n_triple = 0;
            for &(_, bi) in &self.adj[i] {
                let o = self.bonds[bi].order;
                if o >= 2.5 {
                    n_triple += 1;
                } else if o >= 1.75 {
                    n_double += 1;
                }
            }
            if n_triple >= 1 || n_double >= 2 {
                self.atoms[i].hyb = Hyb::Sp;
            } else if self.atoms[i].aromatic || n_double == 1 {
                self.atoms[i].hyb = Hyb::Sp2;
            } else {
                self.atoms[i].hyb = Hyb::Sp3;
            }
        }
        // Amide/aniline-like N bonded to Sp2/aromatic C adopts Sp2 geometry
        let hybs: Vec<Hyb> = self.atoms.iter().map(|a| a.hyb).collect();
        for i in 0..n {
            if self.atoms[i].atomic_num == 7 && hybs[i] == Hyb::Sp3 && self.atoms[i].charge == 0 {
                let adj_sp2_c = self.adj[i]
                    .iter()
                    .any(|&(nb, _)| self.atoms[nb].atomic_num == 6 && hybs[nb] == Hyb::Sp2);
                if adj_sp2_c {
                    self.atoms[i].hyb = Hyb::Sp2;
                }
            }
        }
    }
}

// ============================================================================
// Force Field Parameters (MMFF94 / UFF)
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum ForceFieldKind {
    Mmff,
    Uff,
}

fn cov_radius(z: u8, hyb: Hyb, aromatic: bool) -> f64 {
    match z {
        1 => 0.33,
        5 => 0.84,
        6 => {
            if aromatic {
                0.697
            } else {
                match hyb {
                    Hyb::Sp => 0.680,
                    Hyb::Sp2 => 0.732,
                    _ => 0.763,
                }
            }
        }
        7 => {
            if aromatic {
                0.665
            } else {
                match hyb {
                    Hyb::Sp => 0.630,
                    Hyb::Sp2 => 0.675,
                    _ => 0.720,
                }
            }
        }
        8 => {
            if aromatic {
                0.650
            } else if hyb == Hyb::Sp2 {
                0.610
            } else {
                0.660
            }
        }
        9 => 0.620,
        14 => 1.110,
        15 => if hyb == Hyb::Sp2 { 1.020 } else { 1.070 },
        16 => if aromatic { 1.000 } else if hyb == Hyb::Sp2 { 0.970 } else { 1.040 },
        17 => 0.990,
        35 => 1.140,
        53 => 1.330,
        _ => 1.100,
    }
}

fn bond_params(a: &Atom, b: &Atom, order: f64, ff: ForceFieldKind) -> (f64, f64) {
    // Returns (r0 in Angstrom, k_b in kcal/(mol*A^2))
    let (mut z1, mut h1, mut ar1) = (a.atomic_num, a.hyb, a.aromatic);
    let (mut z2, mut h2, mut ar2) = (b.atomic_num, b.hyb, b.aromatic);
    if z1 > z2 {
        std::mem::swap(&mut z1, &mut z2);
        std::mem::swap(&mut h1, &mut h2);
        std::mem::swap(&mut ar1, &mut ar2);
    }

    let r0 = match (z1, z2) {
        (1, 6) => match h2 {
            Hyb::Sp => 1.063,
            Hyb::Sp2 => 1.084,
            _ => 1.093,
        },
        (1, 7) => 1.012,
        (1, 8) => 0.968,
        (1, 16) => 1.336,
        (6, 6) => {
            if order >= 2.5 {
                1.204
            } else if order >= 1.75 {
                1.338
            } else if (order - 1.5).abs() < 1e-6 || (ar1 && ar2 && order > 1.2) {
                match ff {
                    ForceFieldKind::Mmff => 1.394,
                    ForceFieldKind::Uff => 1.390,
                }
            } else if h1 == Hyb::Sp2 && h2 == Hyb::Sp2 {
                1.470
            } else if h1 == Hyb::Sp2 || h2 == Hyb::Sp2 {
                1.505
            } else {
                match ff {
                    ForceFieldKind::Mmff => 1.526,
                    ForceFieldKind::Uff => 1.514,
                }
            }
        }
        (6, 7) => {
            if order >= 2.5 {
                1.157
            } else if order >= 1.75 {
                1.280
            } else if (order - 1.5).abs() < 1e-6 {
                1.345
            } else if h1 == Hyb::Sp2 || h2 == Hyb::Sp2 {
                1.375
            } else {
                1.460
            }
        }
        (6, 8) => {
            if order >= 1.75 {
                1.220
            } else if (order - 1.5).abs() < 1e-6 {
                1.360
            } else if h1 == Hyb::Sp2 {
                1.365
            } else {
                1.425
            }
        }
        (6, 9) => 1.355,
        (6, 16) => if order >= 1.75 { 1.620 } else if (order - 1.5).abs() < 1e-6 { 1.715 } else { 1.815 },
        (6, 17) => 1.770,
        (6, 35) => 1.940,
        (6, 53) => 2.140,
        (7, 7) => if order >= 2.5 { 1.100 } else if order >= 1.75 { 1.250 } else if (order - 1.5).abs() < 1e-6 { 1.330 } else { 1.440 },
        (7, 8) => if order >= 1.75 { 1.220 } else { 1.400 },
        (8, 8) => if order >= 1.75 { 1.210 } else { 1.450 },
        _ => {
            let base = cov_radius(z1, h1, ar1) + cov_radius(z2, h2, ar2);
            let bo_corr = if order >= 2.5 {
                -0.22
            } else if order >= 1.75 {
                -0.14
            } else if (order - 1.5).abs() < 1e-6 {
                -0.08
            } else {
                0.0
            };
            (base + bo_corr).max(0.85)
        }
    };

    let kb_base = if order >= 2.5 {
        1500.0
    } else if order >= 1.75 {
        1050.0
    } else if (order - 1.5).abs() < 1e-6 {
        800.0
    } else if z1 == 1 {
        660.0
    } else {
        600.0
    };
    let kb = match ff {
        ForceFieldKind::Mmff => kb_base,
        ForceFieldKind::Uff => kb_base * 0.95,
    };
    (r0, kb)
}

fn ideal_angle_rad(center: &Atom) -> f64 {
    let deg: f64 = match center.hyb {
        Hyb::Sp => 180.0,
        Hyb::Sp2 => 120.0,
        Hyb::Sp3 => match center.atomic_num {
            8 => 104.5,
            7 => 107.0,
            16 => 98.0,
            _ => 109.47122,
        },
        Hyb::S => 180.0,
    };
    deg.to_radians()
}

fn vdw_params(z: u8, ff: ForceFieldKind) -> (f64, f64) {
    // Returns (R* in Angstrom, epsilon in kcal/mol)
    let (r, eps) = match z {
        1 => (1.44, 0.020),
        5 => (2.04, 0.180),
        6 => (1.92, 0.086),
        7 => (1.83, 0.069),
        8 => (1.75, 0.060),
        9 => (1.68, 0.050),
        14 => (2.15, 0.300),
        15 => (2.07, 0.200),
        16 => (2.00, 0.250),
        17 => (1.97, 0.227),
        35 => (2.10, 0.251),
        53 => (2.25, 0.339),
        _ => (1.95, 0.100),
    };
    match ff {
        ForceFieldKind::Mmff => (r, eps),
        ForceFieldKind::Uff => (r * 1.01, eps * 0.95),
    }
}

// ============================================================================
// Force Field Terms & Analytic Energy + Gradient
// ============================================================================

struct BondTerm {
    i: usize,
    j: usize,
    r0: f64,
    kb: f64,
}

struct AngleTerm {
    i: usize,
    j: usize,
    k: usize,
    theta0: f64,
    k_theta: f64,
    linear: bool,
}

struct OopTerm {
    center: usize,
    a: usize,
    b: usize,
    c: usize,
    k_oop: f64,
}

struct TorsionTerm {
    i: usize,
    j: usize,
    k: usize,
    l: usize,
    v: f64,
    n: u8,     // 2 or 3
    sign: f64, // +1 or -1
}

struct VdwTerm {
    i: usize,
    j: usize,
    r_star: f64,
    eps: f64,
}

struct ForceField {
    bonds: Vec<BondTerm>,
    angles: Vec<AngleTerm>,
    oops: Vec<OopTerm>,
    torsions: Vec<TorsionTerm>,
    vdw: Vec<VdwTerm>,
}

fn build_forcefield(mol: &Molecule, kind: ForceFieldKind) -> ForceField {
    let n = mol.atoms.len();

    // 1. Bond stretch terms
    let mut bonds = Vec::with_capacity(mol.bonds.len());
    for b in &mol.bonds {
        let (r0, kb) = bond_params(&mol.atoms[b.i], &mol.atoms[b.j], b.order, kind);
        bonds.push(BondTerm { i: b.i, j: b.j, r0, kb });
    }

    // 2. Angle bend terms
    let mut angles = Vec::new();
    for j in 0..n {
        let deg = mol.adj[j].len();
        if deg < 2 {
            continue;
        }
        let theta0 = ideal_angle_rad(&mol.atoms[j]);
        let linear = mol.atoms[j].hyb == Hyb::Sp;
        for a_idx in 0..deg {
            for b_idx in (a_idx + 1)..deg {
                let i = mol.adj[j][a_idx].0;
                let k = mol.adj[j][b_idx].0;
                let h_count = (mol.atoms[i].atomic_num == 1) as u8 + (mol.atoms[k].atomic_num == 1) as u8;
                let k_theta = match h_count {
                    0 => 85.0,
                    1 => 55.0,
                    _ => 42.0,
                };
                angles.push(AngleTerm { i, j, k, theta0, k_theta, linear });
            }
        }
    }

    // 3. Out-of-plane (planarity) terms for Sp2 centers with 3 neighbors
    let mut oops = Vec::new();
    for j in 0..n {
        if mol.atoms[j].hyb == Hyb::Sp2 && mol.adj[j].len() == 3 {
            oops.push(OopTerm {
                center: j,
                a: mol.adj[j][0].0,
                b: mol.adj[j][1].0,
                c: mol.adj[j][2].0,
                k_oop: 45.0,
            });
        }
    }

    // 4. Proper torsions
    let mut torsions = Vec::new();
    for b in &mol.bonds {
        let (j, k) = (b.i, b.j);
        let hj = mol.atoms[j].hyb;
        let hk = mol.atoms[k].hyb;
        if hj == Hyb::Sp || hk == Hyb::Sp || hj == Hyb::S || hk == Hyb::S {
            continue;
        }
        let nb_j: Vec<usize> = mol.adj[j].iter().map(|&(x, _)| x).filter(|&x| x != k).collect();
        let nb_k: Vec<usize> = mol.adj[k].iter().map(|&(x, _)| x).filter(|&x| x != j).collect();
        let n_tor = (nb_j.len() * nb_k.len()) as f64;
        if n_tor == 0.0 {
            continue;
        }
        let (v_total, mult, sign) = if b.order >= 1.75 {
            (24.0, 2u8, -1.0)
        } else if (b.order - 1.5).abs() < 1e-6 {
            (14.0, 2u8, -1.0)
        } else if hj == Hyb::Sp2 && hk == Hyb::Sp2 {
            (3.0, 2u8, -1.0)
        } else if hj == Hyb::Sp3 && hk == Hyb::Sp3 {
            (2.8, 3u8, 1.0)
        } else {
            (0.6, 3u8, 1.0)
        };
        let v = v_total / n_tor;
        for &i in &nb_j {
            for &l in &nb_k {
                if i == l {
                    continue;
                }
                torsions.push(TorsionTerm { i, j, k, l, v, n: mult, sign });
            }
        }
    }

    // 5. Nonbonded vdW (skip 1-2 and 1-3; 1-4 scaled by 0.5)
    let mut dist_mat = vec![vec![255u8; n]; n];
    for start in 0..n {
        let mut q = VecDeque::new();
        dist_mat[start][start] = 0;
        q.push_back(start);
        while let Some(u) = q.pop_front() {
            let d = dist_mat[start][u];
            if d >= 4 {
                continue;
            }
            for &(v, _) in &mol.adj[u] {
                if dist_mat[start][v] == 255 {
                    dist_mat[start][v] = d + 1;
                    q.push_back(v);
                }
            }
        }
    }
    let mut vdw = Vec::new();
    for i in 0..n {
        let (ri, ei) = vdw_params(mol.atoms[i].atomic_num, kind);
        for j in (i + 1)..n {
            let d = dist_mat[i][j];
            if d <= 2 {
                continue;
            }
            let scale = if d == 3 { 0.5 } else { 1.0 };
            let (rj, ej) = vdw_params(mol.atoms[j].atomic_num, kind);
            vdw.push(VdwTerm {
                i,
                j,
                r_star: ri + rj,
                eps: (ei * ej).sqrt() * scale,
            });
        }
    }

    ForceField { bonds, angles, oops, torsions, vdw }
}

impl ForceField {
    fn energy_and_grad(&self, pos: &[[f64; 3]], grad: &mut [[f64; 3]]) -> f64 {
        for g in grad.iter_mut() {
            *g = [0.0; 3];
        }
        let mut energy = 0.0;

        // 1. Bond stretch
        for t in &self.bonds {
            let d = vsub(pos[t.j], pos[t.i]);
            let r = vnorm(d).max(1e-8);
            let dr = r - t.r0;
            energy += 0.5 * t.kb * dr * dr;
            let f = t.kb * dr / r;
            let gv = vscale(d, f);
            for k in 0..3 {
                grad[t.j][k] += gv[k];
                grad[t.i][k] -= gv[k];
            }
        }

        // 2. Angle bend
        for t in &self.angles {
            let v1 = vsub(pos[t.i], pos[t.j]);
            let v2 = vsub(pos[t.k], pos[t.j]);
            let r1 = vnorm(v1).max(1e-8);
            let r2 = vnorm(v2).max(1e-8);
            let u1 = vscale(v1, 1.0 / r1);
            let u2 = vscale(v2, 1.0 / r2);
            let cos_t = vdot(u1, u2).clamp(-1.0, 1.0);

            let (e_term, de_dcos) = if t.linear {
                // E = k * (1 + cos(theta)), minimum at theta = pi (cos = -1)
                (t.k_theta * (1.0 + cos_t), t.k_theta)
            } else {
                let c = cos_t.clamp(-0.999_999_999, 0.999_999_999);
                let theta = c.acos();
                let dtheta = theta - t.theta0;
                let sin_t = (1.0 - c * c).max(1e-12).sqrt();
                (0.5 * t.k_theta * dtheta * dtheta, -t.k_theta * dtheta / sin_t)
            };
            energy += e_term;

            let gi = vscale(vsub(u2, vscale(u1, cos_t)), de_dcos / r1);
            let gk = vscale(vsub(u1, vscale(u2, cos_t)), de_dcos / r2);
            for c in 0..3 {
                grad[t.i][c] += gi[c];
                grad[t.k][c] += gk[c];
                grad[t.j][c] -= gi[c] + gk[c];
            }
        }

        // 3. Out-of-plane planarity
        for t in &self.oops {
            let a = vsub(pos[t.a], pos[t.center]);
            let b = vsub(pos[t.b], pos[t.center]);
            let c = vsub(pos[t.c], pos[t.center]);
            let ra = vnorm(a).max(1e-8);
            let rb = vnorm(b).max(1e-8);
            let rc = vnorm(c).max(1e-8);
            let u = vscale(a, 1.0 / ra);
            let v = vscale(b, 1.0 / rb);
            let w = vscale(c, 1.0 / rc);

            let vw = vcross(v, w);
            let wu = vcross(w, u);
            let uv = vcross(u, v);
            let s = vdot(u, vw);
            energy += 0.5 * t.k_oop * s * s;

            let coeff = t.k_oop * s;
            let gu = vscale(vw, coeff);
            let gv = vscale(wu, coeff);
            let gw = vscale(uv, coeff);

            let ga = vscale(vsub(gu, vscale(u, vdot(gu, u))), 1.0 / ra);
            let gb = vscale(vsub(gv, vscale(v, vdot(gv, v))), 1.0 / rb);
            let gc = vscale(vsub(gw, vscale(w, vdot(gw, w))), 1.0 / rc);

            for d in 0..3 {
                grad[t.a][d] += ga[d];
                grad[t.b][d] += gb[d];
                grad[t.c][d] += gc[d];
                grad[t.center][d] -= ga[d] + gb[d] + gc[d];
            }
        }

        // 4. Proper torsions (singularity-free polynomial in cos(phi))
        for t in &self.torsions {
            let b1 = vsub(pos[t.j], pos[t.i]);
            let b2 = vsub(pos[t.k], pos[t.j]);
            let b3 = vsub(pos[t.l], pos[t.k]);
            let m = vcross(b1, b2);
            let n_vec = vcross(b2, b3);
            let lm = vnorm(m);
            let ln = vnorm(n_vec);
            if lm < 1e-8 || ln < 1e-8 {
                continue;
            }
            let um = vscale(m, 1.0 / lm);
            let un = vscale(n_vec, 1.0 / ln);
            let c = vdot(um, un).clamp(-1.0, 1.0);

            let (cos_nphi, dcos_nphi_dc) = if t.n == 2 {
                (2.0 * c * c - 1.0, 4.0 * c)
            } else {
                (4.0 * c * c * c - 3.0 * c, 12.0 * c * c - 3.0)
            };
            energy += 0.5 * t.v * (1.0 + t.sign * cos_nphi);
            let de_dc = 0.5 * t.v * t.sign * dcos_nphi_dc;

            // d(c)/dm = (un - c * um) / lm, d(c)/dn = (um - c * un) / ln
            let dm = vscale(vsub(un, vscale(um, c)), de_dc / lm);
            let dn = vscale(vsub(um, vscale(un, c)), de_dc / ln);

            // m = b1 x b2, n = b2 x b3
            // dE/db1 = b2 x dm
            // dE/db2 = dm x b1 + b3 x dn
            // dE/db3 = dn x b2
            let gb1 = vcross(b2, dm);
            let gb2 = vadd(vcross(dm, b1), vcross(b3, dn));
            let gb3 = vcross(dn, b2);

            for d in 0..3 {
                grad[t.i][d] -= gb1[d];
                grad[t.j][d] += gb1[d] - gb2[d];
                grad[t.k][d] += gb2[d] - gb3[d];
                grad[t.l][d] += gb3[d];
            }
        }

        // 5. Nonbonded van der Waals (C1-smooth capped LJ 12-6)
        for t in &self.vdw {
            let d = vsub(pos[t.j], pos[t.i]);
            let r2 = vdot(d, d);
            let r_cut = 0.62 * t.r_star;
            let r = r2.sqrt().max(1e-8);
            let (e_term, de_dr) = if r >= r_cut {
                let inv_r = t.r_star / r;
                let sr2 = inv_r * inv_r;
                let sr6 = sr2 * sr2 * sr2;
                let sr12 = sr6 * sr6;
                let e = t.eps * (sr12 - 2.0 * sr6);
                let dedr = t.eps * (-12.0 * sr12 + 12.0 * sr6) / r;
                (e, dedr)
            } else {
                // Smooth linear-quadratic continuation below r_cut so overlapping starts never blow up
                let inv_rc = t.r_star / r_cut;
                let sr2 = inv_rc * inv_rc;
                let sr6 = sr2 * sr2 * sr2;
                let sr12 = sr6 * sr6;
                let e_c = t.eps * (sr12 - 2.0 * sr6);
                let g_c = t.eps * (-12.0 * sr12 + 12.0 * sr6) / r_cut;
                let dr = r - r_cut; // <= 0
                let k_wall = 200.0;
                let e = e_c + g_c * dr + 0.5 * k_wall * dr * dr;
                let dedr = g_c + k_wall * dr;
                (e, dedr)
            };
            energy += e_term;
            let f = de_dr / r;
            let gv = vscale(d, f);
            for k in 0..3 {
                grad[t.j][k] += gv[k];
                grad[t.i][k] -= gv[k];
            }
        }

        energy
    }
}

// ============================================================================
// Seeded 3D Coordinate Embedding (Ring-Aware VSEPR)
// ============================================================================

fn embed_3d(mol: &Molecule, ff_kind: ForceFieldKind, rng: &mut Rng) -> Vec<[f64; 3]> {
    let n = mol.atoms.len();
    let mut pos = vec![[0.0; 3]; n];
    let mut placed = vec![false; n];

    let ideal_len = |u: usize, v: usize| -> f64 {
        for &(nb, bi) in &mol.adj[u] {
            if nb == v {
                return bond_params(&mol.atoms[u], &mol.atoms[v], mol.bonds[bi].order, ff_kind).0;
            }
        }
        1.5
    };

    // Helper: place a regular polygon ring if >= 0 atoms are placed
    // Sort rings by size descending (place larger aromatic rings first)
    let mut ring_order: Vec<usize> = (0..mol.rings.len()).collect();
    ring_order.sort_by(|&a, &b| mol.rings[b].len().cmp(&mol.rings[a].len()));

    // Place disconnected components one by one
    let mut comp_offset = [0.0, 0.0, 0.0];
    for start in 0..n {
        if placed[start] {
            continue;
        }
        // Check if `start` belongs to any ring; if so, place that ring first
        let mut seeded_ring = None;
        for &ri in &ring_order {
            if mol.rings[ri].contains(&start) && mol.rings[ri].iter().all(|&a| !placed[a]) {
                seeded_ring = Some(ri);
                break;
            }
        }

        let mut queue = VecDeque::new();
        if let Some(ri) = seeded_ring {
            let ring = &mol.rings[ri];
            let k = ring.len();
            let mut mean_len = 0.0;
            for idx in 0..k {
                mean_len += ideal_len(ring[idx], ring[(idx + 1) % k]);
            }
            mean_len /= k as f64;
            let radius = mean_len / (2.0 * (std::f64::consts::PI / k as f64).sin());
            let phi0 = rng.next_f64() * std::f64::consts::TAU;
            for (idx, &a) in ring.iter().enumerate() {
                let ang = phi0 + std::f64::consts::TAU * (idx as f64) / (k as f64);
                let z_jit = if mol.atoms[a].hyb == Hyb::Sp2 {
                    rng.next_signed() * 0.02
                } else {
                    if idx % 2 == 0 { 0.22 } else { -0.22 }
                };
                pos[a] = [
                    comp_offset[0] + radius * ang.cos(),
                    comp_offset[1] + radius * ang.sin(),
                    comp_offset[2] + z_jit,
                ];
                placed[a] = true;
                queue.push_back(a);
            }
        } else {
            pos[start] = comp_offset;
            placed[start] = true;
            queue.push_back(start);
        }

        // Iteratively place fused rings sharing an edge with already-placed atoms, and BFS neighbors
        loop {
            // Try to place any ring that has at least 2 adjacent placed atoms and >= 1 unplaced atom
            let mut placed_any_ring = false;
            for &ri in &ring_order {
                let ring = &mol.rings[ri];
                let k = ring.len();
                let n_placed = ring.iter().filter(|&&a| placed[a]).count();
                if n_placed >= 2 && n_placed < k {
                    // Find an edge (ring[idx], ring[idx+1]) where both are placed
                    if let Some(edge_idx) =
                        (0..k).find(|&idx| placed[ring[idx]] && placed[ring[(idx + 1) % k]])
                    {
                        let a = ring[edge_idx];
                        let b = ring[(edge_idx + 1) % k];
                        let ab = vsub(pos[b], pos[a]);
                        let ab_len = vnorm(ab).max(1.0);
                        let e_x = vscale(ab, 1.0 / ab_len);

                        // Estimate plane normal from already-placed neighbors of a or b
                        let mut ref_pt = None;
                        for &(nb, _) in mol.adj[a].iter().chain(mol.adj[b].iter()) {
                            if nb != a && nb != b && placed[nb] {
                                ref_pt = Some(pos[nb]);
                                break;
                            }
                        }
                        let (e_y, _e_z) = if let Some(rp) = ref_pt {
                            let mid = vscale(vadd(pos[a], pos[b]), 0.5);
                            let to_ref = vsub(rp, mid);
                            // Project out e_x and point AWAY from ref_pt
                            let perp = vsub(to_ref, vscale(e_x, vdot(to_ref, e_x)));
                            if vnorm(perp) > 1e-4 {
                                let ey = vscale(vunit(perp), -1.0);
                                (ey, vcross(e_x, ey))
                            } else {
                                ortho_basis(e_x)
                            }
                        } else {
                            ortho_basis(e_x)
                        };

                        let mid = vscale(vadd(pos[a], pos[b]), 0.5);
                        let half_ang = std::f64::consts::PI / (k as f64);
                        let radius = ab_len / (2.0 * half_ang.sin());
                        let apothem = ab_len / (2.0 * half_ang.tan());
                        let center = vadd(mid, vscale(e_y, apothem));

                        // Place unplaced ring atoms around `center` in the (e_x, e_y) plane
                        // Angle of a is -pi/2 - half_ang, angle of b is -pi/2 + half_ang
                        let base_ang = -std::f64::consts::FRAC_PI_2 - half_ang;
                        let step = std::f64::consts::TAU / (k as f64);
                        for step_i in 0..k {
                            let atom = ring[(edge_idx + step_i) % k];
                            if !placed[atom] {
                                let ang = base_ang + step * (step_i as f64);
                                let p = vadd(
                                    center,
                                    vadd(
                                        vscale(e_x, radius * ang.cos()),
                                        vscale(e_y, radius * ang.sin()),
                                    ),
                                );
                                pos[atom] = vadd(
                                    p,
                                    [
                                        rng.next_signed() * 0.02,
                                        rng.next_signed() * 0.02,
                                        rng.next_signed() * 0.02,
                                    ],
                                );
                                placed[atom] = true;
                                queue.push_back(atom);
                            }
                        }
                        placed_any_ring = true;
                    }
                }
            }
            if placed_any_ring {
                continue;
            }

            let Some(u) = queue.pop_front() else {
                break;
            };
            let placed_nbs: Vec<usize> =
                mol.adj[u].iter().map(|&(v, _)| v).filter(|&v| placed[v]).collect();
            let unplaced_nbs: Vec<usize> =
                mol.adj[u].iter().map(|&(v, _)| v).filter(|&v| !placed[v]).collect();
            if unplaced_nbs.is_empty() {
                continue;
            }

            let dirs = generate_vsepr_directions(
                &mol.atoms[u],
                pos[u],
                &placed_nbs.iter().map(|&v| pos[v]).collect::<Vec<_>>(),
                unplaced_nbs.len(),
                rng,
            );
            for (idx, &v) in unplaced_nbs.iter().enumerate() {
                let r0 = ideal_len(u, v);
                let d = dirs[idx];
                pos[v] = vadd(
                    vadd(pos[u], vscale(d, r0)),
                    [
                        rng.next_signed() * 0.03,
                        rng.next_signed() * 0.03,
                        rng.next_signed() * 0.03,
                    ],
                );
                placed[v] = true;
                queue.push_back(v);
            }
        }
        comp_offset[0] += 5.0;
    }

    pos
}

fn generate_vsepr_directions(
    atom: &Atom,
    center: [f64; 3],
    placed_pts: &[[f64; 3]],
    need: usize,
    rng: &mut Rng,
) -> Vec<[f64; 3]> {
    let mut out = Vec::with_capacity(need);
    let existing: Vec<[f64; 3]> = placed_pts.iter().map(|&p| vunit(vsub(p, center))).collect();
    let theta = ideal_angle_rad(atom);

    if existing.is_empty() {
        // Root atom (e.g. methane, ethane, water)
        let templates: Vec<[f64; 3]> = match atom.hyb {
            Hyb::Sp => vec![[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]],
            Hyb::Sp2 => vec![
                [1.0, 0.0, 0.0],
                [-0.5, 0.866_025_4, 0.0],
                [-0.5, -0.866_025_4, 0.0],
            ],
            _ => vec![
                vunit([1.0, 1.0, 1.0]),
                vunit([1.0, -1.0, -1.0]),
                vunit([-1.0, 1.0, -1.0]),
                vunit([-1.0, -1.0, 1.0]),
            ],
        };
        for i in 0..need {
            if i < templates.len() {
                out.push(templates[i]);
            } else {
                out.push(vunit([rng.next_signed(), rng.next_signed(), rng.next_signed()]));
            }
        }
        return out;
    }

    if existing.len() == 1 {
        let e0 = existing[0];
        let (v, w) = ortho_basis(e0);
        let c = theta.cos();
        let s = theta.sin();
        let phi0 = rng.next_f64() * std::f64::consts::TAU;
        let step = if atom.hyb == Hyb::Sp2 {
            std::f64::consts::PI
        } else {
            std::f64::consts::TAU / (need.max(3) as f64)
        };
        for i in 0..need {
            let phi = phi0 + step * (i as f64);
            let dir = vadd(
                vscale(e0, c),
                vscale(vadd(vscale(v, phi.cos()), vscale(w, phi.sin())), s),
            );
            out.push(vunit(dir));
        }
        return out;
    }

    if existing.len() == 2 {
        let bis = vunit(vadd(existing[0], existing[1]));
        let neg_bis = vscale(bis, -1.0);
        if atom.hyb == Hyb::Sp2 || need == 1 {
            out.push(neg_bis);
            for _ in 1..need {
                out.push(vunit([rng.next_signed(), rng.next_signed(), rng.next_signed()]));
            }
        } else {
            let norm = vunit(vcross(existing[0], existing[1]));
            let half = (theta * 0.5).sin();
            let along = (theta * 0.5).cos();
            out.push(vunit(vadd(vscale(neg_bis, along), vscale(norm, half))));
            if need >= 2 {
                out.push(vunit(vadd(vscale(neg_bis, along), vscale(norm, -half))));
            }
            for _ in 2..need {
                out.push(vunit([rng.next_signed(), rng.next_signed(), rng.next_signed()]));
            }
        }
        return out;
    }

    // >= 3 existing directions: point opposite their sum
    let mut sum = [0.0; 3];
    for &e in &existing {
        sum = vadd(sum, e);
    }
    let dir = if vnorm(sum) > 1e-4 {
        vscale(vunit(sum), -1.0)
    } else {
        vunit([rng.next_signed(), rng.next_signed(), rng.next_signed()])
    };
    out.push(dir);
    for _ in 1..need {
        out.push(vunit([rng.next_signed(), rng.next_signed(), rng.next_signed()]));
    }
    out
}

// ============================================================================
// L-BFGS Minimizer with Steepest-Descent Warmup
// ============================================================================

fn dot_flat(a: &[[f64; 3]], b: &[[f64; 3]]) -> f64 {
    let mut s = 0.0;
    for (x, y) in a.iter().zip(b.iter()) {
        s += x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
    }
    s
}

fn minimize(ff: &ForceField, pos: &mut [[f64; 3]], max_iters: usize) -> f64 {
    let n = pos.len();
    if n <= 1 {
        return 0.0;
    }
    let mut grad = vec![[0.0; 3]; n];
    let mut energy = ff.energy_and_grad(pos, &mut grad);

    // Phase 1: short capped steepest-descent warmup to resolve any initial steric overlaps
    let warmup = max_iters.min(40);
    let mut step_size: f64 = 1e-3;
    let mut trial = vec![[0.0; 3]; n];
    let mut trial_grad = vec![[0.0; 3]; n];
    for _ in 0..warmup {
        let max_g = grad
            .iter()
            .map(|g| vnorm(*g))
            .fold(0.0_f64, f64::max);
        if max_g < 1e-5 {
            return energy;
        }
        let scale = step_size.min(0.08 / max_g);
        for i in 0..n {
            for k in 0..3 {
                trial[i][k] = pos[i][k] - scale * grad[i][k];
            }
        }
        let e_new = ff.energy_and_grad(&trial, &mut trial_grad);
        if e_new < energy {
            pos.copy_from_slice(&trial);
            grad.copy_from_slice(&trial_grad);
            energy = e_new;
            step_size = (step_size * 1.25).min(0.05);
        } else {
            step_size *= 0.4;
        }
    }

    // Phase 2: L-BFGS (m = 10) with Armijo backtracking line search
    const M: usize = 10;
    let mut s_hist: VecDeque<Vec<[f64; 3]>> = VecDeque::with_capacity(M);
    let mut y_hist: VecDeque<Vec<[f64; 3]>> = VecDeque::with_capacity(M);
    let mut rho_hist: VecDeque<f64> = VecDeque::with_capacity(M);

    let rem_iters = max_iters.saturating_sub(warmup);
    for _ in 0..rem_iters {
        let g2 = dot_flat(&grad, &grad);
        let rms_g = (g2 / (3 * n) as f64).sqrt();
        if rms_g < 1e-6 {
            break;
        }

        // Two-loop L-BFGS recursion
        let mut q = grad.clone();
        let k_len = s_hist.len();
        let mut alphas = vec![0.0; k_len];
        for idx in (0..k_len).rev() {
            let a = rho_hist[idx] * dot_flat(&s_hist[idx], &q);
            alphas[idx] = a;
            for i in 0..n {
                for c in 0..3 {
                    q[i][c] -= a * y_hist[idx][i][c];
                }
            }
        }
        let gamma = if let (Some(s_last), Some(y_last)) = (s_hist.back(), y_hist.back()) {
            let yy = dot_flat(y_last, y_last);
            if yy > 1e-20 { dot_flat(s_last, y_last) / yy } else { 1.0 }
        } else {
            1.0 / g2.sqrt().max(1.0)
        };
        let mut r = vec![[0.0; 3]; n];
        for i in 0..n {
            for c in 0..3 {
                r[i][c] = gamma * q[i][c];
            }
        }
        for idx in 0..k_len {
            let beta = rho_hist[idx] * dot_flat(&y_hist[idx], &r);
            let diff = alphas[idx] - beta;
            for i in 0..n {
                for c in 0..3 {
                    r[i][c] += s_hist[idx][i][c] * diff;
                }
            }
        }

        // Search direction d = -r
        let mut dir = vec![[0.0; 3]; n];
        for i in 0..n {
            for c in 0..3 {
                dir[i][c] = -r[i][c];
            }
        }
        let mut dg = dot_flat(&dir, &grad);
        if dg >= 0.0 || !dg.is_finite() {
            // Reset L-BFGS history and fall back to steepest descent
            s_hist.clear();
            y_hist.clear();
            rho_hist.clear();
            for i in 0..n {
                for c in 0..3 {
                    dir[i][c] = -grad[i][c];
                }
            }
            dg = -g2;
        }

        // Cap maximum atomic displacement per step
        let max_d = dir.iter().map(|d| vnorm(*d)).fold(0.0_f64, f64::max);
        let mut alpha = if max_d > 0.25 { 0.25 / max_d } else { 1.0 };

        let mut accepted = false;
        for _ in 0..25 {
            for i in 0..n {
                for c in 0..3 {
                    trial[i][c] = pos[i][c] + alpha * dir[i][c];
                }
            }
            let e_new = ff.energy_and_grad(&trial, &mut trial_grad);
            if e_new.is_finite() && e_new <= energy + 1e-4 * alpha * dg {
                let mut s_vec = vec![[0.0; 3]; n];
                let mut y_vec = vec![[0.0; 3]; n];
                for i in 0..n {
                    for c in 0..3 {
                        s_vec[i][c] = trial[i][c] - pos[i][c];
                        y_vec[i][c] = trial_grad[i][c] - grad[i][c];
                    }
                }
                let sy = dot_flat(&s_vec, &y_vec);
                if sy > 1e-18 {
                    if s_hist.len() == M {
                        s_hist.pop_front();
                        y_hist.pop_front();
                        rho_hist.pop_front();
                    }
                    s_hist.push_back(s_vec);
                    y_hist.push_back(y_vec);
                    rho_hist.push_back(1.0 / sy);
                }
                pos.copy_from_slice(&trial);
                grad.copy_from_slice(&trial_grad);
                energy = e_new;
                accepted = true;
                break;
            }
            alpha *= 0.5;
        }

        if !accepted {
            if s_hist.is_empty() {
                break;
            }
            s_hist.clear();
            y_hist.clear();
            rho_hist.clear();
        }
    }

    energy
}

// ============================================================================
// Planarity RMS via 3x3 Symmetric Jacobi Eigenvalues
// ============================================================================

fn planarity_rms(points: &[[f64; 3]]) -> f64 {
    let n = points.len();
    if n < 3 {
        return 0.0;
    }
    let mut mean = [0.0; 3];
    for p in points {
        for k in 0..3 {
            mean[k] += p[k];
        }
    }
    for k in 0..3 {
        mean[k] /= n as f64;
    }

    let mut cov = [[0.0; 3]; 3];
    for p in points {
        let d = [p[0] - mean[0], p[1] - mean[1], p[2] - mean[2]];
        for r in 0..3 {
            for c in 0..3 {
                cov[r][c] += d[r] * d[c];
            }
        }
    }
    for r in 0..3 {
        for c in 0..3 {
            cov[r][c] /= n as f64;
        }
    }

    // Jacobi diagonalization of 3x3 symmetric matrix
    let mut a = cov;
    for _ in 0..50 {
        let mut p = 0;
        let mut q = 1;
        let mut max_off = a[0][1].abs();
        for &(i, j) in &[(0, 2), (1, 2)] {
            if a[i][j].abs() > max_off {
                max_off = a[i][j].abs();
                p = i;
                q = j;
            }
        }
        if max_off < 1e-15 {
            break;
        }
        let tau = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        let app = a[p][p];
        let aqq = a[q][q];
        let apq = a[p][q];
        a[p][p] = app - t * apq;
        a[q][q] = aqq + t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;
        for r in 0..3 {
            if r != p && r != q {
                let arp = a[r][p];
                let arq = a[r][q];
                a[r][p] = c * arp - s * arq;
                a[p][r] = a[r][p];
                a[r][q] = s * arp + c * arq;
                a[q][r] = a[r][q];
            }
        }
    }

    let min_eig = a[0][0].min(a[1][1]).min(a[2][2]).max(0.0);
    min_eig.sqrt()
}

// ============================================================================
// V2000 SDF Writer
// ============================================================================

fn append_sdf(
    out_sdf: &mut String,
    name: &str,
    mol: &Molecule,
    pos: &[[f64; 3]],
    energy: f64,
    ff_name: &str,
) {
    out_sdf.push_str(name);
    out_sdf.push('\n');
    out_sdf.push_str("  Bench-Molecule3D 3D\n\n");
    out_sdf.push_str(&format!(
        "{:3}{:3}  0  0  0  0  0  0  0  0999 V2000\n",
        mol.atoms.len(),
        mol.bonds.len()
    ));
    for (a, p) in mol.atoms.iter().zip(pos.iter()) {
        let chg_code: u8 = match a.charge {
            3 => 1,
            2 => 2,
            1 => 3,
            -1 => 5,
            -2 => 6,
            -3 => 7,
            _ => 0,
        };
        out_sdf.push_str(&format!(
            "{:10.4}{:10.4}{:10.4} {:<3} 0{:3}  0  0  0  0  0  0  0  0  0  0\n",
            p[0], p[1], p[2], a.symbol, chg_code
        ));
    }
    for b in &mol.bonds {
        let bo: u8 = if b.order >= 2.5 {
            3
        } else if b.order >= 1.75 {
            2
        } else if (b.order - 1.5).abs() < 1e-6 {
            4
        } else {
            1
        };
        out_sdf.push_str(&format!("{:3}{:3}{:3}  0  0  0  0\n", b.i + 1, b.j + 1, bo));
    }
    out_sdf.push_str("M  END\n");
    out_sdf.push_str(&format!(">  <ENERGY_KCAL_MOL>\n{energy:.4}\n\n"));
    out_sdf.push_str(&format!(">  <FORCEFIELD>\n{ff_name}\n\n"));
    out_sdf.push_str("$$$$\n");
}

// ============================================================================
// Main Entrypoint
// ============================================================================

fn main() {
    let req = Request::read();
    let smiles_raw = req.str("smiles").unwrap_or("");
    let ff_str = req.str("forcefield").unwrap_or("mmff");
    let seed = req.inputs.get("seed").and_then(Value::as_u64).unwrap_or(42);
    let max_iterations = req
        .inputs
        .get("max_iterations")
        .and_then(Value::as_u64)
        .unwrap_or(2000) as usize;

    let ff_kind = match ff_str {
        "uff" => ForceFieldKind::Uff,
        _ => ForceFieldKind::Mmff,
    };
    let ff_name = match ff_kind {
        ForceFieldKind::Mmff => "mmff",
        ForceFieldKind::Uff => "uff",
    };

    let lines: Vec<&str> = smiles_raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    if lines.is_empty() {
        fail("no SMILES", Some("pass smiles: one per line, optionally followed by a name"));
    }

    let mut scene = Scene::new("molecules", "Å");
    let mut atoms_mesh = Mesh::new("atoms");
    let mut bonds_mesh = Mesh::new("bonds");
    let mut sdf_text = String::new();
    let mut results: Vec<Map<String, Value>> = Vec::with_capacity(lines.len());
    let mut x_offset = 0.0_f64;

    for (idx, line) in lines.iter().enumerate() {
        let (smi, name) = match line.split_once(' ') {
            Some((s, rest)) => {
                let n = rest.trim();
                (s, if n.is_empty() { format!("mol{}", idx + 1) } else { n.to_string() })
            }
            None => (*line, format!("mol{}", idx + 1)),
        };

        let mol = parse_smiles(smi).unwrap_or_else(|e| {
            fail(
                &format!("line {}: cannot read {:?}: {e}", idx + 1, smi),
                Some("check the SMILES"),
            )
        });

        let mut rng = Rng::new(seed.wrapping_add((idx as u64).wrapping_mul(0x9E37_79B9)));
        let mut pos = embed_3d(&mol, ff_kind, &mut rng);
        let ff = build_forcefield(&mol, ff_kind);
        let energy = minimize(&ff, &mut pos, max_iterations);

        // Center molecule by mean of all atoms
        let n_atoms = mol.atoms.len();
        let mut mean = [0.0; 3];
        for p in &pos {
            for k in 0..3 {
                mean[k] += p[k];
            }
        }
        for k in 0..3 {
            mean[k] /= n_atoms as f64;
        }
        for p in &mut pos {
            for k in 0..3 {
                p[k] -= mean[k];
            }
        }

        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        for p in &pos {
            min_x = min_x.min(p[0]);
            max_x = max_x.max(p[0]);
        }
        let span_x = max_x - min_x;
        let shift = [x_offset - min_x, 0.0, 0.0];
        x_offset += span_x + 2.5;

        // Add spheres for atoms
        for (i, a) in mol.atoms.iter().enumerate() {
            let p = vadd(pos[i], shift);
            sphere(
                &mut atoms_mesh,
                [p[0] as f32, p[1] as f32, p[2] as f32],
                sphere_radius(&a.symbol),
                cpk_color(&a.symbol),
                10,
                16,
            );
        }

        // Add half-cylinders for bonds + collect heavy-atom bond lengths
        let mut heavy_lengths: Vec<f64> = Vec::new();
        for b in &mol.bonds {
            let pi = vadd(pos[b.i], shift);
            let pj = vadd(pos[b.j], shift);
            let mid = vscale(vadd(pi, pj), 0.5);
            let pi32 = [pi[0] as f32, pi[1] as f32, pi[2] as f32];
            let pj32 = [pj[0] as f32, pj[1] as f32, pj[2] as f32];
            let mid32 = [mid[0] as f32, mid[1] as f32, mid[2] as f32];
            cylinder(&mut bonds_mesh, pi32, mid32, 0.11, cpk_color(&mol.atoms[b.i].symbol), 12);
            cylinder(&mut bonds_mesh, mid32, pj32, 0.11, cpk_color(&mol.atoms[b.j].symbol), 12);

            if mol.atoms[b.i].atomic_num != 1 && mol.atoms[b.j].atomic_num != 1 {
                heavy_lengths.push(vnorm(vsub(pos[b.i], pos[b.j])));
            }
        }

        let heavy_pts: Vec<[f64; 3]> = mol
            .atoms
            .iter()
            .enumerate()
            .filter(|(_, a)| a.atomic_num != 1)
            .map(|(i, _)| pos[i])
            .collect();
        let planarity = planarity_rms(&heavy_pts);

        append_sdf(&mut sdf_text, &name, &mol, &pos, energy, ff_name);

        let (bmin, bmax, bmean) = if heavy_lengths.is_empty() {
            (Value::Null, Value::Null, Value::Null)
        } else {
            let lo = heavy_lengths.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = heavy_lengths.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let avg = heavy_lengths.iter().sum::<f64>() / heavy_lengths.len() as f64;
            (json!(lo), json!(hi), json!(avg))
        };

        let mut rec = Map::new();
        rec.insert("name".into(), json!(name));
        rec.insert("atoms".into(), json!(n_atoms));
        rec.insert("heavy_atoms".into(), json!(heavy_pts.len()));
        rec.insert("forcefield".into(), json!(ff_name));
        rec.insert("energy_kcal_mol".into(), json!(energy));
        rec.insert("heavy_bond_min".into(), bmin);
        rec.insert("heavy_bond_max".into(), bmax);
        rec.insert("heavy_bond_mean".into(), bmean);
        rec.insert("planarity_rms".into(), json!(planarity));
        results.push(rec);
    }

    if let Err(e) = std::fs::write(out("molecules3d.sdf"), sdf_text) {
        fail(&format!("cannot write out/molecules3d.sdf: {e}"), None);
    }

    scene.meshes.push(atoms_mesh);
    scene.meshes.push(bonds_mesh);
    let glb = scene.to_glb().unwrap_or_else(|e| fail(&format!("cannot encode scene.glb: {e}"), None));
    if let Err(e) = std::fs::write(out("scene.glb"), glb) {
        fail(&format!("cannot write out/scene.glb: {e}"), None);
    }

    let (lo, hi) = scene.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
    let mut values = Map::new();
    values.insert("count".into(), json!(results.len()));
    values.insert(
        "scene".into(),
        json!({
            "file": "scene.glb",
            "triangles": scene.triangle_count(),
            "bounds_min": [lo[0], lo[1], lo[2]],
            "bounds_max": [hi[0], hi[1], hi[2]],
            "unit": "Å",
        }),
    );
    if results.len() == 1 {
        for (k, v) in results.pop().unwrap() {
            values.insert(k, v);
        }
    } else {
        values.insert("molecules".into(), Value::Array(results.into_iter().map(Value::Object).collect()));
    }

    done(Value::Object(values));
}

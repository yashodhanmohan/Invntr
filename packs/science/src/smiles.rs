//! Pure-Rust SMILES parser & molecular graph representation for cheminformatics instruments.

use crate::iupac::{element, format_hill, formula_masses, rdbe};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct MolAtom {
    pub symbol: String,
    pub aromatic: bool,
    pub charge: i32,
    pub explicit_h: Option<usize>,
    pub implicit_h: usize,
}

#[derive(Clone, Debug)]
pub struct MolBond {
    pub a: usize,
    pub b: usize,
    pub order: u8, // 1, 2, 3, or 4 (aromatic)
}

#[derive(Clone, Debug)]
pub struct MolGraph {
    pub atoms: Vec<MolAtom>,
    pub bonds: Vec<MolBond>,
    pub adj: Vec<Vec<(usize, u8)>>,
}

impl MolGraph {
    pub fn parse_smiles(smiles: &str) -> Result<MolGraph, String> {
        let s = smiles.trim();
        if s.is_empty() {
            return Err("empty SMILES".into());
        }
        let b = s.as_bytes();
        let mut i = 0;
        let mut atoms: Vec<MolAtom> = Vec::new();
        let mut bonds: Vec<MolBond> = Vec::new();
        let mut stack: Vec<Option<usize>> = Vec::new();
        let mut prev: Option<usize> = None;
        let mut pending_order: Option<u8> = None;
        let mut rings: HashMap<usize, (usize, Option<u8>)> = HashMap::new();

        while i < b.len() {
            let c = b[i] as char;
            match c {
                '(' => {
                    stack.push(prev);
                    i += 1;
                }
                ')' => {
                    prev = stack.pop().ok_or("unmatched ')' in SMILES")?;
                    pending_order = None;
                    i += 1;
                }
                '.' => {
                    prev = None;
                    pending_order = None;
                    i += 1;
                }
                '-' => {
                    pending_order = Some(1);
                    i += 1;
                }
                '=' => {
                    pending_order = Some(2);
                    i += 1;
                }
                '#' => {
                    pending_order = Some(3);
                    i += 1;
                }
                ':' => {
                    pending_order = Some(4);
                    i += 1;
                }
                '/' | '\\' => {
                    i += 1;
                }
                '%' => {
                    if i + 2 >= b.len() {
                        return Err("truncated % ring closure".into());
                    }
                    let num: usize = std::str::from_utf8(&b[i + 1..i + 3])
                        .unwrap()
                        .parse()
                        .map_err(|_| "invalid % ring number")?;
                    let cur = prev.ok_or("ring closure without preceding atom")?;
                    close_ring(&mut rings, num, cur, pending_order.take(), &atoms, &mut bonds)?;
                    i += 3;
                }
                '0'..='9' => {
                    let num = (b[i] - b'0') as usize;
                    let cur = prev.ok_or("ring closure without preceding atom")?;
                    close_ring(&mut rings, num, cur, pending_order.take(), &atoms, &mut bonds)?;
                    i += 1;
                }
                '[' => {
                    let close = s[i..].find(']').ok_or("unclosed '[' in SMILES")? + i;
                    let inner = &s[i + 1..close];
                    let atom = parse_bracket_atom(inner)?;
                    let idx = atoms.len();
                    atoms.push(atom);
                    if let Some(p) = prev {
                        let order = pending_order.take().unwrap_or_else(|| {
                            if atoms[p].aromatic && atoms[idx].aromatic { 4 } else { 1 }
                        });
                        bonds.push(MolBond { a: p, b: idx, order });
                    }
                    prev = Some(idx);
                    i = close + 1;
                }
                _ => {
                    let (atom, step) = parse_organic_atom(&s[i..])?;
                    let idx = atoms.len();
                    atoms.push(atom);
                    if let Some(p) = prev {
                        let order = pending_order.take().unwrap_or_else(|| {
                            if atoms[p].aromatic && atoms[idx].aromatic { 4 } else { 1 }
                        });
                        bonds.push(MolBond { a: p, b: idx, order });
                    }
                    prev = Some(idx);
                    i += step;
                }
            }
        }
        if !rings.is_empty() {
            return Err(format!("unclosed ring(s) in SMILES '{smiles}'"));
        }
        if !stack.is_empty() {
            return Err(format!("unclosed '(' in SMILES '{smiles}'"));
        }

        let mut adj = vec![Vec::new(); atoms.len()];
        for bd in &bonds {
            adj[bd.a].push((bd.b, bd.order));
            adj[bd.b].push((bd.a, bd.order));
        }

        // Compute implicit hydrogens for non-bracket atoms
        for idx in 0..atoms.len() {
            if let Some(eh) = atoms[idx].explicit_h {
                atoms[idx].implicit_h = eh;
                continue;
            }
            let sym = atoms[idx].symbol.as_str();
            let arom = atoms[idx].aromatic;
            let mut bond_sum_x2: usize = 0;
            let mut arom_bonds = 0usize;
            for &(_, ord) in &adj[idx] {
                if ord == 4 {
                    bond_sum_x2 += 3;
                    arom_bonds += 1;
                } else {
                    bond_sum_x2 += ord as usize * 2;
                }
            }
            // Standard organic subset valence
            let bo = if arom {
                // For aromatic C/N/O/S: e.g. benzene C has 2 aromatic bonds -> bond order 3 -> 1 H
                let non_arom: usize = adj[idx].iter().filter(|&&(_, o)| o != 4).map(|&(_, o)| o as usize).sum();
                if sym == "C" {
                    (arom_bonds + non_arom + 1).min(4)
                } else if sym == "N" {
                    // pyridine N (2 arom bonds, 0 exocyclic) -> 0 H; pyrrole is bracketed [nH]
                    if arom_bonds == 2 && non_arom == 0 { 3 } else { arom_bonds + non_arom }
                } else {
                    (bond_sum_x2 + 1) / 2
                }
            } else {
                bond_sum_x2 / 2
            };
            let target_val = match sym {
                "B" => 3,
                "C" => 4,
                "N" => if bo <= 3 { 3 } else { 5 },
                "O" => 2,
                "P" => if bo <= 3 { 3 } else { 5 },
                "S" => if bo <= 2 { 2 } else if bo <= 4 { 4 } else { 6 },
                "F" | "Cl" | "Br" | "I" => 1,
                _ => bo,
            };
            atoms[idx].implicit_h = target_val.saturating_sub(bo);
        }

        Ok(MolGraph { atoms, bonds, adj })
    }

    pub fn formula_counts(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for a in &self.atoms {
            *counts.entry(a.symbol.clone()).or_insert(0) += 1;
            if a.implicit_h > 0 {
                *counts.entry("H".to_string()).or_insert(0) += a.implicit_h;
            }
        }
        counts
    }

    pub fn formula(&self) -> String {
        format_hill(&self.formula_counts())
    }

    pub fn masses(&self) -> Result<(f64, f64), String> {
        formula_masses(&self.formula_counts())
    }

    pub fn rdbe(&self) -> f64 {
        rdbe(&self.formula_counts())
    }

    pub fn components(&self) -> usize {
        let mut seen = vec![false; self.atoms.len()];
        let mut comp = 0;
        for start in 0..self.atoms.len() {
            if seen[start] {
                continue;
            }
            comp += 1;
            let mut q = vec![start];
            seen[start] = true;
            while let Some(u) = q.pop() {
                for &(v, _) in &self.adj[u] {
                    if !seen[v] {
                        seen[v] = true;
                        q.push(v);
                    }
                }
            }
        }
        comp
    }

    /// Cyclomatic number (SSSR ring count = E - V + C).
    pub fn ring_count(&self) -> usize {
        let e = self.bonds.len();
        let v = self.atoms.len();
        let c = self.components();
        (e + c).saturating_sub(v)
    }

    /// Identify bonds that lie in at least one cycle.
    pub fn ring_bonds(&self) -> HashSet<(usize, usize)> {
        let mut rb = HashSet::new();
        for bd in &self.bonds {
            // BFS from bd.a to bd.b without using edge (bd.a, bd.b)
            let mut seen = vec![false; self.atoms.len()];
            let mut q = std::collections::VecDeque::new();
            seen[bd.a] = true;
            q.push_back(bd.a);
            let mut found = false;
            while let Some(u) = q.pop_front() {
                for &(v, _) in &self.adj[u] {
                    if (u == bd.a && v == bd.b) || (u == bd.b && v == bd.a) {
                        continue;
                    }
                    if v == bd.b {
                        found = true;
                        break;
                    }
                    if !seen[v] {
                        seen[v] = true;
                        q.push_back(v);
                    }
                }
                if found {
                    break;
                }
            }
            if found {
                rb.insert((bd.a.min(bd.b), bd.a.max(bd.b)));
            }
        }
        rb
    }

    pub fn hbd(&self) -> usize {
        self.atoms
            .iter()
            .filter(|a| (a.symbol == "N" || a.symbol == "O") && a.implicit_h > 0)
            .count()
    }

    pub fn hba(&self) -> usize {
        self.atoms
            .iter()
            .filter(|a| a.symbol == "N" || a.symbol == "O")
            .count()
    }

    pub fn rotatable_bonds(&self) -> usize {
        let rb = self.ring_bonds();
        self.bonds
            .iter()
            .filter(|bd| {
                bd.order == 1
                    && !rb.contains(&(bd.a.min(bd.b), bd.a.max(bd.b)))
                    && self.adj[bd.a].len() > 1
                    && self.adj[bd.b].len() > 1
                    && self.atoms[bd.a].symbol != "H"
                    && self.atoms[bd.b].symbol != "H"
            })
            .count()
    }

    /// Ertl (2000) topological polar surface area (N and O contributions, Å²).
    pub fn tpsa(&self) -> f64 {
        let mut area = 0.0;
        for (idx, a) in self.atoms.iter().enumerate() {
            let deg = self.adj[idx].len();
            let h = a.implicit_h;
            let has_double = self.adj[idx].iter().any(|&(_, o)| o == 2);
            let has_triple = self.adj[idx].iter().any(|&(_, o)| o == 3);
            match a.symbol.as_str() {
                "O" => {
                    if a.aromatic {
                        area += 13.14;
                    } else if has_double {
                        area += 17.07;
                    } else if h >= 1 {
                        area += 20.23;
                    } else if a.charge < 0 {
                        area += 23.06;
                    } else {
                        area += 9.23;
                    }
                }
                "N" => {
                    if a.aromatic {
                        area += if h >= 1 { 15.79 } else { 12.89 };
                    } else if has_triple {
                        area += 23.79;
                    } else if has_double {
                        area += if h >= 1 { 23.85 } else { 12.36 };
                    } else if h >= 2 {
                        area += 26.02;
                    } else if h == 1 {
                        area += 12.03;
                    } else if deg >= 3 {
                        area += 3.24;
                    } else {
                        area += 12.36;
                    }
                }
                _ => {}
            }
        }
        area
    }

    /// Circular Morgan-like topological fingerprint (radius r, folded to n_bits).
    pub fn circular_fp(&self, radius: usize, n_bits: usize) -> Vec<bool> {
        let n = self.atoms.len();
        let mut inv: Vec<u64> = (0..n)
            .map(|i| {
                let a = &self.atoms[i];
                let z = element(&a.symbol).map(|e| e.atomic_number as u64).unwrap_or(0);
                let deg = self.adj[i].len() as u64;
                let h = a.implicit_h as u64;
                let arom = if a.aromatic { 1u64 } else { 0u64 };
                mix64(z * 1009 + deg * 131 + h * 17 + arom * 7 + (a.charge + 10) as u64)
            })
            .collect();

        let mut bits = vec![false; n_bits];
        for &v in &inv {
            bits[(v as usize) % n_bits] = true;
        }
        for r in 1..=radius {
            let mut next_inv = vec![0u64; n];
            for i in 0..n {
                let mut nbrs: Vec<(u8, u64)> = self.adj[i].iter().map(|&(j, o)| (o, inv[j])).collect();
                nbrs.sort_unstable();
                let mut h = mix64(inv[i] ^ ((r as u64).wrapping_mul(0x9e3779b97f4a7c15)));
                for (o, nv) in nbrs {
                    h = mix64(h.wrapping_mul(31).wrapping_add(o as u64).wrapping_add(nv));
                }
                next_inv[i] = h;
                bits[(h as usize) % n_bits] = true;
            }
            inv = next_inv;
        }
        bits
    }
}

fn mix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn close_ring(
    rings: &mut HashMap<usize, (usize, Option<u8>)>,
    num: usize,
    cur: usize,
    pending: Option<u8>,
    atoms: &[MolAtom],
    bonds: &mut Vec<MolBond>,
) -> Result<(), String> {
    if let Some((other, other_ord)) = rings.remove(&num) {
        if other == cur {
            return Err("self-loop ring closure in SMILES".into());
        }
        let order = pending.or(other_ord).unwrap_or_else(|| {
            if atoms[other].aromatic && atoms[cur].aromatic { 4 } else { 1 }
        });
        bonds.push(MolBond { a: other, b: cur, order });
    } else {
        rings.insert(num, (cur, pending));
    }
    Ok(())
}

fn parse_organic_atom(s: &str) -> Result<(MolAtom, usize), String> {
    let b = s.as_bytes();
    if b.len() >= 2 && (s.starts_with("Cl") || s.starts_with("Br")) {
        return Ok((
            MolAtom {
                symbol: s[..2].to_string(),
                aromatic: false,
                charge: 0,
                explicit_h: None,
                implicit_h: 0,
            },
            2,
        ));
    }
    let c = b[0] as char;
    let (sym, arom) = match c {
        'B' | 'C' | 'N' | 'O' | 'P' | 'S' | 'F' | 'I' => (c.to_string(), false),
        'b' | 'c' | 'n' | 'o' | 'p' | 's' => (c.to_ascii_uppercase().to_string(), true),
        _ => return Err(format!("unexpected atom token '{c}' in SMILES")),
    };
    Ok((
        MolAtom {
            symbol: sym,
            aromatic: arom,
            charge: 0,
            explicit_h: None,
            implicit_h: 0,
        },
        1,
    ))
}

fn parse_bracket_atom(inner: &str) -> Result<MolAtom, String> {
    let b = inner.as_bytes();
    let mut i = 0;
    // Skip optional isotope digits
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i >= b.len() || !b[i].is_ascii_alphabetic() {
        return Err(format!("invalid bracket atom '[{inner}]'"));
    }
    let arom = b[i].is_ascii_lowercase();
    let mut sym = (b[i] as char).to_ascii_uppercase().to_string();
    i += 1;
    if !arom && i < b.len() && b[i].is_ascii_lowercase() {
        sym.push(b[i] as char);
        i += 1;
    }
    if element(&sym).is_none() {
        return Err(format!("unknown element '{sym}' in bracket atom '[{inner}]'"));
    }
    // Skip chirality @ / @@
    while i < b.len() && b[i] == b'@' {
        i += 1;
    }
    // Explicit H count
    let mut exp_h = 0usize;
    if i < b.len() && b[i] == b'H' {
        i += 1;
        let num_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        exp_h = if num_start == i {
            1
        } else {
            std::str::from_utf8(&b[num_start..i]).unwrap().parse().unwrap_or(1)
        };
    }
    // Charge
    let mut charge = 0i32;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        let sign = if b[i] == b'+' { 1 } else { -1 };
        i += 1;
        let num_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let mag: i32 = if num_start == i {
            let mut cnt = 1;
            while i < b.len() && ((sign > 0 && b[i] == b'+') || (sign < 0 && b[i] == b'-')) {
                cnt += 1;
                i += 1;
            }
            cnt
        } else {
            std::str::from_utf8(&b[num_start..i]).unwrap().parse().unwrap_or(1)
        };
        charge = sign * mag;
    }
    Ok(MolAtom {
        symbol: sym,
        aromatic: arom,
        charge,
        explicit_h: Some(exp_h),
        implicit_h: exp_h,
    })
}

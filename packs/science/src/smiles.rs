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

        let build_adj = |bonds: &[MolBond]| {
            let mut adj = vec![Vec::new(); atoms.len()];
            for bd in bonds {
                adj[bd.a].push((bd.b, bd.order));
                adj[bd.b].push((bd.a, bd.order));
            }
            adj
        };
        let mut adj = build_adj(&bonds);
        // A bond written without a symbol between two aromatic atoms is aromatic only inside a
        // ring; between rings (biphenyl, c1ccccc1c1ccccc1) it is single (OpenSMILES).
        let rb = MolGraph { atoms: atoms.clone(), bonds: bonds.clone(), adj: adj.clone() }.ring_bonds();
        let mut changed = false;
        for bd in bonds.iter_mut() {
            if bd.order == 4 && !rb.contains(&(bd.a.min(bd.b), bd.a.max(bd.b))) {
                bd.order = 1;
                changed = true;
            }
        }
        if changed {
            adj = build_adj(&bonds);
        }

        // Hydrogens. OpenSMILES v1.0 ("Organic Subset"): an organic-subset atom takes implicit
        // hydrogens up to the next normal valence above the sum of its bond orders. An aromatic atom
        // ("Kekule and Aromatic Representations") stands for its Kekule form, so its hydrogens are
        // those of the Kekule structure: each aromatic bond counts 1, and an aromatic atom whose
        // valence still has room takes exactly one double bond inside the aromatic system. A
        // bracket atom has the hydrogens written in it. Thiophene's s has two aromatic bonds and
        // valence 2: no room, no double bond, no hydrogen.
        let mut needs_pi = vec![false; atoms.len()];
        for idx in 0..atoms.len() {
            let sum: usize = adj[idx].iter().map(|&(_, o)| if o == 4 { 1 } else { o as usize }).sum();
            let n_arom = adj[idx].iter().filter(|&&(_, o)| o == 4).count();
            let a = atoms[idx].clone();
            if a.aromatic && n_arom < 2 {
                return Err(format!(
                    "aromatic atom '{}' (atom {}) is not in an aromatic ring: write it in upper case (Kekule form) or close its ring",
                    a.symbol.to_ascii_lowercase(), idx + 1
                ));
            }
            let vals = valences(&a.symbol, a.charge);
            if vals.is_empty() {
                if a.explicit_h.is_none() || a.aromatic {
                    return Err(format!("no normal valence known for '{}' with charge {}: write it as a bracket atom outside an aromatic ring", a.symbol, a.charge));
                }
                continue;
            }
            match a.explicit_h {
                Some(eh) => {
                    atoms[idx].implicit_h = eh;
                    if a.aromatic {
                        let used = sum + eh;
                        let next = vals.iter().copied().find(|&v| v >= used);
                        needs_pi[idx] = matches!(next, Some(v) if v > used);
                    }
                }
                None => {
                    let next = vals.iter().copied().find(|&v| v >= sum);
                    let room = next.map(|v| v - sum).unwrap_or(0);
                    if a.aromatic && room >= 1 {
                        needs_pi[idx] = true;
                        atoms[idx].implicit_h = room - 1;
                    } else {
                        atoms[idx].implicit_h = room;
                    }
                }
            }
        }
        if let Some(bad) = kekule_check(&atoms, &adj, &needs_pi) {
            return Err(bad);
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

    /// Net charge: the sum of the bracket-atom charges.
    pub fn total_charge(&self) -> i32 {
        self.atoms.iter().map(|a| a.charge).sum()
    }

    /// Hill formula, with the net charge after it as PubChem writes it (H4N+, C2H3O2-, Ca+2).
    pub fn formula(&self) -> String {
        let mut f = format_hill(&self.formula_counts());
        let q = self.total_charge();
        if q != 0 {
            f.push(if q > 0 { '+' } else { '-' });
            if q.abs() > 1 {
                f.push_str(&q.abs().to_string());
            }
        }
        f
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

    /// Ertl, Rohde & Selzer (2000) topological polar surface area: the sum of the contributions of
    /// the N and O atom types of their Table 1 (S and P are not counted, as in their standard TPSA).
    /// Each value used here was checked against PubChem's TPSA for a molecule with that one polar
    /// atom type (see the instrument's NOTES.md). Returns the atoms whose type is not implemented
    /// (charged N, charged O other than O-, unusual valences) instead of a number.
    pub fn tpsa_checked(&self) -> Result<f64, Vec<String>> {
        let mut area = 0.0;
        let mut unsupported = Vec::new();
        for (idx, a) in self.atoms.iter().enumerate() {
            if a.symbol != "N" && a.symbol != "O" {
                continue;
            }
            let heavy: Vec<(usize, u8)> = self.adj[idx].iter().copied().filter(|&(j, _)| self.atoms[j].symbol != "H").collect();
            let h = a.implicit_h + self.adj[idx].len() - heavy.len();
            let deg = heavy.len();
            let count = |o: u8| heavy.iter().filter(|&&(_, x)| x == o).count();
            let (s1, d2, t3, ar) = (count(1), count(2), count(3), count(4));
            let in_ring3 = heavy.iter().any(|&(u, _)| heavy.iter().any(|&(v, _)| u < v && self.adj[u].iter().any(|&(w, _)| w == v)));
            let c = match (a.symbol.as_str(), a.charge, a.aromatic) {
                ("O", 0, true) if ar == 2 && h == 0 && deg == 2 => Some(13.14),
                ("O", 0, false) if deg == 1 && d2 == 1 && h == 0 => Some(17.07),
                ("O", 0, false) if deg == 1 && s1 == 1 && h == 1 => Some(20.23),
                ("O", 0, false) if deg == 2 && s1 == 2 && h == 0 => Some(if in_ring3 { 12.53 } else { 9.23 }),
                ("O", -1, false) if deg == 1 && s1 == 1 && h == 0 => Some(23.06),
                ("N", 0, false) if deg == 3 && s1 == 3 && h == 0 => Some(if in_ring3 { 3.01 } else { 3.24 }),
                ("N", 0, false) if deg == 3 && s1 == 1 && d2 == 2 && h == 0 => Some(11.68),
                ("N", 0, false) if deg == 2 && s1 == 1 && d2 == 1 && h == 0 => Some(12.36),
                ("N", 0, false) if deg == 2 && d2 == 1 && t3 == 1 && h == 0 => Some(13.60),
                ("N", 0, false) if deg == 1 && t3 == 1 && h == 0 => Some(23.79),
                ("N", 0, false) if deg == 2 && s1 == 2 && h == 1 => Some(if in_ring3 { 21.94 } else { 12.03 }),
                ("N", 0, false) if deg == 1 && d2 == 1 && h == 1 => Some(23.85),
                ("N", 0, false) if deg == 1 && s1 == 1 && h == 2 => Some(26.02),
                ("N", 0, true) if ar == 2 && deg == 2 && h == 0 => Some(12.89),
                ("N", 0, true) if ar == 2 && deg == 2 && h == 1 => Some(15.79),
                ("N", 0, true) if ar == 3 && deg == 3 && h == 0 => Some(4.41),
                ("N", 0, true) if ar == 2 && s1 == 1 && deg == 3 && h == 0 => Some(4.93),
                ("N", 0, true) if ar == 2 && d2 == 1 && deg == 3 && h == 0 => Some(8.39),
                _ => None,
            };
            match c {
                Some(v) => area += v,
                None => unsupported.push(format!(
                    "atom {} ({}{}{}, {} heavy neighbours, {} H)",
                    idx + 1,
                    if a.aromatic { a.symbol.to_ascii_lowercase() } else { a.symbol.clone() },
                    if a.charge > 0 { "+" } else if a.charge < 0 { "-" } else { "" },
                    if a.charge.abs() > 1 { a.charge.abs().to_string() } else { String::new() },
                    deg,
                    h
                )),
            }
        }
        if unsupported.is_empty() { Ok(area) } else { Err(unsupported) }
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

/// Normal valences (OpenSMILES organic-subset table) for an element, shifted for a charge by the
/// isoelectronic element (N+ like C, O+ like N, C- like N, N- like O ...). Empty when unknown.
fn valences(sym: &str, charge: i32) -> Vec<usize> {
    let group = |s: &str| -> Option<i32> {
        Some(match s {
            "B" => 3,
            "C" | "Si" => 4,
            "N" | "P" | "As" => 5,
            "O" | "S" | "Se" | "Te" => 6,
            "F" | "Cl" | "Br" | "I" => 7,
            _ => return None,
        })
    };
    let Some(g) = group(sym) else { return vec![] };
    // Valence electrons after the charge; the valences are those of that column.
    let e = g - charge;
    let heavy = !matches!(sym, "B" | "C" | "N" | "O" | "F");
    match e {
        3 => vec![3],
        4 => vec![4],
        5 => if heavy || sym == "N" { vec![3, 5] } else { vec![3] },
        6 => if heavy { vec![2, 4, 6] } else { vec![2] },
        7 => vec![1],
        2 => vec![2],
        _ => vec![],
    }
}

/// Every aromatic atom that needs a double bond must get exactly one, from a neighbour that also
/// needs one, over an aromatic bond: a perfect matching (a Kekule structure). Returns why not.
fn kekule_check(atoms: &[MolAtom], adj: &[Vec<(usize, u8)>], needs: &[bool]) -> Option<String> {
    let nodes: Vec<usize> = (0..atoms.len()).filter(|&i| needs[i]).collect();
    if nodes.is_empty() {
        return None;
    }
    let mut mate: Vec<Option<usize>> = vec![None; atoms.len()];
    let mut budget = 2_000_000usize;
    fn search(nodes: &[usize], adj: &[Vec<(usize, u8)>], needs: &[bool], mate: &mut Vec<Option<usize>>, budget: &mut usize) -> Option<bool> {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        // The unmatched atom with the fewest free partners goes first.
        let mut best: Option<(usize, usize)> = None;
        for &u in nodes {
            if mate[u].is_some() {
                continue;
            }
            let k = adj[u].iter().filter(|&&(v, o)| o == 4 && needs[v] && mate[v].is_none()).count();
            if best.is_none_or(|(_, bk)| k < bk) {
                best = Some((u, k));
            }
        }
        let Some((u, k)) = best else { return Some(true) };
        if k == 0 {
            return Some(false);
        }
        let cands: Vec<usize> = adj[u].iter().filter(|&&(v, o)| o == 4 && needs[v] && mate[v].is_none()).map(|&(v, _)| v).collect();
        for v in cands {
            mate[u] = Some(v);
            mate[v] = Some(u);
            match search(nodes, adj, needs, mate, budget) {
                Some(true) => return Some(true),
                None => return None,
                Some(false) => {}
            }
            mate[u] = None;
            mate[v] = None;
        }
        Some(false)
    }
    match search(&nodes, adj, needs, &mut mate, &mut budget) {
        Some(true) => None,
        Some(false) => Some(
            "the aromatic rings have no Kekule structure (no way to place alternating double bonds): a pyrrole-type nitrogen must be written [nH] (or n with a substituent), and every lowercase atom must be in an aromatic ring; or write the molecule in Kekule form with = bonds".into(),
        ),
        None => Some("the aromatic system is too large to check for a Kekule structure: write it in Kekule form with = bonds".into()),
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
    if i < b.len() && b[i].is_ascii_digit() {
        return Err(format!(
            "isotope label in '[{inner}]' is not supported: the masses would be those of the most abundant isotope; remove the label and add the mass shift yourself"
        ));
    }
    if i < b.len() && b[i] == b'*' {
        return Err(format!("wildcard atom '[{inner}]' is not supported: give a real element"));
    }
    if i >= b.len() || !b[i].is_ascii_alphabetic() {
        return Err(format!("invalid bracket atom '[{inner}]'"));
    }
    let arom = b[i].is_ascii_lowercase();
    let sym = if arom {
        // Aromatic bracket symbols (OpenSMILES): b c n o p s se as te.
        let two = inner.get(i..i + 2).unwrap_or("");
        if matches!(two, "se" | "as" | "te") {
            i += 2;
            let mut t = two[..1].to_ascii_uppercase();
            t.push_str(&two[1..]);
            t
        } else if matches!(b[i], b'b' | b'c' | b'n' | b'o' | b'p' | b's') {
            i += 1;
            (b[i - 1] as char).to_ascii_uppercase().to_string()
        } else {
            return Err(format!("'[{inner}]': only b, c, n, o, p, s, se, as and te can be aromatic"));
        }
    } else {
        let mut t = (b[i] as char).to_string();
        i += 1;
        if i < b.len() && b[i].is_ascii_lowercase() {
            let two = format!("{t}{}", b[i] as char);
            if element(&two).is_some() {
                t = two;
                i += 1;
            }
        }
        t
    };
    if element(&sym).is_none() {
        return Err(format!("unknown element '{sym}' in bracket atom '[{inner}]'"));
    }
    // Chirality @ or @@ (does not change the graph).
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
        exp_h = if num_start == i { 1 } else { std::str::from_utf8(&b[num_start..i]).unwrap().parse().unwrap_or(1) };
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
    // Atom class :n (a label, no chemistry).
    if i < b.len() && b[i] == b':' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < b.len() {
        return Err(format!(
            "'[{inner}]': cannot read '{}' (supported inside brackets: element, @ or @@, H count, charge, :class)",
            &inner[i..]
        ));
    }
    Ok(MolAtom {
        symbol: sym,
        aromatic: arom,
        charge,
        explicit_h: Some(exp_h),
        implicit_h: exp_h,
    })
}

#[cfg(test)]
mod tests {
    use super::MolGraph;

    fn formula(s: &str) -> String {
        MolGraph::parse_smiles(s).unwrap().formula()
    }

    #[test]
    fn aromatic_hydrogens_follow_the_kekule_form() {
        // Molecular formulas of named molecules (PubChem): no H on aromatic S, O or a pyridine N.
        assert_eq!(formula("c1ccsc1"), "C4H4S"); // thiophene
        assert_eq!(formula("o1cccc1"), "C4H4O"); // furan
        assert_eq!(formula("[nH]1cccc1"), "C4H5N"); // pyrrole
        assert_eq!(formula("c1ccncc1"), "C5H5N"); // pyridine
        assert_eq!(formula("c1ccc2sccc2c1"), "C8H6S"); // benzothiophene
        assert_eq!(formula("c1ccc2[nH]ccc2c1"), "C8H7N"); // indole
        assert_eq!(formula("O=c1cccc[nH]1"), "C5H5NO"); // 2-pyridone
        assert_eq!(formula("c1cc[nH+]cc1"), "C5H6N+"); // pyridinium
        assert_eq!(formula("c1ccccc1c1ccccc1"), "C12H10"); // biphenyl
        assert_eq!(formula("[se]1cccc1"), "C4H4Se"); // selenophene
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        for bad in ["c1ccnc1", "[13CH4]", "[C@TH1](F)(Cl)Br", "*C", "[*]C", "c1cccc1C", "cC", "[xe]"] {
            assert!(MolGraph::parse_smiles(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn biphenyl_link_is_a_rotatable_single_bond() {
        assert_eq!(MolGraph::parse_smiles("c1ccccc1c1ccccc1").unwrap().rotatable_bonds(), 1);
    }

    #[test]
    fn tpsa_refuses_charged_nitrogen() {
        assert!(MolGraph::parse_smiles("C[N+](=O)[O-]").unwrap().tpsa_checked().is_err());
        assert_eq!(MolGraph::parse_smiles("CC(=O)[O-]").unwrap().tpsa_checked().unwrap(), 17.07 + 23.06); // acetate, PubChem 40.1
    }
}

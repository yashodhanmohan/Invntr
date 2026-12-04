//! MDL MOL files, V2000 connection tables, from the published CTfile format description.
//! Reading takes the atom and bond blocks with `M  CHG`, `M  ISO` and the old atom-line charge
//! code; drawings are rescaled so the median bond is one unit. Writing uses 1.5 Å bonds.

use crate::{Atom, AtomId, BondOrder, ChemError, Element, MAX_ATOMS, Molecule};

/// Bond length written to files, in Ångström-like units, matching common practice.
const FILE_BOND_LENGTH: f64 = 1.5;

fn field(line: &str, from: usize, to: usize) -> &str {
    line.get(from..to.min(line.len())).or_else(|| line.get(from..)).unwrap_or("").trim()
}

fn int(line: &str, from: usize, to: usize, what: &str, line_no: usize) -> Result<i64, ChemError> {
    let f = field(line, from, to);
    f.parse().map_err(|_| ChemError::Parse(format!("line {line_no}: {what} `{f}` is not a whole number")))
}

fn num(line: &str, from: usize, to: usize, what: &str, line_no: usize) -> Result<f64, ChemError> {
    let f = field(line, from, to);
    f.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| ChemError::Parse(format!("line {line_no}: {what} `{f}` is not a number")))
}

/// Read the first molecule of a MOL or SD file. Returns the molecule and its name (first line).
pub fn read_molfile(text: &str) -> Result<(Molecule, String), ChemError> {
    let lines: Vec<&str> = text.lines().collect();
    let name = lines.first().map(|l| l.trim().to_string()).unwrap_or_default();
    let counts = lines.get(3).ok_or_else(|| ChemError::Parse("the file ends before the counts line (line 4)".into()))?;
    if counts.contains("V3000") {
        return Err(ChemError::Parse("V3000 MOL files are not supported yet; save as V2000".into()));
    }
    let n_atoms = usize::try_from(int(counts, 0, 3, "atom count", 4)?).map_err(|_| ChemError::Parse("negative atom count".into()))?;
    let n_bonds = usize::try_from(int(counts, 3, 6, "bond count", 4)?).map_err(|_| ChemError::Parse("negative bond count".into()))?;
    if n_atoms > MAX_ATOMS || n_bonds > MAX_ATOMS * 4 {
        return Err(ChemError::TooLarge(MAX_ATOMS));
    }
    let needed = 4 + n_atoms + n_bonds;
    if lines.len() < needed {
        return Err(ChemError::Parse(format!("the counts line promises {n_atoms} atoms and {n_bonds} bonds, but the file ends early")));
    }

    let mut m = Molecule::new();
    let mut ids = Vec::with_capacity(n_atoms);
    for i in 0..n_atoms {
        let no = 5 + i;
        let line = lines.get(4 + i).copied().unwrap_or("");
        let x = num(line, 0, 10, "x", no)?;
        let y = num(line, 10, 20, "y", no)?;
        let symbol = field(line, 31, 34);
        let element = Element::from_symbol(symbol).ok_or_else(|| ChemError::Parse(format!("line {no}: `{symbol}` is not an element")))?;
        let mut atom = Atom::new(element, [x, y]);
        // Old-style charge code: 1 = +3, 2 = +2, 3 = +1, 5 = −1, 6 = −2, 7 = −3.
        atom.charge = match field(line, 36, 39).parse::<i64>().unwrap_or(0) {
            1 => 3,
            2 => 2,
            3 => 1,
            5 => -1,
            6 => -2,
            7 => -3,
            _ => 0,
        };
        ids.push(m.add_atom(atom)?);
    }
    let atom_ref = |v: i64, no: usize| -> Result<AtomId, ChemError> {
        usize::try_from(v)
            .ok()
            .and_then(|v| v.checked_sub(1))
            .and_then(|i| ids.get(i).copied())
            .ok_or_else(|| ChemError::Parse(format!("line {no}: atom number {v} is out of range")))
    };
    for i in 0..n_bonds {
        let no = 5 + n_atoms + i;
        let line = lines.get(4 + n_atoms + i).copied().unwrap_or("");
        let a = atom_ref(int(line, 0, 3, "first atom", no)?, no)?;
        let b = atom_ref(int(line, 3, 6, "second atom", no)?, no)?;
        let order = match int(line, 6, 9, "bond type", no)? {
            1 => BondOrder::Single,
            2 => BondOrder::Double,
            3 => BondOrder::Triple,
            4 => BondOrder::Aromatic,
            t => return Err(ChemError::Parse(format!("line {no}: bond type {t} is not supported"))),
        };
        if a != b {
            let id = m.add_bond(a, b, order)?;
            // Bond stereo: 1 = wedge, 6 = hash, narrow end at the first atom.
            let stereo = match field(line, 9, 12).parse::<i64>().unwrap_or(0) {
                1 => crate::BondStereo::Wedge,
                6 => crate::BondStereo::Hash,
                _ => crate::BondStereo::None,
            };
            if stereo != crate::BondStereo::None && order == BondOrder::Single {
                m.set_bond_stereo(id, stereo, a)?;
            }
        }
    }
    // Properties block: `M  CHG` and `M  ISO` replace the atom-line values for every atom they name.
    let mut charged = false;
    for (i, line) in lines.iter().enumerate().skip(needed) {
        let no = i + 1;
        if line.starts_with("M  END") || line.starts_with("$$$$") {
            break;
        }
        let kind = field(line, 3, 6);
        if kind != "CHG" && kind != "ISO" {
            continue;
        }
        if kind == "CHG" && !charged {
            charged = true;
            for id in &ids {
                m.atom_mut(*id)?.charge = 0;
            }
        }
        let parts: Vec<&str> = line.get(6..).unwrap_or("").split_whitespace().collect();
        let count: usize = parts.first().and_then(|c| c.parse().ok()).unwrap_or(0).min(8);
        for k in 0..count {
            let (Some(a), Some(v)) = (parts.get(1 + 2 * k), parts.get(2 + 2 * k)) else {
                return Err(ChemError::Parse(format!("line {no}: the {kind} list is shorter than its count")));
            };
            let a = atom_ref(a.parse().map_err(|_| ChemError::Parse(format!("line {no}: bad atom number `{a}`")))?, no)?;
            let v: i64 = v.parse().map_err(|_| ChemError::Parse(format!("line {no}: bad value `{v}`")))?;
            let atom = m.atom_mut(a)?;
            if kind == "CHG" {
                atom.charge = i8::try_from(v).map_err(|_| ChemError::Parse(format!("line {no}: charge {v} is out of range")))?;
            } else {
                atom.isotope = u16::try_from(v).ok().filter(|v| *v > 0);
            }
        }
    }
    // Aromatic bond type 4 becomes alternating single and double bonds where that works; a
    // system that cannot be assigned keeps its aromatic bonds.
    let mut kekule = m.clone();
    if crate::kekulize(&mut kekule).is_ok() {
        m = kekule;
    }
    let median = m.median_bond_length();
    if m.bond_count() > 0 && median > 1e-9 {
        m.scale(1.0 / median);
    }
    Ok((m, name))
}

/// Write a V2000 MOL file. Atom numbers follow ascending atom ids.
pub fn write_molfile(m: &Molecule, name: &str) -> Result<String, ChemError> {
    if m.atom_count() > 999 || m.bond_count() > 999 {
        return Err(ChemError::Invalid("V2000 MOL files hold at most 999 atoms and 999 bonds".into()));
    }
    let first_line: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    let mut out = format!("{first_line}\n  PotionCr          2D\n\n");
    out.push_str(&format!("{:>3}{:>3}  0  0  0  0  0  0  0  0999 V2000\n", m.atom_count(), m.bond_count()));
    let mut number = std::collections::BTreeMap::new();
    let mut charges = Vec::new();
    let mut isotopes = Vec::new();
    for (i, (id, a)) in m.atoms().enumerate() {
        let n = i + 1;
        number.insert(id, n);
        let (x, y) = (a.pos[0] * FILE_BOND_LENGTH, a.pos[1] * FILE_BOND_LENGTH);
        out.push_str(&format!("{x:>10.4}{y:>10.4}{:>10.4} {:<3} 0  0  0  0  0  0  0  0  0  0  0  0\n", 0.0, a.element.symbol()));
        if a.charge != 0 {
            charges.push((n, i64::from(a.charge)));
        }
        if let Some(iso) = a.isotope {
            isotopes.push((n, i64::from(iso)));
        }
    }
    for (_, b) in m.bonds() {
        let (Some(a), Some(c)) = (number.get(&b.a), number.get(&b.b)) else { continue };
        let t = match b.order {
            BondOrder::Single => 1,
            BondOrder::Double => 2,
            BondOrder::Triple => 3,
            BondOrder::Aromatic => 4,
        };
        let st = match b.stereo {
            crate::BondStereo::None => 0,
            crate::BondStereo::Wedge => 1,
            crate::BondStereo::Hash => 6,
        };
        out.push_str(&format!("{a:>3}{c:>3}{t:>3}{st:>3}\n"));
    }
    for (tag, list) in [("CHG", &charges), ("ISO", &isotopes)] {
        for chunk in list.chunks(8) {
            out.push_str(&format!("M  {tag}{:>3}", chunk.len()));
            for (n, v) in chunk {
                out.push_str(&format!(" {n:>3} {v:>3}"));
            }
            out.push('\n');
        }
    }
    out.push_str("M  END\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Composition, write_smiles};

    const ACETATE: &str = "acetate
  hand-made

  4  3  0  0  0  0  0  0  0  0999 V2000
    0.0000    0.0000    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
    1.2990    0.7500    0.0000 C   0  0  0  0  0  0  0  0  0  0  0  0
    2.5981    0.0000    0.0000 O   0  0  0  0  0  0  0  0  0  0  0  0
    1.2990    2.2500    0.0000 O   0  0  0  0  0  0  0  0  0  0  0  0
  1  2  1  0
  2  3  1  0
  2  4  2  0
M  CHG  1   3  -1
M  END
";

    #[test]
    fn reads_atoms_bonds_charges_and_rescales() {
        let (m, name) = read_molfile(ACETATE).unwrap();
        assert_eq!(name, "acetate");
        assert_eq!(Composition::whole(&m).formula(), "C2H3O2-");
        assert!((m.median_bond_length() - 1.0).abs() < 1e-3);
        assert_eq!(write_smiles(&m), "CC([O-])=O");
    }

    #[test]
    fn round_trips() {
        let (m, _) = read_molfile(ACETATE).unwrap();
        let text = write_molfile(&m, "acetate").unwrap();
        let (back, _) = read_molfile(&text).unwrap();
        assert_eq!(Composition::whole(&back).formula(), "C2H3O2-");
        assert_eq!(back.bond_count(), 3);
        for ((_, a), (_, b)) in m.atoms().zip(back.atoms()) {
            assert!((a.pos[0] - b.pos[0]).abs() < 1e-3 && (a.pos[1] - b.pos[1]).abs() < 1e-3);
        }
    }

    #[test]
    fn aromatic_bond_type_is_kekulized() {
        let mut text = String::from("benzene\n\n\n  6  6  0  0  0  0  0  0  0  0999 V2000\n");
        for i in 0..6 {
            let t = std::f64::consts::TAU * f64::from(i) / 6.0;
            text.push_str(&format!("{:>10.4}{:>10.4}{:>10.4} C   0  0  0  0  0  0  0  0  0  0  0  0\n", 1.4 * t.cos(), 1.4 * t.sin(), 0.0));
        }
        for i in 1..=6 {
            text.push_str(&format!("{i:>3}{:>3}  4  0\n", i % 6 + 1));
        }
        text.push_str("M  END\n");
        let (m, _) = read_molfile(&text).unwrap();
        assert_eq!(Composition::whole(&m).formula(), "C6H6");
        assert_eq!(write_smiles(&m), "c1ccccc1");
    }

    #[test]
    fn wedges_survive_a_round_trip() {
        let m = crate::read_smiles("N[C@@H](C)C(=O)O").unwrap();
        let before = crate::perceive_stereo(&m);
        let (back, _) = read_molfile(&write_molfile(&m, "ala").unwrap()).unwrap();
        assert_eq!(crate::perceive_stereo(&back).centers.values().collect::<Vec<_>>(), before.centers.values().collect::<Vec<_>>());
        assert_eq!(before.centers.len(), 1);
    }

    #[test]
    fn hostile_files_are_errors() {
        for bad in [
            "",
            "x\n\n\n",
            "x\n\n\n999999999  0  0  0  0  0  0  0  0  0999 V2000\n",
            "x\n\n\n  2  0  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 C   0\n",
            "x\n\n\n  1  1  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 C   0\n  1  9  1  0\n",
            "x\n\n\n  1  0  0  0  0  0  0  0  0  0999 V2000\n       NaN    0.0000    0.0000 C   0\n",
            "x\n\n\n  1  0  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 Zz  0\n",
            "x\n\n\n  0  0  0     0  0            999 V3000\n",
            "x\n\n\n  1  0  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 C   0\nM  CHG  2   1   1\n",
        ] {
            assert!(read_molfile(bad).is_err(), "{bad:?}");
        }
    }
}

//! Pure-Rust PDB and mmCIF coordinate parser for structural biology instruments.

#[derive(Clone, Debug)]
pub struct Atom {
    pub is_hetatm: bool,
    pub serial: i32,
    pub name: String,
    pub res_name: String,
    pub chain: String,
    pub res_seq: i32,
    /// PDB insertion code (column 27; mmCIF pdbx_PDB_ins_code), empty when none.
    pub icode: String,
    pub coord: [f64; 3],
    pub occupancy: f64,
    pub b_factor: f64,
    pub element: String,
}

pub fn aa3_to_1(res: &str) -> char {
    match res.trim().to_ascii_uppercase().as_str() {
        "ALA" => 'A',
        "ARG" => 'R',
        "ASN" => 'N',
        "ASP" => 'D',
        "CYS" => 'C',
        "GLN" => 'Q',
        "GLU" => 'E',
        "GLY" => 'G',
        "HIS" | "HID" | "HIE" | "HIP" => 'H',
        "ILE" => 'I',
        "LEU" => 'L',
        "LYS" => 'K',
        "MET" | "MSE" => 'M',
        "PHE" => 'F',
        "PRO" => 'P',
        "SER" => 'S',
        "THR" => 'T',
        "TRP" => 'W',
        "TYR" => 'Y',
        "VAL" => 'V',
        _ => 'X',
    }
}

pub fn atomic_mass_rough(el: &str) -> f64 {
    match el.trim().to_ascii_uppercase().as_str() {
        "H" => 1.008,
        "C" => 12.011,
        "N" => 14.007,
        "O" => 15.999,
        "S" => 32.06,
        "P" => 30.974,
        "F" => 18.998,
        "CL" => 35.45,
        "BR" => 79.904,
        "ZN" => 65.38,
        "MG" => 24.305,
        "FE" => 55.845,
        "CA" => 40.078,
        _ => 12.011,
    }
}

fn slice_trim(line: &str, start: usize, end: usize) -> &str {
    let bytes = line.as_bytes();
    if start >= bytes.len() {
        return "";
    }
    let e = end.min(bytes.len());
    std::str::from_utf8(&bytes[start..e]).unwrap_or("").trim()
}

/// Parse PDB or basic mmCIF `_atom_site` records into a list of atoms.
pub fn parse_structure(text: &str) -> Result<Vec<Atom>, String> {
    if text.contains("_atom_site.") {
        parse_mmcif(text)
    } else {
        parse_pdb(text)
    }
}

pub fn parse_pdb(text: &str) -> Result<Vec<Atom>, String> {
    let mut atoms = Vec::new();
    for line in text.lines() {
        let is_atom = line.starts_with("ATOM  ");
        let is_het = line.starts_with("HETATM");
        if !is_atom && !is_het {
            continue;
        }
        let alt = slice_trim(line, 16, 17);
        if !alt.is_empty() && alt != "A" && alt != "1" {
            continue;
        }
        let serial: i32 = slice_trim(line, 6, 11).parse().unwrap_or(atoms.len() as i32 + 1);
        let name = slice_trim(line, 12, 16).to_string();
        let res_name = slice_trim(line, 17, 20).to_string();
        let chain_raw = slice_trim(line, 21, 22);
        let chain = if chain_raw.is_empty() { "A".to_string() } else { chain_raw.to_string() };
        let res_seq: i32 = slice_trim(line, 22, 26).parse().unwrap_or(0);
        let icode = slice_trim(line, 26, 27).to_string();
        let x: f64 = slice_trim(line, 30, 38).parse().map_err(|_| format!("invalid x coord in line: {line}"))?;
        let y: f64 = slice_trim(line, 38, 46).parse().map_err(|_| format!("invalid y coord in line: {line}"))?;
        let z: f64 = slice_trim(line, 46, 54).parse().map_err(|_| format!("invalid z coord in line: {line}"))?;
        let occupancy: f64 = slice_trim(line, 54, 60).parse().unwrap_or(1.0);
        let b_factor: f64 = slice_trim(line, 60, 66).parse().unwrap_or(0.0);
        let el_raw = slice_trim(line, 76, 78);
        let element = if !el_raw.is_empty() {
            el_raw.to_string()
        } else {
            name.chars().find(|c| c.is_ascii_alphabetic()).map(|c| c.to_string()).unwrap_or_else(|| "C".into())
        };
        atoms.push(Atom {
            is_hetatm: is_het,
            serial,
            name,
            res_name,
            chain,
            res_seq,
            icode,
            coord: [x, y, z],
            occupancy,
            b_factor,
            element,
        });
    }
    if atoms.is_empty() {
        return Err("no ATOM or HETATM records found".into());
    }
    Ok(atoms)
}

fn parse_mmcif(text: &str) -> Result<Vec<Atom>, String> {
    let mut cols: Vec<String> = Vec::new();
    let mut in_atom_loop = false;
    let mut atoms = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "loop_" {
            in_atom_loop = false;
            cols.clear();
            continue;
        }
        if line.starts_with("_atom_site.") {
            in_atom_loop = true;
            cols.push(line.to_string());
            continue;
        }
        if in_atom_loop {
            if line.starts_with('_') {
                in_atom_loop = false;
                continue;
            }
            let toks: Vec<&str> = line.split_whitespace().collect();
            if toks.len() < cols.len() {
                continue;
            }
            let get = |key: &str| -> Option<&str> {
                cols.iter().position(|c| c == key).and_then(|i| toks.get(i).copied())
            };
            let group = get("_atom_site.group_PDB").unwrap_or("ATOM");
            if group != "ATOM" && group != "HETATM" {
                continue;
            }
            let x: f64 = get("_atom_site.Cartn_x").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let y: f64 = get("_atom_site.Cartn_y").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let z: f64 = get("_atom_site.Cartn_z").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let b: f64 = get("_atom_site.B_iso_or_equiv").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let occ: f64 = get("_atom_site.occupancy").and_then(|s| s.parse().ok()).unwrap_or(1.0);
            let serial: i32 = get("_atom_site.id").and_then(|s| s.parse().ok()).unwrap_or(atoms.len() as i32 + 1);
            let res_seq: i32 = get("_atom_site.auth_seq_id")
                .or_else(|| get("_atom_site.label_seq_id"))
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let chain = get("_atom_site.auth_asym_id")
                .or_else(|| get("_atom_site.label_asym_id"))
                .unwrap_or("A")
                .to_string();
            let icode = get("_atom_site.pdbx_PDB_ins_code").filter(|s| *s != "?" && *s != ".").unwrap_or("").to_string();
            let name = get("_atom_site.label_atom_id").unwrap_or("CA").trim_matches('"').to_string();
            let res_name = get("_atom_site.label_comp_id").unwrap_or("UNK").to_string();
            let element = get("_atom_site.type_symbol").unwrap_or("C").to_string();
            atoms.push(Atom {
                is_hetatm: group == "HETATM",
                serial,
                name,
                res_name,
                chain,
                res_seq,
                icode,
                coord: [x, y, z],
                occupancy: occ,
                b_factor: b,
                element,
            });
        }
    }
    if atoms.is_empty() {
        return Err("no _atom_site records found in mmCIF".into());
    }
    Ok(atoms)
}

/// Extract C-alpha atoms (standard ATOM records) in file order.
pub fn ca_atoms(atoms: &[Atom], chain_filter: Option<&str>) -> Vec<Atom> {
    atoms
        .iter()
        .filter(|a| !a.is_hetatm && a.name == "CA")
        .filter(|a| chain_filter.map(|c| a.chain == c).unwrap_or(true))
        .cloned()
        .collect()
}

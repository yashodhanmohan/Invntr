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
    /// Model number (PDB `MODEL`, mmCIF `pdbx_PDB_model_num`); 1 when the file has none.
    /// Filled only by [`parse_structure_checked`]; the older parsers leave it at 1.
    pub model: i32,
    /// Alternate location indicator, empty when none. Filled only by [`parse_structure_checked`].
    pub alt_loc: String,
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
            model: 1,
            alt_loc: String::new(),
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
                model: 1,
                alt_loc: String::new(),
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

/// A structure read by [`parse_structure_checked`].
#[derive(Clone, Debug)]
pub struct Structure {
    /// Every ATOM and HETATM record kept, in file order, all models.
    pub atoms: Vec<Atom>,
    /// Number of distinct models in the file (1 when it has no MODEL records).
    pub model_count: usize,
    /// Alternate-location copies dropped: for each atom only the first location listed is kept.
    pub alt_dropped: usize,
}

/// Reads PDB or mmCIF like [`parse_structure`], but refuses what that function lets through
/// silently, and keeps model numbers.
///
/// Refused, with the line number: a coordinate, residue number, B-factor or occupancy field that
/// is present but not a finite number; a coordinate or residue number that is missing; an atom
/// listed twice in one model without an alternate-location letter; an mmCIF `_atom_site` loop
/// whose values do not fill its columns, or that uses a multi-line (`;`) text field; an element
/// that cannot be read from the element column or, failing that, from the atom name (PDB rule:
/// a one-letter element is right of column 13, a two-letter one starts in column 13).
///
/// A missing B-factor or occupancy (blank field, or an mmCIF `?` / `.`) is stored as NaN, so a
/// caller that needs it can refuse it instead of reading 0. Of several alternate locations of one
/// atom, the first listed is kept, whatever its letter, and the others are counted in
/// `alt_dropped`. A blank PDB chain ID is read as "A", as [`parse_structure`] does.
pub fn parse_structure_checked(text: &str) -> Result<Structure, String> {
    let atoms = if text.contains("_atom_site.") { checked_mmcif(text)? } else { checked_pdb(text)? };
    let mut seen: std::collections::BTreeMap<(i32, String, i32, String, String), bool> = std::collections::BTreeMap::new();
    let mut kept = Vec::with_capacity(atoms.len());
    let mut alt_dropped = 0;
    let mut models = std::collections::BTreeSet::new();
    for (line, a) in atoms {
        models.insert(a.model);
        let key = (a.model, a.chain.clone(), a.res_seq, a.icode.clone(), a.name.clone());
        match seen.get(&key) {
            Some(_) if !a.alt_loc.is_empty() => {
                alt_dropped += 1;
                continue;
            }
            Some(_) => {
                return Err(format!(
                    "line {line}: atom {} of {} {}{} in chain {} appears twice in model {} without an alternate-location letter",
                    a.name, a.res_name, a.res_seq, a.icode, a.chain, a.model
                ));
            }
            None => {
                seen.insert(key, true);
            }
        }
        kept.push(a);
    }
    if kept.is_empty() {
        return Err("no ATOM or HETATM records found".into());
    }
    Ok(Structure { atoms: kept, model_count: models.len(), alt_dropped })
}

/// [`parse_structure_checked`], refusing a file with more than one model.
pub fn parse_single_model(text: &str) -> Result<Structure, String> {
    let s = parse_structure_checked(text)?;
    if s.model_count > 1 {
        return Err(format!("the file has {} models; give one model (an NMR ensemble or a trajectory must be split first)", s.model_count));
    }
    Ok(s)
}

/// Element symbol with the PDB capitalisation (first letter upper, second lower).
fn element_case(raw: &str) -> String {
    let mut out = String::new();
    for (i, c) in raw.trim().chars().enumerate() {
        out.push(if i == 0 { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() });
    }
    out
}

/// The element of an ATOM/HETATM line whose element columns (77-78) are blank, read from the
/// atom name in columns 13-16, or `None` when the name leaves it open.
///
/// - Column 13 blank or a digit: the element is the letter in column 14 (" CA " is carbon,
///   "1HG1" hydrogen).
/// - Column 13 a letter and columns 15-16 blank: a two-letter element in columns 13-14 ("CA  "
///   is calcium, "FE  " iron, "HG  " mercury).
/// - Column 13 a letter and a longer name: in an ATOM record, a name starting with H or D is a
///   hydrogen or deuterium ("HG11", "HE21", "HO5'": standard residues give only their hydrogens
///   four-character names); anything else ("FE1 ", "CL12" in a HETATM group) is ambiguous.
fn element_from_name(line: &str, is_atom: bool) -> Option<String> {
    let b = line.as_bytes();
    let at = |i: usize| b.get(i).map(|&c| c as char).unwrap_or(' ');
    let (c13, c14, c15, c16) = (at(12), at(13), at(14), at(15));
    if c13 == ' ' || c13.is_ascii_digit() {
        return c14.is_ascii_alphabetic().then(|| element_case(&c14.to_string()));
    }
    if !c13.is_ascii_alphabetic() {
        return None;
    }
    if c15 == ' ' && c16 == ' ' {
        return match c14 {
            ' ' => Some(element_case(&c13.to_string())),
            c if c.is_ascii_alphabetic() => Some(element_case(&format!("{c13}{c14}"))),
            _ => None,
        };
    }
    (is_atom && matches!(c13.to_ascii_uppercase(), 'H' | 'D')).then(|| c13.to_ascii_uppercase().to_string())
}

fn checked_pdb(text: &str) -> Result<Vec<(usize, Atom)>, String> {
    let mut atoms = Vec::new();
    let mut model = 1;
    let mut model_open = false;
    for (i, line) in text.lines().enumerate() {
        let ln = i + 1;
        if line.starts_with("MODEL ") || line == "MODEL" {
            let num = slice_trim(line, 10, 14);
            model = if num.is_empty() { model + i32::from(model_open) } else { num.parse().map_err(|_| format!("line {ln}: MODEL number '{num}' is not a whole number"))? };
            model_open = true;
            continue;
        }
        let is_atom = line.starts_with("ATOM  ");
        let is_het = line.starts_with("HETATM");
        if !is_atom && !is_het {
            continue;
        }
        if !line.is_ascii() {
            return Err(format!("line {ln}: an ATOM/HETATM record must be plain ASCII (fixed columns)"));
        }
        let num = |start: usize, end: usize, what: &str| -> Result<Option<f64>, String> {
            let t = slice_trim(line, start, end);
            if t.is_empty() {
                return Ok(None);
            }
            match t.parse::<f64>() {
                Ok(v) if v.is_finite() => Ok(Some(v)),
                _ => Err(format!("line {ln}: {what} '{t}' (columns {}-{end}) is not a finite number", start + 1)),
            }
        };
        let coord = |start: usize, axis: &str| -> Result<f64, String> {
            num(start, start + 8, &format!("{axis} coordinate"))?.ok_or_else(|| format!("line {ln}: {axis} coordinate (columns {}-{}) is missing", start + 1, start + 8))
        };
        let x = coord(30, "x")?;
        let y = coord(38, "y")?;
        let z = coord(46, "z")?;
        let occupancy = num(54, 60, "occupancy")?.unwrap_or(f64::NAN);
        let b_factor = num(60, 66, "B-factor")?.unwrap_or(f64::NAN);
        let seq_t = slice_trim(line, 22, 26);
        let res_seq: i32 = seq_t.parse().map_err(|_| format!("line {ln}: residue number '{seq_t}' (columns 23-26) is not a whole number"))?;
        let name = slice_trim(line, 12, 16).to_string();
        let el_col = slice_trim(line, 76, 78);
        let element = if !el_col.is_empty() {
            element_case(el_col)
        } else {
            element_from_name(line, is_atom).ok_or_else(|| {
                format!("line {ln}: no element in columns 77-78, and the atom name '{name}' does not say it unambiguously; give the element symbol in columns 77-78")
            })?
        };
        let chain_raw = slice_trim(line, 21, 22);
        atoms.push((
            ln,
            Atom {
                is_hetatm: is_het,
                serial: slice_trim(line, 6, 11).parse().unwrap_or(atoms.len() as i32 + 1),
                name,
                res_name: slice_trim(line, 17, 20).to_string(),
                chain: if chain_raw.is_empty() { "A".to_string() } else { chain_raw.to_string() },
                res_seq,
                icode: slice_trim(line, 26, 27).to_string(),
                coord: [x, y, z],
                occupancy,
                b_factor,
                element,
                model,
                alt_loc: slice_trim(line, 16, 17).to_string(),
            },
        ));
    }
    Ok(atoms)
}

/// Splits one line of a CIF loop into values: whitespace separates; a value may be quoted with
/// ' or ", the quote closing only where it is followed by whitespace or the end of the line.
fn cif_tokens(line: &str, ln: usize) -> Result<Vec<String>, String> {
    let b: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_whitespace() {
            i += 1;
            continue;
        }
        if b[i] == '#' {
            break;
        }
        if b[i] == '\'' || b[i] == '"' {
            let q = b[i];
            let mut j = i + 1;
            loop {
                if j >= b.len() {
                    return Err(format!("line {ln}: a quoted value is not closed"));
                }
                if b[j] == q && (j + 1 == b.len() || b[j + 1].is_whitespace()) {
                    break;
                }
                j += 1;
            }
            out.push(b[i + 1..j].iter().collect());
            i = j + 1;
        } else {
            let mut j = i;
            while j < b.len() && !b[j].is_whitespace() {
                j += 1;
            }
            out.push(b[i..j].iter().collect());
            i = j;
        }
    }
    Ok(out)
}

fn checked_mmcif(text: &str) -> Result<Vec<(usize, Atom)>, String> {
    let mut atoms = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() != "loop_" {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut cols: Vec<String> = Vec::new();
        while j < lines.len() && lines[j].trim_start().starts_with('_') {
            cols.push(lines[j].split_whitespace().next().unwrap_or("").to_string());
            j += 1;
        }
        if !cols.iter().any(|c| c.starts_with("_atom_site.")) {
            i = j;
            continue;
        }
        if !cols.iter().all(|c| c.starts_with("_atom_site.")) {
            return Err(format!("line {}: a loop mixes _atom_site columns with others", i + 1));
        }
        let col = |key: &str| cols.iter().position(|c| c == &format!("_atom_site.{key}"));
        let need = |keys: &[&str]| -> Result<usize, String> {
            keys.iter().find_map(|k| col(k)).ok_or_else(|| format!("the _atom_site loop has no {} column", keys.join(" or ")))
        };
        let (cx, cy, cz) = (need(&["Cartn_x"])?, need(&["Cartn_y"])?, need(&["Cartn_z"])?);
        let c_name = need(&["label_atom_id", "auth_atom_id"])?;
        let c_res = need(&["label_comp_id", "auth_comp_id"])?;
        let c_seq = need(&["auth_seq_id", "label_seq_id"])?;
        let c_chain = need(&["auth_asym_id", "label_asym_id"])?;
        let (c_group, c_b, c_occ, c_id) = (col("group_PDB"), col("B_iso_or_equiv"), col("occupancy"), col("id"));
        let (c_el, c_ins, c_alt, c_model) = (col("type_symbol"), col("pdbx_PDB_ins_code"), col("label_alt_id"), col("pdbx_PDB_model_num"));
        let mut row: Vec<String> = Vec::new();
        let mut row_line = j + 1;
        while j < lines.len() {
            let t = lines[j].trim_start();
            if t.starts_with('_') || t.starts_with("loop_") || t.starts_with("data_") {
                break;
            }
            if t.starts_with(';') {
                return Err(format!("line {}: multi-line (;) text values inside _atom_site are not supported", j + 1));
            }
            if row.is_empty() {
                row_line = j + 1;
            }
            row.extend(cif_tokens(lines[j], j + 1)?);
            j += 1;
            while row.len() >= cols.len() {
                let r: Vec<String> = row.drain(..cols.len()).collect();
                let ln = row_line;
                let val = |c: usize| r[c].as_str();
                let missing = |v: &str| v == "?" || v == ".";
                let group = c_group.map(val).unwrap_or("ATOM");
                if group != "ATOM" && group != "HETATM" {
                    return Err(format!("line {ln}: group_PDB '{group}' is neither ATOM nor HETATM"));
                }
                let f = |c: usize, what: &str| -> Result<f64, String> {
                    match val(c).parse::<f64>() {
                        Ok(v) if v.is_finite() => Ok(v),
                        _ => Err(format!("line {ln}: {what} '{}' is not a finite number", val(c))),
                    }
                };
                let opt = |c: Option<usize>, what: &str| -> Result<f64, String> {
                    match c {
                        Some(c) if !missing(val(c)) => f(c, what),
                        _ => Ok(f64::NAN),
                    }
                };
                let seq_t = val(c_seq);
                let res_seq: i32 = seq_t.parse().map_err(|_| format!("line {ln}: residue number '{seq_t}' is not a whole number"))?;
                let model: i32 = match c_model.map(val) {
                    Some(m) if !missing(m) => m.parse().map_err(|_| format!("line {ln}: model number '{m}' is not a whole number"))?,
                    _ => 1,
                };
                let element = match c_el.map(val) {
                    Some(e) if !missing(e) => element_case(e),
                    _ => return Err(format!("line {ln}: the element (type_symbol) is missing")),
                };
                let text_or_empty = |c: Option<usize>| c.map(val).filter(|v| !missing(v)).unwrap_or("").to_string();
                atoms.push((
                    ln,
                    Atom {
                        is_hetatm: group == "HETATM",
                        serial: c_id.and_then(|c| val(c).parse().ok()).unwrap_or(atoms.len() as i32 + 1),
                        name: val(c_name).to_string(),
                        res_name: val(c_res).to_string(),
                        chain: val(c_chain).to_string(),
                        res_seq,
                        icode: text_or_empty(c_ins),
                        coord: [f(cx, "Cartn_x")?, f(cy, "Cartn_y")?, f(cz, "Cartn_z")?],
                        occupancy: opt(c_occ, "occupancy")?,
                        b_factor: opt(c_b, "B_iso_or_equiv")?,
                        element,
                        model,
                        alt_loc: text_or_empty(c_alt),
                    },
                ));
            }
        }
        if !row.is_empty() {
            return Err(format!("line {row_line}: the last _atom_site row has {} values for {} columns", row.len(), cols.len()));
        }
        i = j;
    }
    if atoms.is_empty() {
        return Err("no _atom_site records found in mmCIF".into());
    }
    Ok(atoms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, alt: &str, res: i32, x: &str) -> String {
        format!("ATOM      1  {name:<3}{alt:1}ALA A{res:>4}    {x:>8}   0.000   0.000  1.00 20.00           C\n")
    }

    #[test]
    fn checked_parser_keeps_the_first_alternate_location() {
        let t = line("CA", "B", 1, "1.000") + &line("CA", "C", 1, "2.000");
        let s = parse_structure_checked(&t).unwrap();
        assert_eq!(s.atoms.len(), 1);
        assert_eq!(s.atoms[0].coord[0], 1.0);
        assert_eq!(s.alt_dropped, 1);
        // The older parser drops a B-only atom altogether; the checked one keeps it.
        assert!(parse_structure(&line("CA", "B", 1, "1.000")).is_err());
    }

    #[test]
    fn element_from_the_atom_name_never_makes_a_polymer_hydrogen_a_metal() {
        let l = |rec: &str, name: &str| format!("{rec}    1 {name:<4} VAL A   1       0.000   0.000   0.000  1.00 20.00            \n");
        let el = |rec: &str, name: &str| parse_structure_checked(&l(rec, name)).map(|s| s.atoms[0].element.clone());
        assert_eq!(el("ATOM  ", " CA ").unwrap(), "C");
        assert_eq!(el("ATOM  ", "HG11").unwrap(), "H");
        assert_eq!(el("ATOM  ", "HE21").unwrap(), "H");
        assert_eq!(el("ATOM  ", "HO5'").unwrap(), "H");
        assert_eq!(el("ATOM  ", "1HG1").unwrap(), "H");
        assert_eq!(el("HETATM", "CA  ").unwrap(), "Ca");
        assert_eq!(el("HETATM", "HG  ").unwrap(), "Hg");
        assert!(el("HETATM", "FE1 ").is_err());
        assert!(el("HETATM", "HG11").is_err());
    }

    #[test]
    fn checked_parser_refuses_what_the_old_one_lets_through() {
        let dup = line("CA", " ", 1, "1.000") + &line("CA", " ", 1, "2.000");
        assert!(parse_structure_checked(&dup).unwrap_err().contains("appears twice"));
        assert!(parse_structure_checked(&line("CA", " ", 1, "abc")).unwrap_err().contains("not a finite number"));
        let models = format!("MODEL        1\n{}ENDMDL\nMODEL        2\n{}ENDMDL\n", line("CA", " ", 1, "1.000"), line("CA", " ", 1, "1.000"));
        assert_eq!(parse_structure_checked(&models).unwrap().model_count, 2);
        assert!(parse_single_model(&models).unwrap_err().contains("2 models"));
        let cif = "loop_\n_atom_site.group_PDB\n_atom_site.type_symbol\n_atom_site.label_atom_id\n_atom_site.label_comp_id\n_atom_site.label_asym_id\n_atom_site.label_seq_id\n_atom_site.Cartn_x\n_atom_site.Cartn_y\n_atom_site.Cartn_z\nATOM C CA ALA A 1 ? 0.0 0.0\n";
        assert!(parse_structure_checked(cif).unwrap_err().contains("Cartn_x"));
        // The older parser reads the missing coordinate as 0.
        assert_eq!(parse_structure(cif).unwrap()[0].coord[0], 0.0);
    }
}

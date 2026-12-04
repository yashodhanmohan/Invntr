#![forbid(unsafe_code)]
//! Hydrogen bonds and salt bridges in a protein structure, by geometry.
//!
//! Backbone amide hydrogens are taken from the file (atom H or HN) or placed: H lies in the plane
//! of C(i-1), N(i), CA(i), on the outer bisector of the two bonds at N, at `nh_bond_A` from N.
//! An H-bond is a donor D and an acceptor A with d(D,A) <= `dist_max_A`; when the donor's H is
//! known (backbone N) the angle D-H...A must also be >= `angle_min_deg`. Side-chain donors carry
//! no hydrogen here and are judged on distance alone (each such bond is flagged).
//! A pair of atoms that can both give and take (two hydroxyls, a hydroxyl and a His N) is one bond,
//! not two: which of the two is the donor cannot be told without hydrogens.
//! A salt bridge is an Asp/Glu carboxylate O within `salt_bridge_max_A` of a Lys NZ or Arg
//! NE/NH1/NH2 (His ND1/NE2 on request), counted once per residue pair.

use bench_protocol::{Request, done, fail, out};
use bench_science::pdb::{Atom, aa3_to_1, parse_structure};
use bench_science::{finite_json, read_text_or_file};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt::Write as _;

const TABLE_CAP: usize = 2000;

type V3 = [f64; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn dist(a: V3, b: V3) -> f64 {
    norm(sub(a, b))
}
fn unit(a: V3) -> Option<V3> {
    let n = norm(a);
    if n > 1e-9 && n.is_finite() { Some(scale(a, 1.0 / n)) } else { None }
}
/// Angle at `v` between v->a and v->c, in degrees.
fn angle_deg(a: V3, v: V3, c: V3) -> Option<f64> {
    let (p, q) = (sub(a, v), sub(c, v));
    let d = norm(p) * norm(q);
    if d <= 1e-12 {
        return None;
    }
    Some((dot(p, q) / d).clamp(-1.0, 1.0).acos().to_degrees())
}

struct Residue {
    chain: String,
    seq: i32,
    name: String,
    atoms: Vec<usize>,
}

impl Residue {
    fn atom<'a>(&self, all: &'a [Atom], name: &str) -> Option<&'a Atom> {
        self.atoms.iter().map(|&i| &all[i]).find(|a| a.name == name)
    }
    fn label(&self) -> String {
        format!("{} {} {}", self.chain, self.seq, self.name)
    }
}

fn sidechain_donor(res: &str, atom: &str) -> bool {
    matches!(
        (res, atom),
        ("ARG", "NE" | "NH1" | "NH2")
            | ("ASN", "ND2")
            | ("GLN", "NE2")
            | ("HIS" | "HID" | "HIE" | "HIP", "ND1" | "NE2")
            | ("LYS", "NZ")
            | ("SER", "OG")
            | ("THR", "OG1")
            | ("TYR", "OH")
            | ("TRP", "NE1")
    )
}

fn sidechain_acceptor(res: &str, atom: &str) -> bool {
    matches!(
        (res, atom),
        ("ASP", "OD1" | "OD2")
            | ("GLU", "OE1" | "OE2")
            | ("ASN", "OD1")
            | ("GLN", "OE1")
            | ("HIS" | "HID" | "HIE" | "HIP", "ND1" | "NE2")
            | ("SER", "OG")
            | ("THR", "OG1")
            | ("TYR", "OH")
    )
}

fn acidic_o(res: &str, atom: &str) -> bool {
    matches!((res, atom), ("ASP", "OD1" | "OD2") | ("GLU", "OE1" | "OE2"))
}

fn basic_n(res: &str, atom: &str, his: bool) -> bool {
    matches!((res, atom), ("LYS", "NZ") | ("ARG", "NE" | "NH1" | "NH2"))
        || (his && matches!((res, atom), ("HIS" | "HID" | "HIE" | "HIP", "ND1" | "NE2")))
}

struct Donor {
    atom: usize,
    res: usize,
    h: Option<V3>,
    backbone: bool,
}

struct Acceptor {
    atom: usize,
    res: usize,
    backbone: bool,
}

fn get_num(req: &Request, key: &str, default: f64, lo: f64, hi: f64, unit: &str) -> f64 {
    match req.inputs.get(key) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && x >= lo && x <= hi => x,
            Some(x) => fail(
                &format!("{key} = {x} {unit} is outside {lo} to {hi} {unit}"),
                Some(&format!("write {key} between {lo} and {hi} ({unit}); the default is {default}")),
            ),
            None => fail(&format!("{key} must be a number in {unit}"), Some(&format!("write {key}={default}"))),
        },
    }
}

fn r6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

fn main() {
    let req = Request::read();
    let text = read_text_or_file(&req, "structure_text", "structure_file").unwrap_or_else(|e| {
        fail(&e, Some("paste PDB or mmCIF text into structure_text, or pass a file as structure_file=\"@r0001/model.pdb\""))
    });
    let dist_max = get_num(&req, "dist_max_A", 3.5, 2.0, 5.0, "Å");
    let angle_min = get_num(&req, "angle_min_deg", 120.0, 90.0, 180.0, "deg");
    let sb_max = get_num(&req, "salt_bridge_max_A", 4.0, 2.0, 8.0, "Å");
    let nh_len = get_num(&req, "nh_bond_A", 1.01, 0.9, 1.2, "Å");
    let pep_max = get_num(&req, "peptide_bond_max_A", 2.0, 1.2, 3.0, "Å");
    let his_sb = match req.inputs.get("include_his_salt_bridges") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => fail("include_his_salt_bridges must be true or false", Some("write include_his_salt_bridges=true")),
    };
    let chain_filter = match req.inputs.get("chain") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(Value::String(s)) => Some(s.trim().to_string()),
        Some(_) => fail("chain must be a chain id string", Some("write chain='\"A\"', or leave it out for every chain")),
    };

    let parsed = parse_structure(&text).unwrap_or_else(|e| {
        fail(&format!("cannot read the structure: {e}"), Some("give PDB ATOM records (fixed columns) or an mmCIF _atom_site loop"))
    });
    let atoms: Vec<Atom> = parsed
        .into_iter()
        .filter(|a| !a.is_hetatm && aa3_to_1(&a.res_name) != 'X')
        .filter(|a| chain_filter.as_ref().is_none_or(|c| &a.chain == c))
        .filter(|a| a.coord.iter().all(|x| x.is_finite()))
        .collect();
    if atoms.is_empty() {
        let why = match &chain_filter {
            Some(c) => format!("no standard amino-acid ATOM records in chain {c}"),
            None => "no standard amino-acid ATOM records (HETATM, water and ligands are not read)".to_string(),
        };
        fail(&why, Some("check the chain id, or pass a protein structure with ATOM records"));
    }

    // Residues in file order (consecutive atoms with the same chain, number and name).
    let mut residues: Vec<Residue> = Vec::new();
    let mut atom_res: Vec<usize> = Vec::with_capacity(atoms.len());
    for (i, a) in atoms.iter().enumerate() {
        let same = residues.last().is_some_and(|r| r.chain == a.chain && r.seq == a.res_seq && r.name == a.res_name);
        if !same {
            residues.push(Residue { chain: a.chain.clone(), seq: a.res_seq, name: a.res_name.to_ascii_uppercase(), atoms: vec![] });
        }
        let ri = residues.len() - 1;
        residues[ri].atoms.push(i);
        atom_res.push(ri);
    }
    let mut by_key: HashMap<(String, i32), usize> = HashMap::new();
    for (ri, r) in residues.iter().enumerate() {
        by_key.entry((r.chain.clone(), r.seq)).or_insert(ri);
    }

    // Backbone amide hydrogens.
    let mut amide_h: Vec<Option<V3>> = vec![None; residues.len()];
    let mut placed_rows: Vec<Value> = Vec::new();
    let mut n_from_file = 0usize;
    let mut n_placed = 0usize;
    let mut max_nh_dev = 0.0f64;
    let mut max_oop = 0.0f64;
    for (ri, r) in residues.iter().enumerate() {
        if r.name == "PRO" {
            continue;
        }
        let Some(n) = r.atom(&atoms, "N") else { continue };
        if let Some(h) = r.atom(&atoms, "H").or_else(|| r.atom(&atoms, "HN")) {
            amide_h[ri] = Some(h.coord);
            n_from_file += 1;
            continue;
        }
        let Some(ca) = r.atom(&atoms, "CA") else { continue };
        let Some(&pi) = by_key.get(&(r.chain.clone(), r.seq - 1)) else { continue };
        let Some(cp) = residues[pi].atom(&atoms, "C") else { continue };
        if dist(cp.coord, n.coord) > pep_max {
            continue; // chain break: no peptide bond to the previous residue
        }
        let (Some(u1), Some(u2)) = (unit(sub(n.coord, cp.coord)), unit(sub(n.coord, ca.coord))) else { continue };
        let Some(b) = unit(add(u1, u2)) else { continue };
        let h = add(n.coord, scale(b, nh_len));
        amide_h[ri] = Some(h);
        n_placed += 1;
        let nh = dist(h, n.coord);
        let oop = unit(cross(sub(cp.coord, n.coord), sub(ca.coord, n.coord))).map(|nn| dot(sub(h, n.coord), nn).abs());
        max_nh_dev = max_nh_dev.max((nh - nh_len).abs());
        if let Some(o) = oop {
            max_oop = max_oop.max(o);
        }
        if placed_rows.len() < TABLE_CAP {
            placed_rows.push(json!({
                "residue": r.label(),
                "x_A": finite_json(h[0]), "y_A": finite_json(h[1]), "z_A": finite_json(h[2]),
                "n_h_A": finite_json(nh),
                "out_of_plane_A": oop.map(finite_json).unwrap_or(Value::Null),
                "angle_C_N_H_deg": angle_deg(cp.coord, n.coord, h).map(finite_json).unwrap_or(Value::Null),
                "angle_CA_N_H_deg": angle_deg(ca.coord, n.coord, h).map(finite_json).unwrap_or(Value::Null),
            }));
        }
    }

    // Donors and acceptors.
    let mut donors: Vec<Donor> = Vec::new();
    let mut acceptors: Vec<Acceptor> = Vec::new();
    for (i, a) in atoms.iter().enumerate() {
        let ri = atom_res[i];
        let res = residues[ri].name.as_str();
        let name = a.name.as_str();
        if name == "N" {
            if let Some(h) = amide_h[ri] {
                donors.push(Donor { atom: i, res: ri, h: Some(h), backbone: true });
            }
        } else if sidechain_donor(res, name) {
            donors.push(Donor { atom: i, res: ri, h: None, backbone: false });
        }
        if name == "O" || name == "OXT" {
            acceptors.push(Acceptor { atom: i, res: ri, backbone: true });
        } else if sidechain_acceptor(res, name) {
            acceptors.push(Acceptor { atom: i, res: ri, backbone: false });
        }
    }

    let mut rows: Vec<Value> = Vec::new();
    let mut csv = String::from("donor_chain,donor_res_seq,donor_res,donor_atom,acceptor_chain,acceptor_res_seq,acceptor_res,acceptor_atom,type,seq_sep,distance_DA_A,distance_HA_A,angle_DHA_deg\n");
    let (mut n_bb_bb, mut n_sc_bb, mut n_bb_sc, mut n_sc_sc, mut n_dist_only) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut n_i4, mut n_i3) = (0usize, 0usize);
    let mut i4_rows: Vec<Value> = Vec::new();
    let (mut sum_d, mut sum_ang, mut n_ang) = (0.0f64, 0.0f64, 0usize);
    let mut shortest = f64::INFINITY;
    let mut count = 0usize;
    for d in &donors {
        let da = &atoms[d.atom];
        let rd = &residues[d.res];
        for a in &acceptors {
            if a.atom == d.atom || a.res == d.res {
                continue;
            }
            let ra = &residues[a.res];
            let same_chain = rd.chain == ra.chain;
            let sep = if same_chain { Some(rd.seq - ra.seq) } else { None };
            if d.backbone && a.backbone && sep.is_some_and(|s| s.abs() < 2) {
                continue; // neighbouring peptide groups are not H-bonds
            }
            let aa = &atoms[a.atom];
            // Two atoms that can each give or take (Ser/Thr/Tyr O-H, His N) and carry no hydrogen
            // here would pass the distance test in both directions: one bond, counted once, the
            // atom earlier in the file written as the donor.
            if d.h.is_none() && d.atom > a.atom && sidechain_acceptor(&rd.name, &da.name) && sidechain_donor(&ra.name, &aa.name) {
                continue;
            }
            let dda = dist(da.coord, aa.coord);
            if !(dda <= dist_max) {
                continue;
            }
            let (dha, ang) = match d.h {
                Some(h) => {
                    let Some(ang) = angle_deg(da.coord, h, aa.coord) else { continue };
                    if ang < angle_min {
                        continue;
                    }
                    (Some(dist(h, aa.coord)), Some(ang))
                }
                None => (None, None),
            };
            let kind = match (d.backbone, a.backbone) {
                (true, true) => {
                    n_bb_bb += 1;
                    "bb-bb"
                }
                (false, true) => {
                    n_sc_bb += 1;
                    "sc-bb"
                }
                (true, false) => {
                    n_bb_sc += 1;
                    "bb-sc"
                }
                (false, false) => {
                    n_sc_sc += 1;
                    "sc-sc"
                }
            };
            if ang.is_none() {
                n_dist_only += 1;
            }
            if d.backbone && a.backbone && aa.name == "O" {
                if sep == Some(4) {
                    n_i4 += 1;
                    if i4_rows.len() < TABLE_CAP {
                        i4_rows.push(json!({"acceptor_O": ra.label(), "donor_NH": rd.label(), "distance_DA_A": r6(dda)}));
                    }
                } else if sep == Some(3) {
                    n_i3 += 1;
                }
            }
            count += 1;
            sum_d += dda;
            shortest = shortest.min(dda);
            if let Some(x) = ang {
                sum_ang += x;
                n_ang += 1;
            }
            let fmt = |x: Option<f64>| x.map(|v| format!("{v:.4}")).unwrap_or_default();
            let _ = writeln!(
                csv,
                "{},{},{},{},{},{},{},{},{},{},{:.4},{},{}",
                rd.chain, rd.seq, rd.name, da.name, ra.chain, ra.seq, ra.name, aa.name, kind,
                sep.map(|s| s.to_string()).unwrap_or_default(), dda, fmt(dha), fmt(ang)
            );
            if rows.len() < TABLE_CAP {
                rows.push(json!({
                    "donor": format!("{} {}", rd.label(), da.name),
                    "acceptor": format!("{} {}", ra.label(), aa.name),
                    "type": kind,
                    "seq_sep": sep,
                    "distance_DA_A": finite_json(dda),
                    "distance_HA_A": dha.map(finite_json).unwrap_or(Value::Null),
                    "angle_DHA_deg": ang.map(finite_json).unwrap_or(Value::Null),
                }));
            }
        }
    }

    // Salt bridges, once per (acid residue, base residue) pair, at the closest O...N.
    let mut sb: HashMap<(usize, usize), (f64, usize, usize)> = HashMap::new();
    for (i, o) in atoms.iter().enumerate() {
        let ro = atom_res[i];
        if !acidic_o(&residues[ro].name, &o.name) {
            continue;
        }
        for (j, n) in atoms.iter().enumerate() {
            let rn = atom_res[j];
            if rn == ro || !basic_n(&residues[rn].name, &n.name, his_sb) {
                continue;
            }
            let d = dist(o.coord, n.coord);
            if d <= sb_max {
                let e = sb.entry((ro, rn)).or_insert((d, i, j));
                if d < e.0 {
                    *e = (d, i, j);
                }
            }
        }
    }
    let mut sb_list: Vec<((usize, usize), (f64, usize, usize))> = sb.into_iter().collect();
    sb_list.sort_by(|a, b| a.0.cmp(&b.0));
    let mut sb_csv = String::from("acid,acid_atom,base,base_atom,distance_A\n");
    let mut sb_rows: Vec<Value> = Vec::new();
    for ((ro, rn), (d, i, j)) in &sb_list {
        let _ = writeln!(sb_csv, "{},{},{},{},{:.4}", residues[*ro].label(), atoms[*i].name, residues[*rn].label(), atoms[*j].name, d);
        if sb_rows.len() < TABLE_CAP {
            sb_rows.push(json!({
                "acid": residues[*ro].label(), "acid_atom": atoms[*i].name,
                "base": residues[*rn].label(), "base_atom": atoms[*j].name,
                "distance_A": finite_json(*d),
            }));
        }
    }

    let mut h_csv = String::from("residue,x_A,y_A,z_A,n_h_A,out_of_plane_A,angle_C_N_H_deg,angle_CA_N_H_deg\n");
    for r in &placed_rows {
        let g = |k: &str| r[k].as_f64().map(|v| format!("{v:.6}")).unwrap_or_default();
        let _ = writeln!(
            h_csv,
            "{},{},{},{},{},{},{},{}",
            r["residue"].as_str().unwrap_or(""), g("x_A"), g("y_A"), g("z_A"), g("n_h_A"), g("out_of_plane_A"), g("angle_C_N_H_deg"), g("angle_CA_N_H_deg")
        );
    }
    let _ = std::fs::write(out("hbonds.csv"), csv);
    let _ = std::fs::write(out("salt_bridges.csv"), sb_csv);
    let _ = std::fs::write(out("amide_h.csv"), h_csv);

    let mean_d = if count > 0 { finite_json(sum_d / count as f64) } else { Value::Null };
    let mean_ang = if n_ang > 0 { finite_json(sum_ang / n_ang as f64) } else { Value::Null };
    let shortest_v = if count > 0 { finite_json(shortest) } else { Value::Null };
    let n_chains = {
        let mut c: Vec<&str> = residues.iter().map(|r| r.chain.as_str()).collect();
        c.sort();
        c.dedup();
        c.len()
    };
    let mut warnings: Vec<String> = Vec::new();
    if n_dist_only > 0 {
        warnings.push(format!("{n_dist_only} H-bond(s) have a side-chain donor with no hydrogen: judged on distance alone"));
    }
    if count > TABLE_CAP || sb_list.len() > TABLE_CAP {
        warnings.push(format!("tables cut at {TABLE_CAP} rows; out/hbonds.csv and out/salt_bridges.csv hold every row"));
    }
    done(json!({
        "atoms_read": atoms.len(),
        "residues": residues.len(),
        "chains": n_chains,
        "donors": donors.len(),
        "acceptors": acceptors.len(),
        "amide_h_placed": n_placed,
        "amide_h_from_file": n_from_file,
        "placed_h_bond_max_dev_A": finite_json(max_nh_dev),
        "placed_h_out_of_plane_max_A": finite_json(max_oop),
        "hbond_count": count,
        "hbond_bb_bb": n_bb_bb,
        "hbond_sc_bb": n_sc_bb,
        "hbond_bb_sc": n_bb_sc,
        "hbond_sc_sc": n_sc_sc,
        "hbond_distance_only": n_dist_only,
        "helix_i4_count": n_i4,
        "turn_i3_count": n_i3,
        "salt_bridge_count": sb_list.len(),
        "mean_distance_DA_A": mean_d,
        "mean_angle_DHA_deg": mean_ang,
        "shortest_distance_DA_A": shortest_v,
        "warnings": warnings,
        "hbonds": rows,
        "i4_pairs": i4_rows,
        "salt_bridges": sb_rows,
        "placed_h": placed_rows,
    }))
}

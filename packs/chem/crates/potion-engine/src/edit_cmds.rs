//! Edit commands: undo, redo, delete, selection and moving atoms.

use serde_json::{Value as J, json};

use crate::commands::{CommandSpec, always, atoms_param, bad, bonds_param, boolp, f64p, has_content, point};
use crate::{Result, Session, cmd};

fn can_undo(s: &Session) -> std::result::Result<(), String> {
    if s.can_undo() { Ok(()) } else { Err("nothing to undo".into()) }
}

fn can_redo(s: &Session) -> std::result::Result<(), String> {
    if s.can_redo() { Ok(()) } else { Err("nothing to redo".into()) }
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("edit.undo", "Undo", ["Edit"], Some("Ctrl+Z"), "{}", can_undo, undo),
        cmd!("edit.redo", "Redo", ["Edit"], Some("Ctrl+Shift+Z"), "{}", can_redo, redo),
        cmd!(
            "edit.delete",
            "Delete",
            ["Edit"],
            Some("Delete"),
            "{atoms?, bonds?, graphics?}: delete atoms (with their bonds), bonds and scheme graphics; default the selection",
            always,
            delete
        ),
        cmd!("edit.selectAll", "Select All", ["Edit"], Some("Ctrl+A"), "{}", has_content, select_all),
        cmd!("edit.selectNone", "Deselect", ["Edit"], Some("Ctrl+Shift+A"), "{}", always, select_none),
        cmd!(
            "edit.select",
            "Select",
            [],
            None,
            "{atoms?, bonds?, graphics?, rect?: [[x0,y0],[x1,y1]], add?: bool}: select atoms, bonds and scheme graphics by id, or everything inside a rectangle; `add` extends the selection",
            always,
            select
        ),
        cmd!(
            "edit.move",
            "Move",
            [],
            None,
            "{dx, dy, atoms?, graphics?, merge?}: move atoms and scheme graphics by an offset in bond lengths (default the selection); `merge: true` folds a drag into one undo step",
            has_content,
            move_atoms
        ),
        cmd!(
            "edit.flipHorizontal",
            "Flip Horizontal",
            ["Edit"],
            None,
            "{atoms?}: mirror atoms left-right about their centre (default the selection, else everything)",
            has_content,
            flip_h
        ),
        cmd!(
            "edit.flipVertical",
            "Flip Vertical",
            ["Edit"],
            None,
            "{atoms?}: mirror atoms top-bottom about their centre (default the selection, else everything)",
            has_content,
            flip_v
        ),
    ]
}

fn undo(s: &mut Session, _: &J) -> Result<J> {
    Ok(json!({"undone": s.undo()}))
}

fn redo(s: &mut Session, _: &J) -> Result<J> {
    Ok(json!({"redone": s.redo()}))
}

fn delete(s: &mut Session, p: &J) -> Result<J> {
    // Anything named explicitly replaces the selection entirely; unnamed kinds are then empty.
    let named = |keys: &[&str]| keys.iter().any(|k| p.get(*k).is_some());
    let explicit = named(&["atoms", "atom", "bonds", "bond", "graphics", "graphic"]);
    let atoms = if !explicit || named(&["atoms", "atom"]) { atoms_param(s, "edit.delete", p)? } else { Vec::new() };
    let bonds = if !explicit || named(&["bonds", "bond"]) { bonds_param(s, "edit.delete", p)? } else { Vec::new() };
    let graphics = if !explicit || named(&["graphics", "graphic"]) { graphics_param(s, "edit.delete", p)? } else { Vec::new() };
    if atoms.is_empty() && bonds.is_empty() && graphics.is_empty() {
        return Err(bad("edit.delete", "nothing to delete: give `atoms` or `bonds`, or select something"));
    }
    s.edit("Delete", |s| {
        for b in &bonds {
            // A bond may already be gone with one of its atoms.
            let _ = s.doc.molecule.remove_bond(*b);
        }
        for a in &atoms {
            s.doc.molecule.remove_atom(*a)?;
        }
        for g in &graphics {
            s.doc.scheme.remove(*g)?;
        }
        Ok(json!({"atoms": atoms.len(), "bonds": bonds.len(), "graphics": graphics.len()}))
    })
}

fn select_all(s: &mut Session, _: &J) -> Result<J> {
    s.selection.atoms = s.molecule().atoms().map(|(id, _)| id).collect();
    s.selection.bonds = s.molecule().bonds().map(|(id, _)| id).collect();
    s.selection.graphics = s.doc.scheme.iter().map(|(id, _)| id).collect();
    Ok(json!({"atoms": s.selection.atoms.len(), "bonds": s.selection.bonds.len(), "graphics": s.selection.graphics.len()}))
}

fn select_none(s: &mut Session, _: &J) -> Result<J> {
    s.selection = Default::default();
    Ok(json!({}))
}

fn select(s: &mut Session, p: &J) -> Result<J> {
    let add = boolp(p, "add").unwrap_or(false);
    let mut atoms: Vec<_> = if p.get("atoms").is_some() || p.get("atom").is_some() { atoms_param(s, "edit.select", p)? } else { Vec::new() };
    let mut bonds: Vec<_> = if p.get("bonds").is_some() || p.get("bond").is_some() { bonds_param(s, "edit.select", p)? } else { Vec::new() };
    let mut graphics: Vec<_> = if p.get("graphics").is_some() || p.get("graphic").is_some() { graphics_param(s, "edit.select", p)? } else { Vec::new() };
    if let Some(r) = p.get("rect") {
        let corners = J::Array(r.as_array().cloned().unwrap_or_default());
        let (Some(a), Some(b)) = (point(&json!({"p": corners.get(0)}), "p"), point(&json!({"p": corners.get(1)}), "p")) else {
            return Err(bad("edit.select", "`rect` must be [[x0, y0], [x1, y1]]"));
        };
        let (lo, hi) = ([a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])]);
        let inside: Vec<_> = s
            .molecule()
            .atoms()
            .filter(|(_, at)| at.pos[0] >= lo[0] && at.pos[0] <= hi[0] && at.pos[1] >= lo[1] && at.pos[1] <= hi[1])
            .map(|(id, _)| id)
            .collect();
        bonds.extend(s.molecule().bonds().filter(|(_, b)| inside.contains(&b.a) && inside.contains(&b.b)).map(|(id, _)| id));
        atoms.extend(inside);
        let within = |q: &[f64; 2]| q[0] >= lo[0] && q[0] <= hi[0] && q[1] >= lo[1] && q[1] <= hi[1];
        graphics.extend(s.doc.scheme.iter().filter(|(_, g)| g.extent().iter().all(within)).map(|(id, _)| id));
    }
    if !add {
        s.selection = Default::default();
    }
    s.selection.atoms.extend(atoms);
    s.selection.bonds.extend(bonds);
    s.selection.graphics.extend(graphics);
    Ok(json!({
        "atoms": s.selection.atoms.iter().map(|a| a.0).collect::<Vec<_>>(),
        "bonds": s.selection.bonds.iter().map(|b| b.0).collect::<Vec<_>>(),
        "graphics": s.selection.graphics.iter().map(|g| g.0).collect::<Vec<_>>(),
    }))
}

/// Scheme graphic ids from `graphics` (array) or `graphic`, else the selected ones.
fn graphics_param(s: &Session, cmd: &str, p: &J) -> Result<Vec<bench_chem::GraphicId>> {
    let ids: Vec<bench_chem::GraphicId> = match (p.get("graphics").and_then(J::as_array), p.get("graphic")) {
        (Some(list), _) => list
            .iter()
            .map(|v| v.as_u64().and_then(|v| u32::try_from(v).ok()).map(bench_chem::GraphicId).ok_or_else(|| bad(cmd, "`graphics` must be graphic ids")))
            .collect::<Result<_>>()?,
        (None, Some(v)) => {
            vec![bench_chem::GraphicId(v.as_u64().and_then(|v| u32::try_from(v).ok()).ok_or_else(|| bad(cmd, "`graphic` must be a graphic id"))?)]
        }
        (None, None) => s.selection.graphics.iter().copied().collect(),
    };
    for id in &ids {
        s.doc.scheme.get(*id).map_err(|_| bad(cmd, format!("no graphic {}", id.0)))?;
    }
    Ok(ids)
}

/// Atoms an edit applies to: given, else selected (atoms of selected bonds too), else all.
fn targets(s: &Session, cmd: &str, p: &J) -> Result<Vec<bench_chem::AtomId>> {
    let mut ids = atoms_param(s, cmd, p)?;
    if ids.is_empty() && p.get("atoms").is_none() {
        for b in &s.selection.bonds {
            if let Ok(bond) = s.molecule().bond(*b) {
                ids.extend([bond.a, bond.b]);
            }
        }
        if ids.is_empty() {
            ids = s.molecule().atoms().map(|(id, _)| id).collect();
        }
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn move_atoms(s: &mut Session, p: &J) -> Result<J> {
    let (Some(dx), Some(dy)) = (f64p(p, "dx"), f64p(p, "dy")) else {
        return Err(bad("edit.move", "`dx` and `dy` are required numbers"));
    };
    if dx.abs() > 1e6 || dy.abs() > 1e6 {
        return Err(bad("edit.move", "the offset is too large"));
    }
    let explicit = p.get("atoms").is_some() || p.get("atom").is_some() || p.get("graphics").is_some();
    let ids = if p.get("atoms").is_some() || p.get("atom").is_some() || (!explicit && !(s.selection.atoms.is_empty() && s.selection.bonds.is_empty())) {
        targets(s, "edit.move", p)?
    } else {
        Vec::new()
    };
    let graphics = if p.get("graphics").is_some() {
        graphics_param(s, "edit.move", p)?
    } else if explicit {
        Vec::new()
    } else {
        s.selection.graphics.iter().copied().collect()
    };
    if ids.is_empty() && graphics.is_empty() {
        return Err(bad("edit.move", "nothing to move: give `atoms` or `graphics`, or select something"));
    }
    let f = |s: &mut Session| -> Result<J> {
        for id in &ids {
            let a = s.doc.molecule.atom_mut(*id)?;
            a.pos = [a.pos[0] + dx, a.pos[1] + dy];
        }
        for g in &graphics {
            s.doc.scheme.get_mut(*g)?.translate([dx, dy]);
        }
        Ok(json!({"moved": ids.len() + graphics.len()}))
    };
    if boolp(p, "merge") == Some(true) { s.edit_merged("edit.move", "Move", f) } else { s.edit("Move", f) }
}

fn flip(s: &mut Session, p: &J, cmd: &str, axis: usize) -> Result<J> {
    let ids = targets(s, cmd, p)?;
    let coords: Vec<f64> = ids.iter().filter_map(|id| s.molecule().atom(*id).ok()).map(|a| a.pos[axis]).collect();
    let (lo, hi) = coords.iter().fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let mid = (lo + hi) / 2.0;
    s.edit(if axis == 0 { "Flip Horizontal" } else { "Flip Vertical" }, |s| {
        for id in &ids {
            let a = s.doc.molecule.atom_mut(*id)?;
            a.pos[axis] = 2.0 * mid - a.pos[axis];
        }
        Ok(json!({"flipped": ids.len()}))
    })
}

fn flip_h(s: &mut Session, p: &J) -> Result<J> {
    flip(s, p, "edit.flipHorizontal", 0)
}

fn flip_v(s: &mut Session, p: &J) -> Result<J> {
    flip(s, p, "edit.flipVertical", 1)
}

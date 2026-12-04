//! Reaction-scheme commands: arrows, plus signs and text, reaction info, reaction SMILES in, and
//! RXN out.

use crate::Document;
use bench_chem::{ArrowKind, Graphic, GraphicId, interpret_reaction, reaction_smiles, read_reaction_smiles, write_rxn};
use serde_json::{Value as J, json};

use crate::commands::{CommandSpec, always, bad, point, strp};
use crate::{Result, Session, cmd};

fn has_arrow(s: &Session) -> std::result::Result<(), String> {
    if s.doc.scheme.arrows().next().is_some() { Ok(()) } else { Err("the drawing has no reaction arrow".into()) }
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "scheme.addArrow",
            "Add Arrow",
            [],
            None,
            "{tail: [x,y], head: [x,y], kind?: forward|equilibrium|retro}: a reaction arrow. Fragments before its tail are reactants, over it reagents, past its head products. Returns {graphic}",
            always,
            add_arrow
        ),
        cmd!("scheme.addPlus", "Add Plus", [], None, "{at: [x,y]}: a plus sign between molecules. Returns {graphic}", always, add_plus),
        cmd!(
            "scheme.addText",
            "Add Text",
            [],
            None,
            "{at: [x,y], text}: text centred on a point (over or under an arrow it is the conditions). Returns {graphic}",
            always,
            add_text
        ),
        cmd!("scheme.setText", "Edit Text", [], None, "{graphic, text}: change a text's words", always, set_text),
        cmd!("scheme.setArrowKind", "Arrow Kind", [], None, "{graphic, kind: forward|equilibrium|retro}", always, set_kind),
        cmd!(
            "reaction.info",
            "Reaction Info",
            [],
            None,
            "{}: the reaction read off the page: reactants, reagents, products (formula, weight, SMILES), conditions, atom balance, reaction SMILES",
            has_arrow,
            info_cmd
        ),
        cmd!(
            "draw.reactionSmiles",
            "Insert Reaction SMILES",
            [],
            None,
            "{text}: lay out reaction SMILES (reactants>reagents>products) as a scheme, right of the drawing",
            always,
            draw_reaction_smiles
        ),
        cmd!("file.exportRxn", "Export RXN…", ["File"], None, "{path}: write the reaction as an MDL RXN (V2000) file", has_arrow, export_rxn),
    ]
}

fn graphic_param(s: &Session, cmd: &str, p: &J) -> Result<GraphicId> {
    let id = p.get("graphic").and_then(J::as_u64).and_then(|v| u32::try_from(v).ok()).ok_or_else(|| bad(cmd, "`graphic` must be a graphic id"))?;
    s.doc.scheme.get(GraphicId(id)).map_err(|_| bad(cmd, format!("no graphic {id}")))?;
    Ok(GraphicId(id))
}

fn kind_param(cmd: &str, p: &J) -> Result<ArrowKind> {
    match strp(p, "kind") {
        None => Ok(ArrowKind::Forward),
        Some(k) => ArrowKind::parse(k).ok_or_else(|| bad(cmd, "`kind` must be forward, equilibrium or retro")),
    }
}

fn add(s: &mut Session, label: &str, g: Graphic) -> Result<J> {
    s.edit(label, |s| {
        let id = s.doc.scheme.add(g)?;
        Ok(json!({"graphic": id.0}))
    })
}

fn add_arrow(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "scheme.addArrow";
    let (Some(tail), Some(head)) = (point(p, "tail"), point(p, "head")) else { return Err(bad(CMD, "`tail` and `head` must be [x, y]")) };
    let kind = kind_param(CMD, p)?;
    add(s, "Add Arrow", Graphic::Arrow { tail, head, kind })
}

fn add_plus(s: &mut Session, p: &J) -> Result<J> {
    let at = point(p, "at").ok_or_else(|| bad("scheme.addPlus", "`at` must be [x, y]"))?;
    add(s, "Add Plus", Graphic::Plus { at })
}

fn add_text(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "scheme.addText";
    let at = point(p, "at").ok_or_else(|| bad(CMD, "`at` must be [x, y]"))?;
    let text = strp(p, "text").filter(|t| !t.trim().is_empty()).ok_or_else(|| bad(CMD, "`text` is required"))?;
    add(s, "Add Text", Graphic::Text { at, text: text.to_string() })
}

fn set_text(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "scheme.setText";
    let id = graphic_param(s, CMD, p)?;
    let text = strp(p, "text").ok_or_else(|| bad(CMD, "`text` is required"))?.to_string();
    if text.chars().count() > bench_chem::MAX_TEXT {
        return Err(bad(CMD, "the text is too long"));
    }
    s.edit("Edit Text", |s| {
        if text.trim().is_empty() {
            s.doc.scheme.remove(id)?;
            return Ok(json!({"removed": id.0}));
        }
        match s.doc.scheme.get_mut(id)? {
            Graphic::Text { text: t, .. } => *t = text.clone(),
            _ => return Err(bad(CMD, "that graphic is not text")),
        }
        Ok(json!({"graphic": id.0}))
    })
}

fn set_kind(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "scheme.setArrowKind";
    let id = graphic_param(s, CMD, p)?;
    let k = kind_param(CMD, p)?;
    s.edit("Arrow Kind", |s| {
        match s.doc.scheme.get_mut(id)? {
            Graphic::Arrow { kind, .. } => *kind = k,
            _ => return Err(bad(CMD, "that graphic is not an arrow")),
        }
        Ok(json!({"graphic": id.0, "kind": k.name()}))
    })
}

/// The reaction on the page as JSON, or `None` without an arrow.
pub fn reaction_info(doc: &Document) -> Option<J> {
    let m = &doc.molecule;
    let r = interpret_reaction(m, &doc.scheme)?;
    let side = |parts: &[Vec<bench_chem::AtomId>]| -> J {
        J::Array(
            parts
                .iter()
                .map(|p| {
                    let c = bench_chem::Composition::of(m, p);
                    json!({"formula": c.formula(), "weight": (c.weight() * 1000.0).round() / 1000.0, "smiles": bench_chem::write_smiles(&m.subset(p))})
                })
                .collect(),
        )
    };
    // Coefficients typed into the reaction table count; the rows follow the same reading.
    let coefs = |role: bench_chem::stoich::Role| -> Vec<f64> {
        crate::stoich_cmds::rows(doc)
            .unwrap_or_default()
            .iter()
            .filter(|row| row.role == role)
            .map(|row| doc.stoich.get(&row.key).and_then(|i| i.coefficient).unwrap_or(1.0))
            .collect()
    };
    let b = bench_chem::balance_with(m, &r, &coefs(bench_chem::stoich::Role::Reactant), &coefs(bench_chem::stoich::Role::Product));
    Some(json!({
        "reactants": side(&r.reactants),
        "reagents": side(&r.agents),
        "products": side(&r.products),
        "conditions": r.conditions,
        "balanced": b.balanced(),
        "balance": b.describe(),
        "smiles": reaction_smiles(m, &r),
    }))
}

fn info_cmd(s: &mut Session, _: &J) -> Result<J> {
    reaction_info(&s.doc).ok_or_else(|| bad("reaction.info", "the drawing has no reaction arrow"))
}

fn draw_reaction_smiles(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "draw.reactionSmiles";
    let text = strp(p, "text").ok_or_else(|| bad(CMD, "`text` is required"))?;
    let (mut m, mut scheme) = read_reaction_smiles(text)?;
    s.edit("Insert Reaction", |s| {
        // Right of whatever is on the page already.
        let right = s
            .doc
            .molecule
            .bounds()
            .map(|(_, hi)| hi[0] + 2.0)
            .into_iter()
            .chain(s.doc.scheme.iter().flat_map(|(_, g)| g.extent()).map(|p| p[0] + 2.0))
            .fold(f64::MIN, f64::max);
        let dx = if right > f64::MIN { right } else { 0.0 };
        m.translate([dx, 0.0]);
        let map = s.doc.molecule.merge(&m)?;
        let mut graphics = Vec::new();
        let ids: Vec<GraphicId> = scheme.iter().map(|(id, _)| id).collect();
        for id in ids {
            let mut g = scheme.remove(id)?;
            g.translate([dx, 0.0]);
            graphics.push(s.doc.scheme.add(g)?);
        }
        s.selection = Default::default();
        s.selection.atoms = map.values().copied().collect();
        s.selection.graphics = graphics.iter().copied().collect();
        Ok(json!({"atoms": map.values().map(|a| a.0).collect::<Vec<_>>(), "graphics": graphics.iter().map(|g| g.0).collect::<Vec<_>>()}))
    })
}

pub fn rxn_text(s: &Session) -> Result<String> {
    let r = interpret_reaction(&s.doc.molecule, &s.doc.scheme).ok_or_else(|| bad("file.exportRxn", "the drawing has no reaction arrow"))?;
    Ok(write_rxn(&s.doc.molecule, &r, &s.doc.name)?)
}

fn export_rxn(s: &mut Session, p: &J) -> Result<J> {
    let path = strp(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad("file.exportRxn", "`path` is required"))?;
    crate::file_cmds::write_file(path, rxn_text(s)?.as_bytes())?;
    Ok(json!({"path": path}))
}

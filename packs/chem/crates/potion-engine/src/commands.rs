//! The command registry. Every user-visible action is a command with a stable id; the menus,
//! shortcuts, CLI, control channel and MCP server all dispatch them by id.

use serde_json::{Value as J, json};

use bench_chem::{AtomId, BondId, Point};

use crate::{EngineError, Result, Session};

pub type Run = fn(&mut Session, &J) -> Result<J>;
pub type Enabled = fn(&Session) -> std::result::Result<(), String>;

pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Menu placement, e.g. `["Edit"]`. Empty = not in menus.
    pub menu: &'static [&'static str],
    /// Default shortcut in egui notation (`Ctrl+Shift+S`; Ctrl is Cmd on macOS).
    pub shortcut: Option<&'static str>,
    /// Parameters, for humans and agents.
    pub params: &'static str,
    pub enabled: Enabled,
    pub run: Run,
}

pub(crate) fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub(crate) fn has_content(s: &Session) -> std::result::Result<(), String> {
    if s.molecule().is_empty() && s.doc.scheme.is_empty() { Err("the drawing is empty".into()) } else { Ok(()) }
}

pub(crate) fn has_atoms(s: &Session) -> std::result::Result<(), String> {
    if s.molecule().is_empty() { Err("the drawing is empty".into()) } else { Ok(()) }
}

#[macro_export]
#[doc(hidden)]
macro_rules! cmd {
    ($id:literal, $label:literal, [$($m:literal),*], $sc:expr, $params:literal, $en:expr, $run:expr) => {
        $crate::commands::CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: $sc, params: $params, enabled: $en, run: $run }
    };
}

pub fn command_specs() -> &'static [CommandSpec] {
    static SPECS: std::sync::OnceLock<Vec<CommandSpec>> = std::sync::OnceLock::new();
    SPECS.get_or_init(|| {
        let mut v = Vec::new();
        v.extend(crate::file_cmds::specs());
        v.extend(crate::list_cmds::specs());
        v.extend(crate::edit_cmds::specs());
        v.extend(crate::draw_cmds::specs());
        v.extend(crate::info_cmds::specs());
        v.extend(crate::scheme_cmds::specs());
        v.extend(crate::nmr_cmds::specs());
        v.extend(crate::stoich_cmds::specs());
        v
    })
}

pub fn find(id: &str) -> Option<&'static CommandSpec> {
    command_specs().iter().find(|c| c.id == id)
}

/// Run a command by id with JSON params (empty params = defaults, never a dialog).
pub fn execute(s: &mut Session, id: &str, params: &J) -> Result<J> {
    let spec = find(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
    (spec.enabled)(s).map_err(|why| EngineError::Disabled { cmd: id.to_string(), why })?;
    let r = (spec.run)(s, params);
    if let Err(e) = &r {
        s.log(format!("{id}: {e}"));
    }
    r
}

/// Automation requests are separate undo steps unless the caller groups a gesture with `merge`.
pub fn execute_request(s: &mut Session, id: &str, params: &J) -> Result<J> {
    let merged = params.get("merge").and_then(J::as_bool) == Some(true);
    if !merged {
        s.finish_edit();
    }
    let r = execute(s, id, params);
    if !merged {
        s.finish_edit();
    }
    r
}

/// Every command, as JSON (for `commands` listings and MCP).
pub fn list(s: &Session, filter: Option<&str>) -> J {
    let f = filter.map(str::to_ascii_lowercase);
    J::Array(
        command_specs()
            .iter()
            .filter(|c| f.as_ref().is_none_or(|f| c.id.to_ascii_lowercase().contains(f) || c.label.to_ascii_lowercase().contains(f)))
            .map(|c| json!({"id": c.id, "label": c.label, "menu": c.menu, "shortcut": c.shortcut, "params": c.params, "enabled": (c.enabled)(s).is_ok()}))
            .collect(),
    )
}

// ---------- param helpers ----------

pub(crate) fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

pub(crate) fn f64p(p: &J, key: &str) -> Option<f64> {
    p.get(key).and_then(J::as_f64).filter(|v| v.is_finite())
}

pub(crate) fn i64p(p: &J, key: &str) -> Option<i64> {
    p.get(key).and_then(|v| v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f.round() as i64)))
}

pub(crate) fn strp<'a>(p: &'a J, key: &str) -> Option<&'a str> {
    p.get(key).and_then(J::as_str)
}

pub(crate) fn boolp(p: &J, key: &str) -> Option<bool> {
    p.get(key).and_then(J::as_bool)
}

/// A point param (`[x, y]`), in bond lengths with y up.
pub(crate) fn point(p: &J, key: &str) -> Option<Point> {
    let a = p.get(key)?.as_array()?;
    let x = a.first()?.as_f64()?;
    let y = a.get(1)?.as_f64()?;
    (x.is_finite() && y.is_finite() && x.abs() < 1e7 && y.abs() < 1e7).then_some([x, y])
}

fn id_of(v: &J) -> Option<u32> {
    v.as_u64().and_then(|v| u32::try_from(v).ok())
}

/// An atom id param that must exist.
pub(crate) fn atom_param(s: &Session, cmd: &str, p: &J, key: &str) -> Result<Option<AtomId>> {
    match p.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => {
            let id = AtomId(id_of(v).ok_or_else(|| bad(cmd, format!("`{key}` must be an atom id")))?);
            s.molecule().atom(id).map_err(|_| bad(cmd, format!("no atom {}", id.0)))?;
            Ok(Some(id))
        }
    }
}

pub(crate) fn bond_param(s: &Session, cmd: &str, p: &J, key: &str) -> Result<Option<BondId>> {
    match p.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => {
            let id = BondId(id_of(v).ok_or_else(|| bad(cmd, format!("`{key}` must be a bond id")))?);
            s.molecule().bond(id).map_err(|_| bad(cmd, format!("no bond {}", id.0)))?;
            Ok(Some(id))
        }
    }
}

/// Atom ids from `atoms` (array) or `atom`, else the selected atoms.
pub(crate) fn atoms_param(s: &Session, cmd: &str, p: &J) -> Result<Vec<AtomId>> {
    let ids: Vec<AtomId> = match (p.get("atoms").and_then(J::as_array), atom_param(s, cmd, p, "atom")?) {
        (Some(list), _) => list.iter().map(|v| id_of(v).map(AtomId).ok_or_else(|| bad(cmd, "`atoms` must be atom ids"))).collect::<Result<_>>()?,
        (None, Some(one)) => vec![one],
        (None, None) => s.selection.atoms.iter().copied().collect(),
    };
    for id in &ids {
        s.molecule().atom(*id).map_err(|_| bad(cmd, format!("no atom {}", id.0)))?;
    }
    Ok(ids)
}

/// Bond ids from `bonds` (array) or `bond`, else the selected bonds.
pub(crate) fn bonds_param(s: &Session, cmd: &str, p: &J) -> Result<Vec<BondId>> {
    let ids: Vec<BondId> = match (p.get("bonds").and_then(J::as_array), bond_param(s, cmd, p, "bond")?) {
        (Some(list), _) => list.iter().map(|v| id_of(v).map(BondId).ok_or_else(|| bad(cmd, "`bonds` must be bond ids"))).collect::<Result<_>>()?,
        (None, Some(one)) => vec![one],
        (None, None) => s.selection.bonds.iter().copied().collect(),
    };
    for id in &ids {
        s.molecule().bond(*id).map_err(|_| bad(cmd, format!("no bond {}", id.0)))?;
    }
    Ok(ids)
}

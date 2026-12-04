//! File commands: new, open, save, MOL import, import of drawings from other editors, and
//! SVG/MOL export. Byte-level helpers serve the
//! browser build and the UI's own dialogs.

use bench_chem::{Graphic, ImportedDrawing, Molecule, Point, is_drawing, read_drawing, read_molfile, write_molfile};

use crate::{DOCUMENT_EXT, Document};
use bench_depict::{Style, depict, depict_scheme, to_svg};
use serde_json::{Value as J, json};

use crate::commands::{CommandSpec, always, bad, f64p, has_atoms, strp};
use crate::{EngineError, Result, Session, cmd};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("file.new", "New", ["File"], Some("Ctrl+N"), "{name?}: start an empty drawing", always, new),
        cmd!(
            "file.open",
            "Open…",
            ["File"],
            Some("Ctrl+O"),
            "{path}: open a .potion document, a .mol/.sdf file or a drawing from another editor as a new drawing, or a JCAMP-DX spectrum beside the drawing; `leftOut` lists what an imported drawing could not bring across",
            always,
            open
        ),
        cmd!("file.save", "Save", ["File"], Some("Ctrl+S"), "{path?}: save to `path`, or where it was opened or last saved", always, save),
        cmd!("file.saveAs", "Save As…", ["File"], Some("Ctrl+Shift+S"), "{path}: save to a new file", always, save_as),
        cmd!(
            "file.importMol",
            "Import MOL…",
            ["File"],
            None,
            "{path}: add the structure in a MOL/SDF file to the drawing, right of what is there",
            always,
            import_mol
        ),
        cmd!(
            "file.importDrawing",
            "Import from Other Editors…",
            ["File"],
            None,
            "{path}: add a drawing from another structure editor (its XML or binary format) to the drawing, right of what is there; `leftOut` lists what it could not bring across",
            always,
            import_drawing
        ),
        cmd!(
            "file.exportSvg",
            "Export SVG…",
            ["File"],
            Some("Ctrl+E"),
            "{path, pxPerBond?=30, stereoLabels?=false}: write the drawing as SVG",
            has_atoms,
            export_svg
        ),
        cmd!("file.exportMol", "Export MOL…", ["File"], None, "{path}: write the drawing as a V2000 MOL file", has_atoms, export_mol),
    ]
}

fn path_param<'a>(cmd: &str, p: &'a J) -> Result<&'a str> {
    strp(p, "path").filter(|s| !s.trim().is_empty()).ok_or_else(|| bad(cmd, "`path` is required"))
}

/// Read a file no larger than `max` bytes (checked before reading).
pub(crate) fn read_bounded(path: &str, max: usize) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let len = std::fs::metadata(path).map_err(|e| EngineError::Io(format!("cannot read {path}: {e}")))?.len();
        if len > max as u64 {
            return Err(EngineError::Io(format!("{path} is larger than {} MB", max >> 20)));
        }
    }
    let _ = max;
    read(path)
}

fn read(path: &str) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::read(path).map_err(|e| EngineError::Io(format!("cannot read {path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err(EngineError::Io(format!("cannot read {path}: the browser build opens files through the page")))
    }
}

pub(crate) fn write_file(path: &str, bytes: &[u8]) -> Result<()> {
    write(path, bytes)
}

fn write(path: &str, bytes: &[u8]) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Write beside the target, then rename, so a failed save never leaves half a file.
        let target = std::path::Path::new(path);
        let tmp = target.with_extension(format!("{}.tmp", target.extension().and_then(|e| e.to_str()).unwrap_or("save")));
        std::fs::write(&tmp, bytes).map_err(|e| EngineError::Io(format!("cannot write {path}: {e}")))?;
        std::fs::rename(&tmp, target).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            EngineError::Io(format!("cannot write {path}: {e}"))
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = bytes;
        Err(EngineError::Io(format!("cannot write {path}: the browser build saves files through the page")))
    }
}

fn stem(path: &str) -> String {
    std::path::Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled").to_string()
}

fn is_sd(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".sdf") || lower.ends_with(".sd")
}

fn is_mol(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".mol") || lower.ends_with(".sdf") || lower.ends_with(".sd")
}

/// Open a file's bytes as the document (a `.potion` file, MOL/SDF by extension, or a drawing from
/// another editor by its content). JCAMP-DX spectra open beside the drawing instead of replacing
/// it.
pub fn open_bytes(s: &mut Session, name: &str, bytes: &[u8], path: Option<String>) -> Result<()> {
    open_bytes_reporting(s, name, bytes, path).map(|_| ())
}

/// [`open_bytes`], returning what an imported drawing could not bring across.
pub fn open_bytes_reporting(s: &mut Session, name: &str, bytes: &[u8], path: Option<String>) -> Result<Vec<String>> {
    if crate::nmr_cmds::is_jcamp(name) {
        crate::nmr_cmds::open_jcamp_bytes(s, name, bytes)?;
        return Ok(Vec::new());
    }
    if !is_mol(name) && is_drawing(bytes) {
        let d = read_drawing(bytes)?;
        let title = if d.title.trim().is_empty() { stem(name) } else { d.title.clone() };
        let mut doc = Document::new(&title);
        doc.molecule = d.molecule;
        doc.scheme = d.scheme;
        // A drawing from another editor is a new, unsaved document: saving asks for a .potion name.
        s.replace(doc, None);
        s.log(format!("Opened {name}"));
        for w in &d.warnings {
            s.log(format!("Left out of {name}: {w}"));
        }
        return Ok(d.warnings);
    }
    // An SD file with several records opens as a list.
    if is_sd(name)
        && let Ok(text) = std::str::from_utf8(bytes)
        && let Ok(list) = bench_chem::read_sdf(text)
        && list.len() > 1
    {
        crate::list_cmds::open_list_document(s, &stem(name), list)?;
        return Ok(Vec::new());
    }
    let doc = if is_mol(name) {
        let text = std::str::from_utf8(bytes).map_err(|_| EngineError::Io(format!("{name} is not a text MOL file")))?;
        let (molecule, title) = read_molfile(text)?;
        let title = if title.is_empty() { stem(name) } else { title };
        let mut doc = Document::new(&title);
        doc.molecule = molecule;
        doc
    } else {
        Document::from_bytes(bytes)?
    };
    // A MOL file opened is a new, unsaved document: saving asks for a .potion name.
    let keep_path = path.filter(|p| !is_mol(p));
    s.replace(doc, keep_path);
    s.log(format!("Opened {name}"));
    Ok(Vec::new())
}

pub fn open_file(s: &mut Session, path: &str) -> Result<()> {
    open_file_reporting(s, path).map(|_| ())
}

/// [`open_file`], returning what an imported drawing could not bring across.
pub fn open_file_reporting(s: &mut Session, path: &str) -> Result<Vec<String>> {
    let bytes = read(path)?;
    open_bytes_reporting(s, path, &bytes, Some(path.to_string()))
}

pub fn save_bytes(s: &Session) -> Result<Vec<u8>> {
    Ok(s.doc.to_bytes()?)
}

pub fn svg_text(doc: &Document, px_per_bond: f64) -> String {
    svg_text_with(doc, px_per_bond, false)
}

/// SVG with or without (R)/(S)/(E)/(Z) labels.
pub fn svg_text_with(doc: &Document, px_per_bond: f64, stereo_labels: bool) -> String {
    let style = Style { stereo_labels, ..Style::default() };
    let mut d = depict(&doc.molecule, &style);
    depict_scheme(&doc.scheme, &mut d);
    to_svg(&d, &style, px_per_bond)
}

pub fn mol_text(s: &Session) -> Result<String> {
    Ok(write_molfile(s.molecule(), &s.doc.name)?)
}

/// Add a MOL structure to the drawing, to the right of what is there.
pub fn import_mol_text(s: &mut Session, text: &str) -> Result<J> {
    let (incoming, _) = read_molfile(text)?;
    insert_molecule(s, "Import MOL", incoming, None)
}

/// Add a structure to the drawing: centred on `at`, else right of what is there (or at the
/// origin on an empty page). The new atoms become the selection.
pub fn insert_molecule(s: &mut Session, label: &str, incoming: Molecule, at: Option<[f64; 2]>) -> Result<J> {
    s.edit(label, |s| {
        let mut incoming = incoming;
        if let Some((ilo, ihi)) = incoming.bounds() {
            let centre = [(ilo[0] + ihi[0]) / 2.0, (ilo[1] + ihi[1]) / 2.0];
            match (at, s.doc.molecule.bounds()) {
                (Some(p), _) => incoming.translate([p[0] - centre[0], p[1] - centre[1]]),
                (None, Some((lo, hi))) => {
                    let mid_y = (lo[1] + hi[1]) / 2.0 - centre[1];
                    incoming.translate([hi[0] + 2.0 - ilo[0], mid_y]);
                }
                (None, None) => incoming.translate([-centre[0], -centre[1]]),
            }
        }
        let map = s.doc.molecule.merge(&incoming)?;
        s.selection = Default::default();
        s.selection.atoms = map.values().copied().collect();
        Ok(json!({"atoms": map.values().map(|id| id.0).collect::<Vec<_>>()}))
    })
}

/// Add a drawing from another editor beside what is there: its structures, arrows, plus signs and
/// text move together, and the new atoms and graphics become the selection.
pub fn insert_drawing(s: &mut Session, d: ImportedDrawing) -> Result<J> {
    let ImportedDrawing { molecule: mut incoming, scheme, warnings, .. } = d;
    let mut graphics: Vec<Graphic> = scheme.iter().map(|(_, g)| g.clone()).collect();
    s.edit("Import from Other Editors", |s| {
        let extent = |m: &Molecule, gs: &mut dyn Iterator<Item = &Graphic>| -> Option<(Point, Point)> {
            let pts: Vec<Point> = m.atoms().map(|(_, a)| a.pos).chain(gs.flat_map(Graphic::extent)).collect();
            let first = *pts.first()?;
            Some(pts.iter().fold((first, first), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])])))
        };
        if let Some((ilo, ihi)) = extent(&incoming, &mut graphics.iter()) {
            let centre = [(ilo[0] + ihi[0]) / 2.0, (ilo[1] + ihi[1]) / 2.0];
            let d = match extent(&s.doc.molecule, &mut s.doc.scheme.iter().map(|(_, g)| g)) {
                Some((lo, hi)) => [hi[0] + 2.0 - ilo[0], (lo[1] + hi[1]) / 2.0 - centre[1]],
                None => [-centre[0], -centre[1]],
            };
            incoming.translate(d);
            for g in &mut graphics {
                g.translate(d);
            }
        }
        let map = s.doc.molecule.merge(&incoming)?;
        s.selection = Default::default();
        s.selection.atoms = map.values().copied().collect();
        for g in graphics.drain(..) {
            let id = s.doc.scheme.add(g)?;
            s.selection.graphics.insert(id);
        }
        Ok(json!({"atoms": map.values().map(|id| id.0).collect::<Vec<_>>(), "graphics": s.selection.graphics.len(), "leftOut": warnings}))
    })
}

/// Add the drawing in `bytes` (from another editor) beside what is there.
pub fn import_drawing_bytes(s: &mut Session, name: &str, bytes: &[u8]) -> Result<J> {
    if !is_drawing(bytes) {
        return Err(bad("file.importDrawing", format!("{name} is not a drawing from another editor")));
    }
    insert_drawing(s, read_drawing(bytes)?)
}

fn import_drawing(s: &mut Session, p: &J) -> Result<J> {
    let path = path_param("file.importDrawing", p)?;
    let bytes = read(path)?;
    import_drawing_bytes(s, path, &bytes)
}

fn new(s: &mut Session, p: &J) -> Result<J> {
    s.replace(Document::new(strp(p, "name").unwrap_or("Untitled")), None);
    Ok(json!({}))
}

fn open(s: &mut Session, p: &J) -> Result<J> {
    let path = path_param("file.open", p)?;
    let left_out = open_file_reporting(s, path)?;
    Ok(json!({"name": s.doc.name, "atoms": s.molecule().atom_count(), "leftOut": left_out}))
}

fn save_to(s: &mut Session, path: &str) -> Result<J> {
    let path = if std::path::Path::new(path).extension().is_none() { format!("{path}.{DOCUMENT_EXT}") } else { path.to_string() };
    if is_mol(&path) {
        return Err(bad("file.save", "a drawing saves as .potion; use file.exportMol for MOL files"));
    }
    write(&path, &save_bytes(s)?)?;
    if s.doc.list.is_some() {
        s.log("The structure list is not saved in a .potion file: use File > Export Structure List");
    }
    s.path = Some(path.clone());
    s.modified = false;
    s.log(format!("Saved {path}"));
    Ok(json!({"path": path}))
}

fn save(s: &mut Session, p: &J) -> Result<J> {
    let path = match strp(p, "path") {
        Some(p) if !p.trim().is_empty() => p.to_string(),
        _ => s.path.clone().ok_or_else(|| bad("file.save", "the drawing has no file yet: give `path`"))?,
    };
    save_to(s, &path)
}

fn save_as(s: &mut Session, p: &J) -> Result<J> {
    let path = path_param("file.saveAs", p)?.to_string();
    save_to(s, &path)
}

fn import_mol(s: &mut Session, p: &J) -> Result<J> {
    let path = path_param("file.importMol", p)?;
    let bytes = read(path)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| EngineError::Io(format!("{path} is not a text MOL file")))?;
    import_mol_text(s, text)
}

fn export_svg(s: &mut Session, p: &J) -> Result<J> {
    let path = path_param("file.exportSvg", p)?;
    let px = f64p(p, "pxPerBond").unwrap_or(30.0).clamp(4.0, 400.0);
    let labels = p.get("stereoLabels").and_then(J::as_bool).unwrap_or(false);
    write(path, svg_text_with(&s.doc, px, labels).as_bytes())?;
    Ok(json!({"path": path}))
}

fn export_mol(s: &mut Session, p: &J) -> Result<J> {
    let path = path_param("file.exportMol", p)?;
    write(path, mol_text(s)?.as_bytes())?;
    Ok(json!({"path": path}))
}

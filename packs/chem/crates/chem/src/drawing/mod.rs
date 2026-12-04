//! Drawings from other editors: the reference structure editor's XML document format and its
//! binary twin. Both store the same tree of objects (pages, fragments, nodes, bonds, text,
//! graphics, arrows) with the same properties, so each format has a small reader that builds
//! one [`Obj`] tree and [`convert`] turns that tree into a molecule and a scheme.
//!
//! Files are hostile: sizes, depth and object counts are bounded, numbers are checked, and an
//! object the app cannot model (a query atom, an R-group, a curved arrow) becomes a warning,
//! never a failed import.

mod binary;
mod convert;
mod xml;

use crate::{ChemError, Molecule, Point, Scheme};

/// Largest file read.
pub const MAX_DRAWING_BYTES: usize = 64 << 20;
/// Deepest nesting of objects.
const MAX_DEPTH: usize = 64;
/// Most objects in one file.
const MAX_OBJECTS: usize = 1_000_000;

/// What a drawing from another editor became.
#[derive(Clone, Debug, Default)]
pub struct ImportedDrawing {
    pub molecule: Molecule,
    pub scheme: Scheme,
    /// The document's name, when it has one.
    pub title: String,
    /// What could not be brought across, one line each.
    pub warnings: Vec<String>,
}

/// The binary format starts with this.
const BINARY_MAGIC: &[u8] = b"VjCD0100";

/// Whether `bytes` look like a drawing [`read_drawing`] can read (by content, not by name).
pub fn is_drawing(bytes: &[u8]) -> bool {
    bytes.starts_with(BINARY_MAGIC) || xml::looks_like(bytes)
}

/// Read a drawing from another editor, in either of its formats.
pub fn read_drawing(bytes: &[u8]) -> Result<ImportedDrawing, ChemError> {
    if bytes.len() > MAX_DRAWING_BYTES {
        return Err(ChemError::Parse(format!("the drawing is larger than {} MB", MAX_DRAWING_BYTES >> 20)));
    }
    let root = if bytes.starts_with(BINARY_MAGIC) {
        binary::read(bytes)?
    } else if xml::looks_like(bytes) {
        xml::read(bytes)?
    } else {
        return Err(ChemError::Parse("not a drawing from another editor".into()));
    };
    convert::convert(&root)
}

/// The kinds of object the converter looks at; the rest are kept as `Other` so their children
/// are still walked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Document,
    Fragment,
    Node,
    Bond,
    Text,
    Graphic,
    Arrow,
    Curve,
    Other,
}

/// One object and the properties the converter uses, already decoded. Positions are in points
/// with y down, as both formats store them.
#[derive(Clone, Debug)]
struct Obj {
    kind: Kind,
    id: u32,
    p: Props,
    children: Vec<Obj>,
}

impl Obj {
    fn new(kind: Kind, id: u32) -> Obj {
        Obj { kind, id, p: Props::default(), children: Vec::new() }
    }
}

#[derive(Clone, Debug, Default)]
struct Props {
    pos: Option<Point>,
    /// Two corners, or for a line graphic its head then its tail.
    bbox: Option<[f64; 4]>,
    head: Option<Point>,
    tail: Option<Point>,
    element: Option<u8>,
    charge: Option<i32>,
    isotope: Option<u16>,
    num_h: Option<u16>,
    /// The editor flagged the node as changed since its hydrogens were counted.
    needs_clean: bool,
    /// The configuration the editor worked out: 2 (R) or 3 (S); other values are ignored.
    cip: Option<u16>,
    node_type: Option<u16>,
    begin: Option<u32>,
    end: Option<u32>,
    /// Bit set: 1 single, 2 double, 4 triple, 0x80 aromatic, 0x1000 dative, 0x2000 ionic,
    /// 0x4000 hydrogen bond.
    order: Option<u16>,
    display: Option<u16>,
    text: Option<String>,
    graphic_type: Option<u16>,
    /// Bit set of the legacy arrow kinds: 2 full head, 8 equilibrium, 32 retrosynthetic.
    arrow_type: Option<u16>,
    symbol_type: Option<u16>,
    /// Arrow object ends: 0 none, 2 full, 3 or 4 half.
    head_style: Option<u16>,
    tail_style: Option<u16>,
    /// Arrow object head shape: 1 solid, 2 hollow, 3 angle (retrosynthetic).
    head_shape: Option<u16>,
    /// Non-zero for a curved arrow.
    angular_size: Option<i32>,
    superseded_by: Option<u32>,
    bond_length: Option<f64>,
    name: Option<String>,
    /// For a nickname: the outer bonds in the order of its connection points.
    bond_ordering: Vec<u32>,
    /// For a connection point inside a nickname: its 1-based number.
    connection_num: Option<u32>,
}

/// Node types.
mod node {
    pub const UNSPECIFIED: u16 = 0;
    pub const ELEMENT: u16 = 1;
    pub const NICKNAME: u16 = 4;
    pub const FRAGMENT: u16 = 5;
    pub const MULTI_ATTACHMENT: u16 = 10;
    pub const VARIABLE_ATTACHMENT: u16 = 11;
    pub const CONNECTION_POINT: u16 = 12;
}

/// Bond display values that mean a wedge, and which end is narrow.
mod display {
    pub const HASH_BEGIN: u16 = 3;
    pub const HASH_END: u16 = 4;
    pub const WEDGE_BEGIN: u16 = 6;
    pub const WEDGE_END: u16 = 7;
    pub const WAVY: u16 = 8;
}

mod graphic {
    pub const LINE: u16 = 1;
    pub const SYMBOL: u16 = 7;
    pub const SYMBOL_PLUS: u16 = 8;
    pub const ARROW_EQUILIBRIUM: u16 = 8;
    pub const ARROW_RETRO: u16 = 32;
    pub const END_FULL: u16 = 2;
    pub const SHAPE_ANGLE: u16 = 3;
}

/// A finite coordinate within reach, or nothing.
fn coord(v: f64) -> Option<f64> {
    (v.is_finite() && v.abs() < 1e9).then_some(v)
}

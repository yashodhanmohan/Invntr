//! The XML format: one element per object, properties as attributes, enumerations by name.

use super::{Kind, MAX_DEPTH, MAX_OBJECTS, Obj, coord};
use crate::ChemError;

const ROOT: &str = "CDXML";

/// The root element appears near the start, after the declaration and the document type.
pub(super) fn looks_like(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head);
    text.trim_start_matches('\u{feff}').trim_start().starts_with('<') && text.contains(&format!("<{ROOT}"))
}

pub(super) fn read(bytes: &[u8]) -> Result<Obj, ChemError> {
    // Older files are Latin-1; every byte is then one character.
    let text = match std::str::from_utf8(bytes) {
        Ok(t) => t.to_string(),
        Err(_) => bytes.iter().map(|b| char::from(*b)).collect(),
    };
    // The parser walks nesting on the stack: refuse deep files before it sees them.
    if nesting(&text) > MAX_DEPTH {
        return Err(ChemError::Parse(format!("the drawing nests objects more than {MAX_DEPTH} deep")));
    }
    let options = roxmltree::ParsingOptions { allow_dtd: true, nodes_limit: 4_000_000 };
    let doc = roxmltree::Document::parse_with_options(&text, options).map_err(|e| ChemError::Parse(format!("the drawing is not valid XML: {e}")))?;
    let root = doc.root_element();
    if root.tag_name().name() != ROOT {
        return Err(ChemError::Parse("not a drawing from another editor".into()));
    }
    let mut count = 0;
    object(root, 0, &mut count)
}

/// How deep elements nest, roughly (a guard, not a parser): opening tags in, closing tags out.
fn nesting(text: &str) -> usize {
    let b = text.as_bytes();
    let (mut depth, mut max, mut i) = (0usize, 0usize, 0usize);
    while let Some(off) = b.get(i..).and_then(|r| r.iter().position(|c| *c == b'<')) {
        let start = i + off;
        let end = b.get(start..).and_then(|r| r.iter().position(|c| *c == b'>')).map_or(b.len(), |e| start + e);
        match b.get(start + 1) {
            Some(b'/') => depth = depth.saturating_sub(1),
            Some(b'!' | b'?') => {}
            _ if end > 0 && b.get(end - 1) == Some(&b'/') => {}
            _ => {
                depth += 1;
                max = max.max(depth);
            }
        }
        i = end + 1;
    }
    max
}

fn kind(tag: &str) -> Kind {
    match tag {
        ROOT => Kind::Document,
        "fragment" => Kind::Fragment,
        "n" => Kind::Node,
        "b" => Kind::Bond,
        "t" => Kind::Text,
        "graphic" => Kind::Graphic,
        "arrow" => Kind::Arrow,
        "curve" => Kind::Curve,
        _ => Kind::Other,
    }
}

fn object(e: roxmltree::Node, depth: usize, count: &mut usize) -> Result<Obj, ChemError> {
    if depth > MAX_DEPTH {
        return Err(ChemError::Parse(format!("the drawing nests objects more than {MAX_DEPTH} deep")));
    }
    *count += 1;
    if *count > MAX_OBJECTS {
        return Err(ChemError::Parse(format!("the drawing has more than {MAX_OBJECTS} objects")));
    }
    let k = kind(e.tag_name().name());
    let mut o = Obj::new(k, e.attribute("id").and_then(|v| v.trim().parse().ok()).unwrap_or(0));
    let a = |name: &str| e.attribute(name).map(str::trim).filter(|v| !v.is_empty());
    let p = &mut o.p;
    p.pos = a("p").and_then(point);
    p.bbox = a("BoundingBox").and_then(numbers::<4>);
    p.head = a("Head3D").and_then(point);
    p.tail = a("Tail3D").and_then(point);
    p.element = a("Element").and_then(|v| v.parse().ok());
    p.charge = a("Charge").and_then(|v| v.parse().ok());
    p.isotope = a("Isotope").and_then(|v| v.parse().ok());
    p.num_h = a("NumHydrogens").and_then(|v| v.parse().ok());
    p.cip = a("AS").and_then(|v| match v {
        "R" => Some(2),
        "S" => Some(3),
        _ => None,
    });
    p.needs_clean = a("NeedsClean").is_some_and(|v| v != "no");
    p.node_type = a("NodeType").and_then(|v| index(NODE_TYPES, v));
    p.begin = a("B").and_then(|v| v.parse().ok());
    p.end = a("E").and_then(|v| v.parse().ok());
    p.order = a("Order").and_then(order);
    p.display = a("Display").and_then(|v| index(DISPLAYS, v));
    p.graphic_type = a("GraphicType").and_then(|v| index(GRAPHIC_TYPES, v));
    p.arrow_type = a("ArrowType").map(arrow_type);
    p.symbol_type = a("SymbolType").and_then(|v| index(SYMBOL_TYPES, v));
    p.head_style = a("ArrowheadHead").and_then(arrow_end);
    p.tail_style = a("ArrowheadTail").and_then(arrow_end);
    p.head_shape = a("ArrowheadType").and_then(|v| index(HEAD_SHAPES, v));
    p.angular_size = a("AngularSize").and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).map(|v| v as i32);
    p.superseded_by = a("SupersededBy").and_then(|v| v.parse().ok());
    p.bond_length = a("BondLength").and_then(|v| v.parse::<f64>().ok()).and_then(coord);
    p.name = a("Name").map(str::to_string);
    p.bond_ordering = a("BondOrdering").map(|v| v.split_whitespace().filter_map(|t| t.parse().ok()).collect()).unwrap_or_default();
    p.connection_num = a("ExternalConnectionNum").and_then(|v| v.parse().ok());
    if k == Kind::Text {
        p.text = Some(text_runs(e));
    }
    for c in e.children().filter(roxmltree::Node::is_element) {
        if c.tag_name().name() == "s" {
            continue;
        }
        o.children.push(object(c, depth + 1, count)?);
    }
    Ok(o)
}

/// The text of a text object: its style runs, joined.
fn text_runs(e: roxmltree::Node) -> String {
    let mut out = String::new();
    for s in e.children().filter(|c| c.is_element() && c.tag_name().name() == "s") {
        for t in s.descendants().filter(roxmltree::Node::is_text) {
            out.push_str(t.text().unwrap_or(""));
        }
    }
    out
}

fn numbers<const N: usize>(v: &str) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    let mut it = v.split_whitespace();
    for slot in &mut out {
        *slot = it.next()?.parse::<f64>().ok().and_then(coord)?;
    }
    Some(out)
}

/// `x y` (a 3D point's z is ignored).
fn point(v: &str) -> Option<[f64; 2]> {
    numbers::<2>(v)
}

fn index(names: &[&str], v: &str) -> Option<u16> {
    names.iter().position(|n| *n == v).and_then(|i| u16::try_from(i).ok())
}

const NODE_TYPES: &[&str] = &[
    "Unspecified",
    "Element",
    "ElementList",
    "ElementListNickname",
    "Nickname",
    "Fragment",
    "Formula",
    "GenericNickname",
    "AnonymousAlternativeGroup",
    "NamedAlternativeGroup",
    "MultiAttachment",
    "VariableAttachment",
    "ExternalConnectionPoint",
    "LinkNode",
];

const DISPLAYS: &[&str] = &[
    "Solid",
    "Dash",
    "Hash",
    "WedgedHashBegin",
    "WedgedHashEnd",
    "Bold",
    "WedgeBegin",
    "WedgeEnd",
    "Wavy",
    "HollowWedgeBegin",
    "HollowWedgeEnd",
    "WavyWedgeBegin",
    "WavyWedgeEnd",
    "Dot",
    "DashDot",
];

const GRAPHIC_TYPES: &[&str] = &["Undefined", "Line", "Arc", "Rectangle", "Oval", "Orbital", "Bracket", "Symbol"];

const SYMBOL_TYPES: &[&str] = &[
    "LonePair",
    "Electron",
    "RadicalCation",
    "RadicalAnion",
    "CirclePlus",
    "CircleMinus",
    "Dagger",
    "DoubleDagger",
    "Plus",
    "Minus",
    "Racemic",
    "Absolute",
    "Relative",
];

const HEAD_SHAPES: &[&str] = &["Unspecified", "Solid", "Hollow", "Angle"];

fn arrow_end(v: &str) -> Option<u16> {
    match v {
        "None" => Some(1),
        "Full" => Some(2),
        "HalfLeft" => Some(3),
        "HalfRight" => Some(4),
        _ => None,
    }
}

fn arrow_type(v: &str) -> u16 {
    const BITS: &[(&str, u16)] =
        &[("HalfHead", 1), ("FullHead", 2), ("Resonance", 4), ("Equilibrium", 8), ("Hollow", 16), ("RetroSynthetic", 32), ("NoGo", 64), ("Dipole", 128)];
    v.split_whitespace().filter_map(|t| BITS.iter().find(|(n, _)| *n == t).map(|(_, b)| *b)).fold(0, |a, b| a | b)
}

fn order(v: &str) -> Option<u16> {
    const BITS: &[(&str, u16)] = &[
        ("1", 0x1),
        ("2", 0x2),
        ("3", 0x4),
        ("4", 0x8),
        ("5", 0x10),
        ("6", 0x20),
        ("0.5", 0x40),
        ("1.5", 0x80),
        ("2.5", 0x100),
        ("3.5", 0x200),
        ("4.5", 0x400),
        ("5.5", 0x800),
        ("dative", 0x1000),
        ("ionic", 0x2000),
        ("hydrogen", 0x4000),
        ("threecenter", 0x8000),
    ];
    let bits = v.split_whitespace().filter_map(|t| BITS.iter().find(|(n, _)| *n == t).map(|(_, b)| *b)).fold(0, |a, b| a | b);
    (bits != 0).then_some(bits)
}

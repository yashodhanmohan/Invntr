//! The site model: what the drawing means to a factory architect.
//!
//! A placed item is a block reference with `MC_*` attributes, so it is plain DXF and survives a
//! save, a reopen and other CAD tools. Its plan footprint is the block's closed polyline on layer
//! `0`; its clearance halo is the block's closed polyline on [`CLEARANCE_LAYER`]. Base level and
//! height are attributes, in metres. The plot boundary is the largest closed polyline on
//! [`BOUNDARY_LAYER`]. Everything here reads the drawing; nothing is cached in it.

use std::collections::BTreeMap;
use std::sync::Arc;

use bench_draft_doc::color::{Color, Rgb};
use bench_draft_doc::{Attrib, Block, Common, Drawing, Entity, EntityKind, HAlign, Handle, Insert, LwPolyline, Space, Text, VAlign};
use bench_draft_geom::{PolyVertex, Polyline, Vec2, Vec3, point_in_polygon, polygon_centroid, shoelace};

use crate::catalog::{CatalogItem, Kind, exact};
use crate::mesh::{Mesh, extrude_polygon, flat_polygon};

/// The layer of the plot boundary.
pub const BOUNDARY_LAYER: &str = "SITE-BOUNDARY";
/// The layer of the clearance halos inside item blocks.
pub const CLEARANCE_LAYER: &str = "MC-CLEARANCE";
/// The plot boundary's colour, sRGB.
pub const BOUNDARY_COLOR: [u8; 3] = [214, 96, 77];
/// The clearance halos' colour, sRGB.
pub const CLEARANCE_COLOR: [u8; 3] = [196, 170, 92];

/// The attribute that makes a block reference an item: its [`Kind`].
pub const TAG_KIND: &str = "MC_KIND";
/// The item's name, shown at its centre.
pub const TAG_NAME: &str = "MC_NAME";
/// Its height above its base, in metres.
pub const TAG_HEIGHT: &str = "MC_HEIGHT";
/// The level of its base above the site datum, in metres.
pub const TAG_BASE: &str = "MC_BASE";
/// The clear strip around it, in metres (the halo polyline in the block is what is drawn).
pub const TAG_CLEARANCE: &str = "MC_CLEARANCE";

/// The item's properties, as `key=value` pairs parted by `;` (see [`Props`]).
pub const TAG_PROPS: &str = "MC_PROPS";

/// What an architect records about an item beyond its size: a hazard class, a construction, a
/// capacity. Keys are lower-case words; rules select items by them.
pub type Props = BTreeMap<String, String>;

/// The most properties of one item.
pub const MAX_PROPS: usize = 20;
/// The longest property text of one item (keys, values and separators), in characters: it is one
/// attribute value.
const MAX_PROPS_TEXT: usize = 250;
/// How many chords draw a round footprint's preview.
const ROUND_PREVIEW: usize = 64;

/// A property key as it is kept: trimmed and in lower case.
pub fn prop_key(key: &str) -> String {
    key.trim().to_ascii_lowercase()
}

fn key_ok(k: &str) -> bool {
    (1..=40).contains(&k.len()) && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn value_ok(v: &str) -> bool {
    !v.is_empty() && v.chars().count() <= 80 && v == v.trim() && !v.chars().any(|c| c.is_control() || c == ';' || c == '=')
}

/// Why these properties can't be kept, if they can't.
pub fn check_props(props: &Props) -> Result<(), String> {
    if props.len() > MAX_PROPS {
        return Err(format!("an item has at most {MAX_PROPS} properties"));
    }
    if let Some(k) = props.keys().find(|k| !key_ok(k)) {
        return Err(format!("property key \"{k}\" must be 1 to 40 of a-z, 0-9, - and _"));
    }
    if let Some((k, _)) = props.iter().find(|(_, v)| !value_ok(v)) {
        return Err(format!("property \"{k}\": a value is 1 to 80 characters without ; = or control characters"));
    }
    if props_text(props).chars().count() > MAX_PROPS_TEXT {
        return Err(format!("an item's properties take at most {MAX_PROPS_TEXT} characters in all"));
    }
    Ok(())
}

/// Properties as the attribute keeps them: `class=IB;walls=double`.
pub fn props_text(props: &Props) -> String {
    props.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(";")
}

/// Read an attribute's properties; what does not read as a property is left out.
pub fn parse_props(text: &str) -> Props {
    let mut out = Props::new();
    for (k, v) in text.split(';').filter_map(|pair| pair.split_once('=')) {
        let (k, v) = (prop_key(k), v.trim());
        if out.len() < MAX_PROPS && key_ok(&k) && value_ok(v) {
            out.insert(k, v.to_string());
        }
    }
    out
}

/// The largest plan size of one item, in metres.
pub const MAX_SIZE: f64 = 10_000.0;
/// The largest height, base level (either sign) or clearance, in metres.
pub const MAX_HEIGHT: f64 = 1_000.0;
/// The most items read from one drawing.
pub const MAX_ITEMS: usize = 200_000;
/// The most points kept of one footprint or boundary.
const MAX_POINTS: usize = 4_096;

/// Drawing units in one metre, from the drawing's insertion units. A drawing without units is
/// read as millimetres when metric and as inches otherwise.
pub fn units_per_metre(d: &Drawing) -> f64 {
    match d.header.i64("INSUNITS", 0) {
        1 => 1.0 / 0.0254,
        2 => 1.0 / 0.3048,
        3 => 1.0 / 1609.344,
        4 => 1_000.0,
        5 => 100.0,
        6 => 1.0,
        7 => 0.001,
        10 => 1.0 / 0.9144,
        14 => 10.0,
        _ if d.header.i64("MEASUREMENT", 0) == 1 => 1_000.0,
        _ => 1.0 / 0.0254,
    }
}

/// The unit site areas are reported in: square metres in a metric drawing, square feet in an
/// imperial one (a drawing in millimetres still reads its site in m², one in inches in ft²).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AreaUnit {
    #[default]
    SquareMetre,
    SquareFoot,
}

impl AreaUnit {
    pub fn label(self) -> &'static str {
        match self {
            AreaUnit::SquareMetre => "m²",
            AreaUnit::SquareFoot => "ft²",
        }
    }

    /// The side of the unit square, in metres.
    pub fn side_metres(self) -> f64 {
        match self {
            AreaUnit::SquareMetre => 1.0,
            AreaUnit::SquareFoot => 0.3048,
        }
    }
}

/// The unit a drawing's site areas are reported in, from its insertion units.
pub fn area_unit(d: &Drawing) -> AreaUnit {
    match d.header.i64("INSUNITS", 0) {
        1 | 2 | 3 | 10 => AreaUnit::SquareFoot,
        0 if d.header.i64("MEASUREMENT", 0) != 1 => AreaUnit::SquareFoot,
        _ => AreaUnit::SquareMetre,
    }
}

/// What to place: a kind, a name and a size in metres.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemSpec {
    pub kind: Kind,
    pub name: String,
    /// The size along X; the diameter of a round item.
    pub width: f64,
    pub depth: f64,
    pub height: f64,
    pub clearance: f64,
    /// A round footprint (a tank, a silo) of diameter `width`.
    pub round: bool,
    pub props: Props,
}

impl From<&CatalogItem> for ItemSpec {
    fn from(c: &CatalogItem) -> Self {
        ItemSpec {
            kind: c.kind,
            name: c.name.to_string(),
            width: c.width,
            depth: c.depth,
            height: c.height,
            clearance: c.clearance,
            round: c.round,
            props: Props::new(),
        }
    }
}

impl ItemSpec {
    /// Why this can't be placed, if it can't.
    pub fn check(&self) -> Result<(), String> {
        let size = |v: f64, max: f64| v.is_finite() && v > 0.0 && v <= max;
        if !size(self.width, MAX_SIZE) || !size(self.depth, MAX_SIZE) {
            return Err(format!("width and depth must be more than 0 and at most {MAX_SIZE} m"));
        }
        if !size(self.height, MAX_HEIGHT) {
            return Err(format!("height must be more than 0 and at most {MAX_HEIGHT} m"));
        }
        if !(self.clearance.is_finite() && (0.0..=MAX_HEIGHT).contains(&self.clearance)) {
            return Err(format!("clearance must be from 0 to {MAX_HEIGHT} m"));
        }
        if self.round && self.width != self.depth {
            return Err("a round item's width and depth are both its diameter".into());
        }
        check_props(&self.props)?;
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err("name must be 1 to 80 characters without control characters".into());
        }
        Ok(())
    }

    /// The block that holds this footprint and halo. The name and the height are attributes of
    /// each reference, so items of one kind, size and clearance share a block.
    pub fn block_name(&self) -> String {
        let kind = self.kind.id().to_ascii_uppercase();
        let mut n =
            if self.round { format!("MC_{kind}_D{}", exact(self.width)) } else { format!("MC_{kind}_{}X{}", exact(self.width), exact(self.depth)) };
        if self.clearance > 0.0 {
            n.push_str(&format!("_C{}", exact(self.clearance)));
        }
        n
    }

    /// The footprint corners about the origin, in drawing units (`upm` units per metre).
    fn rect(&self, upm: f64, grow: f64) -> [Vec2; 4] {
        let (hx, hy) = ((self.width / 2.0 + grow) * upm, (self.depth / 2.0 + grow) * upm);
        [Vec2::new(-hx, -hy), Vec2::new(hx, -hy), Vec2::new(hx, hy), Vec2::new(-hx, hy)]
    }

    /// The outline about the origin, grown by `grow` metres, in drawing units: the rectangle's
    /// corners, or a round item's circle as chords.
    fn outline(&self, upm: f64, grow: f64) -> Vec<Vec2> {
        if !self.round {
            return self.rect(upm, grow).to_vec();
        }
        let r = (self.width / 2.0 + grow) * upm;
        (0..ROUND_PREVIEW).map(|n| Vec2::from_angle(std::f64::consts::TAU * n as f64 / ROUND_PREVIEW as f64) * r).collect()
    }

    /// The footprint placed at `at` and turned by `rotation` radians, in drawing units. A round
    /// footprint comes as chords, for drawing; the placed item keeps the true circle.
    pub fn footprint(&self, upm: f64, at: Vec2, rotation: f64) -> Vec<Vec2> {
        self.outline(upm, 0.0).iter().map(|p| at + p.rotate(rotation)).collect()
    }

    /// The clearance halo placed the same way; empty when there is no clearance.
    pub fn halo(&self, upm: f64, at: Vec2, rotation: f64) -> Vec<Vec2> {
        if self.clearance <= 0.0 {
            return Vec::new();
        }
        self.outline(upm, self.clearance).iter().map(|p| at + p.rotate(rotation)).collect()
    }

    /// Half the footprint's axis-aligned extent once turned by `rotation`, in drawing units.
    pub fn half_extent(&self, upm: f64, rotation: f64) -> Vec2 {
        let (hx, hy) = (self.width / 2.0 * upm, self.depth / 2.0 * upm);
        if self.round {
            return Vec2::new(hx, hx);
        }
        let (s, c) = rotation.sin_cos();
        Vec2::new((hx * c).abs() + (hy * s).abs(), (hx * s).abs() + (hy * c).abs())
    }

    /// The height of the name at the item's centre, in drawing units: small enough for the name
    /// to fit across the width and within a third of the depth.
    pub fn label_height(&self, upm: f64) -> f64 {
        let chars = self.name.trim().chars().count().clamp(1, 80) as f64;
        // A containment's name is a small line: what stands in it has names of its own.
        let share = if self.kind == Kind::Containment { 0.04 } else { 0.3 };
        (self.depth * share).min(self.width * 0.85 / (0.65 * chars)).max(0.05) * upm
    }

    /// Where the name stands about the item's centre, in drawing units: at the centre, or, for
    /// a containment, just inside its top edge, clear of what stands in it.
    fn label_at(&self, upm: f64) -> Vec2 {
        if self.kind == Kind::Containment { Vec2::new(0.0, self.depth / 2.0 * upm - 1.2 * self.label_height(upm)) } else { Vec2::ZERO }
    }

    /// The contents of this item's block, each with its layer: the footprint on layer `0` (so it
    /// takes the reference's layer and colour), the halo, and the attribute definitions.
    pub fn block_parts(&self, upm: f64) -> Vec<(&'static str, EntityKind)> {
        let poly = |pts: [Vec2; 4]| {
            EntityKind::LwPolyline(LwPolyline {
                vertices: pts.into_iter().map(PolyVertex::new).collect(),
                closed: true,
                const_width: 0.0,
                elevation: 0.0,
                plinegen: false,
            })
        };
        // A circle as a closed polyline of two half-turn arcs.
        let circle = |r: f64| {
            let arc = |x: f64| PolyVertex { bulge: 1.0, ..PolyVertex::new(Vec2::new(x, 0.0)) };
            EntityKind::LwPolyline(LwPolyline { vertices: vec![arc(-r), arc(r)], closed: true, const_width: 0.0, elevation: 0.0, plinegen: false })
        };
        let shape = |grow: f64| if self.round { circle((self.width / 2.0 + grow) * upm) } else { poly(self.rect(upm, grow)) };
        let mut parts = vec![("0", shape(0.0))];
        if self.clearance > 0.0 {
            parts.push((CLEARANCE_LAYER, shape(self.clearance)));
        }
        let label = self.label_height(upm);
        let at = self.label_at(upm);
        let attdef = |tag: &str, value: String, invisible: bool| {
            EntityKind::AttDef(Attrib {
                tag: tag.to_string(),
                text: Text {
                    insert: Vec3::new(at.x, at.y, 0.0),
                    align_pt: Some(Vec3::new(at.x, at.y, 0.0)),
                    height: label,
                    value,
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: HAlign::Center,
                    valign: VAlign::Middle,
                },
                invisible,
                constant: false,
                prompt: tag.to_string(),
                props: Default::default(),
                multiline: None,
                modes: Default::default(),
            })
        };
        parts.push(("0", attdef(TAG_NAME, self.name.trim().to_string(), false)));
        parts.push(("0", attdef(TAG_KIND, self.kind.id().to_string(), true)));
        parts.push(("0", attdef(TAG_HEIGHT, exact(self.height), true)));
        parts.push(("0", attdef(TAG_BASE, "0".into(), true)));
        parts.push(("0", attdef(TAG_CLEARANCE, exact(self.clearance), true)));
        parts.push(("0", attdef(TAG_PROPS, String::new(), true)));
        parts
    }
}

/// Make sure a layer is there; a new one gets `color`.
fn ensure_layer(d: &mut Drawing, name: &str, color: [u8; 3]) {
    if d.ensure_layer(name)
        && let Some(l) = d.layers.iter_mut().find(|l| l.name == name)
    {
        l.color = Color::True(Rgb(color[0], color[1], color[2]));
    }
}

fn on_layer(layer: &str) -> Common {
    Common { layer: layer.to_string(), ..Common::default() }
}

/// The name of the item block for `spec`, made if it is not in the drawing yet. A block of that
/// name that is already there is used as it is, when it has a footprint.
fn ensure_block(d: &mut Drawing, spec: &ItemSpec, upm: f64) -> Result<String, String> {
    let wanted = spec.block_name();
    if let Some((name, b)) = d.blocks.iter().find(|(k, _)| k.eq_ignore_ascii_case(&wanted)) {
        let has_footprint = b.entities.iter().any(|e| matches!(&e.kind, EntityKind::LwPolyline(p) if is_outline(p)) && e.common.layer == "0");
        return if has_footprint { Ok(name.clone()) } else { Err(format!("Block \"{name}\" is in the drawing and is not an item block.")) };
    }
    let mut b = Block::new(&wanted);
    b.description = format!("MasonCraft {} {} m", spec.kind.id(), crate::catalog::shape_label(spec.width, spec.depth, spec.round));
    for (layer, kind) in spec.block_parts(upm) {
        b.entities.push(Entity { handle: d.new_handle(), common: on_layer(layer), kind });
    }
    d.blocks.insert(wanted.clone(), Arc::new(b));
    Ok(wanted)
}

/// Place an item in model space: its centre at `at` (drawing units), turned by `rotation`
/// radians, its base at level `base` metres. Makes the item's block and layers as needed.
pub fn place(d: &mut Drawing, spec: &ItemSpec, at: Vec2, rotation: f64, base: f64) -> Result<Handle, String> {
    spec.check()?;
    if !(at.is_finite() && at.x.abs() <= 1e12 && at.y.abs() <= 1e12) {
        return Err("the position must be a finite point".into());
    }
    if !rotation.is_finite() {
        return Err("the rotation must be a finite angle".into());
    }
    if !(base.is_finite() && base.abs() <= MAX_HEIGHT) {
        return Err(format!("the base level must be within ±{MAX_HEIGHT} m"));
    }
    let upm = units_per_metre(d);
    let name = ensure_block(d, spec, upm)?;
    ensure_layer(d, spec.kind.layer(), spec.kind.color());
    if spec.clearance > 0.0 {
        ensure_layer(d, CLEARANCE_LAYER, CLEARANCE_COLOR);
    }
    let block = d.block(&name).cloned().ok_or_else(|| format!("Block \"{name}\" not found."))?;
    let mut ins = Insert { block: name, insert: at.to3(0.0), rotation, ..Insert::default() };
    let m = ins.transform(block.base.xy());
    for e in block.entities.iter() {
        let EntityKind::AttDef(def) = &e.kind else { continue };
        if def.constant {
            continue;
        }
        let mut placed = EntityKind::Text(def.text.clone());
        placed.transform(&m);
        let EntityKind::Text(mut text) = placed else { continue };
        match def.tag.as_str() {
            TAG_NAME => {
                text.value = spec.name.trim().to_string();
                text.height = spec.label_height(upm);
            }
            TAG_KIND => text.value = spec.kind.id().to_string(),
            TAG_HEIGHT => text.value = exact(spec.height),
            TAG_BASE => text.value = exact(base),
            TAG_CLEARANCE => text.value = exact(spec.clearance),
            TAG_PROPS => text.value = props_text(&spec.props),
            _ => {}
        }
        ins.attribs.push(Attrib {
            tag: def.tag.clone(),
            text,
            invisible: def.invisible,
            constant: false,
            prompt: String::new(),
            props: Default::default(),
            multiline: None,
            modes: def.modes.for_reference(),
        });
    }
    d.add(&Space::Model, on_layer(spec.kind.layer()), EntityKind::Insert(ins)).map_err(|e| e.to_string())
}

/// Whether a model-space entity can be the plot boundary: a closed polyline with an area.
pub fn can_be_boundary(d: &Drawing, kind: &EntityKind) -> bool {
    let EntityKind::LwPolyline(p) = kind else { return false };
    let area = shoelace(&points(p, units_per_metre(d) * 0.01)).abs();
    p.closed && p.vertices.len() >= 3 && area.is_finite() && area > 0.0
}

/// Erase the boundary polylines other than `keep`: a site has one plot.
fn drop_old_boundaries(d: &mut Drawing, keep: Option<Handle>) {
    let old: Vec<Handle> = d
        .model
        .iter()
        .filter(|e| {
            Some(e.handle) != keep && e.common.layer.eq_ignore_ascii_case(BOUNDARY_LAYER) && matches!(&e.kind, EntityKind::LwPolyline(p) if p.closed)
        })
        .map(|e| e.handle)
        .collect();
    for h in old {
        d.remove_entity(h);
    }
}

/// Draw the plot boundary through `pts` (drawing units) and make it the site's one boundary.
pub fn set_boundary(d: &mut Drawing, pts: &[Vec2]) -> Result<Handle, String> {
    if !(3..=MAX_POINTS).contains(&pts.len()) {
        return Err(format!("a boundary takes 3 to {MAX_POINTS} points"));
    }
    if pts.iter().any(|p| !(p.is_finite() && p.x.abs() <= 1e12 && p.y.abs() <= 1e12)) {
        return Err("every boundary point must be a finite point".into());
    }
    let area = shoelace(pts).abs();
    if !(area.is_finite() && area > 0.0) {
        return Err("the boundary encloses no area".into());
    }
    ensure_layer(d, BOUNDARY_LAYER, BOUNDARY_COLOR);
    drop_old_boundaries(d, None);
    let poly =
        LwPolyline { vertices: pts.iter().copied().map(PolyVertex::new).collect(), closed: true, const_width: 0.0, elevation: 0.0, plinegen: false };
    d.add(&Space::Model, on_layer(BOUNDARY_LAYER), EntityKind::LwPolyline(poly)).map_err(|e| e.to_string())
}

/// Make the closed polyline `h` of model space the plot boundary (it moves to
/// [`BOUNDARY_LAYER`]).
pub fn adopt_boundary(d: &mut Drawing, h: Handle) -> Result<(), String> {
    let fits = d.model.get(h).is_some_and(|e| can_be_boundary(d, &e.kind));
    if !fits {
        return Err("the boundary must be a closed polyline in model space that encloses an area".into());
    }
    ensure_layer(d, BOUNDARY_LAYER, BOUNDARY_COLOR);
    drop_old_boundaries(d, Some(h));
    d.modify_entity(h, |e| e.common.layer = BOUNDARY_LAYER.to_string()).map_err(|e| e.to_string())
}

/// The closed polyline of model space with the largest area that is not part of an item: the
/// likely plot outline of a site drawing made elsewhere.
pub fn largest_outline(d: &Drawing) -> Option<Handle> {
    let tol = units_per_metre(d) * 0.01;
    let mut best: Option<(f64, Handle)> = None;
    for e in d.model.iter() {
        let EntityKind::LwPolyline(p) = &e.kind else { continue };
        if !p.closed || p.vertices.len() < 3 {
            continue;
        }
        let area = shoelace(&points(p, tol)).abs();
        if area.is_finite() && area > 0.0 && best.is_none_or(|(a, _)| area > a) {
            best = Some((area, e.handle));
        }
    }
    best.map(|(_, h)| h)
}

/// One placed item, read from the drawing. Lengths in plan are in drawing units; `base`,
/// `height` and `clearance` are in metres.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub handle: Handle,
    pub kind: Kind,
    pub name: String,
    pub block: String,
    pub position: Vec2,
    pub rotation: f64,
    /// The plan outline, in world coordinates.
    pub footprint: Vec<Vec2>,
    /// The clearance outline, in world coordinates; empty when there is none.
    pub halo: Vec<Vec2>,
    pub base: f64,
    pub height: f64,
    pub clearance: f64,
    /// The centre and radius of a round footprint, in drawing units; `footprint` then holds its
    /// chords.
    pub round: Option<(Vec2, f64)>,
    pub props: Props,
}

impl Item {
    /// The footprint's area in drawing units squared.
    pub fn area(&self) -> f64 {
        match self.round {
            Some((_, r)) => std::f64::consts::PI * r * r,
            None => shoelace(&self.footprint).abs(),
        }
    }

    /// What would place this item again, sizes in metres (`upm` drawing units per metre). `None`
    /// when its footprint is neither round nor a rectangle: a block made elsewhere.
    pub fn spec(&self, upm: f64) -> Option<ItemSpec> {
        let (width, depth) = match (self.round, self.footprint.as_slice()) {
            (Some((_, r)), _) => (2.0 * r / upm, 2.0 * r / upm),
            (None, [a, b, c, d]) => {
                let (w, h) = (a.dist(*b), b.dist(*c));
                // A rectangle: opposite sides alike and a right angle.
                let square = (c.dist(*d) - w).abs() <= 1e-9 * w && ((*b - *a).dot(*c - *b)).abs() <= 1e-9 * w * h;
                if !square {
                    return None;
                }
                (w / upm, h / upm)
            }
            _ => return None,
        };
        Some(ItemSpec {
            kind: self.kind,
            name: self.name.clone(),
            width,
            depth,
            height: self.height,
            clearance: self.clearance,
            round: self.round.is_some(),
            props: self.props.clone(),
        })
    }

    /// The footprint's lower-left and upper-right corners.
    pub fn bounds(&self) -> Option<(Vec2, Vec2)> {
        match self.round {
            Some((c, r)) => Some((c - Vec2::new(r, r), c + Vec2::new(r, r))),
            None => bounds(self.footprint.iter().copied()),
        }
    }
}

/// The lower-left and upper-right corners of some points; `None` without a finite point.
pub fn bounds(pts: impl Iterator<Item = Vec2>) -> Option<(Vec2, Vec2)> {
    let mut out: Option<(Vec2, Vec2)> = None;
    for p in pts.filter(|p| p.is_finite()) {
        out = Some(match out {
            None => (p, p),
            Some((lo, hi)) => (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y))),
        });
    }
    out
}

fn attrib<'a>(ins: &'a Insert, tag: &str) -> Option<&'a str> {
    ins.attribs.iter().find(|a| a.tag.eq_ignore_ascii_case(tag)).map(|a| a.text.value.as_str())
}

fn number(ins: &Insert, tag: &str, lo: f64, hi: f64, default: f64) -> f64 {
    attrib(ins, tag).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).map_or(default, |v| v.clamp(lo, hi))
}

/// Whether a polyline can be an item's outline: closed, with three corners or with arcs.
fn is_outline(p: &LwPolyline) -> bool {
    p.closed && (p.vertices.len() >= 3 || (p.vertices.len() == 2 && p.vertices.iter().any(|v| v.bulge != 0.0)))
}

/// The block's first closed polyline on `layer`.
fn outline_of<'a>(block: &'a Block, layer: &str) -> Option<&'a LwPolyline> {
    block.entities.iter().find_map(|e| match &e.kind {
        EntityKind::LwPolyline(p) if is_outline(p) && e.common.layer.eq_ignore_ascii_case(layer) => Some(p),
        _ => None,
    })
}

/// The circle a block's footprint is once placed, as centre and radius: two half-turn arcs, under
/// a reference that keeps it round.
fn circle_of(block: &Block, ins: &Insert) -> Option<(Vec2, f64)> {
    let p = outline_of(block, "0")?;
    let [a, b] = p.vertices.as_slice() else { return None };
    if (a.bulge.abs() - 1.0).abs() > 1e-9 || (b.bulge.abs() - 1.0).abs() > 1e-9 {
        return None;
    }
    let m = ins.transform(block.base.xy());
    let (centre, half) = (a.p.mid(b.p), (b.p - a.p) * 0.5);
    let (c, r1, r2) = (m.apply(centre), m.apply(centre + half).dist(m.apply(centre)), m.apply(centre + half.perp()).dist(m.apply(centre)));
    (c.is_finite() && r1.is_finite() && r1 > 0.0 && (r1 - r2).abs() <= 1e-9 * r1).then_some((c, r1))
}

/// The block's first closed polyline on `layer`, placed by the reference, as points.
fn outline(block: &Block, ins: &Insert, layer: &str, tol: f64) -> Vec<Vec2> {
    let Some(p) = outline_of(block, layer) else { return Vec::new() };
    let m = ins.transform(block.base.xy());
    let pts = points(p, tol);
    let out: Vec<Vec2> = pts.into_iter().map(|q| m.apply(q)).collect();
    if out.iter().all(|q| q.is_finite()) { out } else { Vec::new() }
}

/// A closed polyline as a polygon: arcs become chords within `tol`.
fn points(p: &LwPolyline, tol: f64) -> Vec<Vec2> {
    let mut pts = if p.vertices.iter().any(|v| v.bulge != 0.0) {
        Polyline { vertices: p.vertices.clone(), closed: true }.tessellate(tol)
    } else {
        p.vertices.iter().map(|v| v.p).collect()
    };
    if pts.len() > 1 && pts.first().zip(pts.last()).is_some_and(|(a, b)| a.near(*b, 1e-9)) {
        pts.pop();
    }
    pts.truncate(MAX_POINTS);
    pts
}

/// The item a model-space entity is, if it is one.
pub fn item_of(d: &Drawing, handle: Handle, kind: &EntityKind) -> Option<Item> {
    let EntityKind::Insert(ins) = kind else { return None };
    let item_kind = Kind::parse(attrib(ins, TAG_KIND)?)?;
    let block = d.block(&ins.block)?;
    let tol = units_per_metre(d) * 0.01;
    let footprint = outline(block, ins, "0", tol);
    if footprint.len() < 3 {
        return None;
    }
    Some(Item {
        handle,
        kind: item_kind,
        name: attrib(ins, TAG_NAME).unwrap_or_default().to_string(),
        block: ins.block.clone(),
        position: ins.insert.xy(),
        rotation: ins.rotation,
        footprint,
        halo: outline(block, ins, CLEARANCE_LAYER, tol),
        base: number(ins, TAG_BASE, -MAX_HEIGHT, MAX_HEIGHT, 0.0),
        height: number(ins, TAG_HEIGHT, 0.0, MAX_HEIGHT, 3.0),
        clearance: number(ins, TAG_CLEARANCE, 0.0, MAX_HEIGHT, 0.0),
        round: circle_of(block, ins),
        props: attrib(ins, TAG_PROPS).map(parse_props).unwrap_or_default(),
    })
}

/// Every item in model space, in drawing order.
pub fn items(d: &Drawing) -> Vec<Item> {
    d.model.iter().filter_map(|e| item_of(d, e.handle, &e.kind)).take(MAX_ITEMS).collect()
}

/// The plot boundary: the largest closed polyline on [`BOUNDARY_LAYER`], as its handle and
/// polygon.
pub fn boundary(d: &Drawing) -> Option<(Handle, Vec<Vec2>)> {
    let tol = units_per_metre(d) * 0.01;
    let mut best: Option<(f64, Handle, Vec<Vec2>)> = None;
    for e in d.model.iter() {
        let EntityKind::LwPolyline(p) = &e.kind else { continue };
        if !p.closed || p.vertices.len() < 3 || !e.common.layer.eq_ignore_ascii_case(BOUNDARY_LAYER) {
            continue;
        }
        let pts = points(p, tol);
        let area = shoelace(&pts).abs();
        if area.is_finite() && area > 0.0 && best.as_ref().is_none_or(|(a, ..)| area > *a) {
            best = Some((area, e.handle, pts));
        }
    }
    best.map(|(_, h, pts)| (h, pts))
}

/// The site's numbers. Areas are in `area_unit` ([`area_unit`] of the drawing); ratios run from
/// 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Kpi {
    /// The plot's area; `None` without a boundary.
    pub plot_area: Option<f64>,
    /// The footprints of all buildings.
    pub built_up: f64,
    /// Built-up area over plot area.
    pub coverage: Option<f64>,
    /// The plot less the buildings and less what stands outdoors.
    pub open_area: Option<f64>,
    /// The footprints of what stands inside buildings over the built-up area.
    pub floor_used: Option<f64>,
    pub items: usize,
    /// Items that are not wholly inside the boundary.
    pub outside: usize,
    /// The footprints of every item but the containments (overlaps count twice).
    pub footprints: f64,
    pub area_unit: AreaUnit,
}

/// Work out the [`Kpi`] of a drawing.
pub fn kpi(d: &Drawing) -> Kpi {
    kpi_of(&items(d), boundary(d).as_ref().map(|(_, b)| b.as_slice()), units_per_metre(d), area_unit(d))
}

/// [`kpi`] from items and a boundary already read, in drawing units of `upm` per metre.
pub fn kpi_of(items: &[Item], boundary: Option<&[Vec2]>, upm: f64, unit: AreaUnit) -> Kpi {
    let side = upm * unit.side_metres();
    // `+ 0.0` turns a -0 (an empty float sum starts at -0) into 0.
    let m2 = |a: f64| if side.is_finite() && side > 0.0 { a / (side * side) + 0.0 } else { 0.0 };
    let buildings: Vec<&Item> = items.iter().filter(|i| i.kind == Kind::Building).collect();
    let built_up = buildings.iter().fold(0.0, |sum, i| sum + m2(i.area()));
    let (mut indoor, mut outdoor) = (0.0, 0.0);
    // A containment is ground with a wall round it: what stands in it is counted, it is not.
    for i in items.iter().filter(|i| !matches!(i.kind, Kind::Building | Kind::Containment)) {
        let centre = polygon_centroid(&i.footprint).unwrap_or(i.position);
        if buildings.iter().any(|b| point_in_polygon(&b.footprint, centre)) {
            indoor += m2(i.area());
        } else {
            outdoor += m2(i.area());
        }
    }
    let plot_area = boundary.map(|b| m2(shoelace(b).abs()));
    Kpi {
        plot_area,
        built_up,
        coverage: plot_area.filter(|a| *a > 0.0).map(|a| built_up / a),
        open_area: plot_area.map(|a| (a - built_up - outdoor).max(0.0)),
        floor_used: (built_up > 0.0).then(|| indoor / built_up),
        items: items.len(),
        outside: boundary.map_or(0, |b| items.iter().filter(|i| !inside(b, &i.footprint)).count()),
        footprints: items.iter().filter(|i| i.kind != Kind::Containment).fold(0.0, |sum, i| sum + m2(i.area())),
        area_unit: unit,
    }
}

/// Whether a footprint lies inside a polygon. Its corners are pulled a hair towards its centre
/// first, so an item set flush against the boundary counts as inside.
fn inside(polygon: &[Vec2], footprint: &[Vec2]) -> bool {
    let Some(c) = polygon_centroid(footprint).or_else(|| footprint.first().copied()) else { return false };
    footprint.iter().all(|p| point_in_polygon(polygon, c + (*p - c) * (1.0 - 1e-6)))
}

/// One solid of the 3D site view: a mesh in metres about [`SiteScene::origin`], and its colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Solid {
    pub mesh: Mesh,
    /// sRGB.
    pub color: [u8; 3],
    /// The item it shows; `None` for the ground.
    pub item: Option<Handle>,
}

/// The drawing as solids for the 3D view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiteScene {
    /// The drawing point at the scene's origin (drawing units): the meshes are measured from
    /// it, so a site far from 0,0 keeps its precision.
    pub origin: Vec2,
    pub solids: Vec<Solid>,
    /// Half the site's larger plan side, in metres (at least 1): what a camera has to show.
    pub radius: f64,
    /// The tallest top, in metres.
    pub top: f64,
}

/// The ground's colour, sRGB.
pub const GROUND_COLOR: [u8; 3] = [86, 96, 84];

/// Build the 3D scene of a drawing: the plot (or, without one, a pad under the items) as the
/// ground, and each item's footprint raised from its base by its height.
pub fn scene(d: &Drawing) -> SiteScene {
    let upm = units_per_metre(d);
    let items = items(d);
    let plot = boundary(d).map(|(_, b)| b);
    let all = plot.iter().flatten().copied().chain(items.iter().flat_map(|i| i.footprint.iter().copied()));
    let Some((lo, hi)) = bounds(all) else { return SiteScene { radius: 1.0, ..SiteScene::default() } };
    let origin = (lo + hi) * 0.5;
    let local = |pts: &[Vec2]| -> Vec<Vec2> { pts.iter().map(|p| (*p - origin) * (1.0 / upm)).collect() };
    let mut solids = Vec::with_capacity(items.len() + 1);
    let ground = match &plot {
        Some(b) => local(b),
        None => {
            let pad = ((hi.x - lo.x).max(hi.y - lo.y) * 0.1).max(upm);
            local(&[lo - Vec2::new(pad, pad), Vec2::new(hi.x + pad, lo.y - pad), hi + Vec2::new(pad, pad), Vec2::new(lo.x - pad, hi.y + pad)])
        }
    };
    solids.push(Solid { mesh: flat_polygon(&ground, 0.0), color: GROUND_COLOR, item: None });
    let mut top: f64 = 0.0;
    for i in &items {
        // A flat item (a car park) still shows: give it a sliver of height.
        let height = i.height.max(0.05);
        top = top.max(i.base + height);
        solids.push(Solid { mesh: extrude_polygon(&local(&i.footprint), i.base, height), color: i.kind.color(), item: Some(i.handle) });
    }
    let radius = ((hi.x - lo.x).max(hi.y - lo.y) / upm / 2.0).max(1.0);
    SiteScene { origin, solids, radius: if radius.is_finite() { radius } else { 1.0 }, top }
}

//! The starter catalogue: the things a factory architect places on a site, in a few sizes each.
//!
//! Sizes are in metres and are our own round numbers for layout studies, not any supplier's data.
//! A project's own items are placed by size (`place.item` with `width`, `depth`, `height`).

/// What a placed item is. It decides the item's layer and colour, and how the KPIs count it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Building,
    Machine,
    Storage,
    Handling,
    Yard,
    /// A dike or bund: a walled area that holds what stands in it. Its height is its wall's.
    Containment,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Building, Kind::Machine, Kind::Storage, Kind::Handling, Kind::Yard, Kind::Containment];

    /// The name in commands, attributes and JSON.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Building => "building",
            Kind::Machine => "machine",
            Kind::Storage => "storage",
            Kind::Handling => "handling",
            Kind::Yard => "yard",
            Kind::Containment => "containment",
        }
    }

    /// The heading of its catalogue group.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Building => "Buildings",
            Kind::Machine => "Machines",
            Kind::Storage => "Storage",
            Kind::Handling => "Handling",
            Kind::Yard => "Yard",
            Kind::Containment => "Containment",
        }
    }

    /// The name of one item of this kind that has no name of its own.
    pub fn noun(self) -> &'static str {
        match self {
            Kind::Building => "Building",
            Kind::Machine => "Machine",
            Kind::Storage => "Store",
            Kind::Handling => "Handling",
            Kind::Yard => "Yard",
            Kind::Containment => "Dike",
        }
    }

    /// The layer its items are placed on.
    pub fn layer(self) -> &'static str {
        match self {
            Kind::Building => "MC-BUILDING",
            Kind::Machine => "MC-MACHINE",
            Kind::Storage => "MC-STORAGE",
            Kind::Handling => "MC-HANDLING",
            Kind::Yard => "MC-YARD",
            Kind::Containment => "MC-CONTAINMENT",
        }
    }

    /// The layer colour, sRGB.
    pub fn color(self) -> [u8; 3] {
        match self {
            Kind::Building => [108, 142, 191],
            Kind::Machine => [224, 142, 69],
            Kind::Storage => [130, 179, 102],
            Kind::Handling => [201, 160, 220],
            Kind::Yard => [150, 150, 140],
            Kind::Containment => [176, 120, 96],
        }
    }

    pub fn parse(t: &str) -> Option<Kind> {
        let t = t.trim();
        Kind::ALL.into_iter().find(|k| k.id().eq_ignore_ascii_case(t))
    }
}

/// One catalogue entry: a family (`name`) in one size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CatalogItem {
    /// `family-WxD` (`family-dD` for a round item), as typed at the PLACE prompt.
    pub id: &'static str,
    pub kind: Kind,
    pub name: &'static str,
    /// Size along X before rotation, in metres.
    pub width: f64,
    /// Size along Y before rotation, in metres.
    pub depth: f64,
    pub height: f64,
    /// The clear strip kept free around the footprint, in metres.
    pub clearance: f64,
    /// A round footprint of diameter `width`.
    pub round: bool,
}

const fn item(id: &'static str, kind: Kind, name: &'static str, width: f64, depth: f64, height: f64, clearance: f64) -> CatalogItem {
    CatalogItem { id, kind, name, width, depth, height, clearance, round: false }
}

const fn round(id: &'static str, kind: Kind, name: &'static str, diameter: f64, height: f64, clearance: f64) -> CatalogItem {
    CatalogItem { id, kind, name, width: diameter, depth: diameter, height, clearance, round: true }
}

/// The catalogue, grouped by kind and then by family; a family's sizes follow one another.
pub const CATALOG: &[CatalogItem] = &[
    item("shed-20x40", Kind::Building, "Shed", 20.0, 40.0, 8.0, 5.0),
    item("shed-30x60", Kind::Building, "Shed", 30.0, 60.0, 10.0, 6.0),
    item("shed-40x100", Kind::Building, "Shed", 40.0, 100.0, 12.0, 6.0),
    item("office-12x20", Kind::Building, "Office", 12.0, 20.0, 7.0, 3.0),
    item("office-15x30", Kind::Building, "Office", 15.0, 30.0, 11.0, 3.0),
    item("utility-8x12", Kind::Building, "Utility Block", 8.0, 12.0, 5.0, 3.0),
    item("guard-4x4", Kind::Building, "Guard House", 4.0, 4.0, 3.0, 1.0),
    item("cnc-3x2", Kind::Machine, "CNC Machine", 3.0, 2.0, 2.5, 1.0),
    item("cnc-5x3", Kind::Machine, "CNC Machine", 5.0, 3.0, 3.0, 1.2),
    item("press-4x3", Kind::Machine, "Press", 4.0, 3.0, 5.0, 1.5),
    item("press-6x4", Kind::Machine, "Press", 6.0, 4.0, 7.0, 2.0),
    item("weld-3x3", Kind::Machine, "Welding Cell", 3.0, 3.0, 2.5, 1.0),
    item("weld-6x4", Kind::Machine, "Welding Cell", 6.0, 4.0, 3.0, 1.2),
    item("paint-12x5", Kind::Machine, "Paint Booth", 12.0, 5.0, 4.5, 1.5),
    item("bench-2x1", Kind::Machine, "Assembly Bench", 2.0, 1.0, 1.0, 0.8),
    item("rack-12x1", Kind::Storage, "Pallet Rack", 12.0, 1.0, 6.0, 1.5),
    item("rack-24x1", Kind::Storage, "Pallet Rack", 24.0, 1.0, 8.0, 1.5),
    item("store-6x6", Kind::Storage, "Floor Store", 6.0, 6.0, 2.0, 0.5),
    item("store-10x10", Kind::Storage, "Floor Store", 10.0, 10.0, 3.0, 0.5),
    round("tank-d3", Kind::Storage, "Tank", 3.0, 4.0, 1.0),
    round("tank-d10", Kind::Storage, "Tank", 10.0, 8.0, 3.0),
    round("tank-d30", Kind::Storage, "Tank", 30.0, 12.0, 10.0),
    item("conveyor-10x1", Kind::Handling, "Conveyor", 10.0, 1.0, 1.0, 0.6),
    item("conveyor-20x1", Kind::Handling, "Conveyor", 20.0, 1.0, 1.0, 0.6),
    item("dock-4x3", Kind::Handling, "Loading Dock", 4.0, 3.0, 1.2, 0.0),
    item("parking-25x16", Kind::Yard, "Car Park", 25.0, 16.0, 0.2, 0.0),
    item("parking-50x16", Kind::Yard, "Car Park", 50.0, 16.0, 0.2, 0.0),
    item("truckyard-30x30", Kind::Yard, "Truck Yard", 30.0, 30.0, 0.2, 0.0),
    item("green-10x10", Kind::Yard, "Green Area", 10.0, 10.0, 0.3, 0.0),
    item("bund-12x12", Kind::Containment, "Bund", 12.0, 12.0, 1.0, 0.0),
    item("bund-40x25", Kind::Containment, "Bund", 40.0, 25.0, 1.5, 0.0),
];

/// The catalogue entry with this id (letter case ignored).
pub fn find(id: &str) -> Option<&'static CatalogItem> {
    let id = id.trim();
    CATALOG.iter().find(|c| c.id.eq_ignore_ascii_case(id))
}

/// A size as the palette shows it: `20 × 40`, `2.5 × 1`.
pub fn size_label(width: f64, depth: f64) -> String {
    format!("{} × {}", trim(width), trim(depth))
}

/// A footprint's size as the palette shows it: [`size_label`], or `D 10` for a round one.
pub fn shape_label(width: f64, depth: f64, round: bool) -> String {
    if round { format!("D {}", trim(width)) } else { size_label(width, depth) }
}

/// A number with up to two decimals and no trailing zeros.
pub fn trim(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A stored length in metres: to the micrometre, trailing zeros dropped, so a size given in feet
/// or inches comes back exactly (48 ft is 14.6304 m, not 14.63).
pub fn exact(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_string() } else { s.to_string() }
}

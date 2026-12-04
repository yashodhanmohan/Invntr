//! MasonCraft's sample site drawing (MasonCraft `crates/engine/src/sample.rs` @ 483989c).

#[allow(unused_imports)]
use bench_draft_color::Color;
#[allow(unused_imports)]
use bench_draft_doc::*;
#[allow(unused_imports)]
use bench_draft_engine::cmd::helpers::{arc, circle, line, lwpoly, rect_vertices, v3};
#[allow(unused_imports)]
use bench_draft_geom::*;

/// A small factory site in metres: the plot, a production hall with its machines, a warehouse
/// with its racks, an office and the yard. It is built with the calls the `site.*` and `place.*`
/// commands make, so it is an ordinary site drawing. The sizes are our own round numbers.
pub fn site() -> Drawing {
    use bench_mason_scene::{catalog, site};
    let mut d = Drawing::new_metric();
    d.header.set("INSUNITS", HVal::Int(6));
    for spacing in ["SNAPUNIT", "GRIDUNIT"] {
        d.header.set(spacing, HVal::Point(Vec3::new(1.0, 1.0, 0.0)));
    }
    // A plot of 220 m by 140 m with one corner cut off by the road.
    let plot = [Vec2::ZERO, Vec2::new(220.0, 0.0), Vec2::new(220.0, 100.0), Vec2::new(180.0, 140.0), Vec2::new(0.0, 140.0)];
    let _ = site::set_boundary(&mut d, &plot);
    // (catalogue id, own name, centre, turned a quarter)
    let items: &[(&str, &str, (f64, f64), bool)] = &[
        ("shed-40x100", "Production Hall", (80.0, 80.0), true),
        ("shed-30x60", "Warehouse", (165.0, 60.0), false),
        ("office-15x30", "", (30.0, 30.0), true),
        ("utility-8x12", "", (200.0, 60.0), false),
        ("guard-4x4", "", (8.0, 8.0), false),
        // The machining line along the hall's north wall.
        ("cnc-5x3", "", (40.0, 92.0), false),
        ("cnc-5x3", "", (50.0, 92.0), false),
        ("cnc-5x3", "", (60.0, 92.0), false),
        ("cnc-5x3", "", (70.0, 92.0), false),
        ("cnc-3x2", "", (79.0, 92.0), false),
        ("cnc-3x2", "", (85.0, 92.0), false),
        ("paint-12x5", "", (115.0, 91.0), false),
        // Presses and welding along the south wall, a conveyor between the two lines.
        ("press-6x4", "", (42.0, 68.0), false),
        ("press-6x4", "", (54.0, 68.0), false),
        ("press-4x3", "", (65.0, 68.0), false),
        ("weld-6x4", "", (80.0, 68.0), false),
        ("weld-6x4", "", (92.0, 68.0), false),
        ("weld-3x3", "", (102.0, 68.0), false),
        ("conveyor-20x1", "", (50.0, 80.0), false),
        ("conveyor-20x1", "", (70.0, 80.0), false),
        ("conveyor-20x1", "", (90.0, 80.0), false),
        ("bench-2x1", "", (112.0, 70.0), false),
        ("bench-2x1", "", (116.0, 70.0), false),
        ("bench-2x1", "", (120.0, 70.0), false),
        ("store-6x6", "", (122.0, 80.0), false),
        // The warehouse: four racks and a floor store.
        ("rack-24x1", "", (156.0, 62.0), true),
        ("rack-24x1", "", (162.0, 62.0), true),
        ("rack-24x1", "", (168.0, 62.0), true),
        ("rack-24x1", "", (174.0, 62.0), true),
        ("store-10x10", "", (165.0, 38.0), false),
        // The yard.
        ("dock-4x3", "", (158.0, 91.5), false),
        ("dock-4x3", "", (165.0, 91.5), false),
        ("dock-4x3", "", (172.0, 91.5), false),
        ("truckyard-30x30", "", (165.0, 110.0), false),
        ("parking-50x16", "", (85.0, 14.0), false),
        ("green-10x10", "", (12.0, 128.0), false),
        ("green-10x10", "", (24.0, 128.0), false),
    ];
    for (id, name, (x, y), turned) in items {
        let Some(entry) = catalog::find(id) else { continue };
        let mut spec = site::ItemSpec::from(entry);
        if !name.is_empty() {
            spec.name = (*name).to_string();
        }
        let _ = site::place(&mut d, &spec, Vec2::new(*x, *y), if *turned { std::f64::consts::FRAC_PI_2 } else { 0.0 }, 0.0);
    }
    d
}

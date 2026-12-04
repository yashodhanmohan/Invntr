use super::*;
use bench_draft_geom::Vec2;

fn cam() -> IsoCamera {
    IsoCamera { target: [0.0, 0.0, 0.0], quarter_turns: 0, half_height: 10.0 }
}

#[test]
fn view_proj_rejects_bad_input() {
    assert!(cam().view_proj(0.0).is_none());
    assert!(cam().view_proj(f64::NAN).is_none());
    assert!(IsoCamera { half_height: 0.0, ..cam() }.view_proj(1.0).is_none());
    assert!(IsoCamera { half_height: f64::INFINITY, ..cam() }.view_proj(1.0).is_none());
    assert!(IsoCamera { target: [f64::NAN, 0.0, 0.0], ..cam() }.view_proj(1.0).is_none());
}

#[test]
fn iso_top_corner_projects_above_base() {
    let m = cam().view_proj(1.0).unwrap();
    let base = transform(&m, [0.0, 0.0, 0.0]);
    let top = transform(&m, [0.0, 0.0, 5.0]);
    assert!(top[1] > base[1], "top {top:?} base {base:?}");
    assert!((top[0] - base[0]).abs() < 1e-6, "a vertical edge stays vertical");
}

#[test]
fn iso_axes_are_foreshortened_alike() {
    let m = cam().view_proj(1.0).unwrap();
    let o = transform(&m, [0.0; 3]);
    let len = |p: [f32; 3]| {
        let q = transform(&m, p);
        ((q[0] - o[0]).powi(2) + (q[1] - o[1]).powi(2)).sqrt()
    };
    let (x, y, z) = (len([1.0, 0.0, 0.0]), len([0.0, 1.0, 0.0]), len([0.0, 0.0, 1.0]));
    assert!((x - y).abs() < 1e-5 && (y - z).abs() < 1e-5, "{x} {y} {z}");
}

#[test]
fn plan_x_runs_lower_right_and_y_upper_right() {
    let m = cam().view_proj(1.0).unwrap();
    let x = transform(&m, [1.0, 0.0, 0.0]);
    let y = transform(&m, [0.0, 1.0, 0.0]);
    assert!(x[0] > 0.0 && x[1] < 0.0, "{x:?}");
    assert!(y[0] > 0.0 && y[1] > 0.0, "{y:?}");
}

#[test]
fn nearer_points_have_smaller_depth() {
    let m = cam().view_proj(1.0).unwrap();
    let e = cam().eye_direction();
    let near = transform(&m, [e[0] as f32, e[1] as f32, e[2] as f32]);
    let far = transform(&m, [-e[0] as f32, -e[1] as f32, -e[2] as f32]);
    assert!(near[2] < far[2]);
    assert!((0.0..=1.0).contains(&near[2]) && (0.0..=1.0).contains(&far[2]));
}

#[test]
fn four_quarter_turns_are_identity() {
    let mut c = cam();
    let before = c.view_proj(1.5).unwrap();
    c.turn(4);
    assert_eq!(c.view_proj(1.5).unwrap(), before);
    c.turn(1);
    assert_ne!(c.view_proj(1.5).unwrap(), before);
    c.turn(-1);
    assert_eq!(c.quarter_turns, 0);
    c.turn(-1);
    assert_eq!(c.quarter_turns, 3);
}

#[test]
fn extrude_rect_counts() {
    let m = extrude_rect(Vec2::new(0.0, 0.0), Vec2::new(4.0, 2.0), 0.0, 3.0);
    assert_eq!(m.positions.len(), 20);
    assert_eq!(m.normals.len(), 20);
    assert_eq!(m.indices.len(), 30);
    assert!(m.indices.iter().all(|&i| (i as usize) < m.positions.len()));
    assert!(m.positions.iter().all(|p| p[2] >= 0.0 && p[2] <= 3.0));
}

#[test]
fn extrude_rect_degenerate_is_empty() {
    let z = |w: f64, d: f64, h: f64| extrude_rect(Vec2::new(0.0, 0.0), Vec2::new(w, d), 0.0, h).is_empty();
    assert!(z(4.0, 2.0, 0.0));
    assert!(z(0.0, 2.0, 3.0));
    assert!(z(4.0, -1.0, 3.0));
    assert!(z(f64::NAN, 2.0, 3.0));
    assert!(z(4.0, 2.0, f64::INFINITY));
    assert!(!z(4.0, 2.0, 3.0));
}

// ---------- polygons ----------

fn area3(m: &Mesh) -> f64 {
    m.indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let p = |i: u32| m.positions[i as usize];
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let u = [f64::from(b[0] - a[0]), f64::from(b[1] - a[1]), f64::from(b[2] - a[2])];
            let v = [f64::from(c[0] - a[0]), f64::from(c[1] - a[1]), f64::from(c[2] - a[2])];
            let n = cross(u, v);
            dot(n, n).sqrt() / 2.0
        })
        .sum()
}

fn l_shape() -> Vec<Vec2> {
    [(0.0, 0.0), (4.0, 0.0), (4.0, 1.0), (1.0, 1.0), (1.0, 3.0), (0.0, 3.0)].into_iter().map(|(x, y)| Vec2::new(x, y)).collect()
}

#[test]
fn triangulate_covers_a_concave_polygon_either_way_round() {
    let mut pts = l_shape();
    for _ in 0..2 {
        let tris = triangulate(&pts);
        assert_eq!(tris.len(), 4);
        let area: f64 = tris.iter().map(|t| (pts[t[1] as usize] - pts[t[0] as usize]).cross(pts[t[2] as usize] - pts[t[0] as usize]) / 2.0).sum();
        assert!((area - 6.0).abs() < 1e-9, "every triangle counter-clockwise, area {area}");
        pts.reverse();
    }
}

#[test]
fn triangulate_refuses_what_is_not_a_polygon() {
    assert!(triangulate(&[]).is_empty());
    assert!(triangulate(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)]).is_empty());
    assert!(triangulate(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)]).is_empty(), "no area");
    assert!(triangulate(&[Vec2::new(0.0, 0.0), Vec2::new(f64::NAN, 0.0), Vec2::new(2.0, 1.0)]).is_empty());
    assert!(triangulate(&vec![Vec2::new(1.0, 2.0); MAX_POLYGON + 1]).is_empty());
    // A bow tie crosses itself: any answer will do, as long as there is one.
    let bow = [Vec2::new(0.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0)];
    assert!(triangulate(&bow).len() <= 2);
}

#[test]
fn extrude_polygon_has_a_roof_and_a_wall_per_edge() {
    let m = extrude_polygon(&l_shape(), 1.0, 2.0);
    // Roof 6, walls 2 × (4 + 1 + 3 + 2 + 1 + 3) = 28.
    assert!((area3(&m) - 34.0).abs() < 1e-5, "{}", area3(&m));
    assert!(m.positions.iter().all(|p| p[2] == 1.0 || p[2] == 3.0));
    assert_eq!(m.positions.len(), m.normals.len());
    // The wall on the south edge (y = 0) faces south whichever way the outline runs.
    let mut rev = l_shape();
    rev.reverse();
    for mesh in [&m, &extrude_polygon(&rev, 1.0, 2.0)] {
        let south: Vec<_> = (0..mesh.positions.len()).filter(|&i| mesh.normals[i][2] == 0.0 && mesh.positions[i][1] == 0.0).collect();
        assert!(south.iter().any(|&i| mesh.normals[i] == [0.0, -1.0, 0.0]));
    }
    assert!(extrude_polygon(&l_shape(), 0.0, 0.0).is_empty());
    assert!(extrude_polygon(&l_shape(), f64::NAN, 1.0).is_empty());
}

// ---------- site model ----------

use bench_draft_doc::{Drawing, EntityKind};

use crate::catalog::{self, Kind};
use crate::site::{self, ItemSpec};

/// A drawing in metres.
fn metres() -> Drawing {
    let mut d = Drawing::new_metric();
    d.header.set_i64("INSUNITS", 6);
    d
}

fn spec(id: &str) -> ItemSpec {
    ItemSpec::from(catalog::find(id).unwrap())
}

fn square(side: f64) -> Vec<Vec2> {
    vec![Vec2::new(0.0, 0.0), Vec2::new(side, 0.0), Vec2::new(side, side), Vec2::new(0.0, side)]
}

#[test]
fn catalogue_ids_are_unique_and_every_entry_can_be_placed() {
    let mut d = metres();
    for (n, c) in catalog::CATALOG.iter().enumerate() {
        assert_eq!(catalog::CATALOG.iter().filter(|o| o.id.eq_ignore_ascii_case(c.id)).count(), 1, "{}", c.id);
        let size = if c.round { format!("-d{}", catalog::trim(c.width)) } else { format!("-{}x{}", catalog::trim(c.width), catalog::trim(c.depth)) };
        assert!(c.id.ends_with(&size), "{} names its size", c.id);
        ItemSpec::from(c).check().unwrap();
        site::place(&mut d, &ItemSpec::from(c), Vec2::new(n as f64 * 200.0, 0.0), 0.0, 0.0).unwrap();
    }
    assert_eq!(site::items(&d).len(), catalog::CATALOG.len());
    assert_eq!(catalog::find("SHED-20X40").map(|c| c.kind), Some(Kind::Building));
    assert!(catalog::find("shed").is_none());
}

#[test]
fn a_placed_item_reads_back_with_footprint_halo_base_and_height() {
    let mut d = metres();
    let h = site::place(&mut d, &spec("cnc-3x2"), Vec2::new(10.0, 20.0), std::f64::consts::FRAC_PI_2, 4.5).unwrap();
    let items = site::items(&d);
    let [i] = items.as_slice() else { panic!("{items:?}") };
    assert_eq!((i.handle, i.kind, i.name.as_str(), i.block.as_str()), (h, Kind::Machine, "CNC Machine", "MC_MACHINE_3X2_C1"));
    assert_eq!((i.base, i.height, i.clearance), (4.5, 2.5, 1.0));
    // Turned a quarter turn, the 3 × 2 footprint is 2 wide and 3 deep about its centre.
    let (lo, hi) = i.bounds().unwrap();
    assert!(lo.near(Vec2::new(9.0, 18.5), 1e-9) && hi.near(Vec2::new(11.0, 21.5), 1e-9), "{lo:?} {hi:?}");
    let (lo, hi) = site::bounds(i.halo.iter().copied()).unwrap();
    assert!(lo.near(Vec2::new(8.0, 17.5), 1e-9) && hi.near(Vec2::new(12.0, 22.5), 1e-9), "{lo:?} {hi:?}");
    assert!((i.area() - 6.0).abs() < 1e-9);
    // It sits on its kind's layer, and the layers have their colours.
    let e = d.entity(h).unwrap();
    assert_eq!(e.common.layer, "MC-MACHINE");
    assert!(d.layer("MC-MACHINE").is_some() && d.layer(site::CLEARANCE_LAYER).is_some());
    // The name is the one attribute that shows.
    let EntityKind::Insert(ins) = &e.kind else { panic!() };
    let shown: Vec<&str> = ins.attribs.iter().filter(|a| !a.invisible).map(|a| a.tag.as_str()).collect();
    assert_eq!(shown, [site::TAG_NAME]);
}

#[test]
fn items_of_one_size_share_a_block_and_keep_their_own_names() {
    let mut d = metres();
    let custom = |name: &str| ItemSpec {
        kind: Kind::Machine,
        name: name.into(),
        width: 2.5,
        depth: 1.0,
        height: 2.0,
        clearance: 0.0,
        round: false,
        props: Default::default(),
    };
    site::place(&mut d, &custom("Lathe"), Vec2::new(0.0, 0.0), 0.0, 0.0).unwrap();
    site::place(&mut d, &custom("Saw"), Vec2::new(5.0, 0.0), 0.0, 0.0).unwrap();
    let items = site::items(&d);
    assert_eq!(items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Lathe", "Saw"]);
    assert!(items.iter().all(|i| i.block == "MC_MACHINE_2.5X1" && i.halo.is_empty()));
    assert_eq!(d.blocks.keys().filter(|k| k.starts_with("MC_")).count(), 1);
}

#[test]
fn sizes_follow_the_drawing_units() {
    let mut d = Drawing::new_metric();
    assert_eq!(site::units_per_metre(&d), 1000.0);
    site::place(&mut d, &spec("shed-20x40"), Vec2::new(0.0, 0.0), 0.0, 0.0).unwrap();
    let i = &site::items(&d)[0];
    assert_eq!(i.bounds().unwrap(), (Vec2::new(-10_000.0, -20_000.0), Vec2::new(10_000.0, 20_000.0)));
    assert_eq!(i.height, 8.0, "heights stay in metres");
    assert!((site::kpi(&d).built_up - 800.0).abs() < 1e-9);
    assert!((site::units_per_metre(&Drawing::new_imperial()) - 39.370_078_74).abs() < 1e-6);
}

#[test]
fn place_refuses_bad_input() {
    let mut d = metres();
    let ok = spec("cnc-3x2");
    for bad in [
        ItemSpec { width: 0.0, ..ok.clone() },
        ItemSpec { depth: f64::NAN, ..ok.clone() },
        ItemSpec { width: 1e9, ..ok.clone() },
        ItemSpec { height: -1.0, ..ok.clone() },
        ItemSpec { clearance: -0.1, ..ok.clone() },
        ItemSpec { name: "  ".into(), ..ok.clone() },
        ItemSpec { name: "a\nb".into(), ..ok.clone() },
        ItemSpec { name: "x".repeat(81), ..ok.clone() },
    ] {
        assert!(site::place(&mut d, &bad, Vec2::ZERO, 0.0, 0.0).is_err(), "{bad:?}");
    }
    assert!(site::place(&mut d, &ok, Vec2::new(f64::INFINITY, 0.0), 0.0, 0.0).is_err());
    assert!(site::place(&mut d, &ok, Vec2::ZERO, f64::NAN, 0.0).is_err());
    assert!(site::place(&mut d, &ok, Vec2::ZERO, 0.0, 1e9).is_err());
    assert!(site::items(&d).is_empty() && d.model.is_empty());
}

#[test]
fn the_boundary_is_the_one_closed_polyline_on_its_layer() {
    let mut d = metres();
    assert!(site::boundary(&d).is_none());
    assert!(site::set_boundary(&mut d, &[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)]).is_err());
    assert!(site::set_boundary(&mut d, &[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)]).is_err(), "no area");
    site::set_boundary(&mut d, &square(100.0)).unwrap();
    let second = site::set_boundary(&mut d, &square(50.0)).unwrap();
    assert_eq!(d.model.len(), 1, "a new boundary replaces the old one");
    let (h, pts) = site::boundary(&d).unwrap();
    assert_eq!((h, pts.len()), (second, 4));
    assert_eq!(d.entity(h).unwrap().common.layer, site::BOUNDARY_LAYER);
}

#[test]
fn an_outline_drawn_elsewhere_becomes_the_boundary() {
    let mut d = metres();
    let poly = |pts: Vec<Vec2>, closed| {
        EntityKind::LwPolyline(bench_draft_doc::LwPolyline {
            vertices: pts.into_iter().map(bench_draft_geom::PolyVertex::new).collect(),
            closed,
            const_width: 0.0,
            elevation: 0.0,
            plinegen: false,
        })
    };
    let small = d.add(&bench_draft_doc::Space::Model, Default::default(), poly(square(10.0), true)).unwrap();
    let big = d.add(&bench_draft_doc::Space::Model, Default::default(), poly(square(80.0), true)).unwrap();
    let open = d.add(&bench_draft_doc::Space::Model, Default::default(), poly(square(500.0), false)).unwrap();
    assert_eq!(site::largest_outline(&d), Some(big));
    assert!(site::adopt_boundary(&mut d, open).is_err());
    site::adopt_boundary(&mut d, big).unwrap();
    assert_eq!(site::boundary(&d).map(|(h, _)| h), Some(big));
    site::adopt_boundary(&mut d, small).unwrap();
    assert_eq!(site::boundary(&d).map(|(h, _)| h), Some(small));
    assert!(d.entity(big).is_none(), "the old boundary went");
}

#[test]
fn kpis_count_buildings_indoor_and_outdoor_items() {
    let mut d = metres();
    assert_eq!(site::kpi(&d), site::Kpi::default());
    site::set_boundary(&mut d, &square(100.0)).unwrap();
    // A 20 × 40 shed flush in the corner, a 3 × 2 machine inside it, a 10 × 10 green area outdoors
    // and a guard house half over the boundary.
    site::place(&mut d, &spec("shed-20x40"), Vec2::new(10.0, 20.0), 0.0, 0.0).unwrap();
    site::place(&mut d, &spec("cnc-3x2"), Vec2::new(10.0, 20.0), 0.0, 0.0).unwrap();
    site::place(&mut d, &spec("green-10x10"), Vec2::new(60.0, 60.0), 0.3, 0.0).unwrap();
    site::place(&mut d, &spec("guard-4x4"), Vec2::new(100.0, 50.0), 0.0, 0.0).unwrap();
    let k = site::kpi(&d);
    assert_eq!(k.plot_area, Some(10_000.0));
    assert!((k.built_up - 816.0).abs() < 1e-9, "{k:?}");
    assert!((k.coverage.unwrap() - 0.0816).abs() < 1e-12);
    assert!((k.open_area.unwrap() - (10_000.0 - 816.0 - 100.0)).abs() < 1e-6, "{k:?}");
    assert!((k.floor_used.unwrap() - 6.0 / 816.0).abs() < 1e-12);
    assert_eq!((k.items, k.outside), (4, 1), "flush against the boundary is inside");
}

#[test]
fn the_3d_scene_raises_each_footprint_about_the_site_centre() {
    let mut d = metres();
    assert!(site::scene(&d).solids.is_empty());
    site::set_boundary(&mut d, &[Vec2::new(1000.0, 1000.0), Vec2::new(1100.0, 1000.0), Vec2::new(1100.0, 1060.0), Vec2::new(1000.0, 1060.0)])
        .unwrap();
    let h = site::place(&mut d, &spec("shed-20x40"), Vec2::new(1050.0, 1030.0), 0.0, 2.0).unwrap();
    let s = site::scene(&d);
    assert_eq!(s.origin, Vec2::new(1050.0, 1030.0));
    assert_eq!((s.radius, s.top), (50.0, 10.0));
    let [ground, shed] = s.solids.as_slice() else { panic!("{} solids", s.solids.len()) };
    assert_eq!((ground.item, ground.color), (None, site::GROUND_COLOR));
    assert!((area3(&ground.mesh) - 6000.0).abs() < 1e-3);
    assert_eq!((shed.item, shed.color), (Some(h), Kind::Building.color()));
    let z: Vec<f32> = shed.mesh.positions.iter().map(|p| p[2]).collect();
    assert!(z.iter().all(|z| *z == 2.0 || *z == 10.0), "base 2, height 8");
    assert!(shed.mesh.positions.iter().all(|p| p[0].abs() <= 10.0 && p[1].abs() <= 20.0), "measured from the site centre");
    // Without a plot, the items stand on a pad.
    let mut d = metres();
    site::place(&mut d, &spec("cnc-3x2"), Vec2::ZERO, 0.0, 0.0).unwrap();
    assert_eq!(site::scene(&d).solids.len(), 2);
}

#[test]
fn a_round_item_is_a_true_circle() {
    let mut d = metres();
    let tank = spec("tank-d10");
    assert_eq!((tank.round, tank.block_name().as_str()), (true, "MC_STORAGE_D10_C3"));
    let h = site::place(&mut d, &tank, Vec2::new(50.0, 20.0), 0.3, 0.0).unwrap();
    let i = site::item_of(&d, h, &d.model.get(h).unwrap().kind).unwrap();
    let (c, r) = i.round.unwrap();
    assert!(c.near(Vec2::new(50.0, 20.0), 1e-9) && (r - 5.0).abs() < 1e-9);
    assert!((i.area() - std::f64::consts::PI * 25.0).abs() < 1e-9);
    // The chords stay within a centimetre of the circle, and the halo is 3 m wider.
    assert!(i.footprint.len() > 16 && i.footprint.iter().all(|p| (p.dist(c) - 5.0).abs() < 0.011));
    assert!(i.halo.iter().all(|p| (p.dist(c) - 8.0).abs() < 0.011));
    assert_eq!(i.bounds().map(|(lo, hi)| ((lo.x * 100.0).round(), (hi.x * 100.0).round())), Some((4500.0, 5500.0)));
    // It is round after a file round trip too, and in feet.
    let mut ft = Drawing::new_imperial();
    ft.header.set_i64("INSUNITS", 2);
    let h = site::place(&mut ft, &ItemSpec { width: 110.0 * 0.3048, depth: 110.0 * 0.3048, ..tank.clone() }, Vec2::new(0.0, 0.0), 0.0, 0.0).unwrap();
    let i = site::item_of(&ft, h, &ft.model.get(h).unwrap().kind).unwrap();
    assert!((i.round.unwrap().1 - 55.0).abs() < 1e-9);
    // A reference stretched along one axis is no circle any more.
    d.modify_entity(i.handle, |_| {}).ok();
    let h2 = site::place(&mut d, &tank, Vec2::new(0.0, 0.0), 0.0, 0.0).unwrap();
    d.modify_entity(h2, |e| {
        if let bench_draft_doc::EntityKind::Insert(ins) = &mut e.kind {
            ins.scale.x = 2.0;
        }
    })
    .unwrap();
    let squashed = site::item_of(&d, h2, &d.model.get(h2).unwrap().kind).unwrap();
    assert!(squashed.round.is_none() && squashed.footprint.len() > 16);
    assert!(ItemSpec { depth: 4.0, ..tank }.check().is_err());
    // The preview outline of a round item is a ring of chords of its radius.
    let ghost = spec("tank-d3").footprint(1.0, Vec2::new(1.0, 1.0), 0.0);
    assert!(ghost.len() >= 32 && ghost.iter().all(|p| (p.dist(Vec2::new(1.0, 1.0)) - 1.5).abs() < 1e-9));
    assert_eq!(spec("tank-d3").half_extent(1.0, 0.7), Vec2::new(1.5, 1.5));
}

#[test]
fn properties_are_kept_on_the_item() {
    let mut d = metres();
    let mut tank = spec("tank-d10");
    tank.props = [("class", "IB"), ("walls", "double"), ("capacity-m3", "600")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let h = site::place(&mut d, &tank, Vec2::new(0.0, 0.0), 0.0, 0.0).unwrap();
    let i = site::item_of(&d, h, &d.model.get(h).unwrap().kind).unwrap();
    assert_eq!(i.props, tank.props);
    assert_eq!(site::props_text(&i.props), "capacity-m3=600;class=IB;walls=double");
    // What does not read as a property is left out.
    assert_eq!(site::parse_props(" Class = IB ;;junk; bad key=1;x=").len(), 1);
    assert!(site::parse_props("").is_empty());
    for (k, v) in [("Class", "IB"), ("", "x"), ("a b", "x"), ("k", ""), ("k", "a;b"), ("k", "a=b"), ("k", " pad"), ("k", &"x".repeat(81) as &str)] {
        let props = [(k.to_string(), v.to_string())].into_iter().collect();
        assert!(site::check_props(&props).is_err(), "{k:?}={v:?}");
    }
    let many = (0..21).map(|n| (format!("k{n}"), "v".to_string())).collect();
    assert!(site::check_props(&many).is_err());
    let long = (0..10).map(|n| (format!("key-number-{n}"), "v".repeat(30))).collect();
    assert!(site::check_props(&long).is_err());
}

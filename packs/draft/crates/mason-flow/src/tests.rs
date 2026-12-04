use bench_draft_geom::Vec2;
use serde_json::json;

use crate::search::{Arrange, Block, Rng, arrange, assign, assign_cost};
use crate::{Metric, Pairs, Study, csv_matrix, site_total, table_total};

fn places(list: &[(&str, f64, f64)]) -> Vec<(String, Vec2)> {
    list.iter().map(|(n, x, y)| (n.to_string(), Vec2::new(*x, *y))).collect()
}

#[test]
fn a_study_reads_strictly_and_writes_back() {
    let v = json!({ "unit": "trips/day", "flows": [{ "from": "Saw", "to": "Press", "value": 12 }, ["Press", "Paint", 4.5]] });
    let s = Study::from_json(&v).unwrap();
    assert_eq!((s.flows.len(), s.names()), (2, vec!["Saw".to_string(), "Press".into(), "Paint".into()]));
    assert_eq!(Study::from_text(&s.to_text()).unwrap(), s);
    assert!(Study::from_text(" ").unwrap().is_empty() && Study::default().to_text().is_empty());
    // A table gives the same flows as a list.
    let t = Study::from_json(&json!({ "flows": { "names": ["Saw", "Press", "Paint"], "values": [[0, 12, 0], [0, 0, 4.5], [0, 0, 0]] } })).unwrap();
    assert_eq!(t.flows, s.flows);
    assert_eq!(s.flow_matrix(&s.names()), vec![vec![0.0, 12.0, 0.0], vec![0.0, 0.0, 4.5], vec![0.0; 3]]);
    for bad in [
        json!({ "flows": [{ "from": "A", "to": "A", "value": 1 }] }),
        json!({ "flows": [{ "from": "A", "to": "B", "value": -1 }] }),
        json!({ "flows": [{ "from": "A", "to": "B" }] }),
        json!({ "flows": [["A", "B"]] }),
        json!({ "flows": [{ "from": "", "to": "B", "value": 1 }] }),
        json!({ "flows": { "names": ["A", "a"], "values": [[0, 1], [1, 0]] } }),
        json!({ "flows": { "names": ["A", "B"], "values": [[0, 1]] } }),
        json!({ "flow": [] }),
        json!({ "assignment": { "A": "L1" } }),
        json!([1]),
    ] {
        assert!(Study::from_json(&bad).is_err(), "{bad}");
    }
}

#[test]
fn totals_on_a_site() {
    let s = Study::from_json(&json!({ "flows": [["Saw", "Press", 2], ["press", "Paint", 3], ["Paint", "Store", 5]] })).unwrap();
    let at = places(&[("Saw", 0.0, 0.0), ("Press", 3.0, 4.0), ("Paint", 3.0, 10.0)]);
    let r = site_total(&s, &at, Metric::Rectilinear, Pairs::Flows);
    // 2 × 7 + 3 × 6; the store is not on the site.
    assert_eq!((r.total, r.missing.clone(), r.pairs.len()), (32.0, vec!["Store".to_string()], 2));
    assert_eq!((r.pairs[0].from.as_str(), r.pairs[0].cost()), ("press", 18.0));
    assert_eq!(site_total(&s, &at, Metric::Straight, Pairs::Flows).total, 2.0 * 5.0 + 3.0 * 6.0);
    // Every pair once, unweighted: 7 + 13 + 6.
    let all = site_total(&s, &at, Metric::Rectilinear, Pairs::All);
    assert_eq!((all.total, all.pairs.len(), all.missing.len()), (26.0, 3, 0));
}

#[test]
fn a_study_by_tables() {
    let mut s = Study::from_json(&json!({
        "flows": { "names": ["D1", "D2", "D3"], "values": [[0, 5, 2], [5, 0, 3], [2, 3, 0]] },
        "locations": { "names": ["L1", "L2", "L3"], "values": [[0, 10, 20], [10, 0, 15], [20, 15, 0]], "unit": "m" },
        "assignment": { "D1": "L1", "D2": "L2", "D3": "L3" },
    }))
    .unwrap();
    // Both directions count: 2 × (5 × 10 + 2 × 20 + 3 × 15).
    assert_eq!(table_total(&s).unwrap().total, 270.0);
    s.assign(&json!({ "d1": "l3", "D2": "L2", "D3": "L1" })).unwrap();
    assert_eq!(table_total(&s).unwrap().total, 2.0 * (5.0 * 15.0 + 2.0 * 20.0 + 3.0 * 10.0));
    assert_eq!(Study::from_text(&s.to_text()).unwrap(), s);
    // A thing without a location is left out and named.
    s.assign(&json!({ "D1": "L1", "D2": "L2" })).unwrap();
    let r = table_total(&s).unwrap();
    assert_eq!((r.total, r.missing), (100.0, vec!["D3".to_string()]));
    assert!(s.assign(&json!({ "D1": "L1", "D2": "L1" })).unwrap_err().contains("both at"));
    assert!(s.assign(&json!({ "D1": "L9" })).unwrap_err().contains("no location"));
    assert!(table_total(&Study::default()).is_err());
}

#[test]
fn tables_from_csv() {
    let m = csv_matrix("\u{feff}D,D01,D02,\"D,3\"\r\nD01,0,2,1\r\nD02,2,0,\r\n\"D,3\",1;4;0\r\n\r\n").unwrap();
    assert_eq!(
        (m.names.clone(), m.values.clone()),
        (vec!["D01".to_string(), "D02".into(), "D,3".into()], vec![vec![0.0, 2.0, 1.0], vec![2.0, 0.0, 0.0], vec![1.0, 4.0, 0.0]])
    );
    assert_eq!(m.flows().len(), 5);
    for bad in ["", "D,A,B\nA,0,1\n", "D,A,B\nA,0,1\nC,1,0\n", "D,A,B\nA,0,x\nB,1,0\n", "D,A,B\nA,0,-1\nB,1,0\n", "D,A,A\nA,0,1\nA,1,0\n"] {
        assert!(csv_matrix(bad).is_err(), "{bad:?}");
    }
}

#[allow(clippy::needless_range_loop)]
fn random_table(rng: &mut Rng, n: usize, symmetric: bool) -> Vec<Vec<f64>> {
    let mut m = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in 0..n {
            if i != j && (!symmetric || i < j) {
                m[i][j] = rng.below(10) as f64;
                if symmetric {
                    m[j][i] = m[i][j];
                }
            }
        }
    }
    m
}

/// The least cost over every assignment, by trying them all.
fn brute(flow: &[Vec<f64>], dist: &[Vec<f64>]) -> f64 {
    fn go(perm: &mut Vec<usize>, k: usize, flow: &[Vec<f64>], dist: &[Vec<f64>], best: &mut f64) {
        if k == perm.len() {
            *best = best.min(assign_cost(flow, dist, perm));
            return;
        }
        for i in k..perm.len() {
            perm.swap(k, i);
            go(perm, k + 1, flow, dist, best);
            perm.swap(k, i);
        }
    }
    let mut best = f64::INFINITY;
    go(&mut (0..flow.len()).collect(), 0, flow, dist, &mut best);
    best
}

#[test]
fn the_assignment_search_finds_the_best_of_small_studies() {
    let mut rng = Rng::new(7);
    for (n, symmetric) in [(5, true), (6, false), (8, false), (9, true), (9, false), (10, false)] {
        let (flow, dist) = (random_table(&mut rng, n, symmetric), random_table(&mut rng, n, symmetric));
        let found = assign(&flow, &dist, 20261115, 2000, 3);
        let best = &found[0];
        assert_eq!(best.cost, brute(&flow, &dist), "n = {n}, symmetric = {symmetric}");
        // A true assignment, costed as stated, the options in order.
        let mut seen = best.perm.clone();
        seen.sort_unstable();
        assert_eq!(seen, (0..n).collect::<Vec<_>>());
        assert_eq!(assign_cost(&flow, &dist, &best.perm), best.cost);
        assert!(found.windows(2).all(|w| w[0].cost <= w[1].cost && w[0].perm != w[1].perm));
        // The same seed, the same answer; no table, no answer.
        assert_eq!(assign(&flow, &dist, 20261115, 2000, 3), found);
    }
    assert!(assign(&[], &[], 1, 10, 1).is_empty());
    assert_eq!(assign(&[vec![0.0]], &[vec![0.0]], 1, 10, 1)[0].perm, vec![0]);
}

fn block(x: f64, y: f64, w: f64, d: f64) -> Block {
    Block { centre: Vec2::new(x, y), half: Vec2::new(w / 2.0, d / 2.0), fixed: false, turns: true }
}

fn overlap(a: &Block, b: &Block) -> bool {
    (a.centre.x - b.centre.x).abs() < a.half.x + b.half.x - 1e-9 && (a.centre.y - b.centre.y).abs() < a.half.y + b.half.y - 1e-9
}

#[test]
fn the_arrangement_search_draws_blocks_together_and_keeps_them_legal() {
    // Six 10 × 6 blocks scattered over a 200 × 200 plot; every pair weighs one.
    let start: Vec<Block> = [(20.0, 20.0), (180.0, 30.0), (40.0, 170.0), (160.0, 160.0), (100.0, 20.0), (30.0, 100.0)]
        .iter()
        .map(|(x, y)| block(*x, *y, 10.0, 6.0))
        .collect();
    let n = start.len();
    let weights: Vec<Vec<f64>> = (0..n).map(|i| (0..n).map(|j| if i < j { 1.0 } else { 0.0 }).collect()).collect();
    let plot = |_: usize, lo: Vec2, hi: Vec2| lo.x >= 0.0 && lo.y >= 0.0 && hi.x <= 200.0 && hi.y <= 200.0;
    let how = Arrange { seed: 42, iterations: 20_000, options: 3, step: 1.0, gap: 0.0, metric: Metric::Rectilinear };
    let before: f64 =
        (0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).map(|(i, j)| Metric::Rectilinear.distance(start[i].centre, start[j].centre)).sum();
    let found = arrange(&start, &weights, &plot, &how);
    assert!(!found.is_empty() && found.windows(2).all(|w| w[0].cost <= w[1].cost));
    let best = &found[0];
    // A tight cluster of six such blocks costs well under a tenth of the scatter.
    assert!(best.cost < before / 10.0, "{} from {before}", best.cost);
    let placed: Vec<Block> = best
        .places
        .iter()
        .zip(&start)
        .map(|((c, turned), b)| if *turned { Block { centre: *c, half: Vec2::new(b.half.y, b.half.x), ..*b } } else { Block { centre: *c, ..*b } })
        .collect();
    for (i, a) in placed.iter().enumerate() {
        assert!(plot(i, a.centre - a.half, a.centre + a.half), "{a:?}");
        assert!(placed.iter().skip(i + 1).all(|b| !overlap(a, b)), "{a:?}");
    }
    let cost: f64 =
        (0..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).map(|(i, j)| Metric::Rectilinear.distance(placed[i].centre, placed[j].centre)).sum();
    assert!((cost - best.cost).abs() < 1e-6);
    assert_eq!(arrange(&start, &weights, &plot, &how), found);

    // A gap is kept, and a fixed block stays.
    let mut pinned = start.clone();
    pinned[0].fixed = true;
    let spaced = arrange(&pinned, &weights, &plot, &Arrange { gap: 2.0, options: 1, ..how });
    let p: Vec<Block> = spaced[0]
        .places
        .iter()
        .zip(&pinned)
        .map(|((c, t), b)| if *t { Block { centre: *c, half: Vec2::new(b.half.y, b.half.x), ..*b } } else { Block { centre: *c, ..*b } })
        .collect();
    assert_eq!(p[0].centre, start[0].centre);
    for (i, a) in p.iter().enumerate() {
        for b in p.iter().skip(i + 1) {
            let (dx, dy) = ((a.centre.x - b.centre.x).abs() - a.half.x - b.half.x, (a.centre.y - b.centre.y).abs() - a.half.y - b.half.y);
            assert!(dx >= 2.0 - 1e-6 || dy >= 2.0 - 1e-6, "{a:?} {b:?}");
        }
    }
    // Nothing to move, or a step of nothing: no search.
    assert!(arrange(&[], &weights, &plot, &how).is_empty());
    assert!(arrange(&start, &weights, &plot, &Arrange { step: 0.0, ..how }).is_empty());
    let still: Vec<Block> = start.iter().map(|b| Block { fixed: true, ..*b }).collect();
    assert_eq!(arrange(&still, &weights, &plot, &how)[0].cost, before);
}

#[test]
fn random_numbers_are_the_same_everywhere() {
    let mut r = Rng::new(1);
    assert_eq!([r.word(), r.word()], [0x910A_2DEC_8902_5CC1, 0xBEEB_8DA1_658E_EC67]);
    let u = Rng::new(9).unit();
    assert!((0.0..1.0).contains(&u) && Rng::new(3).below(0) == 0);
}

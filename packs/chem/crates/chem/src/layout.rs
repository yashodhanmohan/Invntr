//! 2D coordinates for molecules that have none (SMILES input): ring systems as regular polygons
//! fused on shared bonds (spiro rings on a shared atom, bridged systems relaxed by springs),
//! chains grown outward in a zig-zag, substituents spread evenly around each atom, clashes
//! removed by flipping substituents across single bonds, and pieces set side by side.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::{PI, TAU};

use crate::{AtomId, BondId, BondOrder, Molecule, Point, dist, rings};

/// Two atoms closer than this (in bond lengths) count as a clash.
const CLASH: f64 = 0.55;

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale(a: Point, k: f64) -> Point {
    [a[0] * k, a[1] * k]
}

fn polar(angle: f64) -> Point {
    [angle.cos(), angle.sin()]
}

fn angle_of(from: Point, to: Point) -> f64 {
    (to[1] - from[1]).atan2(to[0] - from[0])
}

fn centroid(points: &[Point]) -> Point {
    if points.is_empty() {
        return [0.0, 0.0];
    }
    scale(points.iter().fold([0.0, 0.0], |s, p| add(s, *p)), 1.0 / points.len() as f64)
}

type Adj = BTreeMap<AtomId, Vec<(BondId, AtomId)>>;

struct Layout<'a> {
    m: &'a Molecule,
    adj: Adj,
    pos: BTreeMap<AtomId, Point>,
    ring_atoms: BTreeSet<AtomId>,
}

/// Give every atom a position. Existing positions are discarded.
pub fn layout(m: &mut Molecule) {
    let pos = {
        let mut l = Layout { m, adj: m.adjacency(), pos: BTreeMap::new(), ring_atoms: BTreeSet::new() };
        l.run();
        l.pos
    };
    for (id, p) in pos {
        if let Ok(a) = m.atom_mut(id)
            && p[0].is_finite()
            && p[1].is_finite()
        {
            a.pos = p;
        }
    }
}

impl Layout<'_> {
    fn neighbors(&self, a: AtomId) -> &[(BondId, AtomId)] {
        self.adj.get(&a).map(Vec::as_slice).unwrap_or_default()
    }

    fn run(&mut self) {
        let all_rings = rings(self.m);
        self.ring_atoms = all_rings.iter().flatten().copied().collect();
        let mut x_offset = 0.0;
        for part in self.m.components() {
            let part_set: BTreeSet<AtomId> = part.iter().copied().collect();
            let part_rings: Vec<Vec<AtomId>> = all_rings.iter().filter(|r| r.iter().all(|a| part_set.contains(a))).cloned().collect();
            self.component(&part, &part_rings);
            self.resolve_clashes(&part);
            // Set the piece to the right of the previous one, centred on y = 0.
            let pts: Vec<Point> = part.iter().filter_map(|a| self.pos.get(a).copied()).collect();
            let (lo_x, hi_x) = pts.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
            let (lo_y, hi_y) = pts.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p[1]), hi.max(p[1])));
            if pts.is_empty() {
                continue;
            }
            let shift = [x_offset - lo_x, -(lo_y + hi_y) / 2.0];
            for a in &part {
                if let Some(p) = self.pos.get_mut(a) {
                    *p = add(*p, shift);
                }
            }
            x_offset += (hi_x - lo_x) + 1.6;
        }
    }

    fn component(&mut self, part: &[AtomId], part_rings: &[Vec<AtomId>]) {
        // Ring systems first (largest first), then everything grows outward from placed atoms.
        let systems = ring_systems(part_rings);
        let mut seeded = false;
        for system in &systems {
            let anchor_done = system.iter().flatten().any(|a| self.pos.contains_key(a));
            if !anchor_done && seeded {
                // Placed when a chain reaches it (`grow`), so it attaches in the right direction.
                continue;
            }
            self.place_ring_system(system, None);
            seeded = true;
        }
        if !seeded {
            // No rings: start at a terminal atom of the longest chain, heading right.
            let start = longest_path_end(&self.adj, part);
            self.pos.insert(start, [0.0, 0.0]);
        }
        self.grow(part, &systems);
    }

    /// Place one ring system. `attach`: the atom it hangs from and the direction to grow in.
    fn place_ring_system(&mut self, system: &[Vec<AtomId>], attach: Option<(AtomId, Point, Point)>) {
        let mut placed_rings: Vec<usize> = Vec::new();
        let mut order: Vec<usize> = (0..system.len()).collect();
        // Start with a six-membered ring when there is one, else the largest.
        order.sort_by_key(|i| (system[*i].len() != 6, std::cmp::Reverse(system[*i].len())));
        let Some(&first) = order.first() else { return };
        let ring = &system[first];
        let n = ring.len();
        let r = 1.0 / (2.0 * (PI / n as f64).sin());
        match attach {
            Some((root, from, dir)) => {
                // The ring's root atom sits one bond from `from`; the ring opens away from it.
                let root_pos = add(from, dir);
                let centre = add(root_pos, scale(dir, r));
                let start = angle_of(centre, root_pos);
                let k = ring.iter().position(|a| *a == root).unwrap_or(0);
                for (i, a) in ring.iter().enumerate() {
                    let step = (i + n - k) % n;
                    self.pos.insert(*a, add(centre, scale(polar(start + TAU * step as f64 / n as f64), r)));
                }
            }
            None => {
                // Flat bottom edge for even rings, a vertex at the top for odd ones.
                let start = if n.is_multiple_of(2) { -PI / 2.0 + PI / n as f64 } else { PI / 2.0 };
                for (i, a) in ring.iter().enumerate() {
                    self.pos.insert(*a, scale(polar(start + TAU * i as f64 / n as f64), r));
                }
            }
        }
        placed_rings.push(first);
        // Then rings that share atoms with placed ones, most shared first.
        while placed_rings.len() < system.len() {
            let mut best: Option<(usize, usize)> = None;
            for (i, ring) in system.iter().enumerate() {
                if placed_rings.contains(&i) {
                    continue;
                }
                let shared = ring.iter().filter(|a| self.pos.contains_key(a)).count();
                if shared > 0 && best.is_none_or(|(_, s)| shared > s) {
                    best = Some((i, shared));
                }
            }
            let Some((i, shared)) = best else { break };
            let ring = system[i].clone();
            if shared == 2 && self.fuse(&ring) {
            } else if shared == 1 {
                self.spiro(&ring);
            } else {
                self.bridge(&ring);
            }
            placed_rings.push(i);
        }
    }

    /// Place a ring sharing one bond (two adjacent placed atoms) with the system.
    fn fuse(&mut self, ring: &[AtomId]) -> bool {
        let n = ring.len();
        let Some(k) = (0..n).find(|i| self.pos.contains_key(&ring[*i]) && self.pos.contains_key(&ring[(i + 1) % n])) else { return false };
        // Walk the ring from the shared bond: a, b, then the unplaced atoms.
        let cycle: Vec<AtomId> = (0..n).map(|i| ring[(k + i) % n]).collect();
        let (Some(&pa), Some(&pb)) = (self.pos.get(&cycle[0]), self.pos.get(&cycle[1])) else { return false };
        let r = 1.0 / (2.0 * (PI / n as f64).sin());
        let apothem = r * (PI / n as f64).cos();
        let mid = scale(add(pa, pb), 0.5);
        let d = sub(pb, pa);
        let len = d[0].hypot(d[1]).max(1e-9);
        let normal = [-d[1] / len, d[0] / len];
        // The new ring goes on the side away from what is already placed.
        let placed: Vec<Point> = self.pos.values().copied().collect();
        let c = centroid(&placed);
        let side = if (c[0] - mid[0]) * normal[0] + (c[1] - mid[1]) * normal[1] > 0.0 { -1.0 } else { 1.0 };
        let centre = add(mid, scale(normal, side * apothem * len));
        let rr = r * len;
        let ta = angle_of(centre, pa);
        let tb = angle_of(centre, pb);
        let mut step = tb - ta;
        while step > PI {
            step -= TAU;
        }
        while step < -PI {
            step += TAU;
        }
        // From b onward continue in the same rotational sense.
        for (i, a) in cycle.iter().enumerate().skip(2) {
            if !self.pos.contains_key(a) {
                self.pos.insert(*a, add(centre, scale(polar(ta + step * i as f64), rr)));
            }
        }
        true
    }

    /// Place a ring sharing exactly one atom (spiro) on that atom's open side.
    fn spiro(&mut self, ring: &[AtomId]) {
        let n = ring.len();
        let Some(k) = ring.iter().position(|a| self.pos.contains_key(a)) else { return };
        let root = ring[k];
        let Some(&p) = self.pos.get(&root) else { return };
        let dir = self.open_direction(root);
        let r = 1.0 / (2.0 * (PI / n as f64).sin());
        let centre = add(p, scale(dir, r));
        let start = angle_of(centre, p);
        for i in 1..n {
            let a = ring[(k + i) % n];
            self.pos.entry(a).or_insert_with(|| add(centre, scale(polar(start + TAU * i as f64 / n as f64), r)));
        }
    }

    /// A ring sharing more than one bond (bridged): put its new atoms on an arc between the
    /// placed ends, then relax the system with springs.
    fn bridge(&mut self, ring: &[AtomId]) {
        let n = ring.len();
        let placed: Vec<usize> = (0..n).filter(|i| self.pos.contains_key(&ring[*i])).collect();
        let free: Vec<usize> = (0..n).filter(|i| !self.pos.contains_key(&ring[*i])).collect();
        if free.is_empty() {
            return;
        }
        // The run of free atoms between two placed ones.
        let start = free.iter().copied().find(|i| placed.contains(&((i + n - 1) % n))).unwrap_or(free[0]);
        let before = ring[(start + n - 1) % n];
        let mut run = Vec::new();
        let mut i = start;
        while !self.pos.contains_key(&ring[i % n]) && run.len() < n {
            run.push(ring[i % n]);
            i += 1;
        }
        let after = ring[i % n];
        let (Some(&pa), Some(&pb)) = (self.pos.get(&before), self.pos.get(&after)) else { return };
        let all: Vec<Point> = self.pos.values().copied().collect();
        let c = centroid(&all);
        let mid = scale(add(pa, pb), 0.5);
        let out = sub(mid, c);
        let len = out[0].hypot(out[1]).max(1e-6);
        let bulge = scale(out, 0.9 / len);
        for (j, a) in run.iter().enumerate() {
            let t = (j + 1) as f64 / (run.len() + 1) as f64;
            let p = add(add(pa, scale(sub(pb, pa), t)), scale(bulge, (PI * t).sin() * (run.len() as f64 * 0.5 + 0.5)));
            self.pos.insert(*a, p);
        }
        let system: Vec<AtomId> = self.pos.keys().copied().collect();
        self.relax(&system, 300);
    }

    /// The direction (unit) with the most room around a placed atom.
    fn open_direction(&self, a: AtomId) -> Point {
        let Some(&p) = self.pos.get(&a) else { return [1.0, 0.0] };
        let mut angles: Vec<f64> = self.neighbors(a).iter().filter_map(|(_, n)| self.pos.get(n)).map(|q| angle_of(p, *q)).collect();
        match angles.len() {
            0 => [1.0, 0.0],
            1 => polar(angles[0] + PI),
            _ => {
                angles.sort_by(f64::total_cmp);
                let mut best = (0.0, angles[0]);
                for (i, a) in angles.iter().enumerate() {
                    let next = angles.get(i + 1).copied().unwrap_or(angles[0] + TAU);
                    if next - a > best.0 {
                        best = (next - a, a + (next - a) / 2.0);
                    }
                }
                polar(best.1)
            }
        }
    }

    /// Breadth-first from placed atoms: give each placed atom's unplaced neighbours directions
    /// spread around it, placing whole ring systems when a chain reaches one.
    fn grow(&mut self, part: &[AtomId], systems: &[Vec<Vec<AtomId>>]) {
        let system_of: BTreeMap<AtomId, usize> = systems.iter().enumerate().flat_map(|(i, s)| s.iter().flatten().map(move |a| (*a, i))).collect();
        // Turn sense of the last bond at each chain atom, for zig-zags.
        let mut turn: BTreeMap<AtomId, f64> = BTreeMap::new();
        let mut queue: VecDeque<AtomId> = part.iter().copied().filter(|a| self.pos.contains_key(a)).collect();
        let mut guard = 0usize;
        while let Some(a) = queue.pop_front() {
            guard += 1;
            if guard > part.len() * 4 + 16 {
                break;
            }
            let Some(&p) = self.pos.get(&a) else { continue };
            let fresh: Vec<(BondId, AtomId)> = self.neighbors(a).iter().copied().filter(|(_, n)| !self.pos.contains_key(n)).collect();
            if fresh.is_empty() {
                continue;
            }
            let placed: Vec<AtomId> = self.neighbors(a).iter().map(|(_, n)| *n).filter(|n| self.pos.contains_key(n)).collect();
            let dirs = self.spread(a, p, &placed, fresh.len(), &mut turn);
            // Heavier substituents take the middle directions.
            let mut fresh = fresh;
            fresh.sort_by_key(|(_, n)| std::cmp::Reverse(self.branch_size(*n, a)));
            let order = middle_out(fresh.len());
            for (k, (_, n)) in fresh.iter().enumerate() {
                let dir = dirs.get(order.get(k).copied().unwrap_or(k)).copied().unwrap_or([1.0, 0.0]);
                match system_of.get(n) {
                    Some(si) if !self.pos.contains_key(n) => {
                        if let Some(system) = systems.get(*si) {
                            // Hang the whole ring system from `n`, rotated so `n` points back at `a`.
                            let mut sys = system.clone();
                            // Put the ring containing n first.
                            if let Some(i) = sys.iter().position(|r| r.contains(n)) {
                                sys.swap(0, i);
                            }
                            self.place_ring_system_from(&sys, *n, p, dir);
                            for r in &sys {
                                queue.extend(r.iter().copied());
                            }
                        }
                    }
                    _ => {
                        self.pos.insert(*n, add(p, dir));
                        queue.push_back(*n);
                    }
                }
            }
        }
        // Anything unreachable (should not happen) goes near the origin rather than nowhere.
        for a in part {
            self.pos.entry(*a).or_insert([0.0, 0.0]);
        }
    }

    fn place_ring_system_from(&mut self, system: &[Vec<AtomId>], root: AtomId, from: Point, dir: Point) {
        // `place_ring_system` takes its first ring as given when attaching.
        let mut sys = system.to_vec();
        if let Some(i) = sys.iter().position(|r| r.contains(&root)) {
            let ring = sys.remove(i);
            sys.insert(0, ring);
        }
        // Keep the first ring first: sort inside place_ring_system prefers 6-rings, so attach
        // through a one-ring call, then the rest.
        let Some(first) = sys.first().cloned() else { return };
        self.place_ring_system(&[first], Some((root, from, dir)));
        if sys.len() > 1 {
            let rest = sys.clone();
            // All rings: the placed one is skipped because its atoms are already placed.
            let mut placed_rings = vec![0usize];
            while placed_rings.len() < rest.len() {
                let mut best: Option<(usize, usize)> = None;
                for (i, ring) in rest.iter().enumerate() {
                    if placed_rings.contains(&i) {
                        continue;
                    }
                    let shared = ring.iter().filter(|a| self.pos.contains_key(a)).count();
                    if shared > 0 && best.is_none_or(|(_, s)| shared > s) {
                        best = Some((i, shared));
                    }
                }
                let Some((i, shared)) = best else { break };
                let ring = rest[i].clone();
                if shared == 2 && self.fuse(&ring) {
                } else if shared == 1 {
                    self.spiro(&ring);
                } else {
                    self.bridge(&ring);
                }
                placed_rings.push(i);
            }
        }
    }

    /// Atoms reachable from `n` without passing through `parent`, capped (for ordering only).
    fn branch_size(&self, n: AtomId, parent: AtomId) -> usize {
        let mut seen = BTreeSet::from([parent, n]);
        let mut stack = vec![n];
        while let Some(a) = stack.pop() {
            for (_, x) in self.neighbors(a) {
                if seen.len() > 200 {
                    return seen.len();
                }
                if seen.insert(*x) {
                    stack.push(*x);
                }
            }
        }
        seen.len() - 1
    }

    /// Directions for `k` new bonds at atom `a` (at `p`) whose placed neighbours are `placed`.
    fn spread(&self, a: AtomId, p: Point, placed: &[AtomId], k: usize, turn: &mut BTreeMap<AtomId, f64>) -> Vec<Point> {
        let linear = self.is_linear(a);
        let angles: Vec<f64> = placed.iter().filter_map(|n| self.pos.get(n)).map(|q| angle_of(p, *q)).collect();
        match angles.as_slice() {
            [] => {
                // A lone start atom: first bond heads right and slightly up (zig-zag start).
                let total = k;
                (0..total).map(|i| polar(PI / 6.0 + TAU * i as f64 / total.max(1) as f64)).collect()
            }
            [base] => {
                let back = *base;
                if linear && k == 1 {
                    return vec![polar(back + PI)];
                }
                if k == 1 {
                    // Zig-zag: turn opposite to the turn made at the previous atom.
                    let prev = placed.first().and_then(|n| turn.get(n)).copied().unwrap_or(-1.0);
                    let sense = -prev;
                    let ring_root = self.ring_atoms.contains(&a);
                    let ang = if ring_root { back + PI } else { back + PI - sense * PI / 3.0 };
                    turn.insert(a, sense);
                    return vec![polar(ang)];
                }
                // Several substituents: spread over the far side.
                let total = k + 1;
                (1..total).map(|i| polar(back + TAU * i as f64 / total as f64)).collect()
            }
            _ => {
                // Fill the widest gap evenly.
                let mut sorted = angles.clone();
                sorted.sort_by(f64::total_cmp);
                let mut best = (0.0, sorted[0]);
                for (i, s) in sorted.iter().enumerate() {
                    let next = sorted.get(i + 1).copied().unwrap_or(sorted[0] + TAU);
                    if next - s > best.0 {
                        best = (next - s, *s);
                    }
                }
                (1..=k).map(|i| polar(best.1 + best.0 * i as f64 / (k + 1) as f64)).collect()
            }
        }
    }

    /// sp atoms (a triple bond, or two double bonds) are drawn straight through.
    fn is_linear(&self, a: AtomId) -> bool {
        let orders: Vec<BondOrder> = self.neighbors(a).iter().filter_map(|(b, _)| self.m.bond(*b).ok()).map(|b| b.order).collect();
        orders.contains(&BondOrder::Triple) || orders.iter().filter(|o| **o == BondOrder::Double).count() == 2
    }

    /// Spring relaxation of a set of atoms: bonds pull to length 1, non-bonded atoms push apart.
    fn relax(&mut self, atoms: &[AtomId], iterations: usize) {
        let set: BTreeSet<AtomId> = atoms.iter().copied().collect();
        for _ in 0..iterations {
            let mut force: BTreeMap<AtomId, Point> = BTreeMap::new();
            for a in atoms {
                let Some(&pa) = self.pos.get(a) else { continue };
                for b in atoms {
                    if a >= b {
                        continue;
                    }
                    let Some(&pb) = self.pos.get(b) else { continue };
                    let d = sub(pb, pa);
                    let l = d[0].hypot(d[1]).max(1e-6);
                    let bonded = self.m.bond_between(*a, *b).is_some();
                    let f = if bonded {
                        (l - 1.0) * 0.5
                    } else if l < 1.7 {
                        -(1.7 - l) * 0.3
                    } else {
                        0.0
                    };
                    let v = scale(d, f / l);
                    let fa = force.entry(*a).or_insert([0.0, 0.0]);
                    *fa = add(*fa, v);
                    let fb = force.entry(*b).or_insert([0.0, 0.0]);
                    *fb = sub(*fb, v);
                }
            }
            for (a, f) in force {
                if set.contains(&a)
                    && let Some(p) = self.pos.get_mut(&a)
                {
                    *p = add(*p, scale(f, 0.5));
                }
            }
        }
    }

    fn clashes(&self, part: &[AtomId]) -> Vec<(AtomId, AtomId)> {
        let mut out = Vec::new();
        for (i, a) in part.iter().enumerate() {
            let Some(&pa) = self.pos.get(a) else { continue };
            for b in part.iter().skip(i + 1) {
                if let Some(&pb) = self.pos.get(b)
                    && dist(pa, pb) < CLASH
                {
                    out.push((*a, *b));
                }
            }
        }
        out
    }

    /// Atoms on `n`'s side of the single bond a–n.
    fn side(&self, a: AtomId, n: AtomId) -> Option<Vec<AtomId>> {
        let mut seen = BTreeSet::from([n]);
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            for (_, y) in self.neighbors(x) {
                if *y == a && x == n {
                    continue;
                }
                if *y == a {
                    // Reached `a` another way: the bond is in a ring.
                    return None;
                }
                if seen.insert(*y) {
                    stack.push(*y);
                }
            }
        }
        Some(seen.into_iter().collect())
    }

    /// Flip substituents across acyclic bonds while that reduces the number of clashes.
    fn resolve_clashes(&mut self, part: &[AtomId]) {
        if part.len() > 600 {
            return;
        }
        let acyclic: Vec<(AtomId, AtomId)> = self
            .m
            .bonds()
            .filter(|(_, b)| part.contains(&b.a) && !(self.ring_atoms.contains(&b.a) && self.ring_atoms.contains(&b.b)))
            .map(|(_, b)| (b.a, b.b))
            .collect();
        for _ in 0..30 {
            let now = self.clashes(part).len();
            if now == 0 {
                return;
            }
            let mut improved = false;
            for (a, n) in &acyclic {
                for (pivot, root) in [(*a, *n), (*n, *a)] {
                    let Some(side) = self.side(pivot, root) else { continue };
                    if side.len() * 2 > part.len() + 2 {
                        continue;
                    }
                    let (Some(&pp), Some(&pr)) = (self.pos.get(&pivot), self.pos.get(&root)) else { continue };
                    let saved: Vec<(AtomId, Point)> = side.iter().filter_map(|x| self.pos.get(x).map(|p| (*x, *p))).collect();
                    // Mirror the side across the bond's line.
                    let d = sub(pr, pp);
                    let l2 = (d[0] * d[0] + d[1] * d[1]).max(1e-12);
                    for (x, p) in &saved {
                        let v = sub(*p, pp);
                        let t = (v[0] * d[0] + v[1] * d[1]) / l2;
                        let foot = add(pp, scale(d, t));
                        let m = sub(scale(foot, 2.0), *p);
                        self.pos.insert(*x, m);
                    }
                    if self.clashes(part).len() < now {
                        improved = true;
                        break;
                    }
                    for (x, p) in saved {
                        self.pos.insert(x, p);
                    }
                }
                if improved {
                    break;
                }
            }
            if !improved {
                // Last resort: springs over the clashing region.
                let atoms: Vec<AtomId> = part.to_vec();
                self.relax(&atoms, 120);
                return;
            }
        }
    }
}

/// Indices that put the middle directions first: for 3 → [1, 0, 2].
fn middle_out(k: usize) -> Vec<usize> {
    let mut v: Vec<usize> = (0..k).collect();
    let mid = (k as f64 - 1.0) / 2.0;
    v.sort_by(|a, b| (*a as f64 - mid).abs().total_cmp(&(*b as f64 - mid).abs()));
    v
}

/// Rings grouped into systems (rings sharing at least one atom), largest system first.
fn ring_systems(rings: &[Vec<AtomId>]) -> Vec<Vec<Vec<AtomId>>> {
    let mut systems: Vec<Vec<Vec<AtomId>>> = Vec::new();
    for ring in rings {
        let touching: Vec<usize> = systems.iter().enumerate().filter(|(_, s)| s.iter().flatten().any(|a| ring.contains(a))).map(|(i, _)| i).collect();
        let mut merged = vec![ring.clone()];
        for i in touching.iter().rev() {
            merged.extend(systems.remove(*i));
        }
        systems.push(merged);
    }
    systems.sort_by_key(|s| std::cmp::Reverse(s.iter().map(Vec::len).sum::<usize>()));
    systems
}

/// One end of the longest path (two breadth-first sweeps), as a chain's starting atom.
fn longest_path_end(adj: &Adj, part: &[AtomId]) -> AtomId {
    let far = |from: AtomId| -> AtomId {
        let mut seen = BTreeSet::from([from]);
        let mut queue = VecDeque::from([from]);
        let mut last = from;
        while let Some(a) = queue.pop_front() {
            last = a;
            for (_, n) in adj.get(&a).map(Vec::as_slice).unwrap_or_default() {
                if seen.insert(*n) {
                    queue.push_back(*n);
                }
            }
        }
        last
    };
    let first = part.first().copied().unwrap_or(AtomId(0));
    far(far(first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_smiles;

    fn laid_out(smiles: &str) -> Molecule {
        let mut m = parse_smiles(smiles).unwrap().molecule;
        layout(&mut m);
        m
    }

    /// Bonds near unit length, no two atoms on top of each other.
    fn sane(m: &Molecule, name: &str) {
        for (_, b) in m.bonds() {
            let l = dist(m.atom(b.a).unwrap().pos, m.atom(b.b).unwrap().pos);
            assert!((0.6..=1.45).contains(&l), "{name}: bond length {l}");
        }
        let atoms: Vec<_> = m.atoms().collect();
        for (i, (ia, a)) in atoms.iter().enumerate() {
            for (ib, b) in atoms.iter().skip(i + 1) {
                assert!(dist(a.pos, b.pos) >= 0.5, "{name}: atoms {} and {} overlap", ia.0, ib.0);
            }
        }
    }

    #[test]
    fn drug_like_molecules_lay_out_cleanly() {
        for (name, s) in [
            ("ethanol", "CCO"),
            ("hexane", "CCCCCC"),
            ("aspirin", "CC(=O)Oc1ccccc1C(=O)O"),
            ("caffeine", "Cn1cnc2c1c(=O)n(C)c(=O)n2C"),
            ("ibuprofen", "CC(C)Cc1ccc(cc1)C(C)C(=O)O"),
            ("naphthalene", "c1ccc2ccccc2c1"),
            ("anthracene", "c1ccc2cc3ccccc3cc2c1"),
            ("biphenyl", "c1ccc(cc1)-c1ccccc1"),
            ("cyclohexane", "C1CCCCC1"),
            ("spiro", "C1CCC2(CC1)CCCC2"),
            ("tert-butyl", "CC(C)(C)O"),
            ("acetonitrile", "CC#N"),
            ("paracetamol", "CC(=O)Nc1ccc(O)cc1"),
            ("salt", "[Na+].[Cl-]"),
            ("nicotine", "CN1CCCC1c1cccnc1"),
        ] {
            sane(&laid_out(s), name);
        }
    }

    #[test]
    fn bridged_rings_get_positions() {
        // norbornane: no exact template, but every atom placed and bonds sensible
        let m = laid_out("C1CC2CCC1C2");
        for (_, a) in m.atoms() {
            assert!(a.pos[0].is_finite() && a.pos[1].is_finite());
        }
        for (_, b) in m.bonds() {
            let l = dist(m.atom(b.a).unwrap().pos, m.atom(b.b).unwrap().pos);
            assert!((0.5..=1.8).contains(&l), "bond length {l}");
        }
    }

    #[test]
    fn rings_are_regular_and_triple_bonds_straight() {
        let m = laid_out("c1ccccc1");
        let c = centroid(&m.atoms().map(|(_, a)| a.pos).collect::<Vec<_>>());
        for (_, a) in m.atoms() {
            assert!((dist(a.pos, c) - 1.0).abs() < 1e-6);
        }
        let m = laid_out("CC#CC");
        let p: Vec<Point> = m.atoms().map(|(_, a)| a.pos).collect();
        let ang = |a: Point, b: Point, c: Point| {
            let (u, v) = (sub(a, b), sub(c, b));
            ((u[0] * v[0] + u[1] * v[1]) / (u[0].hypot(u[1]) * v[0].hypot(v[1]))).acos().to_degrees()
        };
        assert!((ang(p[0], p[1], p[2]) - 180.0).abs() < 1.0);
        assert!((ang(p[1], p[2], p[3]) - 180.0).abs() < 1.0);
    }
}

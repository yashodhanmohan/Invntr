//! Seeded searches for a cheaper layout.
//!
//! Both are heuristics: they return good layouts, not proven best ones. The same seed and inputs
//! give the same result on every machine: the searches use only exact arithmetic (no `exp`, no
//! `ln`) and their own random numbers.

use bench_draft_geom::Vec2;

use crate::Metric;

/// The most work one search does, in cost evaluations of one pair.
const MAX_WORK: usize = 2_000_000_000;

/// Random numbers from a seed (SplitMix64): the same on every machine.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn word(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A whole number below `n` (0 when `n` is 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.word() % n as u64) as usize }
    }

    /// A number from 0 up to, not including, 1.
    pub fn unit(&mut self) -> f64 {
        (self.word() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn cell(m: &[Vec<f64>], i: usize, j: usize) -> f64 {
    m.get(i).and_then(|row| row.get(j)).copied().unwrap_or(0.0)
}

// ---------- assignment to fixed locations ----------

/// One assignment: thing `i` is at location `perm[i]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Assigned {
    pub perm: Vec<usize>,
    pub cost: f64,
}

/// The cost of an assignment: the sum over every ordered pair of flow times distance.
pub fn assign_cost(flow: &[Vec<f64>], dist: &[Vec<f64>], perm: &[usize]) -> f64 {
    let mut total = 0.0;
    for (i, pi) in perm.iter().enumerate() {
        for (j, pj) in perm.iter().enumerate() {
            total += cell(flow, i, j) * cell(dist, *pi, *pj);
        }
    }
    total
}

/// The tables of one assignment search, and the assignment it is at.
struct Swapper<'a> {
    flow: &'a [Vec<f64>],
    dist: &'a [Vec<f64>],
    perm: Vec<usize>,
}

impl Swapper<'_> {
    fn at(&self, i: usize) -> usize {
        self.perm.get(i).copied().unwrap_or(0)
    }

    /// What swapping the locations of things `r` and `s` adds to the cost.
    fn delta(&self, r: usize, s: usize) -> f64 {
        let (a, b) = (self.flow, self.dist);
        let (pr, ps) = (self.at(r), self.at(s));
        let mut d = cell(a, r, r) * (cell(b, ps, ps) - cell(b, pr, pr))
            + cell(a, r, s) * (cell(b, ps, pr) - cell(b, pr, ps))
            + cell(a, s, r) * (cell(b, pr, ps) - cell(b, ps, pr))
            + cell(a, s, s) * (cell(b, pr, pr) - cell(b, ps, ps));
        for k in (0..self.perm.len()).filter(|k| *k != r && *k != s) {
            let pk = self.at(k);
            d += cell(a, k, r) * (cell(b, pk, ps) - cell(b, pk, pr))
                + cell(a, k, s) * (cell(b, pk, pr) - cell(b, pk, ps))
                + cell(a, r, k) * (cell(b, ps, pk) - cell(b, pr, pk))
                + cell(a, s, k) * (cell(b, pr, pk) - cell(b, ps, pk));
        }
        d
    }

    /// The new value of the swap `u`,`v` after the swap `r`,`s` was made, from its old value
    /// `old`, when the two swaps share no thing (Taillard's update).
    fn updated(&self, old: f64, (r, s): (usize, usize), (u, v): (usize, usize)) -> f64 {
        let (a, b) = (self.flow, self.dist);
        let (pr, ps, pu, pv) = (self.at(r), self.at(s), self.at(u), self.at(v));
        old + (cell(a, r, u) - cell(a, r, v) + cell(a, s, v) - cell(a, s, u))
            * (cell(b, ps, pu) - cell(b, ps, pv) + cell(b, pr, pv) - cell(b, pr, pu))
            + (cell(a, u, r) - cell(a, v, r) + cell(a, v, s) - cell(a, u, s))
                * (cell(b, pu, ps) - cell(b, pv, ps) + cell(b, pv, pr) - cell(b, pu, pr))
    }
}

/// Up to this many things, every assignment is tried: the answer is the best there is.
const EXACT: usize = 8;

/// The `keep` cheapest assignments of a small study, by trying them all (Heap's order).
fn every_assignment(flow: &[Vec<f64>], dist: &[Vec<f64>], keep: usize) -> Vec<Assigned> {
    let n = flow.len();
    let mut perm: Vec<usize> = (0..n).collect();
    let mut found: Vec<Assigned> = Vec::new();
    let note = |perm: &[usize], found: &mut Vec<Assigned>| {
        let cost = assign_cost(flow, dist, perm);
        if found.len() < keep || found.last().is_some_and(|w| cost < w.cost) {
            let at = found.partition_point(|f| f.cost <= cost);
            found.insert(at, Assigned { perm: perm.to_vec(), cost });
            found.truncate(keep);
        }
    };
    note(&perm, &mut found);
    let mut count = vec![0usize; n];
    let mut i = 0;
    while i < n {
        let c = count.get(i).copied().unwrap_or(0);
        if c < i {
            perm.swap(if i % 2 == 0 { 0 } else { c }, i);
            note(&perm, &mut found);
            if let Some(slot) = count.get_mut(i) {
                *slot += 1;
            }
            i = 0;
        } else {
            if let Some(slot) = count.get_mut(i) {
                *slot = 0;
            }
            i += 1;
        }
    }
    found
}

/// One run of robust tabu search from a random assignment.
fn tabu_run(flow: &[Vec<f64>], dist: &[Vec<f64>], rng: &mut Rng, iterations: usize) -> Assigned {
    let n = flow.len();
    let mut perm: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        perm.swap(i, rng.below(i + 1));
    }
    let mut sw = Swapper { flow, dist, perm };
    let mut cost = assign_cost(flow, dist, &sw.perm);
    let mut best = Assigned { perm: sw.perm.clone(), cost };
    // The swaps of every pair, and until when each thing may not go back to each location.
    let mut delta = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in i + 1..n {
            if let Some(c) = delta.get_mut(i).and_then(|row| row.get_mut(j)) {
                *c = sw.delta(i, j);
            }
        }
    }
    let mut tabu = vec![vec![0usize; n]; n];
    let (tenure_min, tenure_span) = ((n * 9 / 10).max(1), (n / 5).max(1));
    for it in 1..=iterations {
        let mut pick: Option<(usize, usize, f64)> = None;
        for i in 0..n {
            for j in i + 1..n {
                let d = cell(&delta, i, j);
                let barred = tabu.get(i).and_then(|t| t.get(sw.at(j))).copied().unwrap_or(0) >= it
                    && tabu.get(j).and_then(|t| t.get(sw.at(i))).copied().unwrap_or(0) >= it;
                if (!barred || cost + d < best.cost) && pick.is_none_or(|(.., best_d)| d < best_d) {
                    pick = Some((i, j, d));
                }
            }
        }
        let Some((r, s, d)) = pick else { break };
        for (thing, was) in [(r, sw.at(r)), (s, sw.at(s))] {
            if let Some(t) = tabu.get_mut(thing).and_then(|t| t.get_mut(was)) {
                *t = it + tenure_min + rng.below(tenure_span);
            }
        }
        sw.perm.swap(r, s);
        cost += d;
        if cost < best.cost {
            best = Assigned { perm: sw.perm.clone(), cost };
        }
        for u in 0..n {
            for v in u + 1..n {
                let shares = u == r || u == s || v == r || v == s;
                let new = if shares { sw.delta(u, v) } else { sw.updated(cell(&delta, u, v), (r, s), (u, v)) };
                if let Some(c) = delta.get_mut(u).and_then(|row| row.get_mut(v)) {
                    *c = new;
                }
            }
        }
    }
    // The running cost gathers rounding; the best is costed afresh.
    best.cost = assign_cost(flow, dist, &best.perm);
    best
}

/// Search for assignments of `n` things to `n` locations that make the sum of flow times distance
/// small. `flow` and `dist` are `n` × `n`. Returns up to `options` different assignments, the
/// cheapest first, from that many runs of `iterations` swaps each (the runs are cut short on very
/// large tables). The same `seed` gives the same result. A study of eight things or fewer is not
/// searched: every assignment is tried, so its first answer is the best there is.
pub fn assign(flow: &[Vec<f64>], dist: &[Vec<f64>], seed: u64, iterations: usize, options: usize) -> Vec<Assigned> {
    let n = flow.len();
    if n == 0 || dist.len() != n {
        return Vec::new();
    }
    if n == 1 {
        return vec![Assigned { perm: vec![0], cost: assign_cost(flow, dist, &[0]) }];
    }
    let runs = options.clamp(1, 50);
    if n <= EXACT {
        return every_assignment(flow, dist, runs);
    }
    let iterations = iterations.min(MAX_WORK / runs / (n * n).max(1)).max(1);
    let mut rng = Rng::new(seed);
    let mut found: Vec<Assigned> = Vec::new();
    for _ in 0..runs {
        let a = tabu_run(flow, dist, &mut rng, iterations);
        if !found.iter().any(|f| f.perm == a.perm) {
            found.push(a);
        }
    }
    found.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    found
}

// ---------- moving rectangles about a plot ----------

/// One thing to arrange: an axis-aligned rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub centre: Vec2,
    /// Half its width and half its depth.
    pub half: Vec2,
    /// It stays where it is.
    pub fixed: bool,
    /// It may be turned a quarter turn.
    pub turns: bool,
}

impl Block {
    fn turned(self) -> Block {
        Block { half: Vec2::new(self.half.y, self.half.x), ..self }
    }
}

/// One arrangement: each block's centre, and whether it was turned a quarter turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Arranged {
    pub places: Vec<(Vec2, bool)>,
    pub cost: f64,
}

/// How to arrange.
#[derive(Clone, Copy, Debug)]
pub struct Arrange {
    pub seed: u64,
    /// Moves tried per run.
    pub iterations: usize,
    /// Runs; each gives one arrangement.
    pub options: usize,
    /// The length of the smallest move.
    pub step: f64,
    /// The least gap between two blocks; 0 lets them touch.
    pub gap: f64,
    pub metric: Metric,
}

/// The state of one arrangement run.
struct Floor<'a> {
    blocks: Vec<Block>,
    turned: Vec<bool>,
    weights: &'a [Vec<f64>],
    inside: &'a dyn Fn(usize, Vec2, Vec2) -> bool,
    gap: f64,
    metric: Metric,
}

impl Floor<'_> {
    fn weight(&self, i: usize, j: usize) -> f64 {
        cell(self.weights, i, j) + cell(self.weights, j, i)
    }

    /// The cost of everything block `i` at `centre` moves to and from, leaving out block `skip`.
    fn cost_of(&self, i: usize, centre: Vec2, skip: Option<usize>) -> f64 {
        self.blocks
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i && Some(*j) != skip)
            .map(|(j, b)| self.weight(i, j) * self.metric.distance(centre, b.centre))
            .sum()
    }

    fn total(&self) -> f64 {
        let mut total = 0.0;
        for (i, a) in self.blocks.iter().enumerate() {
            for (j, b) in self.blocks.iter().enumerate().skip(i + 1) {
                total += self.weight(i, j) * self.metric.distance(a.centre, b.centre);
            }
        }
        total
    }

    fn apart(&self, a: &Block, b: &Block) -> bool {
        let slack = 1e-9 * (a.half.x + a.half.y + b.half.x + b.half.y);
        (a.centre.x - b.centre.x).abs() >= a.half.x + b.half.x + self.gap - slack
            || (a.centre.y - b.centre.y).abs() >= a.half.y + b.half.y + self.gap - slack
    }

    /// Whether `b` can stand as block `i`: in the plot and clear of every block but `skip`.
    fn fits(&self, i: usize, b: &Block, skip: Option<usize>) -> bool {
        b.centre.is_finite()
            && (self.inside)(i, b.centre - b.half, b.centre + b.half)
            && self.blocks.iter().enumerate().all(|(j, o)| j == i || Some(j) == skip || self.apart(b, o))
    }

    fn set(&mut self, i: usize, b: Block, turned: bool) {
        if let (Some(slot), Some(t)) = (self.blocks.get_mut(i), self.turned.get_mut(i)) {
            *slot = b;
            *t ^= turned;
        }
    }
}

/// A move of one run: what it changes and what that adds to the cost.
enum Move {
    Place { i: usize, to: Block, turned: bool, delta: f64 },
    Swap { i: usize, j: usize, a: Block, b: Block, delta: f64 },
}

impl Move {
    fn delta(&self) -> f64 {
        match self {
            Move::Place { delta, .. } | Move::Swap { delta, .. } => *delta,
        }
    }
}

impl Floor<'_> {
    fn place(&self, i: usize, to: Block, turned: bool) -> Option<Move> {
        let from = self.blocks.get(i)?;
        self.fits(i, &to, None).then(|| Move::Place { i, to, turned, delta: self.cost_of(i, to.centre, None) - self.cost_of(i, from.centre, None) })
    }

    /// A random move of a movable block, if the one drawn fits. `reach` is how many steps a
    /// shift may take.
    fn draw(&self, rng: &mut Rng, movable: &[usize], step: f64, reach: usize) -> Option<Move> {
        let i = *movable.get(rng.below(movable.len()))?;
        let me = *self.blocks.get(i)?;
        match rng.below(10) {
            // Shift along an axis.
            0..=4 => {
                let far = step * (1 + rng.below(reach.max(1))) as f64;
                let by = [Vec2::new(far, 0.0), Vec2::new(-far, 0.0), Vec2::new(0.0, far), Vec2::new(0.0, -far)];
                self.place(i, Block { centre: me.centre + *by.get(rng.below(4))?, ..me }, false)
            }
            // Stand flush against a side of another block.
            5..=6 => {
                let o = *self.blocks.get(rng.below(self.blocks.len()))?;
                let (dx, dy) = (me.half.x + o.half.x + self.gap, me.half.y + o.half.y + self.gap);
                let at = [Vec2::new(dx, 0.0), Vec2::new(-dx, 0.0), Vec2::new(0.0, dy), Vec2::new(0.0, -dy)];
                self.place(i, Block { centre: o.centre + *at.get(rng.below(4))?, ..me }, false)
            }
            // Change places with another movable block.
            7..=8 => {
                let j = *movable.get(rng.below(movable.len()))?;
                let other = *self.blocks.get(j)?;
                if i == j {
                    return None;
                }
                let (a, b) = (Block { centre: other.centre, ..me }, Block { centre: me.centre, ..other });
                let ok = self.fits(i, &a, Some(j)) && self.fits(j, &b, Some(i)) && self.apart(&a, &b);
                let delta = self.cost_of(i, a.centre, Some(j)) + self.cost_of(j, b.centre, Some(i))
                    - self.cost_of(i, me.centre, Some(j))
                    - self.cost_of(j, other.centre, Some(i));
                ok.then_some(Move::Swap { i, j, a, b, delta })
            }
            // A quarter turn.
            _ if me.turns && me.half.x != me.half.y => self.place(i, me.turned(), true),
            _ => None,
        }
    }

    fn apply(&mut self, m: &Move) {
        match *m {
            Move::Place { i, to, turned, .. } => self.set(i, to, turned),
            Move::Swap { i, j, a, b, .. } => {
                self.set(i, a, false);
                self.set(j, b, false);
            }
        }
    }

    /// Shift blocks one step at a time while that lowers the cost.
    fn settle(&mut self, movable: &[usize], step: f64, passes: usize) {
        for _ in 0..passes {
            let mut moved = false;
            for &i in movable {
                for by in [Vec2::new(step, 0.0), Vec2::new(-step, 0.0), Vec2::new(0.0, step), Vec2::new(0.0, -step)] {
                    let Some(me) = self.blocks.get(i).copied() else { continue };
                    if let Some(m) = self.place(i, Block { centre: me.centre + by, ..me }, false).filter(|m| m.delta() < -1e-12) {
                        self.apply(&m);
                        moved = true;
                    }
                }
            }
            if !moved {
                break;
            }
        }
    }

    fn snapshot(&self) -> Arranged {
        Arranged { places: self.blocks.iter().zip(&self.turned).map(|(b, t)| (b.centre, *t)).collect(), cost: self.total() }
    }
}

/// One run: threshold accepting (a move is taken when it adds less than a threshold that falls
/// to zero), then settling step by step.
fn arrange_run(floor: &mut Floor, rng: &mut Rng, how: &Arrange, movable: &[usize], span: f64) -> Arranged {
    let far = ((span / how.step).ceil() as usize).clamp(1, 1_000_000);
    // The threshold starts at the size of a usual uphill move.
    let mut uphill = (0.0, 0usize);
    for _ in 0..200 {
        if let Some(d) = floor.draw(rng, movable, how.step, far).map(|m| m.delta()).filter(|d| *d > 0.0) {
            uphill = (uphill.0 + d, uphill.1 + 1);
        }
    }
    let start = if uphill.1 > 0 { uphill.0 / uphill.1 as f64 } else { 0.0 };
    let mut best = floor.snapshot();
    let mut cost = best.cost;
    for it in 0..how.iterations {
        let left = 1.0 - it as f64 / how.iterations as f64;
        let reach = ((far as f64 * left).ceil() as usize).max(1);
        let Some(m) = floor.draw(rng, movable, how.step, reach) else { continue };
        if m.delta() <= start * left {
            cost += m.delta();
            floor.apply(&m);
            if cost < best.cost - 1e-9 {
                best = floor.snapshot();
                cost = best.cost;
            }
        }
    }
    // Back to the best seen, then downhill to rest.
    for (i, (centre, turned)) in best.places.iter().enumerate() {
        if let (Some(b), Some(t)) = (floor.blocks.get(i).copied(), floor.turned.get(i).copied()) {
            let b = if *turned != t { b.turned() } else { b };
            floor.set(i, Block { centre: *centre, ..b }, *turned != t);
        }
    }
    floor.settle(movable, how.step, 10_000);
    floor.snapshot()
}

/// Search for arrangements of `blocks` that make the sum of weight times distance between their
/// centres small. `weights` is a square table over the blocks (`[i][j]` and `[j][i]` are added
/// together). A block may stand where `inside` says it, by its index and its corners (lower-left,
/// upper-right), is in its part of the plot, and clear of the others by `gap`. Blocks move by shifting, by standing flush against
/// another, by changing places and by quarter turns; fixed blocks stay. Returns up to
/// `how.options` different arrangements, the cheapest first; the same seed gives the same result.
pub fn arrange(blocks: &[Block], weights: &[Vec<f64>], inside: &dyn Fn(usize, Vec2, Vec2) -> bool, how: &Arrange) -> Vec<Arranged> {
    let n = blocks.len();
    let movable: Vec<usize> = blocks.iter().enumerate().filter(|(_, b)| !b.fixed).map(|(i, _)| i).collect();
    let usable = how.step.is_finite()
        && how.step > 0.0
        && how.gap.is_finite()
        && how.gap >= 0.0
        && blocks.iter().all(|b| b.centre.is_finite() && b.half.is_finite());
    if n == 0 || !usable {
        return Vec::new();
    }
    let runs = how.options.clamp(1, 50);
    let iterations = how.iterations.min(MAX_WORK / runs / n.max(1) / 4);
    let how = Arrange { iterations, ..*how };
    // How far a shift may reach: the spread of the blocks, and at least their largest side.
    let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    for b in blocks {
        lo = lo.min(b.centre - b.half);
        hi = hi.max(b.centre + b.half);
    }
    let span = (hi.x - lo.x).max(hi.y - lo.y).max(how.step);
    let mut rng = Rng::new(how.seed);
    let mut found: Vec<Arranged> = Vec::new();
    for _ in 0..runs {
        let mut floor = Floor { blocks: blocks.to_vec(), turned: vec![false; n], weights, inside, gap: how.gap, metric: how.metric };
        let a = if movable.is_empty() { floor.snapshot() } else { arrange_run(&mut floor, &mut rng, &how, &movable, span) };
        if !found.iter().any(|f| f.places == a.places) {
            found.push(a);
        }
    }
    found.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    found
}

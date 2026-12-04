#![forbid(unsafe_code)]
//! Evolutionary distances and distance trees.
//!
//! From aligned DNA sequences: the p-distance, the Jukes-Cantor (1969) distance
//! d = -(3/4) ln(1 - 4p/3) and the Kimura two-parameter (1980) distance
//! d = -(1/2) ln(1 - 2P - Q) - (1/4) ln(1 - 2Q), with their large-sample standard errors.
//! From those distances, or from a distance matrix given directly: a neighbour-joining tree
//! (Saitou & Nei 1987, in the Studier & Keppler 1988 form) and a UPGMA tree (Sokal & Michener
//! 1958), as Newick text with branch lengths. Each tree is checked against the distances it was
//! built from: the path length between two leaves minus their input distance (residuals) and the
//! cophenetic correlation. The matrix itself is tested for the three-point (ultrametric) and
//! four-point (additive) conditions: an additive matrix is recovered exactly by neighbour joining,
//! an ultrametric one by UPGMA.

use bench_protocol::{Request, done, fail, out};
use bench_science::read_text_or_file;
use serde_json::{Map, Value, json};

const MAX_TAXA: usize = 200;
const MAX_SITES: usize = 1_000_000;
const MAX_DISTANCE: f64 = 1e9;
/// Pair rows are written into the result up to this many taxa (the csv always has them all).
const PAIR_TABLE_TAXA: usize = 20;

/// A tree as parent links: nodes 0..leaves are the taxa, the rest are joins. `len[i]` is the
/// length of the branch from node i up to its parent (0 for the root).
struct Tree {
    leaves: usize,
    parent: Vec<Option<usize>>,
    len: Vec<f64>,
    children: Vec<Vec<usize>>,
    root: usize,
}

impl Tree {
    fn new(leaves: usize) -> Tree {
        Tree { leaves, parent: vec![None; leaves], len: vec![0.0; leaves], children: vec![vec![]; leaves], root: 0 }
    }
    fn join(&mut self, kids: &[(usize, f64)]) -> usize {
        let id = self.parent.len();
        self.parent.push(None);
        self.len.push(0.0);
        self.children.push(kids.iter().map(|k| k.0).collect());
        for &(k, l) in kids {
            self.parent[k] = Some(id);
            self.len[k] = l;
        }
        self.root = id;
        id
    }
    /// Path length between every pair of leaves.
    fn leaf_distances(&self) -> Vec<Vec<f64>> {
        let n = self.parent.len();
        let mut d = vec![vec![0.0; self.leaves]; self.leaves];
        for start in 0..self.leaves {
            let mut dist = vec![f64::NAN; n];
            dist[start] = 0.0;
            let mut stack = vec![start];
            while let Some(u) = stack.pop() {
                let mut next: Vec<(usize, f64)> = self.children[u].iter().map(|&c| (c, self.len[c])).collect();
                if let Some(p) = self.parent[u] {
                    next.push((p, self.len[u]));
                }
                for (v, l) in next {
                    if dist[v].is_nan() {
                        dist[v] = dist[u] + l;
                        stack.push(v);
                    }
                }
            }
            for j in 0..self.leaves {
                d[start][j] = dist[j];
            }
        }
        d
    }
    fn newick(&self, node: usize, names: &[String]) -> String {
        if node < self.leaves {
            return label(&names[node]);
        }
        let parts: Vec<String> = self.children[node].iter().map(|&c| format!("{}:{}", self.newick(c, names), fmt_len(self.len[c]))).collect();
        format!("({})", parts.join(","))
    }
    /// The leaves under a node, joined by "+", for the tables.
    fn members(&self, node: usize, names: &[String]) -> String {
        if node < self.leaves {
            return names[node].clone();
        }
        self.children[node].iter().map(|&c| self.members(c, names)).collect::<Vec<_>>().join("+")
    }
    fn total_length(&self) -> f64 {
        self.len.iter().sum()
    }
}

/// A Newick label: quoted when it holds anything a parser could trip on.
fn label(name: &str) -> String {
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.|/".contains(c)) {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// A branch length for Newick: ten significant decimals at most, no trailing zeros.
fn fmt_len(x: f64) -> String {
    let mut s = format!("{x:.10}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".into() } else { s }
}

/// Neighbour joining. At each step the pair minimising Q_ij = (m-2) d_ij - r_i - r_j is joined
/// (the first such pair in input order on a tie); the last three nodes meet in one node.
fn neighbour_joining(d: &[Vec<f64>]) -> Tree {
    let n = d.len();
    let cap = 2 * n;
    let mut dm = vec![vec![0.0; cap]; cap];
    for i in 0..n {
        for j in 0..n {
            dm[i][j] = d[i][j];
        }
    }
    let mut tree = Tree::new(n);
    let mut active: Vec<usize> = (0..n).collect();
    while active.len() > 3 {
        let m = active.len();
        let r: Vec<f64> = active.iter().map(|&a| active.iter().map(|&k| dm[a][k]).sum()).collect();
        let (mut bi, mut bj, mut best) = (0, 1, f64::INFINITY);
        for i in 0..m {
            for j in (i + 1)..m {
                let q = (m as f64 - 2.0) * dm[active[i]][active[j]] - r[i] - r[j];
                if q < best {
                    best = q;
                    bi = i;
                    bj = j;
                }
            }
        }
        let (a, b) = (active[bi], active[bj]);
        let dab = dm[a][b];
        let la = 0.5 * dab + (r[bi] - r[bj]) / (2.0 * (m as f64 - 2.0));
        let lb = dab - la;
        let u = tree.join(&[(a, la), (b, lb)]);
        for &k in &active {
            if k != a && k != b {
                let x = 0.5 * (dm[a][k] + dm[b][k] - dab);
                dm[u][k] = x;
                dm[k][u] = x;
            }
        }
        active[bi] = u;
        active.remove(bj);
    }
    if active.len() == 3 {
        let (a, b, c) = (active[0], active[1], active[2]);
        let la = 0.5 * (dm[a][b] + dm[a][c] - dm[b][c]);
        let lb = 0.5 * (dm[a][b] + dm[b][c] - dm[a][c]);
        let lc = 0.5 * (dm[a][c] + dm[b][c] - dm[a][b]);
        tree.join(&[(a, la), (b, lb), (c, lc)]);
    } else {
        // Two taxa: one branch, written from its midpoint.
        let (a, b) = (active[0], active[1]);
        tree.join(&[(a, 0.5 * dm[a][b]), (b, 0.5 * dm[a][b])]);
    }
    tree
}

/// UPGMA: the closest two clusters are joined at half their distance; the distance from the new
/// cluster to another is the mean over all leaf pairs (weights are the cluster sizes).
/// Returns the tree and the height of every node.
fn upgma(d: &[Vec<f64>]) -> (Tree, Vec<f64>) {
    let n = d.len();
    let cap = 2 * n;
    let mut dm = vec![vec![0.0; cap]; cap];
    for i in 0..n {
        for j in 0..n {
            dm[i][j] = d[i][j];
        }
    }
    let mut tree = Tree::new(n);
    let mut size = vec![1.0_f64; cap];
    let mut height = vec![0.0_f64; n];
    let mut active: Vec<usize> = (0..n).collect();
    while active.len() > 1 {
        let m = active.len();
        let (mut bi, mut bj, mut best) = (0, 1, f64::INFINITY);
        for i in 0..m {
            for j in (i + 1)..m {
                let x = dm[active[i]][active[j]];
                if x < best {
                    best = x;
                    bi = i;
                    bj = j;
                }
            }
        }
        let (a, b) = (active[bi], active[bj]);
        let h = 0.5 * dm[a][b];
        let u = tree.join(&[(a, h - height[a]), (b, h - height[b])]);
        height.push(h);
        size[u] = size[a] + size[b];
        for &k in &active {
            if k != a && k != b {
                let x = (size[a] * dm[a][k] + size[b] * dm[b][k]) / size[u];
                dm[u][k] = x;
                dm[k][u] = x;
            }
        }
        active[bi] = u;
        active.remove(bj);
    }
    (tree, height)
}

/// How well a tree reproduces the distances: (largest |tree - input|, rms, Pearson r).
fn fit(d: &[Vec<f64>], t: &[Vec<f64>]) -> (f64, f64, Option<f64>) {
    let n = d.len();
    let (mut max_abs, mut ss, mut count) = (0.0_f64, 0.0, 0.0);
    let (mut sx, mut sy) = (0.0, 0.0);
    for i in 0..n {
        for j in (i + 1)..n {
            let e = t[i][j] - d[i][j];
            max_abs = max_abs.max(e.abs());
            ss += e * e;
            sx += d[i][j];
            sy += t[i][j];
            count += 1.0;
        }
    }
    let (mx, my) = (sx / count, sy / count);
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        for j in (i + 1)..n {
            let (a, b) = (d[i][j] - mx, t[i][j] - my);
            sxx += a * a;
            syy += b * b;
            sxy += a * b;
        }
    }
    let scale = mx.abs().max(my.abs()).max(f64::MIN_POSITIVE);
    let flat = |s: f64| s.sqrt() <= 1e-12 * scale * count.sqrt();
    let r = if count < 2.0 || flat(sxx) || flat(syy) { None } else { Some((sxy / (sxx * syy).sqrt()).clamp(-1.0, 1.0)) };
    (max_abs, (ss / count).sqrt(), r)
}

/// Three-point condition (ultrametric): in every triple the two largest distances are equal.
/// Returns (largest gap between the two largest, number of triples breaking the triangle inequality).
fn three_point(d: &[Vec<f64>], tol: f64) -> (f64, usize) {
    let n = d.len();
    let (mut worst, mut broken) = (0.0_f64, 0);
    for i in 0..n {
        for j in (i + 1)..n {
            for k in (j + 1)..n {
                let mut s = [d[i][j], d[i][k], d[j][k]];
                s.sort_by(|a, b| a.total_cmp(b));
                worst = worst.max(s[2] - s[1]);
                if s[2] > s[0] + s[1] + tol {
                    broken += 1;
                }
            }
        }
    }
    (worst, broken)
}

/// Four-point condition (additive, Buneman 1971): of the three pairings of any four taxa, the two
/// largest sums are equal. Returns the largest gap between the two largest sums.
fn four_point(d: &[Vec<f64>]) -> f64 {
    let n = d.len();
    let mut worst = 0.0_f64;
    for i in 0..n {
        for j in (i + 1)..n {
            for k in (j + 1)..n {
                for l in (k + 1)..n {
                    let mut s = [d[i][j] + d[k][l], d[i][k] + d[j][l], d[i][l] + d[j][k]];
                    s.sort_by(|a, b| a.total_cmp(b));
                    worst = worst.max(s[2] - s[1]);
                }
            }
        }
    }
    worst
}

/// One compared pair of sequences.
#[derive(Clone, Copy, Default)]
struct Pair {
    sites: usize,
    transitions: usize,
    transversions: usize,
    p: f64,
    distance: f64,
    se: f64,
}

/// A base as 0..4 (A, C, G, T; U reads as T); None for a gap or an ambiguity code.
fn base(c: char) -> Result<Option<u8>, ()> {
    match c.to_ascii_uppercase() {
        'A' => Ok(Some(0)),
        'C' => Ok(Some(1)),
        'G' => Ok(Some(2)),
        'T' | 'U' => Ok(Some(3)),
        '-' | '?' | 'N' | 'X' | 'R' | 'Y' | 'S' | 'W' | 'K' | 'M' | 'B' | 'D' | 'H' | 'V' => Ok(None),
        _ => Err(()),
    }
}

fn parse_fasta(text: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(h) = line.strip_prefix('>') {
            let name = h.split_whitespace().next().unwrap_or("").to_string();
            v.push((name, String::new()));
        } else if let Some(last) = v.last_mut() {
            last.1.push_str(line);
        } else {
            fail("the FASTA text does not start with a '>' header line", Some("write each sequence as a line '>name' followed by its aligned bases"));
        }
    }
    v
}

/// The distance and its standard error for one pair under the chosen model.
fn model_distance(model: &str, a: &str, b: &str, pr: &mut Pair) {
    let n = pr.sites as f64;
    let (p, q) = (pr.transitions as f64 / n, pr.transversions as f64 / n);
    let diff = p + q;
    pr.p = diff;
    let saturated = |what: String| -> ! {
        fail(
            &format!("sequences '{a}' and '{b}' are too different for the {what}"),
            Some("use model \"p\", or leave out one of the two sequences: the correction has no finite value at this divergence"),
        )
    };
    match model {
        "p" => {
            pr.distance = diff;
            pr.se = (diff * (1.0 - diff) / n).sqrt();
        }
        "jc69" => {
            let w = 1.0 - 4.0 * diff / 3.0;
            if w <= 0.0 {
                saturated(format!("Jukes-Cantor distance: they differ at {:.1} % of {} compared sites and the formula needs under 75 %", 100.0 * diff, pr.sites));
            }
            pr.distance = if diff == 0.0 { 0.0 } else { -0.75 * w.ln() };
            pr.se = (diff * (1.0 - diff) / n).sqrt() / w;
        }
        _ => {
            let (w1, w2) = (1.0 - 2.0 * p - q, 1.0 - 2.0 * q);
            if w1 <= 0.0 || w2 <= 0.0 {
                saturated(format!(
                    "Kimura two-parameter distance: transitions P = {p:.3} and transversions Q = {q:.3} over {} compared sites, and the formula needs 2P + Q < 1 and Q < 0.5",
                    pr.sites
                ));
            }
            pr.distance = if diff == 0.0 { 0.0 } else { -0.5 * w1.ln() - 0.25 * w2.ln() };
            let (c1, c2) = (1.0 / w1, 1.0 / w2);
            let c3 = 0.5 * (c1 + c2);
            pr.se = ((c1 * c1 * p + c3 * c3 * q - (c1 * p + c3 * q).powi(2)) / n).max(0.0).sqrt();
        }
    }
}

fn csv_name(s: &str) -> String {
    if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

fn write_file(name: &str, text: String) {
    if let Err(e) = std::fs::write(out(name), text) {
        fail(&format!("cannot write out/{name}: {e}"), None);
    }
}

fn main() {
    let req = Request::read();
    let model = req.str("model").unwrap_or("jc69").to_string();
    if !["p", "jc69", "k2p"].contains(&model.as_str()) {
        fail(&format!("unknown model '{model}'"), Some("use \"p\" (proportion of differing sites), \"jc69\" (Jukes-Cantor) or \"k2p\" (Kimura two-parameter)"));
    }
    let gaps = req.str("gaps").unwrap_or("pairwise").to_string();
    if !["pairwise", "complete"].contains(&gaps.as_str()) {
        fail(&format!("unknown gaps '{gaps}'"), Some("use \"pairwise\" (a site is skipped only for the pairs where it is missing) or \"complete\" (a site missing in any sequence is skipped for all)"));
    }

    let given = |k: &str| req.inputs.get(k).is_some_and(|v| match v {
        Value::Null => false,
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        _ => true,
    });
    let has_matrix = given("distances");
    let has_seq = given("sequences") || given("fasta") || given("fasta_file");
    if has_matrix && has_seq {
        fail("both a distance matrix and sequences were given", Some("give either 'distances' (with 'names') or one of 'sequences', 'fasta', 'fasta_file'"));
    }
    if !has_matrix && !has_seq {
        fail(
            "nothing to build a tree from",
            Some("give 'sequences' as {\"name\": \"ACGT...\"} (aligned DNA), or 'fasta' text, or 'names' with a square 'distances' matrix"),
        );
    }

    let mut names: Vec<String>;
    let mut pairs: Vec<Vec<Pair>> = vec![];
    let mut site_count: Option<usize> = None;
    let mut sites_used_min: Option<usize> = None;
    let d: Vec<Vec<f64>>;

    if has_matrix {
        let rows = req.inputs.get("distances").and_then(Value::as_array).unwrap_or_else(|| fail("'distances' is not a list of rows", Some("write a square matrix, for example [[0,5,9],[5,0,10],[9,10,0]]")));
        let n = rows.len();
        let mut m = vec![vec![0.0; n]; n];
        for (i, row) in rows.iter().enumerate() {
            let row = row.as_array().unwrap_or_else(|| fail(&format!("row {} of 'distances' is not a list", i + 1), Some("write every row as a list of numbers, one per taxon")));
            if row.len() != n {
                fail(&format!("'distances' is not square: it has {n} rows but row {} has {} entries", i + 1, row.len()), Some("write the full symmetric matrix with a zero diagonal, one row and one column per taxon"));
            }
            for (j, x) in row.iter().enumerate() {
                let x = x.as_f64().unwrap_or_else(|| fail(&format!("entry ({}, {}) of 'distances' is not a number", i + 1, j + 1), None));
                if !x.is_finite() || !(0.0..=MAX_DISTANCE).contains(&x) {
                    fail(&format!("entry ({}, {}) of 'distances' is {x}; a distance must be between 0 and {MAX_DISTANCE:e}", i + 1, j + 1), Some("distances are non-negative; rescale very large values"));
                }
                m[i][j] = x;
            }
        }
        for i in 0..n {
            if m[i][i] != 0.0 {
                fail(&format!("the diagonal of 'distances' must be 0, but entry ({0}, {0}) is {1}", i + 1, m[i][i]), Some("a taxon is at distance 0 from itself"));
            }
            for j in (i + 1)..n {
                if (m[i][j] - m[j][i]).abs() > 1e-9 * m[i][j].abs().max(m[j][i].abs()).max(1e-300) {
                    fail(&format!("'distances' is not symmetric: entry ({}, {}) is {} but entry ({}, {}) is {}", i + 1, j + 1, m[i][j], j + 1, i + 1, m[j][i]), Some("write the same distance on both sides of the diagonal"));
                }
                let x = 0.5 * (m[i][j] + m[j][i]);
                m[i][j] = x;
                m[j][i] = x;
            }
        }
        names = match req.inputs.get("names").filter(|v| !v.is_null()) {
            None => (1..=n).map(|i| format!("t{i}")).collect(),
            Some(v) => v
                .as_array()
                .unwrap_or_else(|| fail("'names' is not a list", Some("write one name per row of 'distances', for example [\"a\",\"b\",\"c\"]")))
                .iter()
                .map(|x| x.as_str().map(|s| s.trim().to_string()).unwrap_or_else(|| fail("'names' holds something that is not text", Some("write every name in quotes"))))
                .collect(),
        };
        if names.is_empty() {
            names = (1..=n).map(|i| format!("t{i}")).collect();
        }
        if names.len() != n {
            fail(&format!("'names' has {} entries but 'distances' has {n} rows", names.len()), Some("give one name per row of the matrix"));
        }
        d = m;
    } else {
        let seqs: Vec<(String, String)> = if given("sequences") {
            let o = req.inputs.get("sequences").and_then(Value::as_object).unwrap_or_else(|| fail("'sequences' is not an object", Some("write {\"name\": \"ACGT...\", ...}")));
            o.iter()
                .map(|(k, v)| (k.trim().to_string(), v.as_str().unwrap_or_else(|| fail(&format!("sequence '{k}' is not text"), Some("write each sequence as a string of bases"))).to_string()))
                .collect()
        } else {
            let text = read_text_or_file(&req, "fasta", "fasta_file").unwrap_or_else(|e| fail(&e, None));
            parse_fasta(&text)
        };
        names = seqs.iter().map(|s| s.0.clone()).collect();
        let n = seqs.len();
        if n > MAX_TAXA {
            fail(&format!("{n} sequences; this instrument takes at most {MAX_TAXA}"), Some("leave some out or split the set"));
        }
        let mut codes: Vec<Vec<Option<u8>>> = vec![];
        for (name, s) in &seqs {
            let mut row = vec![];
            for (pos, c) in s.chars().filter(|c| !c.is_whitespace()).enumerate() {
                match base(c) {
                    Ok(b) => row.push(b),
                    Err(()) => fail(
                        &format!("sequence '{name}' has '{c}' at site {}, which is not a DNA base, a gap or an ambiguity code", pos + 1),
                        Some("use A, C, G, T (or U); '-', '?', N and the IUPAC ambiguity letters are read as missing"),
                    ),
                }
            }
            codes.push(row);
        }
        let len = codes.first().map_or(0, Vec::len);
        if len == 0 {
            fail("the first sequence is empty", Some("give aligned DNA sequences of equal length"));
        }
        if len > MAX_SITES {
            fail(&format!("the alignment has {len} sites; at most {MAX_SITES} are taken"), Some("use a shorter region"));
        }
        if let Some(i) = codes.iter().position(|c| c.len() != len) {
            fail(
                &format!("the sequences are not aligned: '{}' has {} sites but '{}' has {}", names[i], codes[i].len(), names[0], len),
                Some("align them first (every sequence the same length, gaps written as '-')"),
            );
        }
        let keep: Vec<bool> = (0..len).map(|s| gaps == "pairwise" || codes.iter().all(|c| c[s].is_some())).collect();
        pairs = vec![vec![Pair::default(); n]; n];
        let mut m = vec![vec![0.0; n]; n];
        for i in 0..n {
            for j in (i + 1)..n {
                let mut pr = Pair::default();
                for s in 0..len {
                    if !keep[s] {
                        continue;
                    }
                    if let (Some(x), Some(y)) = (codes[i][s], codes[j][s]) {
                        pr.sites += 1;
                        if x != y {
                            // A and G (0, 2) are purines, C and T (1, 3) pyrimidines.
                            if x % 2 == y % 2 { pr.transitions += 1 } else { pr.transversions += 1 }
                        }
                    }
                }
                if pr.sites == 0 {
                    fail(
                        &format!("sequences '{}' and '{}' share no site where both have a base", names[i], names[j]),
                        Some(if gaps == "complete" { "use gaps \"pairwise\", or leave out the sequences with the most gaps" } else { "leave one of them out: there is nothing to compare" }),
                    );
                }
                model_distance(&model, &names[i], &names[j], &mut pr);
                sites_used_min = Some(sites_used_min.map_or(pr.sites, |s| s.min(pr.sites)));
                pairs[i][j] = pr;
                pairs[j][i] = pr;
                m[i][j] = pr.distance;
                m[j][i] = pr.distance;
            }
        }
        site_count = Some(len);
        d = m;
    }

    let n = names.len();
    if n < 2 {
        fail(&format!("{n} taxon given; a tree needs at least 2"), Some("give two or more sequences, or a matrix of 2 x 2 or larger"));
    }
    if n > MAX_TAXA {
        fail(&format!("{n} taxa; this instrument takes at most {MAX_TAXA}"), Some("leave some out or split the set"));
    }
    for (i, name) in names.iter().enumerate() {
        if name.is_empty() {
            fail(&format!("taxon {} has no name", i + 1), Some("give every sequence or matrix row a name"));
        }
        if names[..i].contains(name) {
            fail(&format!("the name '{name}' is used twice"), Some("give every taxon its own name"));
        }
    }

    let mut flat: Vec<f64> = vec![];
    for i in 0..n {
        for j in (i + 1)..n {
            flat.push(d[i][j]);
        }
    }
    let max_d = flat.iter().copied().fold(0.0, f64::max);
    let min_d = flat.iter().copied().fold(f64::INFINITY, f64::min);
    let mean_d = flat.iter().sum::<f64>() / flat.len() as f64;
    let tol = 1e-9 * max_d.max(f64::MIN_POSITIVE);

    let nj = neighbour_joining(&d);
    let (up, height) = upgma(&d);
    let nj_d = nj.leaf_distances();
    let up_d = up.leaf_distances();
    let (nj_max, nj_rms, nj_r) = fit(&d, &nj_d);
    let (up_max, up_rms, up_r) = fit(&d, &up_d);
    let (three, broken) = three_point(&d, tol);
    let four = four_point(&d);
    let ultrametric = three <= tol;
    let additive = four <= tol;

    let nj_newick = format!("{};", nj.newick(nj.root, &names));
    let up_newick = format!("{};", up.newick(up.root, &names));

    // Branches: the leaves by name, the joins by length.
    let mut leaves = Map::new();
    for i in 0..n {
        leaves.insert(names[i].clone(), json!({"nj_branch": nj.len[i], "upgma_branch": up.len[i]}));
    }
    let mut nj_internal: Vec<f64> = (n..nj.parent.len()).filter(|&i| i != nj.root).map(|i| nj.len[i]).collect();
    nj_internal.sort_by(|a, b| b.total_cmp(a));
    let nj_min_branch = (0..nj.parent.len()).filter(|&i| i != nj.root).map(|i| nj.len[i]).fold(f64::INFINITY, f64::min);
    let nj_negative = (0..nj.parent.len()).filter(|&i| i != nj.root && nj.len[i] < -tol).count();
    let merge_heights: Vec<f64> = height[n..].to_vec();
    let merges: Vec<Value> = (n..up.parent.len()).map(|u| json!({"name": up.members(u, &names), "height": height[u], "taxa": up.members(u, &names).split('+').count()})).collect();

    let mut warnings: Vec<String> = vec![];
    if nj_negative > 0 {
        warnings.push(format!(
            "neighbour joining gave {nj_negative} negative branch length(s) (smallest {nj_min_branch:.6}): the distances are not tree-like there; the Newick text keeps them as computed"
        ));
    }
    if broken > 0 {
        warnings.push(format!("{broken} triple(s) of taxa break the triangle inequality: the matrix is not a metric, and no tree with non-negative branches fits it"));
    }
    if !has_matrix && model != "p" && max_d > 1.0 {
        warnings.push(format!("the largest corrected distance is {max_d:.3} substitutions per site: at this divergence the correction is very sensitive to the count of differences"));
    }
    let tree_ok = nj_negative == 0 && broken == 0;
    let best = if (nj_rms - up_rms).abs() <= tol { "tie" } else if nj_rms < up_rms { "nj" } else { "upgma" };

    // Files.
    let mut csv = format!("taxon,{}\n", names.iter().map(|s| csv_name(s)).collect::<Vec<_>>().join(","));
    for i in 0..n {
        csv.push_str(&format!("{},{}\n", csv_name(&names[i]), d[i].iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(",")));
    }
    write_file("distances.csv", csv);
    let mut csv = String::from("a,b,sites,transitions,transversions,p_distance,distance,standard_error,nj_tree_distance,upgma_tree_distance\n");
    let mut pair_rows = Map::new();
    for i in 0..n {
        for j in (i + 1)..n {
            let mut row = json!({"distance": d[i][j], "nj_tree_distance": nj_d[i][j], "upgma_tree_distance": up_d[i][j]});
            if has_matrix {
                csv.push_str(&format!("{},{},,,,,{},,{},{}\n", csv_name(&names[i]), csv_name(&names[j]), d[i][j], nj_d[i][j], up_d[i][j]));
            } else {
                let p = pairs[i][j];
                csv.push_str(&format!(
                    "{},{},{},{},{},{},{},{},{},{}\n",
                    csv_name(&names[i]),
                    csv_name(&names[j]),
                    p.sites,
                    p.transitions,
                    p.transversions,
                    p.p,
                    p.distance,
                    p.se,
                    nj_d[i][j],
                    up_d[i][j]
                ));
                row["sites"] = json!(p.sites);
                row["transitions"] = json!(p.transitions);
                row["transversions"] = json!(p.transversions);
                row["p_distance"] = json!(p.p);
                row["standard_error"] = json!(p.se);
            }
            if n <= PAIR_TABLE_TAXA {
                pair_rows.insert(format!("{}|{}", names[i], names[j]), row);
            }
        }
    }
    write_file("pairs.csv", csv);
    let mut csv = String::from("tree,node,kind,parent,branch_length,height\n");
    for (tag, t, h) in [("nj", &nj, None), ("upgma", &up, Some(&height))] {
        for i in 0..t.parent.len() {
            let node = if i < n { csv_name(&names[i]) } else { format!("#{}", i - n + 1) };
            let parent = t.parent[i].map_or(String::new(), |p| format!("#{}", p - n + 1));
            let kind = if i < n { "leaf" } else if i == t.root { "root" } else { "join" };
            let len = if i == t.root { String::new() } else { format!("{}", t.len[i]) };
            csv.push_str(&format!("{tag},{node},{kind},{parent},{len},{}\n", h.map_or(String::new(), |h| format!("{}", h[i]))));
        }
    }
    write_file("branches.csv", csv);
    write_file("nj.nwk", format!("{nj_newick}\n"));
    write_file("upgma.nwk", format!("{up_newick}\n"));

    let (mut ts, mut tv) = (0usize, 0usize);
    for i in 0..n {
        for j in (i + 1)..n {
            if !has_matrix {
                ts += pairs[i][j].transitions;
                tv += pairs[i][j].transversions;
            }
        }
    }
    let ts_tv: Option<f64> = if !has_matrix && tv > 0 { Some(ts as f64 / tv as f64) } else { None };

    let mut v = json!({
        "source": if has_matrix { "matrix" } else { "sequences" },
        "model": if has_matrix { Value::Null } else { json!(model) },
        "gaps": if has_matrix { Value::Null } else { json!(gaps) },
        "taxa_count": n,
        "site_count": site_count,
        "sites_compared_min": sites_used_min,
        "ts_tv_ratio": ts_tv,
        "names": names,
        "distance_matrix": d,
        "min_distance": min_d,
        "max_distance": max_d,
        "mean_distance": mean_d,
        "ultrametric": ultrametric,
        "three_point_max_violation": three,
        "additive": additive,
        "four_point_max_violation": four,
        "triangle_violations": broken,
        "nj_newick": nj_newick,
        "nj_tree_length": nj.total_length(),
        "nj_internal_branches": nj_internal,
        "nj_min_branch": nj_min_branch,
        "nj_negative_branches": nj_negative,
        "nj_max_abs_residual": nj_max,
        "nj_rms_residual": nj_rms,
        "nj_cophenetic_r": nj_r,
        "upgma_newick": up_newick,
        "upgma_tree_length": up.total_length(),
        "upgma_root_height": height[up.root],
        "upgma_merge_heights": merge_heights,
        "upgma_merges": merges,
        "upgma_max_abs_residual": up_max,
        "upgma_rms_residual": up_rms,
        "upgma_cophenetic_r": up_r,
        "leaves": leaves,
        "better_fit": best,
        "tree_ok": tree_ok,
        "warnings": warnings,
    });
    if n <= PAIR_TABLE_TAXA {
        v["pairs"] = Value::Object(pair_rows);
    }
    done(v);
}

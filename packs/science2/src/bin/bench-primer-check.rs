#![forbid(unsafe_code)]
//! PCR primer check by counting and exact matching only: no nearest-neighbour tables.
//!
//! Per primer: length, base counts, GC %, G/C in the last five bases (the clamp), longest
//! homopolymer run, longest dinucleotide repeat, the Wallace rule Tm = 2(A+T) + 4(G+C), the
//! Marmur-Doty form Tm = 64.9 + 41 (G + C - 16.4) / N, the longest run of consecutive
//! Watson-Crick pairs two copies can form (anywhere, and including a 3'-terminal base), the
//! longest hairpin stem with a loop of at least `min_hairpin_loop_nt`.
//! Per pair: the same two dimer figures between the primers and the Tm difference.
//! On a template: exact primer sites on both strands and every product they bound.
//!
//! A dimer of strands a and b (both 5'->3') is a run a[i..i+L] that equals a run of the reverse
//! complement of b: the longest common substring of a and revcomp(b). It includes a 3' end when
//! it reaches the last base of a, or the first base of revcomp(b) (the last base of b).

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};

const MIN_PRIMER_NT: usize = 6;
const MAX_PRIMER_NT: usize = 200;
const MAX_TEMPLATE_BP: usize = 5_000_000;
const MAX_SITES: usize = 1_000;
const MAX_PRODUCTS_LISTED: usize = 200;

const SEQ_HINT: &str = "write the sequence 5'->3' with A, C, G, T only: T for U, and one definite base for each ambiguity code (N, R, Y, ...)";

/// Upper-case A/C/G/T. Spaces, digits, hyphens and primes (as in 5'-ACGT-3' or numbered listings)
/// are skipped; FASTA header lines are skipped when `fasta`.
fn clean(name: &str, raw: &str, fasta: bool) -> Vec<u8> {
    let mut s = Vec::new();
    for line in raw.lines() {
        if fasta && line.trim_start().starts_with('>') {
            continue;
        }
        for ch in line.chars() {
            if ch.is_whitespace() || ch.is_ascii_digit() || ch == '-' || ch == '\'' {
                continue;
            }
            match ch.to_ascii_uppercase() {
                u @ ('A' | 'C' | 'G' | 'T') => s.push(u as u8),
                _ => fail(&format!("input '{name}' has the character '{ch}' at base {}; only A, C, G and T are read", s.len() + 1), Some(SEQ_HINT)),
            }
        }
    }
    s
}

fn clean_primer(name: &str, raw: &str) -> Vec<u8> {
    let s = clean(name, raw, false);
    if s.len() < MIN_PRIMER_NT || s.len() > MAX_PRIMER_NT {
        fail(
            &format!("input '{name}' has {} bases; a primer of {MIN_PRIMER_NT} to {MAX_PRIMER_NT} nt is expected", s.len()),
            Some(&format!("{name}='\"GTAAAACGACGGCCAGT\"' (5'->3', {MIN_PRIMER_NT}-{MAX_PRIMER_NT} nt)")),
        );
    }
    s
}

fn comp(b: u8) -> u8 {
    match b {
        b'A' => b'T',
        b'T' => b'A',
        b'C' => b'G',
        _ => b'C',
    }
}

fn revcomp(s: &[u8]) -> Vec<u8> {
    s.iter().rev().map(|&b| comp(b)).collect()
}

fn text(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

fn gc_count(s: &[u8]) -> usize {
    s.iter().filter(|&&b| b == b'G' || b == b'C').count()
}

/// A run of consecutive pairs: a[a_start..a_start+len] against revcomp(b)[k_start..k_start+len].
#[derive(Clone, Copy, Default)]
struct Stretch {
    len: usize,
    a_start: usize,
    k_start: usize,
}

/// (longest run anywhere, longest run that includes a 3'-terminal base of a or of b).
fn dimer(a: &[u8], b: &[u8]) -> (Stretch, Stretch) {
    let rcb = revcomp(b);
    let (n, m) = (a.len(), rcb.len());
    let mut prev = vec![0usize; m + 1];
    let mut cur = vec![0usize; m + 1];
    let mut any = Stretch::default();
    let mut end3 = Stretch::default();
    for i in 0..n {
        for k in 0..m {
            let l = if a[i] == rcb[k] { prev[k] + 1 } else { 0 };
            cur[k + 1] = l;
            if l > 0 {
                let s = Stretch { len: l, a_start: i + 1 - l, k_start: k + 1 - l };
                if l > any.len {
                    any = s;
                }
                if (i == n - 1 || k + 1 == l) && l > end3.len {
                    end3 = s;
                }
            }
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    (any, end3)
}

#[derive(Clone, Copy, Default)]
struct Hairpin {
    stem: usize,
    loop_nt: usize,
    outer_i: usize,
    outer_j: usize,
}

/// Longest stem of consecutive pairs (i, j), (i-1, j+1), ... whose innermost pair leaves at
/// least `min_loop` unpaired bases between them.
fn hairpin(a: &[u8], min_loop: usize) -> Hairpin {
    let n = a.len();
    let mut best = Hairpin::default();
    for i in 0..n {
        for j in (i + min_loop + 1)..n {
            if comp(a[i]) != a[j] {
                continue;
            }
            let mut len = 1;
            while i >= len && j + len < n && comp(a[i - len]) == a[j + len] {
                len += 1;
            }
            if len > best.stem {
                best = Hairpin { stem: len, loop_nt: j - i - 1, outer_i: i + 1 - len, outer_j: j + len - 1 };
            }
        }
    }
    best
}

fn longest_run(a: &[u8]) -> (usize, u8) {
    let (mut best, mut base, mut len) = (0usize, b'A', 0usize);
    for i in 0..a.len() {
        len = if i > 0 && a[i] == a[i - 1] { len + 1 } else { 1 };
        if len > best {
            best = len;
            base = a[i];
        }
    }
    (best, base)
}

/// Largest number of consecutive copies of a two-base unit of two different bases
/// (ATATAT = 3; 1 = no repeat; 0 = the primer is one homopolymer).
fn dinuc_repeats(a: &[u8]) -> (usize, String) {
    let n = a.len();
    let (mut best, mut unit) = (0usize, String::new());
    for i in 0..n.saturating_sub(1) {
        if a[i] == a[i + 1] {
            continue;
        }
        let mut count = 1;
        let mut j = i + 2;
        while j + 1 < n && a[j] == a[i] && a[j + 1] == a[i + 1] {
            count += 1;
            j += 2;
        }
        if count > best {
            best = count;
            unit = text(&a[i..i + 2]);
        }
    }
    (best, unit)
}

fn find_all(t: &[u8], p: &[u8]) -> Vec<usize> {
    if p.is_empty() || t.len() < p.len() {
        return vec![];
    }
    t.windows(p.len()).enumerate().filter(|(_, w)| *w == p).map(|(i, _)| i).collect()
}

struct Limits {
    len_min: usize,
    len_max: usize,
    gc_min: f64,
    gc_max: f64,
    max_run: usize,
    max_dinuc: usize,
    max_3p: usize,
    max_any: usize,
    max_hairpin: usize,
    min_loop: usize,
    max_tm_diff: f64,
}

struct Primer {
    name: &'static str,
    seq: Vec<u8>,
    counts: [usize; 4],
    gc_pct: f64,
    wallace: f64,
    marmur: f64,
    clamp: usize,
    run: usize,
    run_base: u8,
    dinuc: usize,
    dinuc_unit: String,
    self_any: Stretch,
    self_3p: Stretch,
    hairpin: Hairpin,
    palindrome: bool,
    warnings: Vec<String>,
}

fn analyse(name: &'static str, seq: Vec<u8>, lim: &Limits) -> Primer {
    let n = seq.len();
    let cnt = |b: u8| seq.iter().filter(|&&x| x == b).count();
    let counts = [cnt(b'A'), cnt(b'C'), cnt(b'G'), cnt(b'T')];
    let (at, gc) = (counts[0] + counts[3], counts[1] + counts[2]);
    let gc_pct = 100.0 * gc as f64 / n as f64;
    // Wallace rule (2 C per A/T pair, 4 C per G/C pair) and the Marmur-Doty length-corrected form.
    let wallace = 2.0 * at as f64 + 4.0 * gc as f64;
    let marmur = 64.9 + 41.0 * (gc as f64 - 16.4) / n as f64;
    let clamp = gc_count(&seq[n.saturating_sub(5)..]);
    let (run, run_base) = longest_run(&seq);
    let (dinuc, dinuc_unit) = dinuc_repeats(&seq);
    let (self_any, self_3p) = dimer(&seq, &seq);
    let hp = hairpin(&seq, lim.min_loop);
    let palindrome = seq == revcomp(&seq);

    let mut w = vec![];
    if n < lim.len_min || n > lim.len_max {
        w.push(format!("{name}: length {n} nt is outside {}-{} nt", lim.len_min, lim.len_max));
    }
    if gc_pct < lim.gc_min || gc_pct > lim.gc_max {
        w.push(format!("{name}: GC {gc_pct:.1} % is outside {}-{} %", lim.gc_min, lim.gc_max));
    }
    if clamp == 0 {
        w.push(format!("{name}: no G or C in the last five bases (no GC clamp)"));
    } else if clamp > 3 {
        w.push(format!("{name}: {clamp} G/C in the last five bases (more than 3 invites mispriming)"));
    }
    if run > lim.max_run {
        w.push(format!("{name}: run of {run} {} (limit {})", run_base as char, lim.max_run));
    }
    if dinuc > lim.max_dinuc {
        w.push(format!("{name}: {dinuc_unit} repeated {dinuc} times in a row (limit {})", lim.max_dinuc));
    }
    if self_3p.len > lim.max_3p {
        w.push(format!("{name}: two copies pair over {} bases at a 3' end (limit {}): self-dimer", self_3p.len, lim.max_3p));
    }
    if self_any.len > lim.max_any {
        w.push(format!("{name}: two copies pair over {} consecutive bases (limit {})", self_any.len, lim.max_any));
    }
    if hp.stem > lim.max_hairpin {
        w.push(format!("{name}: hairpin stem of {} bp with a {} nt loop (limit {} bp)", hp.stem, hp.loop_nt, lim.max_hairpin));
    }
    Primer { name, seq, counts, gc_pct, wallace, marmur, clamp, run, run_base, dinuc, dinuc_unit, self_any, self_3p, hairpin: hp, palindrome, warnings: w }
}

/// The per-primer readings, in the order they are also written flat as `<name>_<key>`.
fn primer_fields(p: &Primer) -> Vec<(&'static str, Value)> {
    vec![
        ("length_nt", json!(p.seq.len())),
        ("gc_pct", finite_json(p.gc_pct)),
        ("gc_clamp", json!(p.clamp)),
        ("tm_wallace_degC", finite_json(p.wallace)),
        ("tm_marmur_doty_degC", finite_json(p.marmur)),
        ("max_run_nt", json!(p.run)),
        ("max_dinuc_repeats", json!(p.dinuc)),
        ("self_any_bp", json!(p.self_any.len)),
        ("self_3p_bp", json!(p.self_3p.len)),
        ("hairpin_stem_bp", json!(p.hairpin.stem)),
        ("hairpin_loop_nt", json!(p.hairpin.loop_nt)),
        ("palindrome", json!(p.palindrome)),
    ]
}

/// The two strands drawn antiparallel with the pairs of one alignment marked.
fn draw(la: &str, a: &[u8], lb: &str, b: &[u8], s: Stretch) -> String {
    if s.len == 0 {
        return format!("{la} x {lb}: no complementary bases\n");
    }
    let br: Vec<u8> = b.iter().rev().copied().collect();
    let d = s.a_start as isize - s.k_start as isize;
    let pad_a = if d < 0 { (-d) as usize } else { 0 };
    let pad_b = if d > 0 { d as usize } else { 0 };
    let width = la.len().max(lb.len());
    let mut marks = String::new();
    for col in 0..(pad_a + a.len()).max(pad_b + br.len()) {
        let pair = col >= pad_a && col >= pad_b && col - pad_a < a.len() && col - pad_b < br.len() && comp(a[col - pad_a]) == br[col - pad_b];
        let in_run = col >= pad_a + s.a_start && col < pad_a + s.a_start + s.len;
        marks.push(if in_run { '|' } else if pair { '.' } else { ' ' });
    }
    format!(
        "{la:<width$} 5'-{}{}-3'\n{:<width$}    {}\n{lb:<width$} 3'-{}{}-5'\n",
        " ".repeat(pad_a),
        text(a),
        "",
        marks.trim_end(),
        " ".repeat(pad_b),
        text(&br),
    )
}

fn num(req: &Request, k: &str, default: f64) -> f64 {
    match req.inputs.get(k) {
        None | Some(Value::Null) => default,
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() => x,
            _ => fail(&format!("input '{k}' must be a finite number, got {v}"), Some(&format!("{k}={default}"))),
        },
    }
}

fn whole(req: &Request, k: &str, default: usize, max: usize) -> usize {
    let x = num(req, k, default as f64);
    if x < 0.0 || x.fract() != 0.0 || x > max as f64 {
        fail(&format!("input '{k}' must be a whole number from 0 to {max}, got {x}"), Some(&format!("{k}={default}")));
    }
    x as usize
}

struct Product {
    start: usize,
    end: usize,
    orientation: &'static str,
}

fn main() {
    let req = Request::read();

    let fwd_raw = req.str("forward").unwrap_or_else(|| fail("input 'forward' is missing", Some("forward='\"GTAAAACGACGGCCAGT\"' (5'->3')")));
    let fwd_seq = clean_primer("forward", fwd_raw);
    let rev_seq = match req.str("reverse") {
        Some(s) if !s.trim().is_empty() => Some(clean_primer("reverse", s)),
        _ => None,
    };
    let template_raw = match (req.str("template"), req.str("template_file")) {
        (Some(s), _) if !s.trim().is_empty() => Some(s.to_string()),
        (_, Some(path)) if !path.trim().is_empty() => Some(std::fs::read_to_string(path).unwrap_or_else(|e| {
            fail(&format!("cannot read the template file '{path}': {e}"), Some("pass a FASTA or plain-text file as template_file, or the sequence itself as template"))
        })),
        _ => None,
    };
    let template = template_raw.map(|t| {
        let s = clean("template", &t, true);
        if s.is_empty() || s.len() > MAX_TEMPLATE_BP {
            fail(&format!("the template has {} bases; 1 to {MAX_TEMPLATE_BP} are expected", s.len()), Some("pass the template top strand 5'->3' (plain or FASTA), or leave template out to check the primers alone"));
        }
        s
    });

    let lim = Limits {
        len_min: whole(&req, "len_min_nt", 18, MAX_PRIMER_NT),
        len_max: whole(&req, "len_max_nt", 30, MAX_PRIMER_NT),
        gc_min: num(&req, "gc_min_pct", 40.0),
        gc_max: num(&req, "gc_max_pct", 60.0),
        max_run: whole(&req, "max_run_nt", 4, MAX_PRIMER_NT),
        max_dinuc: whole(&req, "max_dinuc_repeats", 4, MAX_PRIMER_NT),
        max_3p: whole(&req, "max_3p_bp", 3, MAX_PRIMER_NT),
        max_any: whole(&req, "max_any_bp", 7, MAX_PRIMER_NT),
        max_hairpin: whole(&req, "max_hairpin_bp", 3, MAX_PRIMER_NT),
        min_loop: whole(&req, "min_hairpin_loop_nt", 3, MAX_PRIMER_NT),
        max_tm_diff: num(&req, "max_tm_diff_K", 5.0),
    };
    let max_amplicon = whole(&req, "max_amplicon_bp", 10_000, MAX_TEMPLATE_BP);
    if lim.len_min > lim.len_max {
        fail(&format!("len_min_nt ({}) is above len_max_nt ({})", lim.len_min, lim.len_max), Some("len_min_nt=18 len_max_nt=30"));
    }
    if !(0.0..=100.0).contains(&lim.gc_min) || !(0.0..=100.0).contains(&lim.gc_max) || lim.gc_min > lim.gc_max {
        fail(&format!("the GC window {} to {} % is not a range inside 0-100 %", lim.gc_min, lim.gc_max), Some("gc_min_pct=40 gc_max_pct=60"));
    }
    if lim.max_tm_diff < 0.0 {
        fail(&format!("max_tm_diff_K must not be negative, got {}", lim.max_tm_diff), Some("max_tm_diff_K=5"));
    }

    let fwd = analyse("forward", fwd_seq, &lim);
    let rev = rev_seq.map(|s| analyse("reverse", s, &lim));

    let mut warnings: Vec<String> = fwd.warnings.clone();
    if let Some(r) = &rev {
        warnings.extend(r.warnings.iter().cloned());
    }

    let mut v = Map::new();
    let mut primers = Map::new();
    let mut primer_csv = String::from("primer,sequence_5to3,length_nt,A,C,G,T,gc_pct,gc_clamp_last5,tm_wallace_degC,tm_marmur_doty_degC,max_run_nt,max_dinuc_repeats,self_any_bp,self_3p_bp,hairpin_stem_bp,hairpin_loop_nt,palindrome,warnings\n");
    let mut dimer_txt = String::new();
    let mut dimer_csv = String::from("strand_a,strand_b,kind,length_bp,a_start,b_start,a_bases_5to3\n");
    let mut dimer_row = |la: &str, a: &[u8], lb: &str, b: &[u8], kind: &str, s: Stretch| {
        let (a_start, b_start, bases) = if s.len == 0 { (0, 0, String::new()) } else { (s.a_start + 1, b.len() - s.k_start - s.len + 1, text(&a[s.a_start..s.a_start + s.len])) };
        dimer_csv.push_str(&format!("{la},{lb},{kind},{},{a_start},{b_start},{bases}\n", s.len));
    };

    for p in [Some(&fwd), rev.as_ref()].into_iter().flatten() {
        let fields = primer_fields(p);
        let mut row = Map::new();
        row.insert("sequence".into(), json!(text(&p.seq)));
        for (k, val) in &fields {
            row.insert((*k).into(), val.clone());
            v.insert(format!("{}_{k}", p.name), val.clone());
        }
        row.insert("max_run_base".into(), json!((p.run_base as char).to_string()));
        row.insert("dinuc_unit".into(), json!(p.dinuc_unit));
        row.insert("warnings".into(), json!(p.warnings.len()));
        row.insert("ok".into(), json!(p.warnings.is_empty()));
        primers.insert(p.name.into(), Value::Object(row));
        primer_csv.push_str(&format!(
            "{},{},{},{},{},{},{},{:.4},{},{:.4},{:.4},{},{},{},{},{},{},{},{}\n",
            p.name,
            text(&p.seq),
            p.seq.len(),
            p.counts[0],
            p.counts[1],
            p.counts[2],
            p.counts[3],
            p.gc_pct,
            p.clamp,
            p.wallace,
            p.marmur,
            p.run,
            p.dinuc,
            p.self_any.len,
            p.self_3p.len,
            p.hairpin.stem,
            p.hairpin.loop_nt,
            p.palindrome,
            p.warnings.len()
        ));
        dimer_row(p.name, &p.seq, p.name, &p.seq, "any", p.self_any);
        dimer_row(p.name, &p.seq, p.name, &p.seq, "3prime", p.self_3p);
        dimer_txt.push_str(&format!("{} self-dimer, longest run {} bp, at a 3' end {} bp\n", p.name, p.self_any.len, p.self_3p.len));
        dimer_txt.push_str(&draw(p.name, &p.seq, p.name, &p.seq, p.self_any));
        if p.self_3p.len > 0 && (p.self_3p.a_start != p.self_any.a_start || p.self_3p.k_start != p.self_any.k_start) {
            dimer_txt.push_str(&draw(p.name, &p.seq, p.name, &p.seq, p.self_3p));
        }
        if p.hairpin.stem > 0 {
            dimer_txt.push_str(&format!(
                "{} hairpin: bases {}-{} pair with {}-{}, loop {} nt\n",
                p.name,
                p.hairpin.outer_i + 1,
                p.hairpin.outer_i + p.hairpin.stem,
                p.hairpin.outer_j + 2 - p.hairpin.stem,
                p.hairpin.outer_j + 1,
                p.hairpin.loop_nt
            ));
        }
        dimer_txt.push('\n');
    }
    if rev.is_none() {
        for (k, _) in primer_fields(&fwd) {
            v.insert(format!("reverse_{k}"), Value::Null);
        }
    }

    // The pair.
    match &rev {
        Some(r) => {
            let (any, end3) = dimer(&fwd.seq, &r.seq);
            let d_wallace = (fwd.wallace - r.wallace).abs();
            let d_marmur = (fwd.marmur - r.marmur).abs();
            if end3.len > lim.max_3p {
                warnings.push(format!("pair: forward and reverse pair over {} bases at a 3' end (limit {}): primer dimer", end3.len, lim.max_3p));
            }
            if any.len > lim.max_any {
                warnings.push(format!("pair: forward and reverse pair over {} consecutive bases (limit {})", any.len, lim.max_any));
            }
            if d_marmur > lim.max_tm_diff {
                warnings.push(format!("pair: Marmur-Doty Tm differs by {d_marmur:.2} K (limit {})", lim.max_tm_diff));
            }
            dimer_row("forward", &fwd.seq, "reverse", &r.seq, "any", any);
            dimer_row("forward", &fwd.seq, "reverse", &r.seq, "3prime", end3);
            dimer_txt.push_str(&format!("forward x reverse, longest run {} bp, at a 3' end {} bp\n", any.len, end3.len));
            dimer_txt.push_str(&draw("forward", &fwd.seq, "reverse", &r.seq, any));
            if end3.len > 0 && (end3.a_start != any.a_start || end3.k_start != any.k_start) {
                dimer_txt.push_str(&draw("forward", &fwd.seq, "reverse", &r.seq, end3));
            }
            v.insert("cross_any_bp".into(), json!(any.len));
            v.insert("cross_3p_bp".into(), json!(end3.len));
            v.insert("tm_diff_wallace_K".into(), finite_json(d_wallace));
            v.insert("tm_diff_marmur_doty_K".into(), finite_json(d_marmur));
        }
        None => {
            for k in ["cross_any_bp", "cross_3p_bp", "tm_diff_wallace_K", "tm_diff_marmur_doty_K"] {
                v.insert(k.into(), Value::Null);
            }
        }
    }

    // The template: exact sites on both strands, and the products a forward and a reverse site bound.
    let mut products: Vec<Product> = vec![];
    let mut product_csv = String::from("start,end,length_bp,gc_pct,top_strand_primer\n");
    let mut amplicon = [Value::Null, Value::Null, Value::Null, Value::Null];
    let (mut fwd_sites, mut rev_sites, mut template_len) = (Value::Null, Value::Null, Value::Null);
    if let Some(t) = &template {
        template_len = json!(t.len());
        let sites = |name: &str, p: &[u8]| -> (Vec<usize>, Vec<usize>) {
            let top = find_all(t, p);
            let bottom = find_all(t, &revcomp(p));
            if top.len() + bottom.len() > MAX_SITES {
                fail(
                    &format!("the {name} primer matches the template at {} places; at most {MAX_SITES} are followed", top.len() + bottom.len()),
                    Some("use a more specific primer or a shorter template"),
                );
            }
            (top, bottom)
        };
        let (f_top, f_bottom) = sites("forward", &fwd.seq);
        let nf = f_top.len() + f_bottom.len();
        fwd_sites = json!(nf);
        if nf != 1 {
            warnings.push(format!("template: the forward primer has {nf} exact sites (1 expected)"));
        }
        if let Some(r) = &rev {
            let (r_top, r_bottom) = sites("reverse", &r.seq);
            let nr = r_top.len() + r_bottom.len();
            rev_sites = json!(nr);
            if nr != 1 {
                warnings.push(format!("template: the reverse primer has {nr} exact sites (1 expected)"));
            }
            // A product runs from the 5' end of the primer read on the top strand to the end of
            // the site of the other primer's reverse complement; the two sites do not overlap.
            let mut add = |tops: &[usize], top_len: usize, bottoms: &[usize], bottom_len: usize, orientation: &'static str| {
                for &p in tops {
                    for &q in bottoms {
                        if q >= p + top_len && q + bottom_len - p <= max_amplicon {
                            products.push(Product { start: p, end: q + bottom_len, orientation });
                        }
                    }
                }
            };
            add(&f_top, fwd.seq.len(), &r_bottom, r.seq.len(), "forward");
            add(&r_top, r.seq.len(), &f_bottom, fwd.seq.len(), "reverse");
            products.sort_by_key(|x| (x.end - x.start, x.start));
            products.dedup_by(|x, y| x.start == y.start && x.end == y.end);
            for x in products.iter().take(MAX_PRODUCTS_LISTED) {
                let len = x.end - x.start;
                let gc = 100.0 * gc_count(&t[x.start..x.end]) as f64 / len as f64;
                product_csv.push_str(&format!("{},{},{len},{gc:.4},{}\n", x.start + 1, x.end, x.orientation));
            }
            match products.first() {
                Some(x) => {
                    let len = x.end - x.start;
                    amplicon = [json!(len), json!(x.start + 1), json!(x.end), finite_json(100.0 * gc_count(&t[x.start..x.end]) as f64 / len as f64)];
                    let seq = text(&t[x.start..x.end]);
                    let mut fasta = format!(">amplicon {}..{} {len} bp\n", x.start + 1, x.end);
                    for chunk in seq.as_bytes().chunks(70) {
                        fasta.push_str(&String::from_utf8_lossy(chunk));
                        fasta.push('\n');
                    }
                    let _ = std::fs::write(out("amplicon.fasta"), fasta);
                    if products.len() > 1 {
                        warnings.push(format!("template: {} products up to {max_amplicon} bp; the shortest ({len} bp) is reported", products.len()));
                    }
                }
                None => warnings.push(format!("template: no product up to {max_amplicon} bp (the primers must match exactly, on opposite strands, 3' ends facing)")),
            }
        }
    }
    let n_products = if template.is_some() && rev.is_some() { json!(products.len()) } else { Value::Null };
    let [a_len, a_start, a_end, a_gc] = amplicon;
    v.insert("template_length_bp".into(), template_len);
    v.insert("forward_sites".into(), fwd_sites);
    v.insert("reverse_sites".into(), rev_sites);
    v.insert("amplicon_count".into(), n_products);
    v.insert("amplicon_bp".into(), a_len);
    v.insert("amplicon_start".into(), a_start);
    v.insert("amplicon_end".into(), a_end);
    v.insert("amplicon_gc_pct".into(), a_gc);
    v.insert(
        "products".into(),
        Value::Array(
            products
                .iter()
                .take(MAX_PRODUCTS_LISTED)
                .map(|x| json!({"start": x.start + 1, "end": x.end, "length_bp": x.end - x.start, "top_strand_primer": x.orientation}))
                .collect(),
        ),
    );

    v.insert("primers".into(), Value::Object(primers));
    v.insert("all_ok".into(), json!(warnings.is_empty()));
    v.insert("n_warnings".into(), json!(warnings.len()));
    v.insert("warnings".into(), json!(warnings));

    let _ = std::fs::write(out("primers.csv"), primer_csv);
    let _ = std::fs::write(out("dimers.csv"), dimer_csv);
    let _ = std::fs::write(out("dimers.txt"), dimer_txt);
    if template.is_some() && rev.is_some() {
        let _ = std::fs::write(out("products.csv"), product_csv);
    }
    done(Value::Object(v))
}

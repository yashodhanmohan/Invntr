#![forbid(unsafe_code)]
//! Position weight matrix scan of a DNA/RNA sequence on one or both strands. See
//! instruments/motif_scan/NOTES.md.

use bench_protocol::{Request, done, fail};
use bench_science::bio::{clean_seq, revcomp};
use serde_json::{Value, json};

fn base_idx(c: char) -> Option<usize> {
    match c {
        'A' => Some(0),
        'C' => Some(1),
        'G' => Some(2),
        'T' | 'U' => Some(3),
        _ => None,
    }
}

fn main() {
    let req = Request::read();
    let seq = clean_seq(
        req.str("sequence").unwrap_or_else(|| fail("missing required input 'sequence'", None)),
    );
    let pfm_obj = req
        .inputs
        .get("pfm")
        .and_then(Value::as_object)
        .unwrap_or_else(|| fail("missing required object 'pfm' with keys A, C, G, T", None));
    let pseudo = req.f64("pseudocount").unwrap_or(0.5);
    if !(pseudo.is_finite() && pseudo >= 0.0) {
        fail(&format!("pseudocount must be a finite number of at least 0, got {pseudo}"), None);
    }
    let min_rel = req.f64("min_rel_score").unwrap_or(0.8);
    if !(0.0..=1.0).contains(&min_rel) {
        fail(&format!("min_rel_score must be between 0 and 1, got {min_rel}"), Some("it is the window's score as a fraction of the way from the lowest possible score to the highest"));
    }
    let both = req.bool("scan_both_strands").unwrap_or(true);
    if let Some(c) = seq.chars().find(|&c| !"ACGTU".contains(c) && !"NRYSWKMBDHV".contains(c)) {
        fail(
            &format!("the sequence has the letter '{c}', which is not a nucleotide"),
            Some("give DNA or RNA: A, C, G, T or U, and the IUPAC ambiguity letters (windows that contain one are skipped)"),
        );
    }

    let keys = ["A", "C", "G", "T"];
    let mut rows: [Vec<f64>; 4] = Default::default();
    for (k_i, k) in keys.iter().enumerate() {
        let arr = pfm_obj
            .get(*k)
            .and_then(Value::as_array)
            .unwrap_or_else(|| fail(&format!("pfm missing array for base '{k}'"), None));
        rows[k_i] = arr
            .iter()
            .enumerate()
            .map(|(i, v)| match v.as_f64() {
                Some(x) if x.is_finite() && x >= 0.0 => x,
                _ => fail(&format!("pfm {k}[{i}] is {v}: every entry must be a count (a finite number of at least 0)"), None),
            })
            .collect();
    }
    if let Some(extra) = pfm_obj.keys().find(|k| !keys.contains(&k.as_str())) {
        fail(&format!("pfm has a key '{extra}'; it takes exactly A, C, G and T"), Some("an RNA matrix's U row goes under T"));
    }
    let w = rows[0].len();
    if w == 0 || rows.iter().any(|r| r.len() != w) {
        fail("all PFM rows (A, C, G, T) must have equal non-zero length", None);
    }

    // Build log2-odds PWM against uniform 0.25 background + information content
    let mut pwm = vec![[0.0_f64; 4]; w];
    let mut ic_total = 0.0;
    let mut min_s = 0.0;
    let mut max_s = 0.0;
    for pos in 0..w {
        let col_sum: f64 = (0..4).map(|b| rows[b][pos]).sum();
        let denom = col_sum + 4.0 * pseudo;
        let mut h = 0.0;
        let mut cmin = f64::INFINITY;
        let mut cmax = f64::NEG_INFINITY;
        for b in 0..4 {
            let p = (rows[b][pos] + pseudo) / denom;
            if !(p > 0.0 && p.is_finite()) {
                fail(
                    &format!("pfm column {} gives base {} a probability that is not above zero (count {}, pseudocount {pseudo})", pos + 1, keys[b], rows[b][pos]),
                    Some("the log-odds score of a zero probability is minus infinity: use a pseudocount above 0, or a matrix with no zero count"),
                );
            }
            let lo = (p / 0.25).log2();
            pwm[pos][b] = lo;
            h -= p * p.log2();
            cmin = cmin.min(lo);
            cmax = cmax.max(lo);
        }
        ic_total += (2.0 - h).max(0.0);
        min_s += cmin;
        max_s += cmax;
    }
    let span = max_s - min_s;
    if !(span > 0.0) {
        fail("every column of the motif has the same probability for all four bases, so every window scores the same", Some("a motif with no information cannot rank sites"));
    }

    let mut skipped = 0usize;
    let mut scan = |s: &str, strand: &str| -> Vec<Value> {
        let chars: Vec<char> = s.chars().collect();
        let mut out = Vec::new();
        if chars.len() < w {
            return out;
        }
        for start in 0..=(chars.len() - w) {
            let mut sc = 0.0;
            let mut ok = true;
            for j in 0..w {
                if let Some(bi) = base_idx(chars[start + j]) {
                    sc += pwm[j][bi];
                } else {
                    ok = false;
                    break;
                }
            }
            if !ok {
                skipped += 1;
                continue;
            }
            let rel = (sc - min_s) / span;
            if rel >= min_rel {
                let pos_1 = if strand == "+" {
                    start + 1
                } else {
                    chars.len() - (start + w) + 1
                };
                let matched: String = chars[start..start + w].iter().collect();
                out.push(json!({
                    "position": pos_1,
                    "strand": strand,
                    "score_bits": sc,
                    "rel_score": rel,
                    "matched_seq": matched,
                }));
            }
        }
        out
    };

    let mut hits = scan(&seq, "+");
    if both {
        let rc = revcomp(&seq);
        hits.extend(scan(&rc, "-"));
    }
    hits.sort_by(|a, b| {
        b["rel_score"].as_f64().unwrap_or(0.0).total_cmp(&a["rel_score"].as_f64().unwrap_or(0.0))
    });
    let top_rel = hits.first().and_then(|h| h["rel_score"].as_f64());
    let top_pos = hits.first().and_then(|h| h["position"].as_u64());

    done(json!({
        "motif_width": w,
        "information_content_bits": ic_total,
        "hit_count": hits.len(),
        "skipped_windows": skipped,
        "top_rel_score": top_rel,
        "top_position": top_pos,
        "hits": hits,
    }));
}

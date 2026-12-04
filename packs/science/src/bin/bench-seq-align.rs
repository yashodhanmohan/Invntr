#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use bench_science::bio::{blosum62, clean_seq};
use serde_json::{Value, json};

fn main() {
    let req = Request::read();
    let seq_a = clean_seq(
        req.str("seq_a").unwrap_or_else(|| fail("missing required input 'seq_a'", None)),
    );
    let seq_b = clean_seq(
        req.str("seq_b").unwrap_or_else(|| fail("missing required input 'seq_b'", None)),
    );
    if seq_a.is_empty() || seq_b.is_empty() {
        fail("sequences must be non-empty", None);
    }
    let mode = req.str("mode").unwrap_or("global");
    let seq_type = req.str("seq_type").unwrap_or("protein");
    let match_score = req.inputs.get("match_score").and_then(Value::as_i64).unwrap_or(2) as i32;
    let mismatch_score = req.inputs.get("mismatch_score").and_then(Value::as_i64).unwrap_or(-1) as i32;
    let gap_penalty = req
        .inputs
        .get("gap_penalty")
        .and_then(Value::as_i64)
        .unwrap_or(if seq_type == "protein" { -4 } else { -2 }) as i32;

    let a: Vec<char> = seq_a.chars().collect();
    let b: Vec<char> = seq_b.chars().collect();
    let m = a.len();
    let n = b.len();

    let sub = |ca: char, cb: char| -> i32 {
        if seq_type == "protein" {
            blosum62(ca, cb)
        } else if ca == cb {
            match_score
        } else {
            mismatch_score
        }
    };

    let mut dp = vec![vec![0i32; n + 1]; m + 1];
    let mut bt = vec![vec![0u8; n + 1]; m + 1]; // 1=diag, 2=up, 3=left, 0=stop
    let is_local = mode == "local";

    if !is_local {
        for i in 1..=m {
            dp[i][0] = i as i32 * gap_penalty;
            bt[i][0] = 2;
        }
        for j in 1..=n {
            dp[0][j] = j as i32 * gap_penalty;
            bt[0][j] = 3;
        }
    }

    let mut best_score = i32::MIN;
    let mut best_pos = (m, n);
    if is_local {
        best_score = 0;
        best_pos = (0, 0);
    }

    for i in 1..=m {
        for j in 1..=n {
            let d = dp[i - 1][j - 1] + sub(a[i - 1], b[j - 1]);
            let u = dp[i - 1][j] + gap_penalty;
            let l = dp[i][j - 1] + gap_penalty;
            let mut val = d;
            let mut dir = 1u8;
            if u > val {
                val = u;
                dir = 2;
            }
            if l > val {
                val = l;
                dir = 3;
            }
            if is_local && val < 0 {
                val = 0;
                dir = 0;
            }
            dp[i][j] = val;
            bt[i][j] = dir;
            if is_local && val > best_score {
                best_score = val;
                best_pos = (i, j);
            }
        }
    }

    let (mut i, mut j) = if is_local { best_pos } else { (m, n) };
    let score = if is_local { best_score } else { dp[m][n] };

    let mut aln_a = Vec::new();
    let mut aln_b = Vec::new();
    let mut ops = Vec::new();
    while i > 0 || j > 0 {
        let dir = bt[i][j];
        if is_local && dir == 0 {
            break;
        }
        match dir {
            1 => {
                aln_a.push(a[i - 1]);
                aln_b.push(b[j - 1]);
                ops.push('M');
                i -= 1;
                j -= 1;
            }
            2 => {
                aln_a.push(a[i - 1]);
                aln_b.push('-');
                ops.push('D');
                i -= 1;
            }
            3 => {
                aln_a.push('-');
                aln_b.push(b[j - 1]);
                ops.push('I');
                j -= 1;
            }
            _ => break,
        }
    }
    aln_a.reverse();
    aln_b.reverse();
    ops.reverse();

    let aligned_len = aln_a.len();
    let matches = aln_a
        .iter()
        .zip(aln_b.iter())
        .filter(|&(&ca, &cb)| ca != '-' && ca == cb)
        .count();
    let gaps = aln_a
        .iter()
        .zip(aln_b.iter())
        .filter(|&(&ca, &cb)| ca == '-' || cb == '-')
        .count();
    let identity_pct = if aligned_len > 0 {
        matches as f64 / aligned_len as f64 * 100.0
    } else {
        0.0
    };

    // Build CIGAR string
    let mut cigar = String::new();
    let mut idx = 0;
    while idx < ops.len() {
        let op = ops[idx];
        let mut run = 1;
        while idx + run < ops.len() && ops[idx + run] == op {
            run += 1;
        }
        cigar.push_str(&format!("{run}{op}"));
        idx += run;
    }

    done(json!({
        "mode": mode,
        "seq_type": seq_type,
        "score": score,
        "aligned_length": aligned_len,
        "matches": matches,
        "gaps": gaps,
        "identity_pct": identity_pct,
        "cigar": cigar,
        "aligned_a": aln_a.into_iter().collect::<String>(),
        "aligned_b": aln_b.into_iter().collect::<String>(),
    }));
}

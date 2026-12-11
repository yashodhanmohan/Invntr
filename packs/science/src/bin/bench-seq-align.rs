#![forbid(unsafe_code)]
//! Pairwise alignment with a linear gap penalty: Needleman-Wunsch (global) and Smith-Waterman
//! (local). See instruments/seq_align/NOTES.md.

use bench_protocol::{Request, done, fail};
use bench_science::bio::{blosum62, clean_seq};
use serde_json::{Value, json};

/// Largest size of match_score, mismatch_score and gap_penalty.
const MAX_SCORE: i64 = 100;
/// Most cells of the score table, (len_a + 1) x (len_b + 1); with scores up to 100 in size the
/// total stays far inside a 32-bit integer.
const MAX_CELLS: usize = 25_000_000;

/// IUPAC nucleotide letters that stand for more than one base, plus N. Each scores as a mismatch
/// against every letter, itself included, and never counts as an identity.
const DNA_AMBIGUOUS: &str = "NRYSWKMBDHV";

fn main() {
    let req = Request::read();
    let mode = req.str("mode").unwrap_or("global");
    if mode != "global" && mode != "local" {
        fail(&format!("unknown mode '{mode}'"), Some("use 'global' or 'local'"));
    }
    let seq_type = req.str("seq_type").unwrap_or("protein");
    if seq_type != "protein" && seq_type != "dna" {
        fail(&format!("unknown seq_type '{seq_type}'"), Some("use 'protein' or 'dna' (dna also reads RNA: U is read as T)"));
    }
    let protein = seq_type == "protein";
    let read = |key: &str| -> Vec<char> {
        let raw = clean_seq(req.str(key).unwrap_or_else(|| fail(&format!("missing required input '{key}'"), None)));
        let s: Vec<char> = if protein { raw.chars().collect() } else { raw.replace('U', "T").chars().collect() };
        if s.is_empty() {
            fail(&format!("'{key}' has no letters"), None);
        }
        for &c in &s {
            let ok = if protein { blosum62(c, c).is_some() } else { "ACGT".contains(c) || DNA_AMBIGUOUS.contains(c) };
            if !ok {
                fail(
                    &format!("'{key}' has the letter '{c}', which a {seq_type} alignment here cannot score"),
                    Some(if protein {
                        "protein letters are the 20 amino acids, B, Z, X and * (the NCBI BLOSUM62 alphabet)"
                    } else {
                        "DNA letters are A, C, G, T (U is read as T) and the IUPAC ambiguity letters N, R, Y, S, W, K, M, B, D, H, V"
                    }),
                );
            }
        }
        s
    };
    let a = read("seq_a");
    let b = read("seq_b");
    let int = |name: &str, default: i32| -> i32 {
        match req.inputs.get(name) {
            None | Some(Value::Null) => default,
            Some(v) => match v.as_i64() {
                Some(x) if (-MAX_SCORE..=MAX_SCORE).contains(&x) => x as i32,
                _ => fail(&format!("'{name}' must be a whole number from -{MAX_SCORE} to {MAX_SCORE}, got {v}"), None),
            },
        }
    };
    let match_score = int("match_score", 2);
    let mismatch_score = int("mismatch_score", -1);
    let gap_penalty = int("gap_penalty", if protein { -4 } else { -2 });
    if gap_penalty > 0 {
        fail(
            &format!("gap_penalty must be zero or negative, got {gap_penalty}"),
            Some("it is added to the score once per gap column, so a positive value would reward gaps"),
        );
    }
    let m = a.len();
    let n = b.len();
    if (m + 1).saturating_mul(n + 1) > MAX_CELLS {
        fail(
            &format!("sequences too long ({m} and {n} letters): ({m} + 1) x ({n} + 1) must be at most {MAX_CELLS} cells"),
            Some("the whole score table is kept in memory; align shorter pieces"),
        );
    }

    let sub = |ca: char, cb: char| -> i32 {
        if protein {
            blosum62(ca, cb).expect("letters checked above")
        } else if ca == cb && !DNA_AMBIGUOUS.contains(ca) {
            match_score
        } else {
            mismatch_score
        }
    };
    // Same letter, and a letter that names one residue (not X, B or Z; not an IUPAC ambiguity).
    let identical = |ca: char, cb: char| -> bool { ca == cb && if protein { !"XBZ".contains(ca) } else { !DNA_AMBIGUOUS.contains(ca) } };

    let mut dp = vec![vec![0i32; n + 1]; m + 1];
    let mut bt = vec![vec![0u8; n + 1]; m + 1]; // 1=diag, 2=up (gap in b), 3=left (gap in a), 0=stop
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

    let mut best_score = 0;
    let mut best_pos = (0, 0);

    for i in 1..=m {
        for j in 1..=n {
            let d = dp[i - 1][j - 1] + sub(a[i - 1], b[j - 1]);
            let u = dp[i - 1][j] + gap_penalty;
            let l = dp[i][j - 1] + gap_penalty;
            // Ties keep the first of diagonal, up, left.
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
            // Smith-Waterman: a cell that scores zero or less starts afresh, so the traceback
            // stops at the first zero cell and never carries a prefix that adds nothing.
            if is_local && val <= 0 {
                val = 0;
                dir = 0;
            }
            dp[i][j] = val;
            bt[i][j] = dir;
            // The first cell, row by row, that reaches the best score ends the local alignment.
            if is_local && val > best_score {
                best_score = val;
                best_pos = (i, j);
            }
        }
    }

    let (mut i, mut j) = if is_local { best_pos } else { (m, n) };
    let (end_i, end_j) = (i, j);
    let score = if is_local { best_score } else { dp[m][n] };

    let mut aln_a = Vec::new();
    let mut aln_b = Vec::new();
    let mut ops = Vec::new();
    while i > 0 || j > 0 {
        match bt[i][j] {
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
    let matches = aln_a.iter().zip(aln_b.iter()).filter(|&(&ca, &cb)| ca != '-' && identical(ca, cb)).count();
    let gaps = aln_a.iter().zip(aln_b.iter()).filter(|&(&ca, &cb)| ca == '-' || cb == '-').count();
    let identity_pct = if aligned_len > 0 { json!(matches as f64 / aligned_len as f64 * 100.0) } else { Value::Null };
    // 1-based, inclusive positions of the aligned stretch in each sequence; null when a local
    // alignment is empty (no pair scores above zero).
    let span = |from: usize, to: usize| if aligned_len == 0 { (Value::Null, Value::Null) } else { (json!(from + 1), json!(to)) };
    let (a_start, a_end) = span(i, end_i);
    let (b_start, b_end) = span(j, end_j);

    // CIGAR: M = a letter of a against a letter of b, D = a letter of a against a gap,
    // I = a gap against a letter of b.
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
        "a_start": a_start,
        "a_end": a_end,
        "b_start": b_start,
        "b_end": b_end,
        "aligned_a": aln_a.into_iter().collect::<String>(),
        "aligned_b": aln_b.into_iter().collect::<String>(),
    }));
}

//! Zuker-Stiegler O(N^3) minimum free energy (MFE) RNA secondary-structure prediction
//! with exact deterministic traceback.

use crate::energy::{
    ext_branch_penalty, hairpin_energy, loop_energy, ml_branch_penalty, ml_closing_penalty,
    pairs_to_dot_bracket, MAX_LOOP, MIN_HAIRPIN,
};
use crate::params::{Base, DangleMode, Pair, Params, INF_ENERGY};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VChoice {
    None,
    Hairpin,
    Loop(u16, u16),
    Multi(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum M1Choice {
    None,
    Pair,
    ExtendRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MChoice {
    None,
    Single(u16),
    Split(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WChoice {
    Unpaired,
    Pair(u16),
}

/// Result of Zuker-Stiegler MFE folding.
pub struct MfeResult {
    pub mfe_kcal_mol: f64,
    pub pairs: Vec<(usize, usize)>,
    pub dot_bracket: String,
}

/// Compute the exact MFE secondary structure and free energy (kcal/mol) under Turner 2004.
pub fn fold_mfe(seq: &[Base], params: &Params, dangle: DangleMode) -> MfeResult {
    let n = seq.len();
    if n <= MIN_HAIRPIN + 1 {
        return MfeResult {
            mfe_kcal_mol: 0.0,
            pairs: Vec::new(),
            dot_bracket: ".".repeat(n),
        };
    }

    let sz = n * n;
    let mut v = vec![INF_ENERGY; sz];
    let mut m1 = vec![INF_ENERGY; sz];
    let mut m = vec![INF_ENERGY; sz];
    let mut v_ptr = vec![VChoice::None; sz];
    let mut m1_ptr = vec![M1Choice::None; sz];
    let mut m_ptr = vec![MChoice::None; sz];

    let idx = |i: usize, j: usize| i * n + j;
    let inf_cut = INF_ENERGY * 0.5;

    // Fill tables in order of increasing span len = j - i.
    for len in (MIN_HAIRPIN + 1)..n {
        for i in 0..(n - len) {
            let j = i + len;
            let ij = idx(i, j);

            // 1. V(i, j): region [i, j] closed by canonical pair (i, j).
            if Pair::from_bases(seq[i], seq[j]).is_some() {
                let mut best = hairpin_energy(seq, i, j, params);
                let mut best_ptr = VChoice::Hairpin;

                // Stack, bulge, or internal loop with inner pair (p, q).
                if j >= i + MIN_HAIRPIN + 3 {
                    let p_max = (j - MIN_HAIRPIN - 2).min(i + 1 + MAX_LOOP);
                    for p in (i + 1)..=p_max {
                        let n1 = p - i - 1;
                        let rem = MAX_LOOP - n1;
                        let q_min = (p + MIN_HAIRPIN + 1).max(j.saturating_sub(1 + rem));
                        for q in q_min..j {
                            let vpq = v[idx(p, q)];
                            if vpq >= inf_cut {
                                continue;
                            }
                            let cand = loop_energy(seq, i, j, p, q, params) + vpq;
                            if cand < best {
                                best = cand;
                                best_ptr = VChoice::Loop(p as u16, q as u16);
                            }
                        }
                    }
                }

                // Multibranch loop with >= 2 inner branches (needs at least 2 * 5 = 10 bases inside).
                if j >= i + 2 * (MIN_HAIRPIN + 2) + 1 {
                    let close_pen = ml_closing_penalty(seq, i, j, params, dangle);
                    let k_start = i + MIN_HAIRPIN + 3;
                    let k_end = j - MIN_HAIRPIN - 2;
                    for k in k_start..=k_end {
                        let left = m[idx(i + 1, k - 1)];
                        let right = m1[idx(k, j - 1)];
                        if left < inf_cut && right < inf_cut {
                            let cand = close_pen + left + right;
                            if cand < best {
                                best = cand;
                                best_ptr = VChoice::Multi(k as u16);
                            }
                        }
                    }
                }

                v[ij] = best;
                v_ptr[ij] = best_ptr;
            }

            // 2. M1(i, j): exactly one branch starting at i, followed by trailing unpaired bases.
            // Only valid inside a multibranch loop (so i > 0 and j + 1 < n).
            if i > 0 && j + 1 < n {
                let mut best_m1 = INF_ENERGY;
                let mut best_m1_ptr = M1Choice::None;

                if v[ij] < inf_cut {
                    let cand = v[ij] + ml_branch_penalty(seq, i, j, params, dangle);
                    if cand < best_m1 {
                        best_m1 = cand;
                        best_m1_ptr = M1Choice::Pair;
                    }
                }
                if j > i + MIN_HAIRPIN + 1 {
                    let prev = m1[idx(i, j - 1)];
                    if prev < inf_cut {
                        let cand = prev + params.ml_b;
                        if cand < best_m1 {
                            best_m1 = cand;
                            best_m1_ptr = M1Choice::ExtendRight;
                        }
                    }
                }
                m1[ij] = best_m1;
                m1_ptr[ij] = best_m1_ptr;

                // 3. M(i, j): >= 1 branch in [i, j], split at the rightmost branch starting at k.
                let mut best_m = INF_ENERGY;
                let mut best_m_ptr = MChoice::None;
                let k_max = j - (MIN_HAIRPIN + 1);
                for k in i..=k_max {
                    let right = m1[idx(k, j)];
                    if right >= inf_cut {
                        continue;
                    }
                    // Single branch in [i, j] with (k - i) leading unpaired nucleotides.
                    let cand_single = ((k - i) as f64) * params.ml_b + right;
                    if cand_single < best_m {
                        best_m = cand_single;
                        best_m_ptr = MChoice::Single(k as u16);
                    }
                    // >= 2 branches in [i, j].
                    if k >= i + MIN_HAIRPIN + 2 {
                        let left = m[idx(i, k - 1)];
                        if left < inf_cut {
                            let cand_split = left + right;
                            if cand_split < best_m {
                                best_m = cand_split;
                                best_m_ptr = MChoice::Split(k as u16);
                            }
                        }
                    }
                }
                m[ij] = best_m;
                m_ptr[ij] = best_m_ptr;
            }
        }
    }

    // 4. Exterior loop prefix W(j) for [0, j].
    let mut w = vec![0.0_f64; n];
    let mut w_ptr = vec![WChoice::Unpaired; n];
    for j in 0..n {
        let mut best = if j == 0 { 0.0 } else { w[j - 1] };
        let mut best_ptr = WChoice::Unpaired;
        if j >= MIN_HAIRPIN + 1 {
            for i in 0..=(j - MIN_HAIRPIN - 1) {
                let vij = v[idx(i, j)];
                if vij >= inf_cut {
                    continue;
                }
                let prefix = if i == 0 { 0.0 } else { w[i - 1] };
                let cand = prefix + vij + ext_branch_penalty(seq, i, j, params, dangle);
                if cand < best {
                    best = cand;
                    best_ptr = WChoice::Pair(i as u16);
                }
            }
        }
        w[j] = best;
        w_ptr[j] = best_ptr;
    }

    // 5. Deterministic traceback.
    let mut pairs = Vec::new();
    trace_w(n - 1, n, &w_ptr, &v_ptr, &m1_ptr, &m_ptr, &mut pairs);
    pairs.sort_unstable();
    let dot_bracket = pairs_to_dot_bracket(n, &pairs);

    MfeResult {
        mfe_kcal_mol: w[n - 1],
        pairs,
        dot_bracket,
    }
}

fn trace_w(
    j: usize,
    n: usize,
    w_ptr: &[WChoice],
    v_ptr: &[VChoice],
    m1_ptr: &[M1Choice],
    m_ptr: &[MChoice],
    pairs: &mut Vec<(usize, usize)>,
) {
    match w_ptr[j] {
        WChoice::Unpaired => {
            if j > 0 {
                trace_w(j - 1, n, w_ptr, v_ptr, m1_ptr, m_ptr, pairs);
            }
        }
        WChoice::Pair(i_u16) => {
            let i = i_u16 as usize;
            if i > 0 {
                trace_w(i - 1, n, w_ptr, v_ptr, m1_ptr, m_ptr, pairs);
            }
            trace_v(i, j, n, v_ptr, m1_ptr, m_ptr, pairs);
        }
    }
}

fn trace_v(
    i: usize,
    j: usize,
    n: usize,
    v_ptr: &[VChoice],
    m1_ptr: &[M1Choice],
    m_ptr: &[MChoice],
    pairs: &mut Vec<(usize, usize)>,
) {
    pairs.push((i, j));
    match v_ptr[i * n + j] {
        VChoice::Hairpin | VChoice::None => {}
        VChoice::Loop(p, q) => {
            trace_v(p as usize, q as usize, n, v_ptr, m1_ptr, m_ptr, pairs);
        }
        VChoice::Multi(k_u16) => {
            let k = k_u16 as usize;
            trace_m(i + 1, k - 1, n, v_ptr, m1_ptr, m_ptr, pairs);
            trace_m1(k, j - 1, n, v_ptr, m1_ptr, m_ptr, pairs);
        }
    }
}

fn trace_m1(
    i: usize,
    j: usize,
    n: usize,
    v_ptr: &[VChoice],
    m1_ptr: &[M1Choice],
    m_ptr: &[MChoice],
    pairs: &mut Vec<(usize, usize)>,
) {
    match m1_ptr[i * n + j] {
        M1Choice::Pair => trace_v(i, j, n, v_ptr, m1_ptr, m_ptr, pairs),
        M1Choice::ExtendRight => trace_m1(i, j - 1, n, v_ptr, m1_ptr, m_ptr, pairs),
        M1Choice::None => {}
    }
}

fn trace_m(
    i: usize,
    j: usize,
    n: usize,
    v_ptr: &[VChoice],
    m1_ptr: &[M1Choice],
    m_ptr: &[MChoice],
    pairs: &mut Vec<(usize, usize)>,
) {
    match m_ptr[i * n + j] {
        MChoice::Single(k_u16) => trace_m1(k_u16 as usize, j, n, v_ptr, m1_ptr, m_ptr, pairs),
        MChoice::Split(k_u16) => {
            let k = k_u16 as usize;
            trace_m(i, k - 1, n, v_ptr, m1_ptr, m_ptr, pairs);
            trace_m1(k, j, n, v_ptr, m1_ptr, m_ptr, pairs);
        }
        MChoice::None => {}
    }
}

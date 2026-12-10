//! McCaskill (1990) O(N^3) overflow-safe inside-outside partition function,
//! equilibrium base-pair probabilities, ensemble diversity, centroid structure,
//! and maximum expected accuracy (MEA) structure.

use crate::energy::{
    ext_branch_penalty, hairpin_energy, loop_energy, ml_branch_penalty, ml_closing_penalty,
    pairs_to_dot_bracket, structure_free_energy, MAX_LOOP, MIN_HAIRPIN,
};
use crate::params::{Base, DangleMode, Pair, Params, INF_ENERGY};

/// Result of McCaskill partition function and ensemble analysis.
pub struct PartitionResult {
    pub ensemble_free_energy_kcal_mol: f64,
    pub mfe_probability: f64,
    pub ensemble_diversity: f64,
    pub centroid_structure: String,
    pub centroid_free_energy_kcal_mol: f64,
    pub centroid_distance: f64,
    pub mea_structure: String,
    pub mea_score: f64,
    pub mea_free_energy_kcal_mol: f64,
    pub mean_unpaired_probability: f64,
    /// Full upper-triangular base-pair probability matrix (`prob[i * n + j]` for `i < j`).
    pub prob_matrix: Vec<f64>,
}

/// Compute the exact McCaskill partition function and base-pair probabilities under Turner 2004.
pub fn compute_partition(
    seq: &[Base],
    params: &Params,
    dangle: DangleMode,
    mfe_kcal_mol: f64,
) -> PartitionResult {
    let n = seq.len();
    if n <= MIN_HAIRPIN + 1 {
        return PartitionResult {
            ensemble_free_energy_kcal_mol: 0.0,
            mfe_probability: 1.0,
            ensemble_diversity: 0.0,
            centroid_structure: ".".repeat(n),
            centroid_free_energy_kcal_mol: 0.0,
            centroid_distance: 0.0,
            mea_structure: ".".repeat(n),
            mea_score: n as f64,
            mea_free_energy_kcal_mol: 0.0,
            mean_unpaired_probability: 1.0,
            prob_matrix: vec![0.0; n * n],
        };
    }

    let rt = params.rt;
    let inv_rt = 1.0 / rt;
    let inf_cut = INF_ENERGY * 0.5;

    // Per-nucleotide exponential scaling so the MFE structure has scaled weight ~1.0,
    // preventing f64 overflow/underflow for sequences up to N = 600 at any T in [273.15, 373.15] K.
    let scale_e = mfe_kcal_mol.min(0.0) / (n as f64);
    let sigma = libm::exp(scale_e * inv_rt);
    let wb = libm::exp(-params.ml_b * inv_rt) * sigma;

    let mut sigma_pow = vec![1.0_f64; n + 1];
    let mut wb_pow = vec![1.0_f64; n + 1];
    for k in 1..=n {
        sigma_pow[k] = sigma_pow[k - 1] * sigma;
        wb_pow[k] = wb_pow[k - 1] * wb;
    }

    let boltz = |e: f64| -> f64 {
        if e >= inf_cut {
            0.0
        } else {
            libm::exp(-e * inv_rt)
        }
    };

    let sz = n * n;
    let idx = |i: usize, j: usize| i * n + j;

    // Precompute canonical pairing mask and branch Boltzmann weights.
    let mut can_pair = vec![false; sz];
    let mut w_ext = vec![0.0_f64; sz];
    let mut w_ml_br = vec![0.0_f64; sz];
    let mut w_ml_cl = vec![0.0_f64; sz];
    for i in 0..n {
        for j in (i + MIN_HAIRPIN + 1)..n {
            if Pair::from_bases(seq[i], seq[j]).is_some() {
                let ij = idx(i, j);
                can_pair[ij] = true;
                w_ext[ij] = boltz(ext_branch_penalty(seq, i, j, params, dangle));
                if i > 0 && j + 1 < n {
                    w_ml_br[ij] = boltz(ml_branch_penalty(seq, i, j, params, dangle));
                }
                if j >= i + 2 * (MIN_HAIRPIN + 2) + 1 {
                    w_ml_cl[ij] = boltz(ml_closing_penalty(seq, i, j, params, dangle))
                        * sigma_pow[2];
                }
            }
        }
    }

    // --- 1. Inside recursion ---
    let mut qb = vec![0.0_f64; sz];
    let mut qm1 = vec![0.0_f64; sz];
    let mut qm = vec![0.0_f64; sz];

    for len in (MIN_HAIRPIN + 1)..n {
        for i in 0..(n - len) {
            let j = i + len;
            let ij = idx(i, j);

            if can_pair[ij] {
                // Hairpin contribution.
                let mut sum = boltz(hairpin_energy(seq, i, j, params)) * sigma_pow[len + 1];

                // Stack, bulge, and internal loop contributions.
                if j >= i + MIN_HAIRPIN + 3 {
                    let p_max = (j - MIN_HAIRPIN - 2).min(i + 1 + MAX_LOOP);
                    for p in (i + 1)..=p_max {
                        let n1 = p - i - 1;
                        let rem = MAX_LOOP - n1;
                        let q_min = (p + MIN_HAIRPIN + 1).max(j.saturating_sub(1 + rem));
                        for q in q_min..j {
                            let qbpq = qb[idx(p, q)];
                            if qbpq == 0.0 {
                                continue;
                            }
                            let consumed = (p - i) + (j - q);
                            sum += boltz(loop_energy(seq, i, j, p, q, params))
                                * sigma_pow[consumed]
                                * qbpq;
                        }
                    }
                }

                // Multibranch loop contribution (>= 2 inner branches).
                if j >= i + 2 * (MIN_HAIRPIN + 2) + 1 {
                    let w_cl = w_ml_cl[ij];
                    if w_cl > 0.0 {
                        let mut ml_sum = 0.0;
                        let k_start = i + MIN_HAIRPIN + 3;
                        let k_end = j - MIN_HAIRPIN - 2;
                        for k in k_start..=k_end {
                            ml_sum += qm[idx(i + 1, k - 1)] * qm1[idx(k, j - 1)];
                        }
                        sum += w_cl * ml_sum;
                    }
                }

                qb[ij] = sum;
            }

            if i > 0 && j + 1 < n {
                let mut v_m1 = if can_pair[ij] {
                    qb[ij] * w_ml_br[ij]
                } else {
                    0.0
                };
                if j > i + MIN_HAIRPIN + 1 {
                    v_m1 += qm1[idx(i, j - 1)] * wb;
                }
                qm1[ij] = v_m1;

                let mut v_m = 0.0;
                let k_max = j - (MIN_HAIRPIN + 1);
                for k in i..=k_max {
                    let right = qm1[idx(k, j)];
                    if right == 0.0 {
                        continue;
                    }
                    let mut left = wb_pow[k - i];
                    if k >= i + MIN_HAIRPIN + 2 {
                        left += qm[idx(i, k - 1)];
                    }
                    v_m += left * right;
                }
                qm[ij] = v_m;
            }
        }
    }

    // Prefix partition function qpref[j] for [0, j], and suffix qsuff[i] for [i, n - 1].
    let mut qpref = vec![0.0_f64; n];
    for j in 0..n {
        let mut s = if j == 0 { sigma } else { qpref[j - 1] * sigma };
        if j >= MIN_HAIRPIN + 1 {
            for i in 0..=(j - MIN_HAIRPIN - 1) {
                let ij = idx(i, j);
                if can_pair[ij] {
                    let prev = if i == 0 { 1.0 } else { qpref[i - 1] };
                    s += prev * qb[ij] * w_ext[ij];
                }
            }
        }
        qpref[j] = s;
    }

    let mut qsuff = vec![0.0_f64; n + 1];
    qsuff[n] = 1.0;
    for i in (0..n).rev() {
        let mut s = qsuff[i + 1] * sigma;
        for j in (i + MIN_HAIRPIN + 1)..n {
            let ij = idx(i, j);
            if can_pair[ij] {
                s += qb[ij] * w_ext[ij] * qsuff[j + 1];
            }
        }
        qsuff[i] = s;
    }

    let q_scaled = qpref[n - 1];
    // Exact ensemble free energy: G_ens = -RT ln(Q) = N * scale_e - RT * ln(Q_scaled).
    let ensemble_free_energy_kcal_mol = (n as f64) * scale_e - rt * libm::log(q_scaled);
    let mfe_probability = libm::exp(-(mfe_kcal_mol - ensemble_free_energy_kcal_mol) * inv_rt)
        .clamp(0.0, 1.0);

    // --- 2. Outside recursion (McCaskill 1990) ---
    let mut zout = vec![0.0_f64; sz];
    let mut aux_a = vec![0.0_f64; sz];
    let mut aux_b = vec![0.0_f64; sz];

    // Iterate i increasing, j decreasing: every enclosing pair (p, q) with p < i, q > j is already computed.
    for i in 0..n {
        for j in ((i + MIN_HAIRPIN + 1)..n).rev() {
            let ij = idx(i, j);
            if !can_pair[ij] {
                continue;
            }

            // (a) Exterior pair contribution.
            let prev = if i == 0 { 1.0 } else { qpref[i - 1] };
            let mut z = prev * w_ext[ij] * qsuff[j + 1];

            // (b) Stack / bulge / internal loop from enclosing pair (p, q).
            if i > 0 && j + 1 < n {
                let p_min = i.saturating_sub(1 + MAX_LOOP);
                for p in p_min..i {
                    let n1 = i - p - 1;
                    let rem = MAX_LOOP - n1;
                    let q_max = (j + 1 + rem).min(n - 1);
                    for q in (j + 1)..=q_max {
                        let zpq = zout[idx(p, q)];
                        if zpq == 0.0 {
                            continue;
                        }
                        let consumed = (i - p) + (q - j);
                        z += zpq
                            * boltz(loop_energy(seq, p, q, i, j, params))
                            * sigma_pow[consumed];
                    }
                }

                // (c) Multibranch loop from enclosing pair (p, q) using O(N^3) auxiliary arrays A and B.
                let w_br = w_ml_br[ij];
                if w_br > 0.0 {
                    let mut ml_z = 0.0;
                    for p in 0..i {
                        let gap = i - p - 1;
                        let qm_left = if gap >= MIN_HAIRPIN + 2 {
                            qm[idx(p + 1, i - 1)]
                        } else {
                            0.0
                        };
                        let qm0_left = wb_pow[gap] + qm_left;
                        let pj = idx(p, j);
                        ml_z += qm_left * aux_a[pj] + qm0_left * aux_b[pj];
                    }
                    z += w_br * ml_z;
                }
            }

            zout[ij] = z;
        }

        // Row i of zout is now complete; populate aux_a[i, *] and aux_b[i, *] for later rows (> i).
        // aux_a[i, j] = sum_{q > j} zc(i, q) * wb_pow[q - j - 1]
        let mut running_a = 0.0;
        for j in (i + 1..(n - 1)).rev() {
            let iq = idx(i, j + 1);
            let zc = if can_pair[iq] {
                zout[iq] * w_ml_cl[iq]
            } else {
                0.0
            };
            running_a = zc + running_a * wb;
            aux_a[idx(i, j)] = running_a;
        }

        // aux_b[i, j] = sum_{q >= j + 6} zc(i, q) * qm[j + 1, q - 1]
        let q_min_ml = i + 2 * (MIN_HAIRPIN + 2) + 1;
        for q in q_min_ml..n {
            let iq = idx(i, q);
            if !can_pair[iq] {
                continue;
            }
            let zc = zout[iq] * w_ml_cl[iq];
            if zc == 0.0 {
                continue;
            }
            let j_end = q - (MIN_HAIRPIN + 2);
            for j in (i + MIN_HAIRPIN + 2)..=j_end {
                aux_b[idx(i, j)] += zc * qm[idx(j + 1, q - 1)];
            }
        }
    }

    // --- 3. Base-pair probabilities and ensemble metrics ---
    let mut prob_matrix = vec![0.0_f64; sz];
    let mut unpaired_prob = vec![1.0_f64; n];
    let mut ensemble_diversity = 0.0;
    let mut centroid_pairs = Vec::new();
    let mut centroid_distance = 0.0;

    for i in 0..n {
        for j in (i + MIN_HAIRPIN + 1)..n {
            let ij = idx(i, j);
            if !can_pair[ij] {
                continue;
            }
            let p = ((qb[ij] * zout[ij]) / q_scaled).clamp(0.0, 1.0);
            prob_matrix[ij] = p;
            unpaired_prob[i] -= p;
            unpaired_prob[j] -= p;
            ensemble_diversity += 2.0 * p * (1.0 - p);
            if p > 0.5 {
                centroid_pairs.push((i, j));
                centroid_distance += 1.0 - p;
            } else {
                centroid_distance += p;
            }
        }
    }

    for q in &mut unpaired_prob {
        *q = q.clamp(0.0, 1.0);
    }
    let mean_unpaired_probability = unpaired_prob.iter().sum::<f64>() / (n as f64);

    let centroid_structure = pairs_to_dot_bracket(n, &centroid_pairs);
    let centroid_free_energy_kcal_mol =
        structure_free_energy(seq, &centroid_pairs, params, dangle);

    // --- 4. MEA (gamma = 1.0) structure via Nussinov-style O(N^3) DP ---
    let (mea_pairs, mea_score) = compute_mea(n, &prob_matrix, &unpaired_prob);
    let mea_structure = pairs_to_dot_bracket(n, &mea_pairs);
    let mea_free_energy_kcal_mol = structure_free_energy(seq, &mea_pairs, params, dangle);

    PartitionResult {
        ensemble_free_energy_kcal_mol,
        mfe_probability,
        ensemble_diversity,
        centroid_structure,
        centroid_free_energy_kcal_mol,
        centroid_distance,
        mea_structure,
        mea_score,
        mea_free_energy_kcal_mol,
        mean_unpaired_probability,
        prob_matrix,
    }
}

#[derive(Debug, Clone, Copy)]
enum MeaChoice {
    UnpairedRight,
    Pair(u16),
}

fn compute_mea(n: usize, prob_matrix: &[f64], unpaired_prob: &[f64]) -> (Vec<(usize, usize)>, f64) {
    let sz = n * n;
    let idx = |i: usize, j: usize| i * n + j;
    let mut dp = vec![0.0_f64; sz];
    let mut ptr = vec![MeaChoice::UnpairedRight; sz];

    for i in 0..n {
        dp[idx(i, i)] = unpaired_prob[i];
    }

    for len in 1..n {
        for i in 0..(n - len) {
            let j = i + len;
            let mut best = dp[idx(i, j - 1)] + unpaired_prob[j];
            let mut best_ptr = MeaChoice::UnpairedRight;

            if len >= MIN_HAIRPIN + 1 {
                for k in i..=(j - MIN_HAIRPIN - 1) {
                    let pkj = prob_matrix[idx(k, j)];
                    if pkj <= 0.0 {
                        continue;
                    }
                    let left = if k > i { dp[idx(i, k - 1)] } else { 0.0 };
                    let inner = dp[idx(k + 1, j - 1)];
                    let cand = left + 2.0 * pkj + inner;
                    if cand > best {
                        best = cand;
                        best_ptr = MeaChoice::Pair(k as u16);
                    }
                }
            }

            dp[idx(i, j)] = best;
            ptr[idx(i, j)] = best_ptr;
        }
    }

    let mut pairs = Vec::new();
    fn trace(i: usize, j: usize, n: usize, ptr: &[MeaChoice], pairs: &mut Vec<(usize, usize)>) {
        if i >= j {
            return;
        }
        match ptr[i * n + j] {
            MeaChoice::UnpairedRight => {
                trace(i, j - 1, n, ptr, pairs);
            }
            MeaChoice::Pair(k_u16) => {
                let k = k_u16 as usize;
                if k > i {
                    trace(i, k - 1, n, ptr, pairs);
                }
                pairs.push((k, j));
                if k + 1 < j {
                    trace(k + 1, j - 1, n, ptr, pairs);
                }
            }
        }
    }
    trace(0, n - 1, n, &ptr, &mut pairs);
    pairs.sort_unstable();
    (pairs, dp[idx(0, n - 1)])
}

//! Turner 2004 loop free energy functions and exact secondary-structure scoring.

use crate::params::{Base, DangleMode, Pair, Params, INF_ENERGY};

/// Minimum number of unpaired nucleotides in a hairpin loop (Turner 2004).
pub const MIN_HAIRPIN: usize = 3;

/// Maximum total unpaired nucleotides in an internal or bulge loop during O(N^3) DP.
pub const MAX_LOOP: usize = 30;

/// Free energy (kcal/mol) of a hairpin loop closed by canonical pair `(i, j)`.
///
/// NNDB Turner 2004 section 5: special loops (3, 4, 6 unpaired) take their tabulated value;
/// 3-nt loops get initiation (+ all-C penalty); longer loops get initiation + terminal
/// mismatch + UU/GA and GG first-mismatch bonuses + special GU closure + all-C penalty.
/// The AU/GU helix-end penalty of the closing pair is added in every case.
#[inline]
pub fn hairpin_energy(seq: &[Base], i: usize, j: usize, params: &Params) -> f64 {
    debug_assert!(j > i + MIN_HAIRPIN);
    let Some(pair) = Pair::from_bases(seq[i], seq[j]) else {
        return INF_ENERGY;
    };
    let m = j - i - 1;
    let end_pen = params.helix_end[pair.idx()];

    if m == 3 || m == 4 || m == 6 {
        let slice = &seq[i..=j];
        for (pat, val) in &params.special_hairpins {
            if slice == pat.as_slice() {
                return *val + end_pen;
            }
        }
    }

    let init = params.hairpin_init(m);
    let all_c = seq[i + 1..j].iter().all(|&b| b == Base::C);

    if m == 3 {
        let c_pen = if all_c { params.hp_penalty_c3 } else { 0.0 };
        return end_pen + init + c_pen;
    }

    let x = seq[i + 1];
    let y = seq[j - 1];
    let mut e = end_pen + init + params.terminal_mismatch[pair.idx()][x.idx()][y.idx()];
    // UU or GA first mismatch (G on the 5' side of the loop, A on the 3' side; not AG).
    if (x == Base::U && y == Base::U) || (x == Base::G && y == Base::A) {
        e += params.hp_bonus_uu_ga;
    }
    if x == Base::G && y == Base::G {
        e += params.hp_bonus_gg;
    }
    // Special GU closure: G-U closing pair (not U-G) whose G is preceded by two Gs.
    if i >= 2 && seq[i - 2] == Base::G && seq[i - 1] == Base::G && seq[i] == Base::G && seq[j] == Base::U {
        e += params.hp_bonus_special_gu;
    }
    if all_c {
        e += params.hp_penalty_all_c_a * (m as f64) + params.hp_penalty_all_c_b;
    }
    e
}

/// Free energy (kcal/mol) of a stack, bulge, or internal loop enclosed by outer pair `(i, j)`
/// and inner pair `(p, q)` with `i < p < q < j`.
#[inline]
pub fn loop_energy(
    seq: &[Base],
    i: usize,
    j: usize,
    p: usize,
    q: usize,
    params: &Params,
) -> f64 {
    debug_assert!(i < p && p < q && q < j);
    let (Some(outer), Some(inner)) = (
        Pair::from_bases(seq[i], seq[j]),
        Pair::from_bases(seq[p], seq[q]),
    ) else {
        return INF_ENERGY;
    };

    let n1 = p - i - 1;
    let n2 = j - q - 1;

    // 1. Canonical base-pair stack.
    if n1 == 0 && n2 == 0 {
        return params.stack[outer.idx()][seq[p].idx()][seq[q].idx()];
    }

    // 2. Bulge loop (one side has 0 unpaired nucleotides).
    if n1 == 0 || n2 == 0 {
        let n = n1 + n2;
        let init = params.bulge_init(n);
        if n == 1 {
            // Helical stacking continues across a 1-nt bulge; no terminal AU/GU penalty.
            // The macrostate `-RT ln(number of states)` term of NNDB section 6.1 is not added
            // to single microstates: each shifted bulge position is its own structure in the
            // partition function, so their Boltzmann weights already sum to that degeneracy.
            let mut e = init + params.stack[outer.idx()][seq[p].idx()][seq[q].idx()];
            let is_c_bulge = if n1 == 1 {
                seq[i + 1] == Base::C && (seq[i] == Base::C || seq[p] == Base::C)
            } else {
                seq[j - 1] == Base::C && (seq[j] == Base::C || seq[q] == Base::C)
            };
            if is_c_bulge {
                e += params.c_bulge_bonus;
            }
            return e;
        }
        // n > 1: helix interrupted; AU/GU end penalty on both closing pairs.
        return init + params.helix_end[outer.idx()] + params.helix_end[inner.flip().idx()];
    }

    // 3. Internal loop (n1 >= 1 and n2 >= 1). No helix-end penalty: the 1x1, 1x2 and 2x2
    // tables include the AU/GU closure, generic loops add `internal_closure` per AU/GU pair.
    let inner_rev = inner.flip();

    if n1 == 1 && n2 == 1 {
        return params.int11[outer.idx()][inner.idx()][seq[i + 1].idx()][seq[j - 1].idx()];
    }
    if n1 == 1 && n2 == 2 {
        return params.int21[outer.idx()][inner.idx()][seq[q + 1].idx()][seq[i + 1].idx()]
            [seq[j - 1].idx()];
    }
    if n1 == 2 && n2 == 1 {
        // Rotate 180 degrees so the 1-nt side is on top (5' -> 3').
        let outer_rev = outer.flip();
        return params.int21[inner_rev.idx()][outer_rev.idx()][seq[i + 1].idx()][seq[q + 1].idx()]
            [seq[p - 1].idx()];
    }
    if n1 == 2 && n2 == 2 {
        let row = seq[i + 1].idx() * 4 + seq[j - 1].idx();
        let col = seq[i + 2].idx() * 4 + seq[j - 2].idx();
        return params.int22[outer.idx()][inner.idx()][row][col];
    }

    // Generic internal loop (n >= 4, excluding 2x2).
    let n = n1 + n2;
    let init = params.internal_init(n);
    let asym = n1.abs_diff(n2) as f64 * params.internal_asym;
    let mismatch = if n1 == 1 || n2 == 1 {
        &params.mismatch_1xn
    } else if (n1 == 2 && n2 == 3) || (n1 == 3 && n2 == 2) {
        &params.mismatch_2x3
    } else {
        &params.mismatch_other
    };
    let mm_outer = mismatch[outer.idx()][seq[i + 1].idx()][seq[j - 1].idx()];
    let mm_inner = mismatch[inner_rev.idx()][seq[q + 1].idx()][seq[p - 1].idx()];
    let closure = params.internal_closure[outer.idx()] + params.internal_closure[inner_rev.idx()];

    init + asym + mm_outer + mm_inner + closure
}

/// Exterior-loop branch energy for closing pair `(i, j)` (helix end penalty + optional d2 dangles).
#[inline]
pub fn ext_branch_penalty(
    seq: &[Base],
    i: usize,
    j: usize,
    params: &Params,
    dangle: DangleMode,
) -> f64 {
    let Some(ext_pair) = Pair::from_bases(seq[j], seq[i]) else {
        return INF_ENERGY;
    };
    let mut e = params.helix_end[ext_pair.idx()];
    if dangle == DangleMode::D2 {
        if i > 0 {
            e += params.dangle5[ext_pair.idx()][seq[i - 1].idx()];
        }
        if j + 1 < seq.len() {
            e += params.dangle3[ext_pair.idx()][seq[j + 1].idx()];
        }
    }
    e
}

/// Inner-branch penalty for branch `(i, j)` inside a multibranch loop (always `i > 0` and `j + 1 < n`).
#[inline]
pub fn ml_branch_penalty(
    seq: &[Base],
    i: usize,
    j: usize,
    params: &Params,
    dangle: DangleMode,
) -> f64 {
    let Some(ext_pair) = Pair::from_bases(seq[j], seq[i]) else {
        return INF_ENERGY;
    };
    let mut e = params.ml_c + params.helix_end[ext_pair.idx()];
    if dangle == DangleMode::D2 {
        e += params.dangle5[ext_pair.idx()][seq[i - 1].idx()];
        e += params.dangle3[ext_pair.idx()][seq[j + 1].idx()];
    }
    e
}

/// Closing-pair penalty for a multibranch loop closed by `(i, j)` (`i + 1 < j - 1`).
#[inline]
pub fn ml_closing_penalty(
    seq: &[Base],
    i: usize,
    j: usize,
    params: &Params,
    dangle: DangleMode,
) -> f64 {
    let Some(pair) = Pair::from_bases(seq[i], seq[j]) else {
        return INF_ENERGY;
    };
    let mut e = params.ml_a + params.ml_c + params.helix_end[pair.idx()];
    if dangle == DangleMode::D2 {
        e += params.dangle3[pair.idx()][seq[i + 1].idx()];
        e += params.dangle5[pair.idx()][seq[j - 1].idx()];
    }
    e
}

/// Exact Turner 2004 free energy (kcal/mol) of any valid non-crossing secondary structure.
pub fn structure_free_energy(
    seq: &[Base],
    pairs: &[(usize, usize)],
    params: &Params,
    dangle: DangleMode,
) -> f64 {
    let n = seq.len();
    let mut partner = vec![None; n];
    for &(i, j) in pairs {
        debug_assert!(i < j && j < n);
        partner[i] = Some(j);
        partner[j] = Some(i);
    }

    fn score_enclosed(
        seq: &[Base],
        partner: &[Option<usize>],
        i: usize,
        j: usize,
        params: &Params,
        dangle: DangleMode,
    ) -> f64 {
        let mut children = Vec::new();
        let mut k = i + 1;
        let mut unpaired = 0usize;
        while k < j {
            if let Some(m) = partner[k] {
                children.push((k, m));
                k = m + 1;
            } else {
                unpaired += 1;
                k += 1;
            }
        }
        match children.len() {
            0 => hairpin_energy(seq, i, j, params),
            1 => {
                let (p, q) = children[0];
                loop_energy(seq, i, j, p, q, params)
                    + score_enclosed(seq, partner, p, q, params, dangle)
            }
            _ => {
                let mut e = ml_closing_penalty(seq, i, j, params, dangle)
                    + (unpaired as f64) * params.ml_b;
                for (p, q) in children {
                    e += ml_branch_penalty(seq, p, q, params, dangle)
                        + score_enclosed(seq, partner, p, q, params, dangle);
                }
                e
            }
        }
    }

    let mut total = 0.0;
    let mut k = 0usize;
    while k < n {
        if let Some(m) = partner[k] {
            total += ext_branch_penalty(seq, k, m, params, dangle)
                + score_enclosed(seq, &partner, k, m, params, dangle);
            k = m + 1;
        } else {
            k += 1;
        }
    }
    total
}

/// Format a list of base pairs as a standard dot-bracket string of length `n`.
pub fn pairs_to_dot_bracket(n: usize, pairs: &[(usize, usize)]) -> String {
    let mut chars = vec!['.'; n];
    for &(i, j) in pairs {
        chars[i] = '(';
        chars[j] = ')';
    }
    chars.into_iter().collect()
}

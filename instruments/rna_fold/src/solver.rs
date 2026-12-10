//! Input validation, sequence normalization, and Turner 2004 folding dispatch.

use crate::energy::structure_free_energy;
use crate::mfe::fold_mfe;
use crate::params::{Base, DangleMode, Params, T_REF_K};
use crate::partition::compute_partition;
use serde_json::{json, Map, Value};

pub const MAX_SEQUENCE_LEN: usize = 600;
pub const MIN_TEMP_K: f64 = 273.15;
pub const MAX_TEMP_K: f64 = 373.15;

#[inline]
fn clean_zero(x: f64) -> f64 {
    if x == 0.0 {
        0.0
    } else {
        x
    }
}

/// Structured refusal returned as `{"error": ..., "hint": ...}` to Invntr.
#[derive(Debug, Clone)]
pub struct Refusal {
    pub error: String,
    pub hint: Option<String>,
}

impl Refusal {
    pub fn new(error: impl Into<String>, hint: Option<impl Into<String>>) -> Self {
        Self {
            error: error.into(),
            hint: hint.map(Into::into),
        }
    }
}

/// Dispatch an Invntr `inputs` map to the Turner 2004 MFE + McCaskill partition-function solver.
pub fn dispatch(inputs: &Map<String, Value>) -> Result<Value, Refusal> {
    let raw_seq = inputs
        .get("sequence")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Refusal::new(
                "missing or non-string required input 'sequence'",
                Some("provide an RNA sequence of 1 to 600 bases over A, C, G, U"),
            )
        })?;

    if raw_seq.is_empty() {
        return Err(Refusal::new(
            "input 'sequence' must not be empty",
            Some("provide an RNA sequence of 1 to 600 nucleotides (A, C, G, U)"),
        ));
    }

    let char_count = raw_seq.chars().count();
    if char_count > MAX_SEQUENCE_LEN {
        return Err(Refusal::new(
            format!(
                "input 'sequence' length {char_count} exceeds maximum supported length {MAX_SEQUENCE_LEN}"
            ),
            Some("truncate or split the RNA sequence to at most 600 nucleotides"),
        ));
    }

    let mut warnings: Vec<String> = Vec::new();
    let mut seq = Vec::with_capacity(char_count);
    let mut norm_chars = String::with_capacity(char_count);
    let mut had_thymine = false;

    for (idx, ch) in raw_seq.chars().enumerate() {
        let upper = ch.to_ascii_uppercase();
        let base = match upper {
            'A' => {
                norm_chars.push('A');
                Base::A
            }
            'C' => {
                norm_chars.push('C');
                Base::C
            }
            'G' => {
                norm_chars.push('G');
                Base::G
            }
            'U' => {
                norm_chars.push('U');
                Base::U
            }
            'T' => {
                had_thymine = true;
                norm_chars.push('U');
                Base::U
            }
            _ => {
                return Err(Refusal::new(
                    format!(
                        "invalid nucleotide character {ch:?} at 1-based position {} in 'sequence'",
                        idx + 1
                    ),
                    Some("allowed characters are A, C, G, U (case-insensitive; T is accepted with a warning and mapped to U)"),
                ));
            }
        };
        seq.push(base);
    }

    if had_thymine {
        warnings.push("DNA thymine ('T') detected in sequence and converted to RNA uracil ('U').".into());
    }

    let temperature_k = match inputs.get("temperature_k") {
        None | Some(Value::Null) => T_REF_K,
        Some(v) => {
            let t = v.as_f64().ok_or_else(|| {
                Refusal::new(
                    "input 'temperature_k' must be a finite number",
                    Some("specify temperature in kelvin between 273.15 and 373.15 K"),
                )
            })?;
            if !t.is_finite() || !(MIN_TEMP_K..=MAX_TEMP_K).contains(&t) {
                return Err(Refusal::new(
                    format!(
                        "input 'temperature_k' = {t} K is outside supported liquid-water range [{MIN_TEMP_K}, {MAX_TEMP_K}] K"
                    ),
                    Some("provide temperature_k between 273.15 K (0 C) and 373.15 K (100 C)"),
                ));
            }
            t
        }
    };

    if (temperature_k - T_REF_K).abs() > 1e-9 {
        warnings.push(format!(
            "Folding temperature {temperature_k:.2} K differs from the Turner 2004 reference 310.15 K (37 C); linear dH/dS extrapolation assumes dCp = 0 and degrades far from 37 C."
        ));
    }

    let dangle_str = match inputs.get("dangle_mode") {
        None | Some(Value::Null) => "d2",
        Some(v) => v.as_str().ok_or_else(|| {
            Refusal::new(
                "input 'dangle_mode' must be a string ('d2' or 'd0')",
                Some("set dangle_mode to 'd2' (default) or 'd0'"),
            )
        })?,
    };
    let dangle = match dangle_str {
        "d2" => DangleMode::D2,
        "d0" => DangleMode::D0,
        other => {
            return Err(Refusal::new(
                format!("unsupported dangle_mode {other:?}"),
                Some("valid dangle_mode values are 'd2' and 'd0'"),
            ));
        }
    };

    let pair_prob_threshold = match inputs.get("pair_prob_threshold") {
        None | Some(Value::Null) => 0.001,
        Some(v) => {
            let p = v.as_f64().ok_or_else(|| {
                Refusal::new(
                    "input 'pair_prob_threshold' must be a finite number in [0, 1]",
                    Some("provide a probability threshold between 0.0 and 1.0"),
                )
            })?;
            if !p.is_finite() || !(0.0..=1.0).contains(&p) {
                return Err(Refusal::new(
                    format!("input 'pair_prob_threshold' = {p} is outside [0, 1]"),
                    Some("provide a probability threshold between 0.0 and 1.0"),
                ));
            }
            p
        }
    };

    if seq.len() < 5 {
        warnings.push(format!(
            "Sequence length {} is shorter than 5 nucleotides; no canonical hairpin loop (minimum 3 unpaired nucleotides) can form.",
            seq.len()
        ));
    }

    let params = Params::at_temperature(temperature_k);
    let mfe = fold_mfe(&seq, &params, dangle);

    // Internal consistency check: DP MFE must equal standalone structure free energy.
    let rescored = structure_free_energy(&seq, &mfe.pairs, &params, dangle);
    if (mfe.mfe_kcal_mol - rescored).abs() > 1e-8 {
        return Err(Refusal::new(
            format!(
                "internal consistency mismatch between MFE DP ({:.9}) and structure score ({:.9})",
                mfe.mfe_kcal_mol, rescored
            ),
            None::<&str>,
        ));
    }

    let pf = compute_partition(&seq, &params, dangle, mfe.mfe_kcal_mol);

    let n = seq.len();
    let mut pair_probs = Vec::new();
    for i in 0..n {
        for j in (i + 1)..n {
            let p = pf.prob_matrix[i * n + j];
            if p >= pair_prob_threshold && p > 0.0 {
                pair_probs.push(json!({
                    "i": i + 1,
                    "j": j + 1,
                    "probability": p
                }));
            }
        }
    }

    let all_ok = warnings.is_empty();

    Ok(json!({
        "sequence": norm_chars,
        "length": n,
        "temperature_k": temperature_k,
        "dangle_mode": dangle_str,
        "mfe_kcal_mol": clean_zero(mfe.mfe_kcal_mol),
        "mfe_structure": mfe.dot_bracket,
        "mfe_pair_count": mfe.pairs.len(),
        "ensemble_free_energy_kcal_mol": clean_zero(pf.ensemble_free_energy_kcal_mol),
        "mfe_probability": clean_zero(pf.mfe_probability),
        "ensemble_diversity": clean_zero(pf.ensemble_diversity),
        "centroid_structure": pf.centroid_structure,
        "centroid_free_energy_kcal_mol": clean_zero(pf.centroid_free_energy_kcal_mol),
        "centroid_distance": clean_zero(pf.centroid_distance),
        "mea_structure": pf.mea_structure,
        "mea_score": clean_zero(pf.mea_score),
        "mea_free_energy_kcal_mol": clean_zero(pf.mea_free_energy_kcal_mol),
        "mean_unpaired_probability": clean_zero(pf.mean_unpaired_probability),
        "pair_probabilities": pair_probs,
        "warnings": warnings,
        "all_ok": all_ok
    }))
}

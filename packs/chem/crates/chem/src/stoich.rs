//! The reaction table: amounts, equivalents, theoretical mass and yield.
//!
//! Every quantity is in grams, moles and litres here; the edges format mg, mmol and mL. A row is
//! given at most one amount (mass, moles, volume, or equivalents); the rest follows. Volume needs
//! a density (neat liquids) or a molarity (solutions).
//!
//! The reference row (1.00 equiv) is the reactant marked as reference, else the limiting reactant
//! among those with an amount, as experimental sections state equivalents. The limiting reactant
//! is the one that runs out first: least moles per unit of its coefficient. Products' theoretical
//! amount follows from the limiting reactant. A chosen reference that is not limiting is noted.

use serde::{Deserialize, Serialize};

/// Which side of the arrow a row is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Reactant,
    Reagent,
    Product,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Reactant => "reactant",
            Role::Reagent => "reagent",
            Role::Product => "product",
        }
    }
}

/// The one amount a row is given.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum Given {
    Grams(f64),
    Moles(f64),
    Litres(f64),
    Equiv(f64),
}

/// What the user typed for one row. Everything is optional.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub given: Option<Given>,
    /// g/mL, for neat liquids.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<f64>,
    /// mol/L, for solutions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub molarity: Option<f64>,
    /// Stoichiometric coefficient (1 when unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coefficient: Option<f64>,
    /// This reactant is the 1.00 equiv reference.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reference: bool,
    /// Grams of product isolated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obtained: Option<f64>,
}

impl RowInput {
    pub fn is_empty(&self) -> bool {
        *self == RowInput::default()
    }
}

/// One row going in: its role, molecular weight (g/mol) and input.
#[derive(Clone, Debug, PartialEq)]
pub struct RowSpec {
    pub role: Role,
    pub weight: f64,
    pub input: RowInput,
}

/// One row worked out. `None` where there is not enough to say.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RowResult {
    pub moles: Option<f64>,
    pub grams: Option<f64>,
    pub litres: Option<f64>,
    pub equiv: Option<f64>,
    /// Products: the most that can form, in grams.
    pub theoretical: Option<f64>,
    /// Products: obtained over theoretical, in percent.
    #[serde(rename = "yield")]
    pub yield_pct: Option<f64>,
    /// This reactant runs out first.
    pub limiting: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    pub rows: Vec<RowResult>,
    /// Index of the 1.00 equiv row.
    pub reference: Option<usize>,
    /// Index of the reactant that runs out first.
    pub limiting: Option<usize>,
    /// Problems worth showing: a volume without density or molarity, and so on.
    pub notes: Vec<String>,
}

fn positive(v: f64) -> Option<f64> {
    (v.is_finite() && v > 0.0).then_some(v)
}

/// Moles from a row's own amount (not from equivalents).
fn own_moles(spec: &RowSpec, notes: &mut Vec<String>, index: usize) -> Option<f64> {
    let mw = positive(spec.weight)?;
    match spec.input.given? {
        Given::Grams(g) => positive(g).map(|g| g / mw),
        Given::Moles(n) => positive(n),
        Given::Litres(l) => {
            let l = positive(l)?;
            if let Some(d) = spec.input.density.and_then(positive) {
                Some(l * 1000.0 * d / mw)
            } else if let Some(c) = spec.input.molarity.and_then(positive) {
                Some(l * c)
            } else {
                notes.push(format!("row {}: a volume needs a density or a molarity", index + 1));
                None
            }
        }
        Given::Equiv(_) => None,
    }
}

pub fn compute(rows: &[RowSpec]) -> Table {
    let mut notes = Vec::new();
    let mut out: Vec<RowResult> = vec![RowResult::default(); rows.len()];
    let own: Vec<Option<f64>> = rows.iter().enumerate().map(|(i, r)| own_moles(r, &mut notes, i)).collect();

    let reactants = || rows.iter().enumerate().filter(|(_, r)| r.role == Role::Reactant).map(|(i, _)| i);
    let coefficient = |i: usize| rows.get(i).and_then(|r| r.input.coefficient).and_then(positive).unwrap_or(1.0);
    let chosen = reactants().find(|i| rows.get(*i).is_some_and(|r| r.input.reference) && own.get(*i).copied().flatten().is_some());
    // Without a choice: the reactant with an amount that runs out first.
    let first_out =
        reactants().filter_map(|i| own.get(i).copied().flatten().map(|n| (i, n / coefficient(i)))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i);
    let reference = chosen.or(first_out);
    let ref_moles = reference.and_then(|i| own.get(i).copied().flatten());

    // Moles for every reactant and reagent: its own amount, else equivalents of the reference.
    for (i, spec) in rows.iter().enumerate() {
        if spec.role == Role::Product {
            continue;
        }
        let moles = own.get(i).copied().flatten().or_else(|| match spec.input.given {
            Some(Given::Equiv(e)) => Some(positive(e)? * ref_moles?),
            _ => None,
        });
        let Some(r) = out.get_mut(i) else { continue };
        r.moles = moles;
        r.equiv = match (moles, ref_moles) {
            (Some(n), Some(nr)) => Some(n / nr),
            _ => None,
        };
    }

    // The limiting reactant: fewest moles per unit of coefficient.
    let limiting = reactants().filter_map(|i| out.get(i).and_then(|r| r.moles).map(|n| (i, n / coefficient(i)))).min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((i, _)) = limiting
        && let Some(r) = out.get_mut(i)
    {
        r.limiting = true;
    }

    for (i, spec) in rows.iter().enumerate() {
        let Some(r) = out.get_mut(i) else { continue };
        let mw = positive(spec.weight);
        if spec.role == Role::Product {
            r.moles = limiting.map(|(_, per)| per * coefficient(i));
            r.theoretical = r.moles.zip(mw).map(|(n, mw)| n * mw);
            r.grams = r.theoretical;
            if let Some(obtained) = spec.input.obtained.and_then(positive) {
                r.yield_pct = r.theoretical.and_then(positive).map(|t| obtained / t * 100.0);
            }
            continue;
        }
        r.grams = r.moles.zip(mw).map(|(n, mw)| n * mw);
        r.litres = match (spec.input.density.and_then(positive), spec.input.molarity.and_then(positive)) {
            (Some(d), _) => r.grams.map(|g| g / d / 1000.0),
            (None, Some(c)) => r.moles.map(|n| n / c),
            _ => None,
        };
    }

    if let (Some(c), Some((l, _))) = (chosen, limiting)
        && c != l
    {
        notes.push(format!("the reference (row {}) is not the limiting reactant (row {}); equivalents are relative to the reference", c + 1, l + 1));
    }
    if rows.iter().any(|r| r.role == Role::Reactant && matches!(r.input.given, Some(Given::Equiv(_)))) && ref_moles.is_none() {
        notes.push("equivalents need one reactant with an amount".into());
    }
    if rows.iter().any(|r| r.role == Role::Product && r.input.obtained.is_some()) && limiting.is_none() {
        notes.push("a yield needs the reactant amounts".into());
    }
    Table { rows: out, reference, limiting: limiting.map(|(i, _)| i), notes }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(role: Role, weight: f64, input: RowInput) -> RowSpec {
        RowSpec { role, weight, input }
    }

    fn close(a: Option<f64>, b: f64, tol: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() <= tol)
    }

    #[test]
    fn aspirin_by_hand() {
        // 1.000 g salicylic acid, 1.5 equiv acetic anhydride, 1.10 g aspirin isolated
        let rows = [
            row(Role::Reactant, 138.122, RowInput { given: Some(Given::Grams(1.0)), ..Default::default() }),
            row(Role::Reactant, 102.089, RowInput { given: Some(Given::Equiv(1.5)), density: Some(1.08), ..Default::default() }),
            row(Role::Reagent, 98.072, RowInput { given: Some(Given::Equiv(0.1)), ..Default::default() }),
            row(Role::Product, 180.159, RowInput { obtained: Some(1.10), ..Default::default() }),
            row(Role::Product, 60.052, RowInput::default()),
        ];
        let t = compute(&rows);
        assert_eq!(t.reference, Some(0));
        assert_eq!(t.limiting, Some(0));
        assert!(close(t.rows[0].moles, 7.240e-3, 1e-6));
        assert!(close(t.rows[0].equiv, 1.0, 1e-12));
        assert!(close(t.rows[1].grams, 1.1087, 1e-4));
        assert!(close(t.rows[1].litres, 1.1087 / 1.08 / 1000.0, 1e-7)); // 1.03 mL
        assert!(close(t.rows[2].moles, 7.240e-4, 1e-7));
        assert!(close(t.rows[3].theoretical, 1.3044, 1e-4));
        assert!(close(t.rows[3].yield_pct, 84.33, 0.01));
        assert!(close(t.rows[4].theoretical, 0.4348, 1e-4));
        assert!(t.notes.is_empty(), "{:?}", t.notes);
    }

    #[test]
    fn limiting_follows_coefficients_not_the_reference() {
        // 2 H2 + O2 -> 2 H2O, 10 mmol H2 (reference) and 4 mmol O2: oxygen runs out first.
        let rows = [
            row(Role::Reactant, 2.016, RowInput { given: Some(Given::Moles(0.010)), coefficient: Some(2.0), reference: true, ..Default::default() }),
            row(Role::Reactant, 31.998, RowInput { given: Some(Given::Moles(0.004)), ..Default::default() }),
            row(Role::Product, 18.015, RowInput { coefficient: Some(2.0), ..Default::default() }),
        ];
        let t = compute(&rows);
        assert_eq!((t.reference, t.limiting), (Some(0), Some(1)));
        assert!(close(t.rows[1].equiv, 0.4, 1e-12));
        assert!(close(t.rows[2].moles, 0.008, 1e-12));
        assert!(t.rows[1].limiting && !t.rows[0].limiting);
    }

    #[test]
    fn volumes_from_density_or_molarity() {
        let rows = [
            // 2.0 mL of a 1.6 M solution: 3.2 mmol
            row(Role::Reactant, 64.06, RowInput { given: Some(Given::Litres(0.002)), molarity: Some(1.6), ..Default::default() }),
            // 0.5 mL of neat liquid, density 0.79 g/mL
            row(Role::Reactant, 46.07, RowInput { given: Some(Given::Litres(0.0005)), density: Some(0.79), ..Default::default() }),
            // a volume with neither: a note, no amount
            row(Role::Reactant, 18.0, RowInput { given: Some(Given::Litres(0.001)), ..Default::default() }),
        ];
        let t = compute(&rows);
        assert!(close(t.rows[0].moles, 0.0032, 1e-12));
        assert!(close(t.rows[1].grams, 0.395, 1e-9));
        assert_eq!(t.rows[2].moles, None);
        assert_eq!(t.notes.len(), 1);
    }

    #[test]
    fn nonsense_inputs_give_nothing_not_nan() {
        let rows = [
            row(Role::Reactant, 0.0, RowInput { given: Some(Given::Grams(1.0)), ..Default::default() }),
            row(Role::Reactant, 50.0, RowInput { given: Some(Given::Grams(f64::NAN)), ..Default::default() }),
            row(Role::Reactant, 50.0, RowInput { given: Some(Given::Moles(-1.0)), ..Default::default() }),
            row(Role::Product, 50.0, RowInput { obtained: Some(f64::INFINITY), ..Default::default() }),
        ];
        let t = compute(&rows);
        assert!(t.rows.iter().all(|r| r.moles.is_none() && r.grams.is_none() && r.yield_pct.is_none()));
        assert_eq!((t.reference, t.limiting), (None, None));
        assert!(compute(&[]).rows.is_empty());
    }

    /// The patent convention: with no reference chosen, the limiting reactant is 1.00 equiv, so a
    /// 1.05 equiv excess reads as 1.05 (UC-POTION-02, step 1).
    #[test]
    fn equivalents_default_to_the_limiting_reactant() {
        let rows = [
            row(Role::Reactant, 137.113, RowInput { given: Some(Given::Moles(0.01677)), ..Default::default() }),
            row(Role::Reactant, 187.195, RowInput { given: Some(Given::Moles(0.01603)), ..Default::default() }),
            row(Role::Reagent, 129.247, RowInput { given: Some(Given::Moles(0.01923)), ..Default::default() }),
            row(Role::Product, 324.308, RowInput::default()),
        ];
        let t = compute(&rows);
        assert_eq!(t.reference, Some(1));
        assert_eq!(t.limiting, Some(1));
        assert!(close(t.rows[0].equiv, 1.046, 0.001));
        assert!(close(t.rows[1].equiv, 1.0, 1e-9));
        assert!(close(t.rows[2].equiv, 1.200, 0.001));
        assert!(t.notes.is_empty(), "{:?}", t.notes);
    }

    /// A reference the user chooses stays, with a note when it is not the limiting reactant.
    #[test]
    fn a_chosen_reference_that_is_not_limiting_is_noted() {
        let rows = [
            row(Role::Reactant, 137.113, RowInput { given: Some(Given::Moles(0.01677)), reference: true, ..Default::default() }),
            row(Role::Reactant, 187.195, RowInput { given: Some(Given::Moles(0.01603)), ..Default::default() }),
        ];
        let t = compute(&rows);
        assert_eq!(t.reference, Some(0));
        assert!(close(t.rows[1].equiv, 0.9559, 0.0005));
        assert!(t.notes.iter().any(|n| n.contains("limiting")), "{:?}", t.notes);
    }
}

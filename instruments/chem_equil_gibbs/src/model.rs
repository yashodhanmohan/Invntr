//! Request and result types for multicomponent chemical equilibrium calculations.

use std::collections::BTreeMap;

use crate::newton::EquilMode;

#[derive(Debug, Clone)]
pub struct ReactantInput {
    pub species: String,
    pub moles: Option<f64>,
    pub mass: Option<f64>,
    pub temperature: Option<f64>,
    pub enthalpy_molar: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct EquilRequest {
    pub mode: EquilMode,
    pub reactants: Vec<ReactantInput>,
    pub pressure_bar: Option<f64>,
    pub temperature_k: Option<f64>,
    pub density_kg_m3: Option<f64>,
    pub assigned_enthalpy_kj_kg: Option<f64>,
    pub assigned_internal_energy_kj_kg: Option<f64>,
    pub include_condensed: bool,
    pub product_species: Option<Vec<String>>,
    pub omit_species: Option<Vec<String>>,
    pub trace_threshold: f64,
    pub max_iterations: usize,
}

#[derive(Debug, Clone)]
pub struct EquilResult {
    /// Equilibrium temperature, K.
    pub temperature: f64,
    /// Equilibrium pressure, bar.
    pub pressure: f64,
    /// Gas-basis mixture molar mass $M = 1/n_{\mathrm{gas}}$, g/mol (NASA CEA `M, (1/n)`).
    pub molar_mass: f64,
    /// Total mixture molar mass including condensed phases $1/(n_{\mathrm{gas}} + \sum n_c)$, g/mol.
    pub molar_mass_total: f64,
    /// Mixture mass density $\rho = P M / (R T)$, kg/m^3.
    pub density: f64,
    /// Specific enthalpy $h$, kJ/kg.
    pub h: f64,
    /// Specific internal energy $u$, kJ/kg.
    pub u: f64,
    /// Specific entropy $s$, kJ/(kg K).
    pub s: f64,
    /// Specific Gibbs energy $g = h - T s$, kJ/kg.
    pub g: f64,
    /// Frozen specific heat at constant pressure $c_{p,f}$, kJ/(kg K).
    pub cp_frozen: f64,
    /// Equilibrium specific heat at constant pressure $c_{p,e}$, kJ/(kg K).
    pub cp_eq: f64,
    /// Equilibrium specific heat at constant volume $c_{v,e}$, kJ/(kg K).
    pub cv_eq: f64,
    /// Logarithmic volume derivative $(\partial \ln V / \partial \ln T)_P$.
    pub dlnv_dlnt_p: f64,
    /// Logarithmic volume derivative $(\partial \ln V / \partial \ln P)_T$.
    pub dlnv_dlnp_t: f64,
    /// Isentropic exponent $\gamma_s = -(\partial \ln P / \partial \ln V)_s$.
    pub gamma_s: f64,
    /// Equilibrium velocity of sound $a$, m/s.
    pub sonic_velocity: f64,
    /// Gas-phase mole fractions $n_j / n_{\mathrm{gas}}$ above `trace_threshold`.
    pub gas_mole_fractions: BTreeMap<String, f64>,
    /// Gas-phase specific molar abundances $n_j$ above `trace_threshold`, mol/kg.
    pub gas_moles: BTreeMap<String, f64>,
    /// Active condensed-phase specific molar abundances $n_c$, mol/kg.
    pub condensed_moles: BTreeMap<String, f64>,
    /// Maximum relative element-balance residual $\max_k |b_k - b_k^\circ| / b_k^\circ$.
    pub element_balance_max_residual: f64,
    /// Total Newton-Raphson iterations across all phase-selection passes.
    pub iterations: usize,
    /// Diagnostic warnings (phase precipitation, extrapolation, trace clipping).
    pub warnings: Vec<String>,
}

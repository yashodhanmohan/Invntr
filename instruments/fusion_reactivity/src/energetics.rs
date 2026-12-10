//! Energy released per reaction and how it splits between the two products.
//!
//! Q from AME2020 atomic mass excesses (W. J. Huang et al., Chin. Phys. C 45 (2021) 030002;
//! M. Wang et al., ibid. 030003; file mass_1.mas20). The electron count is the same on both sides,
//! so Q is the difference of atomic mass excesses (electron binding energies, tens of eV, ignored).
//! Product kinetic energies: exact relativistic two-body kinematics for reactants at zero relative
//! energy, with nuclear masses A·u + Δ − Z·m_e. At temperature T the reacting pairs bring a further
//! few tens of keV (the Gamow-peak energy), which this does not add.

use crate::bosch_hale::Reaction;

/// AME2020 mass excesses, keV.
const ME_N: f64 = 8071.31806;
const ME_P: f64 = 7288.971064;
const ME_D: f64 = 13135.722895;
const ME_T: f64 = 14949.81090;
const ME_HE3: f64 = 14931.21888;
const ME_HE4: f64 = 2424.91587;
/// CODATA 2018: atomic mass constant and electron mass, keV.
const U_KEV: f64 = 931494.10242;
const ME_KEV: f64 = 510.99895000;
/// SI 2019, exact: 1 MeV in J.
pub const MEV_J: f64 = 1.602176634e-13;

#[derive(Clone, Copy)]
struct Nuclide {
    name: &'static str,
    a: f64,
    z: f64,
    me: f64,
}

const N: Nuclide = Nuclide { name: "n", a: 1.0, z: 0.0, me: ME_N };
const P: Nuclide = Nuclide { name: "p", a: 1.0, z: 1.0, me: ME_P };
const D: Nuclide = Nuclide { name: "D", a: 2.0, z: 1.0, me: ME_D };
const T: Nuclide = Nuclide { name: "T", a: 3.0, z: 1.0, me: ME_T };
const HE3: Nuclide = Nuclide { name: "He3", a: 3.0, z: 2.0, me: ME_HE3 };
const HE4: Nuclide = Nuclide { name: "alpha", a: 4.0, z: 2.0, me: ME_HE4 };

fn mass_kev(x: Nuclide) -> f64 {
    x.a * U_KEV + x.me - x.z * ME_KEV
}

pub struct Product {
    pub name: &'static str,
    pub charged: bool,
    pub energy_mev: f64,
}

pub struct Energetics {
    pub q_mev: f64,
    pub products: [Product; 2],
    pub charged_mev: f64,
    pub neutron_mev: f64,
}

pub fn of(r: Reaction) -> Energetics {
    let (i1, i2, f1, f2) = match r {
        Reaction::DT => (D, T, HE4, N),
        Reaction::DDnHe3 => (D, D, HE3, N),
        Reaction::DDpT => (D, D, T, P),
        Reaction::DHe3 => (D, HE3, HE4, P),
    };
    let q = i1.me + i2.me - f1.me - f2.me; // keV
    let (m1, m2) = (mass_kev(f1), mass_kev(f2));
    let m = m1 + m2 + q;
    // Two-body decay of a system at rest with invariant mass M: E_i = (M² + m_i² − m_j²) / 2M.
    let e1 = (m * m + m1 * m1 - m2 * m2) / (2.0 * m) - m1;
    let e2 = (m * m + m2 * m2 - m1 * m1) / (2.0 * m) - m2;
    let prods = [
        Product { name: f1.name, charged: f1.z > 0.0, energy_mev: e1 / 1000.0 },
        Product { name: f2.name, charged: f2.z > 0.0, energy_mev: e2 / 1000.0 },
    ];
    let charged: f64 = prods.iter().filter(|p| p.charged).map(|p| p.energy_mev).sum();
    let neutron: f64 = prods.iter().filter(|p| !p.charged).map(|p| p.energy_mev).sum();
    Energetics { q_mev: q / 1000.0, products: prods, charged_mev: charged, neutron_mev: neutron }
}

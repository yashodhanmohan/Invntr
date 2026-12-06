//! Physical constants and characteristic X-ray anode wavelengths.
//!
//! Wavelengths follow NIST SRM 640g / 676a certificates (Hölzer et al., Phys. Rev. A 56, 4554, 1997)
//! and International Tables for Crystallography Vol. C, Table 4.2.2.1.

/// Characteristic X-ray wavelength preset entry.
#[derive(Clone, Copy, Debug)]
pub struct RadiationLine {
    pub name: &'static str,
    pub wavelength_angstrom: f64,
    /// Index into the Brennan-Cowan anomalous dispersion anode table (0..8), if tabulated.
    pub bc_anode_idx: Option<usize>,
}

/// Supported characteristic anode lines.
///
/// For `CuKa1`, the NIST SRM 640g & 676a certified reference value 1.5405929 A (0.15405929 nm,
/// Hölzer et al. 1997) is used so certified peak tables reproduce to < 0.0005 deg.
pub const RADIATION_LINES: &[RadiationLine] = &[
    RadiationLine { name: "CuKa1", wavelength_angstrom: 1.540_592_9, bc_anode_idx: Some(0) },
    RadiationLine { name: "CuKa2", wavelength_angstrom: 1.544_427_4, bc_anode_idx: Some(1) },
    RadiationLine { name: "CuKa_avg", wavelength_angstrom: 1.541_871_1, bc_anode_idx: Some(0) },
    RadiationLine { name: "CuKb", wavelength_angstrom: 1.392_246_0, bc_anode_idx: Some(2) },
    RadiationLine { name: "MoKa1", wavelength_angstrom: 0.709_317_2, bc_anode_idx: Some(3) },
    RadiationLine { name: "MoKa2", wavelength_angstrom: 0.713_607_0, bc_anode_idx: Some(3) },
    RadiationLine { name: "MoKa_avg", wavelength_angstrom: 0.710_747_1, bc_anode_idx: Some(3) },
    RadiationLine { name: "MoKb", wavelength_angstrom: 0.632_288_0, bc_anode_idx: None },
    RadiationLine { name: "CoKa1", wavelength_angstrom: 1.788_996_0, bc_anode_idx: Some(4) },
    RadiationLine { name: "CoKa2", wavelength_angstrom: 1.792_850_0, bc_anode_idx: Some(4) },
    RadiationLine { name: "CoKa_avg", wavelength_angstrom: 1.790_280_7, bc_anode_idx: Some(4) },
    RadiationLine { name: "CoKb", wavelength_angstrom: 1.620_790_0, bc_anode_idx: None },
    RadiationLine { name: "FeKa1", wavelength_angstrom: 1.936_042_0, bc_anode_idx: Some(5) },
    RadiationLine { name: "FeKa2", wavelength_angstrom: 1.939_980_0, bc_anode_idx: Some(5) },
    RadiationLine { name: "FeKa_avg", wavelength_angstrom: 1.937_354_7, bc_anode_idx: Some(5) },
    RadiationLine { name: "FeKb", wavelength_angstrom: 1.756_610_0, bc_anode_idx: None },
    RadiationLine { name: "CrKa1", wavelength_angstrom: 2.289_760_0, bc_anode_idx: Some(6) },
    RadiationLine { name: "CrKa2", wavelength_angstrom: 2.293_663_0, bc_anode_idx: Some(6) },
    RadiationLine { name: "CrKa_avg", wavelength_angstrom: 2.291_061_0, bc_anode_idx: Some(6) },
    RadiationLine { name: "CrKb", wavelength_angstrom: 2.084_870_0, bc_anode_idx: None },
    RadiationLine { name: "AgKa1", wavelength_angstrom: 0.559_407_5, bc_anode_idx: Some(7) },
    RadiationLine { name: "AgKa2", wavelength_angstrom: 0.563_798_0, bc_anode_idx: Some(7) },
    RadiationLine { name: "AgKa_avg", wavelength_angstrom: 0.560_871_0, bc_anode_idx: Some(7) },
    RadiationLine { name: "AgKb", wavelength_angstrom: 0.497_069_0, bc_anode_idx: None },
];

/// Look up a named characteristic radiation line.
pub fn lookup_radiation(name: &str) -> Option<RadiationLine> {
    RADIATION_LINES.iter().copied().find(|r| r.name == name)
}

/// Match a custom wavelength against a tabulated Brennan-Cowan anode line within 0.005 A.
pub fn match_bc_anode_by_wavelength(wavelength_angstrom: f64) -> Option<usize> {
    const TABULATED: &[(usize, f64)] = &[
        (0, 1.540_592_9),
        (1, 1.544_427_4),
        (2, 1.392_246_0),
        (3, 0.709_317_2),
        (4, 1.788_996_0),
        (5, 1.936_042_0),
        (6, 2.289_760_0),
        (7, 0.559_407_5),
    ];
    let mut best: Option<(usize, f64)> = None;
    for &(idx, wl) in TABULATED {
        let diff = (wavelength_angstrom - wl).abs();
        if diff <= 0.005 && best.is_none_or(|(_, d)| diff < d) {
            best = Some((idx, diff));
        }
    }
    best.map(|(idx, _)| idx)
}

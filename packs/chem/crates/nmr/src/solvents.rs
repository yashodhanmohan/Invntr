//! Deuterated solvents: their residual peaks and the water they carry, so the analysis can leave
//! them out of integrals and reports and offer to reference the axis to them. Shifts are the
//! standard tabulated values (H. E. Gottlieb, V. Kotlyar, A. Nudelman, *J. Org. Chem.* 1997, 62,
//! 7512; G. R. Fulmer et al., *Organometallics* 2010, 29, 2176).

use serde::Serialize;

use crate::{Peak, Spectrum};

/// What a known peak is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SolventKind {
    /// The solvent's own residual signal; good for referencing.
    Residual,
    /// Water in that solvent; its shift wanders with temperature and concentration.
    Water,
}

/// A residual signal: shift, number of lines and their spacing in Hz (deuterium splits the
/// residual CHD₂ / CD₃ carbon and the CHD₂ proton into 1:2:3:2:1-style multiplets).
#[derive(Clone, Copy)]
struct Line {
    ppm: f64,
    lines: u32,
    j_hz: f64,
}

const fn l(ppm: f64, lines: u32, j_hz: f64) -> Line {
    Line { ppm, lines, j_hz }
}

struct Entry {
    /// Lower-case names files use.
    names: &'static [&'static str],
    /// Display name.
    label: &'static str,
    h1: &'static [Line],
    water_h1: Option<f64>,
    c13: &'static [Line],
}

const SOLVENTS: &[Entry] = &[
    Entry { names: &["cdcl3", "chloroform-d", "chloroform"], label: "CDCl3", h1: &[l(7.26, 1, 0.0)], water_h1: Some(1.56), c13: &[l(77.16, 3, 32.0)] },
    Entry {
        names: &["dmso", "dmso-d6", "(cd3)2so", "dmso_d6", "dimethylsulfoxide-d6"],
        label: "DMSO-d6",
        h1: &[l(2.50, 5, 1.9)],
        water_h1: Some(3.33),
        c13: &[l(39.52, 7, 21.0)],
    },
    Entry { names: &["d2o", "h2o+d2o", "h2o/d2o", "water"], label: "D2O", h1: &[], water_h1: Some(4.79), c13: &[] },
    Entry { names: &["cd3od", "meod", "methanol-d4", "methanol"], label: "CD3OD", h1: &[l(3.31, 5, 1.7)], water_h1: Some(4.87), c13: &[l(49.00, 7, 21.4)] },
    Entry {
        names: &["acetone", "acetone-d6", "(cd3)2co"],
        label: "acetone-d6",
        h1: &[l(2.05, 5, 2.2)],
        water_h1: Some(2.84),
        c13: &[l(206.26, 1, 0.0), l(29.84, 7, 19.4)],
    },
    Entry { names: &["c6d6", "benzene-d6", "benzene"], label: "C6D6", h1: &[l(7.16, 1, 0.0)], water_h1: Some(0.40), c13: &[l(128.06, 3, 24.3)] },
    Entry {
        names: &["cd2cl2", "dichloromethane-d2", "methylene chloride-d2", "dcm-d2"],
        label: "CD2Cl2",
        h1: &[l(5.32, 3, 1.1)],
        water_h1: Some(1.52),
        c13: &[l(53.84, 5, 27.2)],
    },
    Entry {
        names: &["cd3cn", "acetonitrile-d3", "acetonitrile"],
        label: "CD3CN",
        h1: &[l(1.94, 5, 2.5)],
        water_h1: Some(2.13),
        c13: &[l(118.26, 1, 0.0), l(1.32, 7, 21.0)],
    },
    Entry {
        names: &["thf", "thf-d8", "tetrahydrofuran-d8"],
        label: "THF-d8",
        h1: &[l(3.58, 1, 0.0), l(1.72, 1, 0.0)],
        water_h1: Some(2.46),
        c13: &[l(67.21, 5, 22.2), l(25.31, 5, 20.5)],
    },
    Entry {
        names: &["tol", "toluene-d8", "toluene"],
        label: "toluene-d8",
        h1: &[l(7.09, 1, 0.0), l(7.01, 1, 0.0), l(6.97, 1, 0.0), l(2.08, 5, 2.3)],
        water_h1: Some(0.43),
        c13: &[l(137.48, 1, 0.0), l(129.24, 3, 23.0), l(128.33, 3, 24.0), l(125.13, 3, 24.0), l(20.43, 7, 19.0)],
    },
];

fn entry(solvent: &str) -> Option<&'static Entry> {
    let s = solvent.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    SOLVENTS.iter().find(|e| e.names.contains(&s.as_str())).or_else(|| SOLVENTS.iter().find(|e| e.label.eq_ignore_ascii_case(&s)))
}

/// The usual name for a solvent as a file writes it (`DMSO` → `DMSO-d6`), or the text itself.
pub fn solvent_label(solvent: &str) -> String {
    entry(solvent).map_or_else(|| solvent.trim().to_string(), |e| e.label.to_string())
}

/// A solvent or water peak found in a spectrum.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SolventPeak {
    pub label: String,
    pub kind: SolventKind,
    /// Where the tables put it.
    pub expected_ppm: f64,
    /// Where it is in this spectrum.
    pub found_ppm: f64,
    /// The span it covers: `found_ppm` ± this.
    pub half_width_ppm: f64,
    /// Its lines, and how close a peak must be to one to be it.
    pub lines_ppm: Vec<f64>,
    pub tolerance_ppm: f64,
}

impl SolventPeak {
    /// Whether a peak at `ppm` is one of this signal's lines.
    pub fn covers(&self, ppm: f64) -> bool {
        self.lines_ppm.iter().any(|l| (ppm - l).abs() <= self.tolerance_ppm)
    }
}

/// The solvent's peaks in `spec`, found among `peaks` near the tabulated shifts. A residual
/// signal must also look like itself: its pattern of lines (a CDCl3 carbon triplet, a CD2Cl2
/// carbon quintet), and a singlet must not have neighbours as tall as itself a few hertz away (so
/// a compound's triplet next to CHCl3 is not taken for it). Nothing for an unknown solvent.
pub fn find_solvent_peaks(spec: &Spectrum, peaks: &[Peak]) -> Vec<SolventPeak> {
    let Some(e) = entry(&spec.solvent) else { return Vec::new() };
    let mhz = if spec.observe_mhz > 0.0 { spec.observe_mhz } else { return Vec::new() };
    let carbon = spec.nucleus.contains('C') && spec.nucleus.contains("13");
    let proton = !carbon && (spec.nucleus.is_empty() || spec.nucleus.contains('H'));
    let (residuals, search_ppm): (&[Line], f64) = if proton {
        (e.h1, 0.15)
    } else if carbon {
        (e.c13, 1.5)
    } else {
        (&[], 0.0)
    };
    let mut out = Vec::new();
    for line in residuals {
        if let Some((centre, half)) = find_pattern(peaks, line, search_ppm, mhz) {
            let step = line.j_hz / mhz;
            let n = line.lines.max(1);
            let lines_ppm = (0..n).map(|k| centre + f64::from(n - 1) / 2.0 * step - f64::from(k) * step).collect();
            let tolerance_ppm = (0.3 * line.j_hz).max(1.5) / mhz;
            out.push(SolventPeak {
                label: e.label.into(),
                kind: SolventKind::Residual,
                expected_ppm: line.ppm,
                found_ppm: centre,
                half_width_ppm: half,
                lines_ppm,
                tolerance_ppm,
            });
        }
    }
    if proton && let Some(w) = e.water_h1 {
        // Water: broad and wandering; the tallest line near where it should be.
        let near = peaks.iter().filter(|p| (p.ppm - w).abs() <= 0.35 && p.height > 0.0);
        if let Some(top) = near.max_by(|a, b| a.height.total_cmp(&b.height)) {
            let half = 0.06_f64.max(top.width_ppm);
            out.push(SolventPeak {
                label: "water".into(),
                kind: SolventKind::Water,
                expected_ppm: w,
                found_ppm: top.ppm,
                half_width_ppm: half,
                lines_ppm: vec![top.ppm],
                tolerance_ppm: half,
            });
        }
    }
    out
}

/// The centre and half width (ppm) of the best match for `line` among the peaks.
fn find_pattern(peaks: &[Peak], line: &Line, search_ppm: f64, mhz: f64) -> Option<(f64, f64)> {
    let step = line.j_hz / mhz;
    let n = line.lines.max(1);
    let tol = (0.3 * line.j_hz).max(1.5) / mhz;
    let half_span = f64::from(n - 1) / 2.0 * step;
    let real: Vec<&Peak> = peaks.iter().filter(|p| p.height > 0.0).collect();
    let mut best: Option<(u32, f64, f64, f64)> = None; // (lines matched, their height, distance from expected, centre)
    for c in real.iter().filter(|p| (p.ppm - line.ppm).abs() <= search_ppm) {
        // Try this peak as each line of the pattern, so a weak centre line still works.
        for k in 0..n {
            let centre = c.ppm + half_span - f64::from(k) * step;
            if (centre - line.ppm).abs() > search_ppm {
                continue;
            }
            let hits: Vec<f64> = (0..n)
                .filter_map(|j| {
                    let at = centre + half_span - f64::from(j) * step;
                    // A line of the same signal is within a factor of ten of the one tried.
                    real.iter()
                        .filter(|p| (p.ppm - at).abs() <= tol && p.height >= 0.1 * c.height && p.height <= 10.0 * c.height)
                        .map(|p| p.height)
                        .reduce(f64::max)
                })
                .collect();
            let matched = hits.len() as u32;
            let height: f64 = hits.iter().sum();
            let enough = if n == 1 { 1 } else { (n * 3).div_ceil(5).max(2) };
            if matched < enough {
                continue;
            }
            if n == 1 {
                // A singlet: nothing nearly as tall within 12 Hz of it.
                let crowded = real.iter().any(|p| {
                    let d = (p.ppm - c.ppm).abs() * mhz;
                    d > 0.4 && d < 12.0 && p.height > 0.3 * c.height
                });
                if crowded {
                    continue;
                }
            }
            let dist = (centre - line.ppm).abs();
            let better = best.is_none_or(|(m, h, d, _)| matched > m || (matched == m && (height > h * 1.05 || (height >= h * 0.95 && dist < d))));
            if better {
                best = Some((matched, height, dist, centre));
            }
        }
    }
    best.map(|(_, _, _, centre)| (centre, half_span + (3.0 / mhz).max(tol)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(ppm: f64, height: f64) -> Peak {
        Peak { ppm, height, width_ppm: 0.0025, width_hz: 1.0, index: 0 }
    }

    fn spec(nucleus: &str, solvent: &str) -> Spectrum {
        Spectrum { real: vec![0.0; 4], imag: None, first_ppm: 10.0, last_ppm: 0.0, observe_mhz: 400.0, nucleus: nucleus.into(), solvent: solvent.into() }
    }

    #[test]
    fn finds_residual_and_water_even_when_misreferenced() {
        // CHCl3 (a singlet at 7.24) next to a compound triplet at 7.307 / 7.28 / 7.256 (J 8 Hz
        // at 300 MHz): the triplet's middle line is nearer 7.26 but has neighbours.
        let peaks = [peak(7.307, 20.0), peak(7.28, 40.0), peak(7.256, 20.0), peak(7.205, 15.0), peak(2.29, 90.0), peak(1.60, 10.0)];
        let found = find_solvent_peaks(&Spectrum { observe_mhz: 300.0, ..spec("1H", "CDCl3") }, &peaks);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!((found[0].label.as_str(), found[0].kind), ("CDCl3", SolventKind::Residual));
        assert!((found[0].found_ppm - 7.205).abs() < 1e-9, "the singlet, not the triplet: {}", found[0].found_ppm);
        assert_eq!(found[1].kind, SolventKind::Water);
        // the carbon triplet of CDCl3 at 101 MHz, 0.9 ppm off: centred on the middle line
        let c = [peak(76.56, 10.0), peak(76.24, 11.0), peak(75.93, 10.0), peak(169.4, 3.0)];
        let found = find_solvent_peaks(&Spectrum { observe_mhz: 100.6, ..spec("13C", "CDCl3") }, &c);
        assert_eq!(found.len(), 1);
        assert!((found[0].found_ppm - 76.24).abs() < 0.01, "{}", found[0].found_ppm);
        // CD2Cl2's carbon quintet (27 Hz at 151 MHz) with compound carbons 0.29 and 0.91 ppm away
        let q: Vec<Peak> =
            [-2.0, -1.0, 0.0, 1.0, 2.0].iter().map(|k| peak(53.84 + k * 27.2 / 150.9, 10.0)).chain([peak(53.55, 30.0), peak(52.93, 30.0)]).collect();
        let found = find_solvent_peaks(&Spectrum { observe_mhz: 150.9, ..spec("13C", "CD2Cl2") }, &q);
        assert_eq!(found.len(), 1);
        let s = &found[0];
        assert!((s.found_ppm - 53.84).abs() < 0.01, "{}", s.found_ppm);
        assert!(!s.covers(52.93) && !s.covers(53.55), "compound carbons inside the quintet's span are not solvent");
        assert!(s.covers(53.84 + 27.2 / 150.9));
        // the same quintet drowned in low, broad wiggles (as truncated 13C FIDs give)
        let mut noisy = q.clone();
        noisy.extend((0..40).map(|i| peak(53.3 + f64::from(i) * 0.017, 0.15)));
        let found = find_solvent_peaks(&Spectrum { observe_mhz: 150.9, ..spec("13C", "CD2Cl2") }, &noisy);
        assert!((found[0].found_ppm - 53.84).abs() < 0.01, "wiggles ignored: {}", found[0].found_ppm);
    }

    #[test]
    fn unknown_solvents_and_names() {
        assert!(find_solvent_peaks(&spec("1H", ""), &[peak(7.26, 1.0)]).is_empty());
        assert!(find_solvent_peaks(&spec("1H", "unobtainium"), &[peak(7.26, 1.0)]).is_empty());
        assert_eq!(solvent_label("DMSO"), "DMSO-d6");
        assert_eq!(solvent_label("cd2cl2"), "CD2Cl2");
        assert_eq!(solvent_label("Foo"), "Foo");
        // D2O: just the HOD peak
        let f = find_solvent_peaks(&spec("1H", "D2O"), &[peak(4.81, 100.0), peak(3.65, 20.0)]);
        assert_eq!(f[0].kind, SolventKind::Water);
        assert_eq!(f.len(), 1);
    }
}

//! The group delay of Bruker's digital filter, for data that does not record it.
//!
//! Spectrometers with digital oversampling start the FID with a filter delay of a few dozen
//! points; left in, it shows up as a huge first-order phase error. Files from TopSpin record it
//! as `GRPDLY`. Older files (UXNMR, XWIN-NMR) leave `GRPDLY` out or set it to -1; the delay then
//! follows from the firmware version `DSPFVS` and the decimation factor `DECIM`, by the table
//! Bruker published for its DSP firmware (as tabulated by W. M. Westler and F. Abildgaard, and in
//! many open NMR readers since).

/// `(DECIM, group delay in points)` for DSPFVS 10.
const V10: &[(u32, f64)] = &[
    (2, 44.75),
    (3, 33.5),
    (4, 66.625),
    (6, 59.083_333_333_333_336),
    (8, 68.5625),
    (12, 60.375),
    (16, 69.531_25),
    (24, 61.020_833_333_333_336),
    (32, 70.015_625),
    (48, 61.343_75),
    (64, 70.257_812_5),
    (96, 61.505_208_333_333_336),
    (128, 70.378_906_25),
    (192, 61.585_937_5),
    (256, 70.439_453_125),
    (384, 61.626_302_083_333_336),
    (512, 70.469_726_562_5),
    (768, 61.646_484_375),
    (1024, 70.484_863_281_25),
    (1536, 61.656_575_520_833_336),
    (2048, 70.492_431_640_625),
];

/// DSPFVS 11 and 12 differ only at DECIM 16, 32 and 64.
const V11: &[(u32, f64)] = &[
    (2, 46.0),
    (3, 36.5),
    (4, 48.0),
    (6, 50.166_666_666_666_664),
    (8, 53.25),
    (12, 69.5),
    (16, 72.25),
    (24, 70.166_666_666_666_67),
    (32, 72.75),
    (48, 70.5),
    (64, 73.0),
    (96, 70.666_666_666_666_67),
    (128, 72.5),
    (192, 71.333_333_333_333_33),
    (256, 72.25),
    (384, 71.666_666_666_666_67),
    (512, 72.125),
    (768, 71.833_333_333_333_33),
    (1024, 72.0625),
    (1536, 71.916_666_666_666_67),
    (2048, 72.031_25),
];

const V12_DIFFERENT: &[(u32, f64)] = &[(16, 71.625), (32, 72.125), (64, 72.375)];

const V13: &[(u32, f64)] = &[
    (2, 2.75),
    (3, 2.833_333_333_333_333_5),
    (4, 2.875),
    (6, 2.916_666_666_666_666_5),
    (8, 2.9375),
    (12, 2.958_333_333_333_333_5),
    (16, 2.968_75),
    (24, 2.979_166_666_666_666_5),
    (32, 2.984_375),
    (48, 2.989_583_333_333_333_5),
    (64, 2.992_187_5),
    (96, 2.994_791_666_666_666_5),
];

/// The filter's group delay in points, from the recorded `GRPDLY` when it is usable, else from
/// `DSPFVS` and `DECIM`. `None` when neither says (analogue-filtered data: no delay).
pub fn group_delay(grpdly: Option<f64>, dspfvs: Option<f64>, decim: Option<f64>) -> Option<f64> {
    if let Some(g) = grpdly.filter(|g| g.is_finite() && *g > 0.0) {
        return Some(g);
    }
    let decim = decim.filter(|d| d.is_finite() && *d >= 1.0 && d.fract() == 0.0)?;
    let key = decim as u32;
    let find = |t: &[(u32, f64)]| t.iter().find(|(d, _)| *d == key).map(|(_, g)| *g);
    match dspfvs.filter(|v| v.is_finite())? as i64 {
        10 => find(V10),
        11 => find(V11),
        12 => find(V12_DIFFERENT).or_else(|| find(V11)),
        13 => find(V13),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_delay_wins_and_old_firmware_uses_the_table() {
        assert_eq!(group_delay(Some(67.98), Some(12.0), Some(32.0)), Some(67.98));
        // UXNMR 400 MHz data (DSPFVS 12, DECIM 32) and a -1 placeholder (DSPFVS 10, DECIM 24)
        assert_eq!(group_delay(None, Some(12.0), Some(32.0)), Some(72.125));
        assert_eq!(group_delay(Some(-1.0), Some(10.0), Some(24.0)), Some(61.020_833_333_333_336));
        assert_eq!(group_delay(None, Some(11.0), Some(32.0)), Some(72.75));
        assert_eq!(group_delay(None, Some(12.0), Some(24.0)), Some(70.166_666_666_666_67));
        // newer firmware without GRPDLY, odd decimations, nonsense: no guess
        assert_eq!(group_delay(None, Some(20.0), Some(2432.0)), None);
        assert_eq!(group_delay(None, Some(12.0), Some(4341.333)), None);
        assert_eq!(group_delay(None, None, Some(32.0)), None);
        assert_eq!(group_delay(Some(f64::NAN), Some(f64::INFINITY), Some(-3.0)), None);
    }
}

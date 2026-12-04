//! The ways real instrument files differ from the textbook, each reproduced with synthetic data
//! (the real spectra that showed them are not ours to ship; `tests/real_spectra.rs` in the engine
//! runs on them when they are downloaded, see docs/nmr-test-data.md).

use bench_nmr::{Coupling, NmrData, PeakParams, Pipeline, SynthParams, SynthSignal, pick_peaks, read_bruker_1d, read_jcamp, synthesize_fid};

/// A 400 MHz ethyl group (q 3.64, t 1.17, J 7.1) as an older spectrometer stores it: a digital
/// filter delay of 72.125 points that the parameter file does not record.
fn delayed_fid() -> bench_nmr::Fid {
    let ethyl = |ppm: f64, nuclei: f64, partners: u32| SynthSignal { ppm, nuclei, linewidth_hz: 1.0, couplings: vec![Coupling { j_hz: 7.1, partners }] };
    synthesize_fid(&SynthParams {
        observe_mhz: 400.13,
        spectral_width_hz: 4807.69230769231,
        carrier_ppm: 4.7,
        points: 16384,
        nucleus: "1H".into(),
        signals: vec![ethyl(3.64, 2.0, 3), ethyl(1.17, 3.0, 2)],
        noise_rms: 0.0005,
        seed: 7,
        group_delay: 72.125,
    })
    .unwrap()
}

fn acqus(extra: &str) -> String {
    format!(
        "##TITLE= Parameter file, UXNMR\n##JCAMPDX= 5.0\n##$BF1= 400.13\n##$O1= 1880.611\n##$SFO1= 400.131880611\n\
         ##$SW_h= 4807.69230769231\n##$NUC1= <1H>\n##$TD= 32768\n##$BYTORDA= 1\n##$DTYPA= 0\n##$NC= 0\n{extra}##END=\n"
    )
}

fn int32_be(fid: &bench_nmr::Fid) -> Vec<u8> {
    let peak = fid.points.iter().map(|z| z.re.abs().max(z.im.abs())).fold(0.0, f64::max);
    let k = 1e8 / peak;
    fid.points.iter().flat_map(|z| [(z.re * k) as i32, (z.im * k) as i32]).flat_map(i32::to_be_bytes).collect()
}

#[test]
fn old_bruker_data_without_grpdly_uses_the_firmware_table() {
    let bytes = int32_be(&delayed_fid());
    let fid = read_bruker_1d(acqus("##$DSPFVS= 12\n##$DECIM= 32\n##$SOLVENT= <D2O>\n").as_bytes(), &bytes, None).unwrap();
    assert_eq!(fid.group_delay, 72.125, "DSPFVS 12, DECIM 32");
    assert_eq!(fid.solvent, "D2O");
    let p = Pipeline::standard().run_detailed(&NmrData::Fid(fid)).unwrap();
    // Absorptive lines: nothing dips far below the baseline (a wrong delay leaves dispersive,
    // half-negative lines no phasing can fix).
    let dip = |s: &bench_nmr::Spectrum| {
        let max = s.real.iter().copied().fold(0.0, f64::max);
        s.real.iter().copied().fold(0.0, f64::min) / max
    };
    assert!(dip(&p.spectrum) > -0.02, "dips to {} of the tallest line", dip(&p.spectrum));
    assert_eq!(pick_peaks(&p.spectrum, &PeakParams::default()).unwrap().len(), 7, "a quartet and a triplet");
    let peaks = pick_peaks(&p.spectrum, &PeakParams::default()).unwrap();
    // the quartet's inner lines and the triplet's centre, where they belong
    for want in [3.64 + 3.55 / 400.13, 3.64 - 3.55 / 400.13, 1.17] {
        assert!(peaks.iter().any(|q| (q.ppm - want).abs() < 0.002), "no line at {want}: {:?}", peaks.iter().map(|q| q.ppm).collect::<Vec<_>>());
    }
    // the same data with the delay unknown (newer firmware, no table entry) cannot be phased:
    // the table is doing the work
    let fid = read_bruker_1d(acqus("##$DSPFVS= 20\n##$DECIM= 32\n").as_bytes(), &bytes, None).unwrap();
    assert_eq!(fid.group_delay, 0.0);
    let bad = Pipeline::standard().run_detailed(&NmrData::Fid(fid)).unwrap();
    // Measured: 38 broken lines dipping to -15 %, against the clean 4 + 3 with the table.
    let count = |s: &bench_nmr::Spectrum| pick_peaks(s, &PeakParams::default()).unwrap().len();
    assert!(count(&bad.spectrum) > 7 && dip(&bad.spectrum) < -0.1, "{} lines, dip {}", count(&bad.spectrum), dip(&bad.spectrum));
}

/// A processed spectrum as TopSpin exports it: X in Hz counted from the right edge (FIRST = the
/// spectral width, LAST = 0), the real axis given by `$OFFSET` (ppm of the first point) or by
/// `.SHIFT REFERENCE` (ppm of a numbered point).
fn exported(axis_lines: &str) -> String {
    let n = 1000;
    let sw = 4000.0; // Hz, at 400 MHz: 10 ppm wide
    // one sharp line at point 400
    let ys: Vec<i64> = (0..n)
        .map(|i| {
            if i == 400 {
                1_000_000
            } else if (i as i64 - 400).abs() == 1 {
                300_000
            } else {
                0
            }
        })
        .collect();
    let mut data = String::new();
    for (row, chunk) in ys.chunks(10).enumerate() {
        let x = sw - sw * (row * 10) as f64 / (n - 1) as f64;
        data.push_str(&format!("{x} {}\n", chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(" ")));
    }
    format!(
        "##TITLE= exported\n##JCAMPDX= 5.0\n##DATA TYPE= NMR SPECTRUM\n##DATA CLASS= NTUPLES\n##.OBSERVE FREQUENCY= 400.13\n\
         ##.OBSERVE NUCLEUS= ^1H\n##.SOLVENT NAME= CDCl3\n{axis_lines}##$SF= 400.0\n##NTUPLES= NMR SPECTRUM\n##VAR_NAME= MASS, SPECTRUM/REAL\n\
         ##SYMBOL= X, R\n##VAR_TYPE= INDEPENDENT, DEPENDENT\n##VAR_FORM= AFFN, AFFN\n##VAR_DIM= {n}, {n}\n##UNITS= HZ, ARBITRARY UNITS\n\
         ##FIRST= {sw}, 0\n##LAST= 0, 0\n##FACTOR= 1, 1\n##PAGE= N=1\n##DATA TABLE= (X++(R..R)), XYDATA\n{data}##END NTUPLES= NMR SPECTRUM\n##END=\n"
    )
}

fn axis(text: &str) -> (f64, f64, String) {
    match read_jcamp(text.as_bytes()).unwrap() {
        NmrData::Spectrum(s) => (s.first_ppm, s.last_ppm, s.solvent),
        NmrData::Fid(_) => panic!("expected a spectrum"),
    }
}

#[test]
fn hz_axes_counted_from_the_edge_are_placed_by_offset_or_shift_reference() {
    // $OFFSET: the first point is 12.0 ppm, so the window is 12.0 .. 2.0
    let (first, last, solvent) = axis(&exported("##$OFFSET= 12.0\n"));
    assert!((first - 12.0).abs() < 1e-9 && (last - 2.0).abs() < 1e-9, "{first} {last}");
    assert_eq!(solvent, "CDCl3");
    // .SHIFT REFERENCE wins and may name any point (here point 501 is 7.0 ppm)
    let (first, last, _) = axis(&exported("##.SHIFT REFERENCE= INTERNAL, CDCl3, 501, 7.0\n##$OFFSET= 99\n"));
    assert!((first - 12.0).abs() < 0.01 && (last - 2.0).abs() < 0.01, "{first} {last}");
    // the parenthesised form, point 0 meaning the first point
    let (first, _, _) = axis(&exported("##.SHIFT REFERENCE= (INTERNAL, CDCl3, 0, 11.5)\n"));
    assert!((first - 11.5).abs() < 1e-9, "{first}");
    // nothing to place it: Hz over the frequency, as before
    let (first, last, _) = axis(&exported(""));
    assert!((first - 10.0).abs() < 1e-9 && last.abs() < 1e-9, "{first} {last}");
    // a hostile reference is refused, not believed
    assert!(read_jcamp(exported("##$OFFSET= 1e300\n").as_bytes()).is_err());
}

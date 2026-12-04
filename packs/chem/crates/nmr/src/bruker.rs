//! Bruker raw 1D data: the `acqus` parameter file (JCAMP-DX style `##$KEY= value` records), the
//! binary `fid` and, optionally, `procs` for the reference frequency. Implemented from the publicly
//! documented parameter names and file layout.

use crate::jcamp::{Header, clean_nucleus, split_ldrs};
use crate::model::count_from_f64;
use crate::{Complex64, Fid, MAX_INPUT_BYTES, NmrError, Result};

fn err(file: &'static str, message: impl Into<String>) -> NmrError {
    NmrError::Bruker { file, message: message.into() }
}

fn header(file: &'static str, bytes: &[u8]) -> Result<Header> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(NmrError::InputTooLarge { bytes: bytes.len(), max: MAX_INPUT_BYTES });
    }
    let ldrs = split_ldrs(&String::from_utf8_lossy(bytes)).map_err(|e| err(file, e.to_string()))?;
    if ldrs.is_empty() {
        return Err(err(file, "no ##$KEY= parameter records"));
    }
    Ok(Header::from_ldrs(&ldrs))
}

fn num(h: &Header, file: &'static str, key: &str) -> Result<Option<f64>> {
    h.num(key).map_err(|e| err(file, e.to_string()))
}

/// Reads a Bruker 1D FID from the bytes of `acqus`, `fid` and optionally `procs`.
///
/// Uses `TD` (total stored values, real and imaginary interleaved), `SW_h`, `SFO1` (or
/// `BF1 + O1`), `BF1`, `O1`, `NUC1`, `BYTORDA` (0 little-endian, 1 big-endian), `DTYPA` (0 32-bit
/// integers, 2 64-bit floats), `NC` (integer scaling exponent) and `GRPDLY` (digital filter group
/// delay in points). The carrier ppm is `(SFO1 - SF) / SF * 1e6`, with `SF` from `procs` when given
/// and `BF1` otherwise. When `GRPDLY` is missing or negative (older UXNMR / XWIN-NMR data) the
/// group delay comes from `DSPFVS` and `DECIM` ([`crate::group_delay`]); failing that it is 0.
pub fn read_bruker_1d(acqus: &[u8], fid: &[u8], procs: Option<&[u8]>) -> Result<Fid> {
    if fid.len() > MAX_INPUT_BYTES {
        return Err(NmrError::InputTooLarge { bytes: fid.len(), max: MAX_INPUT_BYTES });
    }
    let a = header("acqus", acqus)?;
    let sw = num(&a, "acqus", "$SWH")?.filter(|v| *v > 0.0).ok_or_else(|| err("acqus", "missing or non-positive ##$SW_h="))?;
    let bf1 = num(&a, "acqus", "$BF1")?.filter(|v| *v > 0.0);
    let o1 = num(&a, "acqus", "$O1")?.unwrap_or(0.0);
    let sfo1 = match num(&a, "acqus", "$SFO1")?.filter(|v| *v > 0.0) {
        Some(v) => v,
        None => bf1.map(|b| b + o1 * 1e-6).ok_or_else(|| err("acqus", "missing ##$SFO1= and ##$BF1="))?,
    };
    let sf = match procs {
        Some(p) => num(&header("procs", p)?, "procs", "$SF")?.filter(|v| *v > 0.0),
        None => None,
    }
    .or(bf1)
    .unwrap_or(sfo1);
    let carrier_ppm = (sfo1 - sf) / sf * 1e6;

    let big_endian = match num(&a, "acqus", "$BYTORDA")? {
        None | Some(0.0) => false,
        Some(1.0) => true,
        Some(v) => return Err(err("acqus", format!("##$BYTORDA= {v}: expected 0 (little-endian) or 1 (big-endian)"))),
    };
    let float = match num(&a, "acqus", "$DTYPA")? {
        None | Some(0.0) => false,
        Some(2.0) => true,
        Some(v) => return Err(err("acqus", format!("##$DTYPA= {v}: only 0 (32-bit integer) and 2 (64-bit float) are supported"))),
    };
    let width = if float { 8 } else { 4 };
    let available = fid.len() / width;
    let td = match num(&a, "acqus", "$TD")? {
        Some(v) if v > 0.0 => {
            // TD counts real values (pairs); reject odd and absurd sizes before comparing with the file.
            if v % 2.0 != 0.0 {
                return Err(err("acqus", format!("##$TD= {v} is not an even whole number: real and imaginary values must pair up")));
            }
            count_from_f64("##$TD / 2", v / 2.0).map_err(|e| err("acqus", e.to_string()))?.saturating_mul(2)
        }
        _ => available,
    };
    if td % 2 != 0 {
        return Err(err("acqus", format!("##$TD= {td} is odd: real and imaginary values must pair up")));
    }
    if td > available {
        return Err(err("fid", format!("file holds {available} values but ##$TD= {td} (truncated?)")));
    }
    if td < 4 {
        return Err(err("fid", format!("only {td} values: at least 2 complex points needed")));
    }
    // Integer data are scaled by 2^NC.
    let nc_scale = match num(&a, "acqus", "$NC")? {
        Some(nc) if !float && nc.fract() == 0.0 && nc.abs() <= 60.0 => 2f64.powi(nc as i32),
        _ => 1.0,
    };
    let bytes = fid.get(..td * width).ok_or_else(|| err("fid", "file shorter than ##$TD="))?;
    let mut values = Vec::with_capacity(td);
    if float {
        for &b in bytes.as_chunks::<8>().0 {
            let v = if big_endian { f64::from_be_bytes(b) } else { f64::from_le_bytes(b) };
            if !v.is_finite() {
                return Err(err("fid", format!("value {} is not a finite number", values.len())));
            }
            values.push(v);
        }
    } else {
        for &b in bytes.as_chunks::<4>().0 {
            let v = if big_endian { i32::from_be_bytes(b) } else { i32::from_le_bytes(b) };
            values.push(v as f64 * nc_scale);
        }
    }
    let points: Vec<Complex64> = values.as_chunks::<2>().0.iter().map(|&[re, im]| Complex64::new(re, im)).collect();
    let n = points.len();
    let group_delay = crate::dsp::group_delay(num(&a, "acqus", "$GRPDLY")?, num(&a, "acqus", "$DSPFVS")?, num(&a, "acqus", "$DECIM")?)
        .filter(|g| *g < n as f64)
        .unwrap_or(0.0);
    let nucleus = a.text("$NUC1").map(clean_nucleus).unwrap_or_default();
    let solvent = a.text("$SOLVENT").map(|s| s.trim().trim_matches(|c| c == '<' || c == '>').chars().take(40).collect()).unwrap_or_default();
    let fid = Fid { points, spectral_width_hz: sw, observe_mhz: sfo1, nucleus, carrier_ppm, group_delay, solvent };
    fid.validate()?;
    Ok(fid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acqus(extra: &str) -> String {
        format!(
            "##TITLE= Parameter file\n##JCAMPDX= 5.0\n##$BF1= 400.13\n##$O1= 1880.611\n##$SFO1= 400.131880611\n\
             ##$SW_h= 4807.69230769231\n##$NUC1= <1H>\n##$GRPDLY= 67.9862518310547\n##$NUC= (0..15)\n<1H> <off> <off>\n{extra}##END=\n"
        )
    }

    fn values() -> Vec<i32> {
        (0..512).map(|i| ((i as f64 * 0.3).sin() * 1e6) as i32).collect()
    }

    #[test]
    fn reads_int32_both_endians_and_float64() {
        let v = values();
        let le: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).chain([0u8; 1024]).collect();
        let fid = read_bruker_1d(acqus("##$TD= 512\n##$BYTORDA= 0\n##$DTYPA= 0\n").as_bytes(), &le, None).unwrap();
        assert_eq!(fid.len(), 256);
        assert_eq!(fid.points[3], Complex64::new(v[6] as f64, v[7] as f64));
        assert!((fid.carrier_ppm - 1880.611 / 400.13).abs() < 1e-6);
        assert_eq!(fid.nucleus, "1H");
        assert!((fid.group_delay - 67.98625).abs() < 1e-4);
        assert!((fid.observe_mhz - 400.131880611).abs() < 1e-12);

        let be: Vec<u8> = v.iter().flat_map(|x| x.to_be_bytes()).collect();
        let fid_be = read_bruker_1d(acqus("##$TD= 512\n##$BYTORDA= 1\n##$NC= 2\n").as_bytes(), &be, None).unwrap();
        assert_eq!(fid_be.points[3], fid.points[3] * 4.0);

        let f: Vec<u8> = v.iter().flat_map(|x| (*x as f64 * 0.5).to_le_bytes()).collect();
        let fid_f = read_bruker_1d(acqus("##$TD= 512\n##$DTYPA= 2\n##$NC= 2\n").as_bytes(), &f, None).unwrap();
        assert_eq!(fid_f.points[3], fid.points[3] * 0.5);

        // procs SF moves the reference: carrier = (SFO1 - SF) / SF.
        let procs = b"##$SF= 400.13\n";
        let p = read_bruker_1d(acqus("##$TD= 512\n").as_bytes(), &le, Some(procs)).unwrap();
        assert!((p.carrier_ppm - (400.131880611 - 400.13) / 400.13 * 1e6).abs() < 1e-9);
    }

    #[test]
    fn mutated_parameters_never_panic() {
        let le: Vec<u8> = values().iter().flat_map(|x| x.to_le_bytes()).collect();
        let base = acqus("##$TD= 512\n##$DTYPA= 0\n").into_bytes();
        let alphabet = b"#=$<>-.0123456789e\n ";
        let mut state = 5u64;
        let mut next = |m: usize| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % m.max(1)
        };
        for _ in 0..500 {
            let mut a = base.clone();
            for _ in 0..1 + next(3) {
                let at = next(a.len());
                a[at] = alphabet[next(alphabet.len())];
            }
            let cut = next(le.len() + 1);
            let _ = read_bruker_1d(&a, &le[..cut], Some(&a));
        }
    }

    #[test]
    fn rejects_hostile_input() {
        let le: Vec<u8> = values().iter().flat_map(|x| x.to_le_bytes()).collect();
        let cases: Vec<(String, Vec<u8>)> = vec![
            (acqus("##$TD= 1024\n"), le.clone()),               // truncated fid
            (acqus("##$TD= 511\n"), le.clone()),                // odd TD
            (acqus("##$TD= 4000000000000\n"), le.clone()),      // absurd TD
            (acqus("##$TD= 512\n##$DTYPA= 1\n"), le.clone()),   // unsupported type
            (acqus("##$TD= 512\n##$BYTORDA= 7\n"), le.clone()), // bad byte order
            (acqus("##$TD= 512\n").replace("##$SW_h= 4807.69230769231", "##$SW_h= nan"), le.clone()),
            (acqus("##$TD= 512\n").replace("##$SW_h= 4807.69230769231", ""), le.clone()),
            (acqus("").replace("##$SFO1= 400.131880611\n", "").replace("##$BF1= 400.13\n", ""), le.clone()),
            (acqus(""), vec![1, 2, 3]), // too short
            ("garbage".into(), le.clone()),
            (acqus("##$DTYPA= 2\n"), f64::NAN.to_le_bytes().repeat(8)),
        ];
        for (i, (a, f)) in cases.iter().enumerate() {
            assert!(read_bruker_1d(a.as_bytes(), f, None).is_err(), "case {i} should be rejected");
        }
    }
}

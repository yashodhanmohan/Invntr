//! JCAMP-DX 1D NMR: reads `##XYDATA=(X++(Y..Y))` spectra and `##NTUPLES` FIDs and spectra with
//! real and imaginary pages, and writes both. Implemented from the public JCAMP-DX 4.24 and NMR
//! 5.x specifications.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::asdf::{decode_xy_table, encode_affn, encode_dif};
use crate::model::count_from_f64;
use crate::{Complex64, Fid, MAX_INPUT_BYTES, NmrData, NmrError, Result, Spectrum};

/// Most labelled data records accepted in one file.
const MAX_RECORDS: usize = 1 << 20;
/// Longest nucleus label kept from a file.
const NUCLEUS_LEN: usize = 16;

/// One labelled data record: `##LABEL= value` plus any following lines that do not start a new
/// record (the data of a table).
#[derive(Debug, Clone)]
pub(crate) struct Ldr {
    /// Normalised label: upper case without spaces, dashes, slashes or underscores.
    pub label: String,
    pub value: String,
    pub line: usize,
    pub data: Vec<(usize, String)>,
}

fn normalise_label(label: &str) -> String {
    label.chars().filter(|c| !matches!(c, ' ' | '\t' | '-' | '/' | '_')).flat_map(char::to_uppercase).collect()
}

/// Splits JCAMP-DX text (also Bruker parameter files) into labelled records, dropping `$$`
/// comments.
pub(crate) fn split_ldrs(text: &str) -> Result<Vec<Ldr>> {
    let mut out: Vec<Ldr> = Vec::new();
    for (i, raw) in text.split('\n').enumerate() {
        let line_no = i + 1;
        let mut line = raw.trim_end_matches('\r');
        if let Some(pos) = line.find("$$") {
            line = &line[..pos];
        }
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("##") {
            let (label, value) = rest.split_once('=').unwrap_or((rest, ""));
            let label = normalise_label(label);
            if label.is_empty() {
                continue;
            }
            if out.len() >= MAX_RECORDS {
                return Err(NmrError::JcampFormat(format!("more than {MAX_RECORDS} labelled records")));
            }
            out.push(Ldr { label, value: value.trim().to_string(), line: line_no, data: Vec::new() });
        } else if !trimmed.trim().is_empty()
            && let Some(last) = out.last_mut()
        {
            last.data.push((line_no, trimmed.trim_end().to_string()));
        }
    }
    Ok(out)
}

/// Header values seen so far, by normalised label.
#[derive(Debug, Default, Clone)]
pub(crate) struct Header {
    map: HashMap<String, (usize, String)>,
}

impl Header {
    pub(crate) fn from_ldrs(ldrs: &[Ldr]) -> Self {
        let mut h = Header::default();
        for l in ldrs {
            h.insert(l);
        }
        h
    }

    fn insert(&mut self, l: &Ldr) {
        self.map.insert(l.label.clone(), (l.line, l.value.clone()));
    }

    pub(crate) fn text(&self, key: &str) -> Option<&str> {
        self.map.get(key).map(|(_, v)| v.as_str())
    }

    /// A numeric value; a present but unparsable or non-finite value is an error.
    pub(crate) fn num(&self, key: &str) -> Result<Option<f64>> {
        let Some((line, v)) = self.map.get(key) else { return Ok(None) };
        let tok = v.split(|c: char| c.is_whitespace() || c == ',').find(|t| !t.is_empty());
        let Some(tok) = tok else { return Ok(None) };
        match tok.parse::<f64>() {
            Ok(x) if x.is_finite() => Ok(Some(x)),
            _ => Err(NmrError::Jcamp { line: *line, message: format!("##{key}= '{v}' is not a finite number") }),
        }
    }

    /// A positive numeric value, ignoring zero or negative ones (used for optional frequencies).
    pub(crate) fn positive(&self, key: &str) -> Result<Option<f64>> {
        Ok(self.num(key)?.filter(|v| *v > 0.0))
    }
}

/// Strips the decorations used for nucleus names: `^1H` (JCAMP) and `<1H>` (Bruker).
pub(crate) fn clean_nucleus(raw: &str) -> String {
    let s: String = raw.trim().trim_start_matches('^').trim_matches(|c| c == '<' || c == '>').trim().chars().take(NUCLEUS_LEN).collect();
    if s.eq_ignore_ascii_case("off") { String::new() } else { s }
}

/// `##.SOLVENT NAME= CDCl3` or Bruker's `##$SOLVENT= <CDCl3>`.
fn solvent(h: &Header) -> String {
    h.text(".SOLVENTNAME")
        .or_else(|| h.text("$SOLVENT"))
        .map(|s| s.trim().trim_matches(|c| c == '<' || c == '>').chars().take(40).collect())
        .unwrap_or_default()
}

fn nucleus(h: &Header) -> String {
    h.text(".OBSERVENUCLEUS").or_else(|| h.text("$NUC1")).map(clean_nucleus).unwrap_or_default()
}

/// Reads a JCAMP-DX 1D NMR file: an FID (`##NTUPLES= NMR FID`) or a spectrum (`##XYDATA` or
/// `##NTUPLES= NMR SPECTRUM`). The first data table in the file is used.
pub fn read_jcamp(bytes: &[u8]) -> Result<NmrData> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(NmrError::InputTooLarge { bytes: bytes.len(), max: MAX_INPUT_BYTES });
    }
    let text = String::from_utf8_lossy(bytes);
    let ldrs = split_ldrs(&text)?;
    if ldrs.is_empty() {
        return Err(NmrError::JcampFormat("not a JCAMP-DX file: no ##LABEL= records".into()));
    }
    let mut header = Header::default();
    for (i, l) in ldrs.iter().enumerate() {
        match l.label.as_str() {
            "XYDATA" => return read_xydata(&header, l),
            "NTUPLES" => return read_ntuples(header, l, ldrs.get(i + 1..).unwrap_or(&[])),
            _ => header.insert(l),
        }
    }
    Err(NmrError::JcampFormat("no ##XYDATA or ##NTUPLES data table found".into()))
}

fn require(h: &Header, key: &str) -> Result<f64> {
    h.num(key)?.ok_or_else(|| NmrError::JcampFormat(format!("missing ##{key}=")))
}

fn compact_upper(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_uppercase).collect()
}

fn read_xydata(h: &Header, l: &Ldr) -> Result<NmrData> {
    let form = compact_upper(&l.value);
    if form != "(X++(Y..Y))" {
        return Err(NmrError::Jcamp { line: l.line, message: format!("unsupported XYDATA form '{}'; expected (X++(Y..Y))", l.value) });
    }
    if h.text("DATATYPE").is_some_and(|t| t.to_uppercase().contains("FID")) {
        return Err(NmrError::JcampFormat("an NMR FID needs ##NTUPLES with real and imaginary pages".into()));
    }
    let n = count_from_f64("##NPOINTS", require(h, "NPOINTS")?)?;
    if n < 2 {
        return Err(NmrError::JcampFormat(format!("##NPOINTS= {n}: a spectrum needs at least 2 points")));
    }
    let first = require(h, "FIRSTX")?;
    let last = require(h, "LASTX")?;
    let yfactor = h.num("YFACTOR")?.unwrap_or(1.0);
    let real = scale(decode_xy_table(&l.data, n)?, yfactor)?;
    let units = h.text("XUNITS").unwrap_or("HZ");
    build_spectrum(h, first, last, units, real, None)
}

fn scale(mut v: Vec<f64>, factor: f64) -> Result<Vec<f64>> {
    if !factor.is_finite() || factor == 0.0 {
        return Err(NmrError::JcampFormat(format!("Y factor must be finite and non-zero, got {factor}")));
    }
    for y in &mut v {
        *y *= factor;
        if !y.is_finite() {
            return Err(NmrError::JcampFormat("scaled ordinate is not finite".into()));
        }
    }
    Ok(v)
}

/// Reference frequency for converting an axis in Hz to ppm.
fn reference_mhz(h: &Header) -> Result<Option<f64>> {
    Ok(match h.positive("$SF")? {
        Some(v) => Some(v),
        None => h.positive(".OBSERVEFREQUENCY")?,
    })
}

fn build_spectrum(h: &Header, first: f64, last: f64, units: &str, mut real: Vec<f64>, mut imag: Option<Vec<f64>>) -> Result<NmrData> {
    let obs = reference_mhz(h)?;
    let units = compact_upper(units);
    let (mut fp, mut lp) = match units.as_str() {
        "HZ" => {
            let mhz = obs.ok_or_else(|| NmrError::JcampFormat("X axis in Hz but no ##.OBSERVE FREQUENCY= or ##$SF= to convert to ppm".into()))?;
            let (fp, lp) = (first / mhz, last / mhz);
            // Hz are often counted from the edge of the window, not from 0 ppm: the file says
            // where the axis sits with ##.SHIFT REFERENCE= (the ppm of one point) or Bruker's
            // ##$OFFSET= (the ppm of the first point).
            let n = real.len().max(2) as f64;
            let shift = match (shift_reference(h), h.num("$OFFSET")?) {
                (Some((point, ppm)), _) => {
                    let k = (point.max(1.0) - 1.0).min(n - 1.0);
                    ppm - (fp + (lp - fp) * k / (n - 1.0))
                }
                (None, Some(offset)) => offset - fp,
                (None, None) => 0.0,
            };
            if !shift.is_finite() || shift.abs() > 1e4 {
                return Err(NmrError::JcampFormat(format!("the shift reference moves the axis by {shift} ppm")));
            }
            (fp + shift, lp + shift)
        }
        "PPM" => (first, last),
        other => return Err(NmrError::JcampFormat(format!("unsupported X units '{other}' for a spectrum (HZ or PPM)"))),
    };
    if fp == lp {
        return Err(NmrError::JcampFormat("first and last X are equal".into()));
    }
    if fp < lp {
        real.reverse();
        if let Some(im) = &mut imag {
            im.reverse();
        }
        std::mem::swap(&mut fp, &mut lp);
    }
    let s = Spectrum { real, imag, first_ppm: fp, last_ppm: lp, observe_mhz: obs.unwrap_or(0.0), nucleus: nucleus(h), solvent: solvent(h) };
    s.validate()?;
    Ok(NmrData::Spectrum(s))
}

/// `##.SHIFT REFERENCE= INTERNAL, CDCl3, 1, 7.26` (optionally in parentheses): the 1-based point
/// number and its ppm.
fn shift_reference(h: &Header) -> Option<(f64, f64)> {
    let v = h.text(".SHIFTREFERENCE")?.trim().trim_start_matches('(').trim_end_matches(')').to_string();
    let parts = list(&v);
    let point = parts.get(2)?.parse::<f64>().ok().filter(|p| p.is_finite() && *p >= 0.0)?;
    let ppm = parts.get(3)?.parse::<f64>().ok().filter(|p| p.is_finite())?;
    Some((point, ppm))
}

fn list(v: &str) -> Vec<String> {
    v.split(',').map(|s| s.trim().to_string()).collect()
}

fn list_num(v: &[String], i: usize, what: &str) -> Result<Option<f64>> {
    let Some(s) = v.get(i).filter(|s| !s.is_empty()) else { return Ok(None) };
    match s.parse::<f64>() {
        Ok(x) if x.is_finite() => Ok(Some(x)),
        _ => Err(NmrError::JcampFormat(format!("##{what}= entry '{s}' is not a finite number"))),
    }
}

#[derive(Default)]
struct Page {
    npoints: Option<f64>,
}

fn read_ntuples(mut h: Header, start: &Ldr, rest: &[Ldr]) -> Result<NmrData> {
    let kind = start.value.to_uppercase();
    let is_fid = kind.contains("FID") || (!kind.contains("SPECTRUM") && h.text("DATATYPE").is_some_and(|t| t.to_uppercase().contains("FID")));
    let mut names = Vec::new();
    let mut symbols = Vec::new();
    let mut types = Vec::new();
    let mut dims = Vec::new();
    let mut units = Vec::new();
    let mut firsts = Vec::new();
    let mut lasts = Vec::new();
    let mut factors = Vec::new();
    let mut page = Page::default();
    let mut real: Option<Vec<f64>> = None;
    let mut imag: Option<Vec<f64>> = None;
    for l in rest {
        match l.label.as_str() {
            "ENDNTUPLES" | "END" => break,
            "VARNAME" => names = list(&l.value).iter().map(|s| s.to_uppercase()).collect(),
            "SYMBOL" => symbols = list(&l.value).iter().map(|s| s.to_uppercase()).collect(),
            "VARTYPE" => types = list(&l.value).iter().map(|s| s.to_uppercase()).collect(),
            "VARDIM" => dims = list(&l.value),
            "UNITS" => units = list(&l.value),
            "FIRST" => firsts = list(&l.value),
            "LAST" => lasts = list(&l.value),
            "FACTOR" => factors = list(&l.value),
            "PAGE" => page = Page::default(),
            "NPOINTS" => page.npoints = Some(l.value.trim().parse::<f64>().unwrap_or(f64::NAN)),
            "DATATABLE" => {
                let form = compact_upper(&l.value);
                let sym = form
                    .strip_prefix("(X++(")
                    .and_then(|r| r.split_once(".."))
                    .map(|(s, _)| s.to_string())
                    .ok_or_else(|| NmrError::Jcamp { line: l.line, message: format!("unsupported data table '{}'; expected (X++(R..R))", l.value) })?;
                let col = symbols
                    .iter()
                    .position(|s| *s == sym)
                    .ok_or_else(|| NmrError::Jcamp { line: l.line, message: format!("data table symbol '{sym}' is not in ##SYMBOL=") })?;
                let n = match page.npoints {
                    Some(v) => v,
                    None => list_num(&dims, col, "VAR_DIM")?.ok_or_else(|| NmrError::JcampFormat("page has no ##NPOINTS= and no ##VAR_DIM=".into()))?,
                };
                let n = count_from_f64("##NPOINTS", n)?;
                if n < 2 {
                    return Err(NmrError::Jcamp { line: l.line, message: format!("page has {n} points; at least 2 needed") });
                }
                let factor = list_num(&factors, col, "FACTOR")?.unwrap_or(1.0);
                let values = scale(decode_xy_table(&l.data, n)?, factor)?;
                let name = names.get(col).map(String::as_str).unwrap_or("");
                let is_imag = name.contains("IMAG") || (!name.contains("REAL") && sym == "I");
                let is_real = name.contains("REAL") || (!name.contains("IMAG") && sym == "R");
                let slot = if is_imag {
                    &mut imag
                } else if is_real {
                    &mut real
                } else {
                    return Err(NmrError::Jcamp { line: l.line, message: format!("cannot tell whether column '{name}' is real or imaginary") });
                };
                if slot.is_some() {
                    return Err(NmrError::Jcamp { line: l.line, message: "more than one real or imaginary page: only 1D data is supported".into() });
                }
                *slot = Some(values);
            }
            _ => h.insert(l),
        }
    }
    let real = real.ok_or_else(|| NmrError::JcampFormat("NTUPLES has no real page".into()))?;
    if let Some(im) = &imag
        && im.len() != real.len()
    {
        return Err(NmrError::JcampFormat(format!("real page has {} points, imaginary page {}", real.len(), im.len())));
    }
    let xcol = symbols.iter().position(|s| s == "X").or_else(|| types.iter().position(|t| t == "INDEPENDENT")).unwrap_or(0);
    let first = list_num(&firsts, xcol, "FIRST")?.ok_or_else(|| NmrError::JcampFormat("missing ##FIRST= for the X axis".into()))?;
    let last = list_num(&lasts, xcol, "LAST")?.ok_or_else(|| NmrError::JcampFormat("missing ##LAST= for the X axis".into()))?;
    let xunits = units.get(xcol).cloned().unwrap_or_default();
    if is_fid {
        let imag = imag.ok_or_else(|| NmrError::JcampFormat("an NMR FID needs an imaginary page".into()))?;
        build_fid(&h, first, last, &xunits, real, imag)
    } else {
        build_spectrum(&h, first, last, &xunits, real, imag)
    }
}

fn build_fid(h: &Header, first: f64, last: f64, units: &str, real: Vec<f64>, imag: Vec<f64>) -> Result<NmrData> {
    let u = compact_upper(units);
    if !matches!(u.as_str(), "SECONDS" | "SECOND" | "SEC" | "S" | "") {
        return Err(NmrError::JcampFormat(format!("FID time axis must be in SECONDS, got '{units}'")));
    }
    let n = real.len();
    let sw = match h.positive("$SWH")? {
        Some(sw) => sw,
        None => {
            let dwell = (last - first) / (n - 1) as f64;
            if dwell.is_nan() || dwell <= 0.0 {
                return Err(NmrError::JcampFormat("FID time axis does not increase".into()));
            }
            1.0 / dwell
        }
    };
    let obs = match h.positive(".OBSERVEFREQUENCY")? {
        Some(v) => v,
        None => {
            h.positive("$SFO1")?.or(h.positive("$SF")?).or(h.positive("$BF1")?).ok_or_else(|| NmrError::JcampFormat("missing ##.OBSERVE FREQUENCY=".into()))?
        }
    };
    let carrier = match (h.positive("$SFO1")?, h.positive("$SF")?, h.num("$O1")?, h.positive("$BF1")?) {
        (Some(sfo1), Some(sf), _, _) => (sfo1 - sf) / sf * 1e6,
        (_, _, Some(o1), Some(bf1)) => o1 / bf1,
        (_, _, Some(o1), None) => o1 / obs,
        _ => 0.0,
    };
    let group_delay = crate::dsp::group_delay(h.num("$GRPDLY")?, h.num("$DSPFVS")?, h.num("$DECIM")?).filter(|g| *g < n as f64).unwrap_or(0.0);
    let points = real.into_iter().zip(imag).map(|(re, im)| Complex64::new(re, im)).collect();
    let fid = Fid { points, spectral_width_hz: sw, observe_mhz: obs, nucleus: nucleus(h), carrier_ppm: carrier, group_delay, solvent: solvent(h) };
    fid.validate()?;
    Ok(NmrData::Fid(fid))
}

/// Ordinate encoding for written tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JcampCompression {
    /// Plain space-separated integers.
    Affn,
    /// ASDF difference form (DIF/DUP with Y checks): compact.
    #[default]
    Dif,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JcampWriteOptions {
    pub title: String,
    pub compression: JcampCompression,
}

impl Default for JcampWriteOptions {
    fn default() -> Self {
        JcampWriteOptions { title: "PotionCraft NMR".into(), compression: JcampCompression::Dif }
    }
}

/// Scales values to integers of at most about 1e9 in magnitude; returns the factor.
fn quantise(values: &[f64]) -> (f64, Vec<i64>) {
    let max = values.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let factor = if max > 0.0 { max / 1e9 } else { 1.0 };
    (factor, values.iter().map(|v| (v / factor).round() as i64).collect())
}

fn table(ys: &[i64], compression: JcampCompression, x: impl Fn(usize) -> f64) -> Vec<String> {
    match compression {
        JcampCompression::Affn => encode_affn(ys, x),
        JcampCompression::Dif => encode_dif(ys, x),
    }
}

fn clean_title(t: &str) -> String {
    t.chars().filter(|c| !c.is_control()).take(200).collect::<String>().replace("##", "#")
}

fn form_name(c: JcampCompression) -> &'static str {
    match c {
        JcampCompression::Affn => "AFFN",
        JcampCompression::Dif => "ASDF",
    }
}

struct Column<'a> {
    name: &'a str,
    symbol: &'a str,
    values: &'a [f64],
}

/// Writes an NTUPLES block with an X axis and one page per column.
#[allow(clippy::too_many_arguments)]
fn write_ntuples(out: &mut String, kind: &str, xname: &str, xunits: &str, first: f64, last: f64, cols: &[Column<'_>], compression: JcampCompression) {
    let n = cols.first().map(|c| c.values.len()).unwrap_or(0);
    let step = if n > 1 { (last - first) / (n - 1) as f64 } else { 0.0 };
    let q: Vec<(f64, Vec<i64>)> = cols.iter().map(|c| quantise(c.values)).collect();
    let join = |f: &dyn Fn(usize) -> String| (0..cols.len()).map(f).collect::<Vec<_>>().join(", ");
    let _ = writeln!(out, "##NTUPLES= {kind}");
    let _ = writeln!(out, "##VAR_NAME= {xname}, {}, PAGE NUMBER", join(&|i| cols.get(i).map(|c| c.name.to_string()).unwrap_or_default()));
    let _ = writeln!(out, "##SYMBOL= X, {}, N", join(&|i| cols.get(i).map(|c| c.symbol.to_string()).unwrap_or_default()));
    let _ = writeln!(out, "##VAR_TYPE= INDEPENDENT, {}, PAGE", join(&|_| "DEPENDENT".to_string()));
    let _ = writeln!(out, "##VAR_FORM= AFFN, {}, AFFN", join(&|_| form_name(compression).to_string()));
    let _ = writeln!(out, "##VAR_DIM= {n}, {}, {}", join(&|_| n.to_string()), cols.len());
    let _ = writeln!(out, "##UNITS= {xunits}, {},", join(&|_| "ARBITRARY UNITS".to_string()));
    let _ = writeln!(out, "##FIRST= {first}, {}, 1", join(&|i| cols.get(i).and_then(|c| c.values.first()).copied().unwrap_or(0.0).to_string()));
    let _ = writeln!(out, "##LAST= {last}, {}, {}", join(&|i| cols.get(i).and_then(|c| c.values.last()).copied().unwrap_or(0.0).to_string()), cols.len());
    let _ = writeln!(out, "##FACTOR= 1, {}, 1", join(&|i| q.get(i).map(|(f, _)| f.to_string()).unwrap_or_default()));
    for (page, (col, (_, ints))) in cols.iter().zip(&q).enumerate() {
        let _ = writeln!(out, "##PAGE= N={}", page + 1);
        let _ = writeln!(out, "##NPOINTS= {n}");
        let _ = writeln!(out, "##DATA TABLE= (X++({0}..{0})), XYDATA", col.symbol);
        for line in table(ints, compression, |i| first + step * i as f64) {
            let _ = writeln!(out, "{line}");
        }
    }
    let _ = writeln!(out, "##END NTUPLES= {kind}");
}

/// Writes a spectrum as JCAMP-DX 5.01: `##XYDATA` for a real spectrum, `##NTUPLES` with real and
/// imaginary pages for a complex one. The X axis is in Hz when the observe frequency is known,
/// else in ppm. Ordinates are scaled to integers (relative precision about 1e-9).
pub fn write_jcamp_spectrum(spec: &Spectrum, opts: &JcampWriteOptions) -> Result<String> {
    spec.validate()?;
    let n = spec.len();
    let (scale_x, xunits) = if spec.observe_mhz > 0.0 { (spec.observe_mhz, "HZ") } else { (1.0, "PPM") };
    let first = spec.first_ppm * scale_x;
    let last = spec.last_ppm * scale_x;
    let mut out = String::new();
    let _ = writeln!(out, "##TITLE= {}", clean_title(&opts.title));
    let _ = writeln!(out, "##JCAMP-DX= 5.01");
    let _ = writeln!(out, "##DATA TYPE= NMR SPECTRUM");
    let _ = writeln!(out, "##DATA CLASS= {}", if spec.imag.is_some() { "NTUPLES" } else { "XYDATA" });
    let _ = writeln!(out, "##ORIGIN= PotionCraft");
    let _ = writeln!(out, "##OWNER= public domain");
    if spec.observe_mhz > 0.0 {
        let _ = writeln!(out, "##.OBSERVE FREQUENCY= {}", spec.observe_mhz);
    }
    if !spec.nucleus.is_empty() {
        let _ = writeln!(out, "##.OBSERVE NUCLEUS= ^{}", clean_title(&spec.nucleus));
    }
    match &spec.imag {
        Some(imag) => {
            let cols = [Column { name: "SPECTRUM/REAL", symbol: "R", values: &spec.real }, Column { name: "SPECTRUM/IMAG", symbol: "I", values: imag }];
            write_ntuples(&mut out, "NMR SPECTRUM", "FREQUENCY", xunits, first, last, &cols, opts.compression);
        }
        None => {
            let (yfactor, ints) = quantise(&spec.real);
            let step = (last - first) / (n - 1) as f64;
            let _ = writeln!(out, "##XUNITS= {xunits}");
            let _ = writeln!(out, "##YUNITS= ARBITRARY UNITS");
            let _ = writeln!(out, "##XFACTOR= 1");
            let _ = writeln!(out, "##YFACTOR= {yfactor}");
            let _ = writeln!(out, "##FIRSTX= {first}");
            let _ = writeln!(out, "##LASTX= {last}");
            let _ = writeln!(out, "##NPOINTS= {n}");
            let _ = writeln!(out, "##FIRSTY= {}", spec.real.first().copied().unwrap_or(0.0));
            let _ = writeln!(out, "##XYDATA= (X++(Y..Y))");
            for line in table(&ints, opts.compression, |i| first + step * i as f64) {
                let _ = writeln!(out, "{line}");
            }
        }
    }
    let _ = writeln!(out, "##END=");
    Ok(out)
}

/// Writes an FID as JCAMP-DX 5.01 `##NTUPLES= NMR FID` with real and imaginary pages. The
/// carrier, spectral width and group delay go in `##$O1`, `##$BF1`, `##$SW_h` and `##$GRPDLY`.
pub fn write_jcamp_fid(fid: &Fid, opts: &JcampWriteOptions) -> Result<String> {
    fid.validate()?;
    let n = fid.len();
    let real: Vec<f64> = fid.points.iter().map(|z| z.re).collect();
    let imag: Vec<f64> = fid.points.iter().map(|z| z.im).collect();
    let mut out = String::new();
    let _ = writeln!(out, "##TITLE= {}", clean_title(&opts.title));
    let _ = writeln!(out, "##JCAMP-DX= 5.01");
    let _ = writeln!(out, "##DATA TYPE= NMR FID");
    let _ = writeln!(out, "##DATA CLASS= NTUPLES");
    let _ = writeln!(out, "##ORIGIN= PotionCraft");
    let _ = writeln!(out, "##OWNER= public domain");
    let _ = writeln!(out, "##.OBSERVE FREQUENCY= {}", fid.observe_mhz);
    if !fid.nucleus.is_empty() {
        let _ = writeln!(out, "##.OBSERVE NUCLEUS= ^{}", clean_title(&fid.nucleus));
    }
    let _ = writeln!(out, "##$SW_h= {}", fid.spectral_width_hz);
    let _ = writeln!(out, "##$BF1= {}", fid.observe_mhz);
    let _ = writeln!(out, "##$O1= {}", fid.carrier_ppm * fid.observe_mhz);
    let _ = writeln!(out, "##$GRPDLY= {}", fid.group_delay);
    let cols = [Column { name: "FID/REAL", symbol: "R", values: &real }, Column { name: "FID/IMAG", symbol: "I", values: &imag }];
    let last = (n - 1) as f64 / fid.spectral_width_hz;
    write_ntuples(&mut out, "NMR FID", "TIME", "SECONDS", 0.0, last, &cols, opts.compression);
    let _ = writeln!(out, "##END=");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spectrum(complex: bool) -> Spectrum {
        let n = 777;
        let real: Vec<f64> = (0..n).map(|i| 1e4 / (1.0 + ((i as f64 - 300.0) / 3.0).powi(2)) + (i as f64 * 0.1).sin()).collect();
        let imag = complex.then(|| (0..n).map(|i| (i as f64 * 0.05).cos() * 37.0 - 5.0).collect());
        Spectrum { real, imag, first_ppm: 11.5, last_ppm: -0.75, observe_mhz: 400.13, nucleus: "1H".into(), solvent: String::new() }
    }

    fn close(a: &[f64], b: &[f64]) {
        let max = a.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() <= max * 1e-8, "{x} vs {y}");
        }
    }

    #[test]
    fn spectrum_round_trips() {
        for complex in [false, true] {
            for compression in [JcampCompression::Affn, JcampCompression::Dif] {
                let s = spectrum(complex);
                let text = write_jcamp_spectrum(&s, &JcampWriteOptions { title: "test".into(), compression }).unwrap();
                let NmrData::Spectrum(back) = read_jcamp(text.as_bytes()).unwrap() else { panic!("not a spectrum") };
                close(&s.real, &back.real);
                assert_eq!(s.imag.is_some(), back.imag.is_some());
                if let (Some(a), Some(b)) = (&s.imag, &back.imag) {
                    close(a, b);
                }
                assert!((back.first_ppm - s.first_ppm).abs() < 1e-9);
                assert!((back.last_ppm - s.last_ppm).abs() < 1e-9);
                assert_eq!(back.observe_mhz, s.observe_mhz);
                assert_eq!(back.nucleus, "1H");
            }
        }
    }

    #[test]
    fn ppm_spectrum_without_frequency_round_trips() {
        let mut s = spectrum(false);
        s.observe_mhz = 0.0;
        let text = write_jcamp_spectrum(&s, &JcampWriteOptions::default()).unwrap();
        assert!(text.contains("##XUNITS= PPM"));
        let NmrData::Spectrum(back) = read_jcamp(text.as_bytes()).unwrap() else { panic!() };
        close(&s.real, &back.real);
        assert_eq!(back.observe_mhz, 0.0);
    }

    #[test]
    fn fid_round_trips() {
        let fid = Fid {
            points: (0..300).map(|i| Complex64::from_polar(1000.0 * (-(i as f64) / 80.0).exp(), i as f64 * 0.3)).collect(),
            spectral_width_hz: 4807.69,
            observe_mhz: 400.13,
            nucleus: "1H".into(),
            carrier_ppm: 4.7,
            group_delay: 67.98,
            solvent: String::new(),
        };
        for compression in [JcampCompression::Affn, JcampCompression::Dif] {
            let text = write_jcamp_fid(&fid, &JcampWriteOptions { title: "fid".into(), compression }).unwrap();
            let NmrData::Fid(back) = read_jcamp(text.as_bytes()).unwrap() else { panic!("not an FID") };
            close(&fid.points.iter().map(|z| z.re).collect::<Vec<_>>(), &back.points.iter().map(|z| z.re).collect::<Vec<_>>());
            close(&fid.points.iter().map(|z| z.im).collect::<Vec<_>>(), &back.points.iter().map(|z| z.im).collect::<Vec<_>>());
            assert_eq!(back.spectral_width_hz, fid.spectral_width_hz);
            assert!((back.carrier_ppm - 4.7).abs() < 1e-12);
            assert_eq!(back.group_delay, 67.98);
            assert_eq!(back.observe_mhz, 400.13);
        }
    }

    #[test]
    fn reads_hand_written_files() {
        // Ascending ppm X axis with a Y factor and comments: reversed on read.
        let text = "##TITLE= tiny $$ comment\r\n##JCAMP-DX= 4.24\r\n##DATA TYPE= NMR SPECTRUM\r\n##XUNITS= PPM\r\n\
                    ##FIRSTX= 0.0\r\n##LASTX= 4.0\r\n##YFACTOR= 0.5\r\n##NPOINTS= 5\r\n##XYDATA= (X++(Y..Y))\r\n\
                    0.0 2 4 6\r\n3.0 8 10\r\n##END=\r\n";
        let NmrData::Spectrum(s) = read_jcamp(text.as_bytes()).unwrap() else { panic!() };
        assert_eq!(s.real, vec![5.0, 4.0, 3.0, 2.0, 1.0]);
        assert_eq!((s.first_ppm, s.last_ppm), (4.0, 0.0));
        assert_eq!(s.observe_mhz, 0.0);

        // A processed spectrum in Hz with $SF taking precedence for the ppm conversion.
        let text = "##TITLE= hz\n##.OBSERVE FREQUENCY= 100.5\n##$SF= 100.0\n##.OBSERVE NUCLEUS= ^13C\n##XUNITS= HZ\n\
                    ##FIRSTX= 1000\n##LASTX= 0\n##NPOINTS= 3\n##XYDATA= (X++(Y..Y))\n1000 1 2 3\n##END=\n";
        let NmrData::Spectrum(s) = read_jcamp(text.as_bytes()).unwrap() else { panic!() };
        assert_eq!((s.first_ppm, s.last_ppm), (10.0, 0.0));
        assert_eq!(s.nucleus, "13C");
    }

    #[test]
    fn mutated_files_never_panic() {
        let good = write_jcamp_spectrum(&spectrum(true), &JcampWriteOptions::default()).unwrap().into_bytes();
        let fid = Fid {
            points: (0..64).map(|i| Complex64::new(i as f64, -(i as f64))).collect(),
            spectral_width_hz: 1000.0,
            observe_mhz: 100.0,
            nucleus: "13C".into(),
            carrier_ppm: 100.0,
            group_delay: 0.0,
            solvent: String::new(),
        };
        let good_fid = write_jcamp_fid(&fid, &JcampWriteOptions { title: "f".into(), compression: JcampCompression::Affn }).unwrap().into_bytes();
        let mut state = 99u64;
        let mut next = |m: usize| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % m.max(1)
        };
        let alphabet = b"#=$@%?.+-0123456789AJSjsEeZz(),\n XYRI";
        for base in [&good, &good_fid] {
            for cut in (0..base.len()).step_by(97) {
                let _ = read_jcamp(&base[..cut]);
            }
            for _ in 0..400 {
                let mut m = base.clone();
                for _ in 0..1 + next(4) {
                    let at = next(m.len());
                    m[at] = alphabet[next(alphabet.len())];
                }
                let _ = read_jcamp(&m);
            }
        }
    }

    #[test]
    fn rejects_hostile_input() {
        let good = write_jcamp_spectrum(&spectrum(true), &JcampWriteOptions::default()).unwrap();
        let cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"not jcamp at all".to_vec(),
            (0..4096u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect(),
            good.as_bytes()[..good.len() / 2].to_vec(),
            good.replace("##NPOINTS= 777", "##NPOINTS= 1000000000000").into_bytes(),
            good.replace("##NPOINTS= 777", "##NPOINTS= 5000000").into_bytes(),
            good.replace("##NPOINTS= 777", "##NPOINTS= NaN").into_bytes(),
            good.replace("##.OBSERVE FREQUENCY= 400.13", "##.OBSERVE FREQUENCY= inf").into_bytes(),
            good.replace("##.OBSERVE FREQUENCY= 400.13", "").into_bytes(),
            good.replace("(X++(I..I))", "(X++(Q..Q))").into_bytes(),
            b"##TITLE= x\n##XUNITS= PPM\n##FIRSTX= 1\n##LASTX= 1\n##NPOINTS= 2\n##XYDATA= (X++(Y..Y))\n0 1 2\n".to_vec(),
            b"##TITLE= x\n##XUNITS= PPM\n##FIRSTX= 1\n##LASTX= 0\n##NPOINTS= 2\n##XYDATA= (XY..XY)\n0 1 2\n".to_vec(),
            b"##TITLE= x\n##XUNITS= PPM\n##FIRSTX= 1\n##LASTX= 0\n##NPOINTS= 2\n##YFACTOR= 1e308\n##XYDATA= (X++(Y..Y))\n0 1e300 2\n".to_vec(),
            b"##TITLE= x\n##DATA TYPE= NMR FID\n##XUNITS= PPM\n##FIRSTX= 1\n##LASTX= 0\n##NPOINTS= 2\n##XYDATA= (X++(Y..Y))\n0 1 2\n".to_vec(),
            b"##TITLE= x\n##END=\n".to_vec(),
        ];
        for (i, bytes) in cases.iter().enumerate() {
            assert!(read_jcamp(bytes).is_err(), "case {i} should be rejected");
        }
    }
}

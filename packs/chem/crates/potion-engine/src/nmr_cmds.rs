//! NMR commands: open a spectrum (JCAMP-DX, a Bruker experiment folder, or the built-in
//! sample), adjust processing, reference, integrate, assign regions to atoms, and report.

use bench_nmr::{JcampCompression, JcampWriteOptions, NmrData, read_bruker_1d, read_jcamp, sample_ethanol_1h, write_jcamp_spectrum};
use serde_json::{Value as J, json};

use crate::commands::{CommandSpec, always, atoms_param, bad, boolp, f64p, i64p, strp};
use crate::nmr::{NmrDoc, Norm, auto_regions, report};
use crate::{EngineError, Result, Session, cmd};

/// Extensions read as JCAMP-DX spectra.
pub const JCAMP_EXTS: &[&str] = &["jdx", "dx", "jcamp", "jcm"];

fn has_nmr(s: &Session) -> std::result::Result<(), String> {
    if s.doc.nmr.is_some() { Ok(()) } else { Err("no NMR spectrum is open".into()) }
}

/// The residual solvent peak, when the spectrum names a known solvent and it was found.
fn residual(s: &Session) -> Option<bench_nmr::SolventPeak> {
    s.nmr_cache.as_ref()?.solvent.iter().find(|p| p.kind == bench_nmr::SolventKind::Residual).cloned()
}

fn has_solvent(s: &Session) -> std::result::Result<(), String> {
    has_nmr(s)?;
    if residual(s).is_some() { Ok(()) } else { Err("no known solvent peak found (the file must name the solvent)".into()) }
}

fn reference_solvent(s: &mut Session, _: &J) -> Result<J> {
    const CMD: &str = "nmr.referenceSolvent";
    let _ = s.nmr_view();
    let peak = residual(s).ok_or_else(|| bad(CMD, "no known solvent peak found (the file must name the solvent)"))?;
    let shift = peak.expected_ppm - peak.found_ppm;
    s.edit("Reference to Solvent", |s| {
        let n = nmr_mut(s)?;
        n.settings.reference_offset += shift;
        n.regions = n.regions.iter().map(|(a, b)| (a + shift, b + shift)).collect();
        Ok(json!({"solvent": peak.label, "from": peak.found_ppm, "to": peak.expected_ppm, "shift": shift}))
    })
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "nmr.open",
            "Open Spectrum…",
            ["NMR"],
            None,
            "{path}: open a 1D spectrum or FID alongside the drawing: a JCAMP-DX file (.jdx/.dx), or a Bruker experiment folder (or its fid/acqus file)",
            always,
            open
        ),
        cmd!("nmr.sample", "Sample Spectrum (Ethanol ¹H)", ["NMR"], None, "{}: open a synthetic 400 MHz ¹H spectrum of ethanol", always, sample),
        cmd!("nmr.close", "Close Spectrum", ["NMR"], None, "{}: remove the spectrum from the document", has_nmr, close),
        cmd!(
            "nmr.set",
            "Processing",
            [],
            None,
            "{lineBroadeningHz?, zeroFill?, autoPhase?, p0?, p1?, pivotPpm?, baseline?, peakSnr?, merge?}: processing settings; giving p0/p1 turns automatic phasing off",
            has_nmr,
            set
        ),
        cmd!("nmr.autoPhase", "Auto Phase", ["NMR"], None, "{}: phase automatically again", has_nmr, auto_phase),
        cmd!(
            "nmr.reference",
            "Reference",
            [],
            None,
            "{observedPpm, targetPpm}: shift the axis so a signal now at observedPpm reads targetPpm (e.g. TMS → 0.00, CDCl3 → 7.26)",
            has_nmr,
            reference
        ),
        cmd!(
            "nmr.referenceSolvent",
            "Reference to Solvent",
            ["NMR"],
            None,
            "{}: shift the axis so the solvent's residual peak reads its tabulated shift (CDCl3 7.26 / 77.16, DMSO-d6 2.50 / 39.52…)",
            has_solvent,
            reference_solvent
        ),
        cmd!("nmr.autoIntegrate", "Auto Integrate", ["NMR"], None, "{}: find integral regions automatically (replaces existing ones)", has_nmr, auto_integrate),
        cmd!("nmr.addIntegral", "Add Integral", [], None, "{from, to}: add an integral region between two shifts (ppm)", has_nmr, add_integral),
        cmd!("nmr.removeIntegral", "Remove Integral", [], None, "{index}: remove an integral region", has_nmr, remove_integral),
        cmd!("nmr.normalize", "Set Integral", [], None, "{index, value}: set one integral to a number of nuclei; the others scale with it", has_nmr, normalize),
        cmd!(
            "nmr.assign",
            "Assign Region",
            [],
            None,
            "{index, atoms}: link an integral region to atoms of the structure (empty atoms clears)",
            has_nmr,
            assign
        ),
        cmd!(
            "nmr.info",
            "Spectrum Info",
            [],
            None,
            "{}: nucleus, frequency, settings, phase, noise, peaks (ppm, height, width), integrals with multiplicity and J, assignments and the journal report line",
            has_nmr,
            info_cmd
        ),
        cmd!("nmr.exportJcamp", "Export Spectrum (JCAMP-DX)…", ["NMR"], None, "{path}: write the processed spectrum as JCAMP-DX", has_nmr, export_jcamp),
        cmd!("nmr.exportPeaks", "Export Peak List (CSV)…", ["NMR"], None, "{path}: write peaks and integrals as CSV", has_nmr, export_peaks),
    ]
}

fn read(path: &std::path::Path) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::read(path).map_err(|e| EngineError::Io(format!("cannot read {}: {e}", path.display())))
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err(EngineError::Io(format!("cannot read {}: the browser build opens files through the page", path.display())))
    }
}

fn attach(s: &mut Session, doc: NmrDoc) -> Result<J> {
    let name = doc.name.clone();
    s.edit("Open Spectrum", |s| {
        s.doc.nmr = Some(doc);
        Ok(())
    })?;
    // Integrate straight away so a fresh spectrum shows its regions.
    let _ = auto_integrate(s, &J::Null);
    s.finish_edit();
    Ok(json!({"name": name}))
}

/// Attach JCAMP-DX bytes as the document's spectrum.
pub fn open_jcamp_bytes(s: &mut Session, name: &str, bytes: &[u8]) -> Result<J> {
    let data = read_jcamp(bytes).map_err(|e| EngineError::Io(format!("{name}: {e}")))?;
    let stem = std::path::Path::new(name).file_stem().and_then(|x| x.to_str()).unwrap_or("spectrum");
    attach(s, NmrDoc::new(stem, data))
}

pub fn is_jcamp(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    JCAMP_EXTS.iter().any(|e| lower.ends_with(&format!(".{e}")))
}

fn open(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "nmr.open";
    let path = strp(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(CMD, "`path` is required"))?;
    let pb = std::path::PathBuf::from(path);
    if is_jcamp(path) {
        return open_jcamp_bytes(s, path, &read(&pb)?);
    }
    // A Bruker experiment: the folder, or a file inside it.
    let dir = if pb.is_dir() { pb.clone() } else { pb.parent().map(std::path::Path::to_path_buf).unwrap_or_default() };
    let acqus = read(&dir.join("acqus")).map_err(|_| bad(CMD, format!("{path} is neither a JCAMP-DX file nor a Bruker folder with acqus and fid")))?;
    let fid = read(&dir.join("fid"))?;
    let procs = read(&dir.join("pdata").join("1").join("procs")).ok();
    let fid = read_bruker_1d(&acqus, &fid, procs.as_deref()).map_err(|e| EngineError::Io(format!("{path}: {e}")))?;
    let name = dir.file_name().and_then(|x| x.to_str()).unwrap_or("spectrum").to_string();
    attach(s, NmrDoc::new(&name, NmrData::Fid(fid)))
}

fn sample(s: &mut Session, _: &J) -> Result<J> {
    attach(s, NmrDoc::new("ethanol 1H (synthetic)", NmrData::Fid(sample_ethanol_1h())))
}

fn close(s: &mut Session, _: &J) -> Result<J> {
    s.edit("Close Spectrum", |s| {
        s.doc.nmr = None;
        Ok(json!({}))
    })
}

fn nmr_mut(s: &mut Session) -> Result<&mut NmrDoc> {
    s.doc.nmr.as_mut().ok_or_else(|| bad("nmr", "no NMR spectrum is open"))
}

fn set(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "nmr.set";
    let num = |k: &str, lo: f64, hi: f64| -> Result<Option<f64>> {
        match p.get(k) {
            None | Some(J::Null) => Ok(None),
            Some(_) => f64p(p, k).filter(|v| (lo..=hi).contains(v)).map(Some).ok_or_else(|| bad(CMD, format!("`{k}` must be a number from {lo} to {hi}"))),
        }
    };
    let lb = num("lineBroadeningHz", 0.0, 100.0)?;
    let p0 = num("p0", -3600.0, 3600.0)?;
    let p1 = num("p1", -36000.0, 36000.0)?;
    let pivot = num("pivotPpm", -1000.0, 2000.0)?;
    let snr = num("peakSnr", 1.0, 1000.0)?;
    let f = |s: &mut Session| -> Result<J> {
        let current_auto = s.nmr_view().and_then(|v| v.auto_phase);
        let n = nmr_mut(s)?;
        let st = &mut n.settings;
        if let Some(v) = lb {
            st.line_broadening_hz = v;
        }
        if let Some(v) = boolp(p, "zeroFill") {
            st.zero_fill = v;
        }
        if let Some(v) = boolp(p, "baseline") {
            st.baseline = v;
        }
        if let Some(v) = snr {
            st.peak_snr = v;
        }
        if p0.is_some() || p1.is_some() || pivot.is_some() {
            // Manual phase starts from what automatic phasing chose, so a nudge is a nudge.
            if st.auto_phase
                && let Some(a) = current_auto
            {
                st.p0 = a.p0_deg;
                st.p1 = a.p1_deg;
                st.pivot_ppm = a.pivot_ppm;
            }
            st.auto_phase = false;
            st.p0 = p0.unwrap_or(st.p0);
            st.p1 = p1.unwrap_or(st.p1);
            st.pivot_ppm = pivot.unwrap_or(st.pivot_ppm);
        }
        if let Some(v) = boolp(p, "autoPhase") {
            st.auto_phase = v;
        }
        Ok(serde_json::to_value(&*st).unwrap_or(J::Null))
    };
    if boolp(p, "merge") == Some(true) { s.edit_merged("nmr.set", "Processing", f) } else { s.edit("Processing", f) }
}

fn auto_phase(s: &mut Session, _: &J) -> Result<J> {
    s.edit("Auto Phase", |s| {
        nmr_mut(s)?.settings.auto_phase = true;
        Ok(json!({}))
    })
}

fn reference(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "nmr.reference";
    let (Some(obs), Some(target)) = (f64p(p, "observedPpm"), f64p(p, "targetPpm")) else {
        return Err(bad(CMD, "`observedPpm` and `targetPpm` are required"));
    };
    if (obs - target).abs() > 1000.0 {
        return Err(bad(CMD, "that is not a referencing shift"));
    }
    s.edit("Reference", |s| {
        let n = nmr_mut(s)?;
        let d = target - obs;
        n.settings.reference_offset += d;
        for r in &mut n.regions {
            *r = (r.0 + d, r.1 + d);
        }
        Ok(json!({"offset": n.settings.reference_offset}))
    })
}

fn auto_integrate(s: &mut Session, _: &J) -> Result<J> {
    let regions = s.nmr_view().map(auto_regions).unwrap_or_default();
    let raws: Vec<f64> = {
        let doc = s.doc.nmr.as_ref().ok_or_else(|| bad("nmr.autoIntegrate", "no NMR spectrum is open"))?;
        let view = s.nmr_cache.as_ref();
        match view.and_then(|v| v.spectrum.as_ref()) {
            Some(spec) => bench_nmr::integrate(spec, &regions, None).map(|v| v.iter().map(|i| i.raw).collect()).unwrap_or_default(),
            None => {
                let _ = doc;
                Vec::new()
            }
        }
    };
    s.edit("Auto Integrate", |s| {
        let n = nmr_mut(s)?;
        n.regions = regions.clone();
        n.assignments.clear();
        // Whole numbers of nuclei until the user says otherwise.
        n.norm = bench_nmr::whole_number_norm(&raws).map(|w| Norm { region: w.index, value: w.value });
        Ok(json!({"regions": n.regions}))
    })
}

fn add_integral(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "nmr.addIntegral";
    let (Some(a), Some(b)) = (f64p(p, "from"), f64p(p, "to")) else { return Err(bad(CMD, "`from` and `to` (ppm) are required")) };
    if (a - b).abs() < 1e-4 || a.abs() > 2000.0 || b.abs() > 2000.0 {
        return Err(bad(CMD, "the region needs some width"));
    }
    s.edit("Add Integral", |s| {
        let n = nmr_mut(s)?;
        if n.regions.len() >= 500 {
            return Err(bad(CMD, "too many integral regions"));
        }
        n.regions.push((a.max(b), a.min(b)));
        if n.norm.is_none() {
            n.norm = Some(Norm { region: n.regions.len() - 1, value: 1.0 });
        }
        n.sort_regions();
        Ok(json!({"regions": n.regions}))
    })
}

fn index_param(s: &Session, cmd: &str, p: &J) -> Result<usize> {
    let i = i64p(p, "index").and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(cmd, "`index` must be a region index"))?;
    let len = s.doc.nmr.as_ref().map_or(0, |n| n.regions.len());
    if i >= len {
        return Err(bad(cmd, format!("no integral region {i}")));
    }
    Ok(i)
}

fn remove_integral(s: &mut Session, p: &J) -> Result<J> {
    let i = index_param(s, "nmr.removeIntegral", p)?;
    s.edit("Remove Integral", |s| {
        nmr_mut(s)?.remove_region(i);
        Ok(json!({}))
    })
}

fn normalize(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "nmr.normalize";
    let i = index_param(s, CMD, p)?;
    let v = f64p(p, "value").filter(|v| *v > 0.0 && *v <= 1000.0).ok_or_else(|| bad(CMD, "`value` must be a positive number of nuclei"))?;
    s.edit("Set Integral", |s| {
        nmr_mut(s)?.norm = Some(Norm { region: i, value: v });
        Ok(json!({}))
    })
}

fn assign(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "nmr.assign";
    let i = index_param(s, CMD, p)?;
    let atoms = if p.get("atoms").is_some() || p.get("atom").is_some() { atoms_param(s, CMD, p)? } else { Vec::new() };
    s.edit("Assign Region", |s| {
        let n = nmr_mut(s)?;
        if atoms.is_empty() {
            n.assignments.remove(&i);
        } else {
            n.assignments.insert(i, atoms.clone());
        }
        Ok(json!({"index": i, "atoms": atoms.iter().map(|a| a.0).collect::<Vec<_>>()}))
    })
}

/// Everything about the open spectrum, as JSON.
pub fn nmr_info(s: &mut Session) -> Option<J> {
    let view = s.nmr_view()?.clone();
    let doc = s.doc.nmr.as_ref()?;
    let spec = view.spectrum.as_ref();
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    Some(json!({
        "name": doc.name,
        "nucleus": spec.map(|x| crate::nmr::nucleus_label(&x.nucleus)),
        "mhz": spec.map(|x| r3(x.observe_mhz)),
        "points": spec.map(|x| x.real.len()),
        "ppmRange": spec.map(|x| [r3(x.first_ppm), r3(x.last_ppm)]),
        "settings": doc.settings,
        "phase": view.auto_phase.map(|a| json!({"p0": r3(a.p0_deg), "p1": r3(a.p1_deg), "pivotPpm": r3(a.pivot_ppm)})).unwrap_or_else(|| json!({"p0": doc.settings.p0, "p1": doc.settings.p1, "pivotPpm": doc.settings.pivot_ppm})),
        "noise": view.noise,
        "peaks": view.peaks.iter().map(|p| json!({"ppm": (p.ppm * 10000.0).round() / 10000.0, "height": p.height, "widthHz": r3(p.width_hz)})).collect::<Vec<_>>(),
        "integrals": view.integrals.iter().enumerate().map(|(i, it)| {
            let m = view.multiplets.iter().find(|m| m.ppm <= it.from_ppm && m.ppm >= it.to_ppm);
            json!({
                "index": i, "from": r3(it.from_ppm), "to": r3(it.to_ppm), "value": (it.value * 100.0).round() / 100.0,
                "multiplicity": m.map(|m| m.kind.clone()), "jHz": m.and_then(|m| m.j_hz).map(|j| (j * 10.0).round() / 10.0), "jAllHz": m.map(|m| m.j_all.iter().map(|j| (j * 10.0).round() / 10.0).collect::<Vec<_>>()).unwrap_or_default(), "centre": m.map(|m| r3(m.ppm)),
                "atoms": doc.assignments.get(&i).map(|a| a.iter().map(|x| x.0).collect::<Vec<_>>()).unwrap_or_default(),
            })
        }).collect::<Vec<_>>(),
        "solvent": spec.map(|x| bench_nmr::solvent_label(&x.solvent)),
        "solventPeaks": view.solvent.iter().map(|p| json!({"label": p.label, "kind": p.kind, "expected": r3(p.expected_ppm), "found": r3(p.found_ppm)})).collect::<Vec<_>>(),
        "report": report(doc, &view),
        "error": view.error,
    }))
}

fn info_cmd(s: &mut Session, _: &J) -> Result<J> {
    nmr_info(s).ok_or_else(|| bad("nmr.info", "no NMR spectrum is open"))
}

fn write_path<'a>(cmd: &str, p: &'a J) -> Result<&'a str> {
    strp(p, "path").filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(cmd, "`path` is required"))
}

/// The processed spectrum as JCAMP-DX text.
pub fn jcamp_text(s: &mut Session) -> Result<String> {
    let name = s.doc.nmr.as_ref().map(|n| n.name.clone()).unwrap_or_default();
    let view = s.nmr_view().ok_or_else(|| bad("nmr.exportJcamp", "no NMR spectrum is open"))?;
    let spec =
        view.spectrum.as_ref().ok_or_else(|| bad("nmr.exportJcamp", view.error.clone().unwrap_or_else(|| "the spectrum could not be processed".into())))?;
    write_jcamp_spectrum(spec, &JcampWriteOptions { title: name, compression: JcampCompression::Dif }).map_err(|e| EngineError::Io(e.to_string()))
}

/// Peaks and integrals as CSV.
pub fn peaks_csv(s: &mut Session) -> Result<String> {
    let info = nmr_info(s).ok_or_else(|| bad("nmr.exportPeaks", "no NMR spectrum is open"))?;
    let mut out = String::from("kind,ppm,height_or_value,width_hz_or_range,multiplicity,j_hz\n");
    for p in info["peaks"].as_array().into_iter().flatten() {
        out.push_str(&format!("peak,{},{},{},,\n", p["ppm"], p["height"], p["widthHz"]));
    }
    for i in info["integrals"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "integral,{},{},{}-{},{},{}\n",
            i["centre"],
            i["value"],
            i["from"],
            i["to"],
            i["multiplicity"].as_str().unwrap_or(""),
            i["jHz"].as_f64().map(|v| v.to_string()).unwrap_or_default()
        ));
    }
    Ok(out)
}

fn export_jcamp(s: &mut Session, p: &J) -> Result<J> {
    let path = write_path("nmr.exportJcamp", p)?.to_string();
    let text = jcamp_text(s)?;
    crate::file_cmds::write_file(&path, text.as_bytes())?;
    Ok(json!({"path": path}))
}

fn export_peaks(s: &mut Session, p: &J) -> Result<J> {
    let path = write_path("nmr.exportPeaks", p)?.to_string();
    let text = peaks_csv(s)?;
    crate::file_cmds::write_file(&path, text.as_bytes())?;
    Ok(json!({"path": path}))
}

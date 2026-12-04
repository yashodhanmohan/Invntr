#![forbid(unsafe_code)]

use bench_protocol::{Request, done, fail};
use serde_json::{Map, Value, json};

const LBF_N: f64 = 4.4482216152605;
const IN_M: f64 = 0.0254;
const LB_KG: f64 = 0.45359237;
const PSI_PA: f64 = LBF_N / (IN_M * IN_M);

fn to_pa(u: &str) -> Option<f64> {
    Some(match u {
        "Pa" => 1.0,
        "kPa" => 1e3,
        "MPa" | "N/mm^2" | "MN/m2" => 1e6,
        "GPa" => 1e9,
        "psi" => PSI_PA,
        "ksi" => 1e3 * PSI_PA,
        "10^3 ksi" | "Msi" => 1e6 * PSI_PA,
        _ => return None,
    })
}

fn to_kg_m3(u: &str) -> Option<f64> {
    Some(match u {
        "kg/m^3" | "kg/m3" => 1.0,
        "g/cm^3" | "g/cm3" => 1e3,
        "lb/in^3" | "lb/in3" => LB_KG / (IN_M * IN_M * IN_M),
        "lb/ft^3" => LB_KG / (12.0 * IN_M).powi(3),
        _ => return None,
    })
}

fn is_stress(prop: &str) -> bool {
    matches!(prop, "ultimate" | "yield" | "E" | "Ec" | "G")
}

fn to_si(prop: &str, v: f64, unit: &str) -> Result<(f64, &'static str), (String, Option<String>)> {
    if is_stress(prop) {
        let f = to_pa(unit).ok_or_else(|| (format!("{prop}: unknown unit '{unit}'"), None))?;
        return Ok((v * f, "Pa"));
    }
    match prop {
        "density" => {
            let f = to_kg_m3(unit).ok_or_else(|| (format!("density: unknown unit '{unit}'"), None))?;
            Ok((v * f, "kg/m^3"))
        }
        "poisson" => {
            if matches!(unit, "1" | "" | "-") {
                Ok((v, "1"))
            } else {
                Err(("poisson: Poisson's ratio has no unit".into(), Some("give unit \"1\"".into())))
            }
        }
        "elongation" => {
            if unit == "%" {
                Ok((v, "%"))
            } else {
                Err(("elongation: give it in %".into(), None))
            }
        }
        _ => Err((format!("unknown property '{prop}'"), None)),
    }
}

fn prop_range(prop: &str) -> Option<(f64, f64, &'static str)> {
    Some(match prop {
        "ultimate" => (1e6, 1e10, "Pa"),
        "yield" => (1e5, 1e10, "Pa"),
        "E" | "Ec" => (1e7, 1.2e12, "Pa"),
        "G" => (1e6, 6e11, "Pa"),
        "density" => (10.0, 25000.0, "kg/m^3"),
        "poisson" => (0.0, 0.5, "1"),
        "elongation" => (0.0, 1000.0, "%"),
        _ => return None,
    })
}

/// Acklam's rational approximation to the inverse standard normal CDF (accuracy < 1.15e-9).
fn norm_inv_cdf(p: f64) -> f64 {
    const A: [f64; 6] = [
        -3.969683028665376e1, 2.209460984245205e2, -2.759285104469687e2,
        1.383577518672690e2, -3.066479806614716e1, 2.506628277459239e0,
    ];
    const B: [f64; 5] = [
        -5.447609879822406e1, 1.615858368580409e2, -1.556989798598866e2,
        6.680131188771972e1, -1.328068155288572e1,
    ];
    const C: [f64; 6] = [
        -7.784894002430293e-3, -3.223964580411365e-1, -2.400758277161838e0,
        -2.549732539343734e0, 4.374664141464968e0, 2.938163982698783e0,
    ];
    const D: [f64; 4] = [
        7.784695709041462e-3, 3.224671290700398e-1, 2.445134137142996e0, 3.754408661907416e0,
    ];
    let p_low = 0.02425;
    let p_high = 1.0 - p_low;
    if p < p_low {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= p_high {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    }
}

fn load_library() -> Value {
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&format!("exe path: {e}"), None));
    let lib_path = exe.parent().and_then(|p| p.parent()).unwrap().join("library.json");
    let txt = std::fs::read_to_string(&lib_path)
        .unwrap_or_else(|e| fail(&format!("cannot read library.json at {}: {e}", lib_path.display()), None));
    serde_json::from_str(&txt).unwrap_or_else(|e| fail(&format!("invalid library.json: {e}"), None))
}

fn flat_props(name: &str, cond: &str, table: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("name".into(), json!(name));
    out.insert("condition".into(), json!(cond));
    for (prop, row) in table {
        let v = row["value"].as_f64().unwrap_or(0.0);
        if is_stress(prop) {
            out.insert(format!("{prop}_Pa"), json!(v));
            if matches!(prop.as_str(), "E" | "Ec" | "G") {
                out.insert(format!("{prop}_GPa"), json!(v / 1e9));
            } else {
                out.insert(format!("{prop}_MPa"), json!(v / 1e6));
            }
        } else if prop == "density" {
            out.insert("density_kg_m3".into(), json!(v));
        } else if prop == "poisson" {
            out.insert("poisson".into(), json!(v));
        } else if prop == "elongation" {
            out.insert("elongation_pct".into(), json!(v));
        }
    }
    if out.contains_key("E_Pa") && out.contains_key("density_kg_m3") && out.contains_key("yield_Pa") {
        out.insert(
            "arm_material".into(),
            json!({
                "name": format!("{name}, {cond}"),
                "E_Pa": out["E_Pa"],
                "density_kg_m3": out["density_kg_m3"],
                "yield_Pa": out["yield_Pa"],
            }),
        );
    }
    out
}

fn eval_sn(fat: &Value, cycles: f64, r: f64) -> Value {
    if fat["kind"].as_str() != Some("equivalent_stress") {
        fail("this fatigue entry has no S-N law", None);
    }
    if !(1e3..=1e8).contains(&cycles) {
        fail(&format!("fatigue_cycles {cycles} is outside the tested lives (10^3 to 10^8 cycles)"), None);
    }
    if !(-1.0..=0.5).contains(&r) {
        fail(&format!("stress ratio {r} is outside the ratios tested (-1.0 to 0.5)"), None);
    }
    let a = fat["A"].as_f64().unwrap();
    let b = fat["B"].as_f64().unwrap();
    let m = fat["m"].as_f64().unwrap();
    let unit = fat["unit"].as_str().unwrap();
    let seq = 10_f64.powf((a - cycles.log10()) / b);
    let smax = seq / (1.0 - r).powf(m);
    let sa = smax * (1.0 - r) / 2.0;
    let u = to_pa(unit).unwrap() / 1e6;
    let mut out = Map::new();
    out.insert("cycles".into(), json!(cycles));
    out.insert("stress_ratio".into(), json!(r));
    out.insert(format!("Seq_{unit}"), json!(seq));
    out.insert("max_MPa".into(), json!(smax * u));
    out.insert("amplitude_MPa".into(), json!(sa * u));
    out.insert("mean_MPa".into(), json!(smax * (1.0 + r) / 2.0 * u));
    out.insert("basquin_k".into(), json!(b));
    out.insert("equation".into(), fat["equation"].clone());
    out.insert("A".into(), json!(a));
    out.insert("B".into(), json!(b));
    out.insert("m".into(), json!(m));
    out.insert("source".into(), fat["source"].clone());
    out.insert("where".into(), fat["where"].clone());
    out.insert("test".into(), fat["test"].clone());
    out.insert("caution".into(), fat["caution"].clone());
    out.insert(
        "test_for_endurance".into(),
        json!({
            "amplitude_MPa": sa * u,
            "mean_MPa": smax * (1.0 + r) / 2.0 * u,
            "cycles": cycles,
            "survival": 0.5,
            "loading": "axial",
            "trust": "high",
            "source": format!("{}, {} (best-fit mean curve)", fat["source"].as_str().unwrap_or(""), fat["where"].as_str().unwrap_or("")),
            "basquin_k": b,
        }),
    );
    Value::Object(out)
}

fn points_summary(fat: &Value) -> Value {
    let tu = to_pa(fat["unit"].as_str().unwrap()).unwrap() / 1e6;
    let mean = fat["mean"]["printed"].as_f64().unwrap() * to_pa(fat["mean"]["unit"].as_str().unwrap()).unwrap() / 1e6;
    let mut rows = Vec::new();
    let mut consistent = true;
    let mut worst = 0.0_f64;
    let mut failures: Vec<(f64, f64)> = Vec::new();
    let mut runouts: Vec<(f64, f64)> = Vec::new();
    for item in fat["rows"].as_array().unwrap() {
        let a = item.as_array().unwrap();
        let sheet = a[0].clone();
        let smax = a[1].as_f64().unwrap();
        let check = a[2].as_f64().unwrap();
        let conv = smax * tu;
        let dev = (conv - check).abs();
        worst = worst.max(dev);
        consistent &= dev <= 1.1;
        let (run, cycles) = if let Some(s) = a[3].as_str() {
            (true, s.trim_start_matches('>').parse::<f64>().unwrap_or(0.0) * 1e3)
        } else {
            (false, a[3].as_f64().unwrap_or(0.0) * 1e3)
        };
        rows.push(json!({
            "sheet": sheet,
            "max_MPa": conv,
            "amplitude_MPa": conv - mean,
            "cycles": cycles,
            "runout": run,
            "printed_ksi": smax,
            "printed_MN_m2": check,
        }));
        if run { runouts.push((conv, cycles)); } else { failures.push((conv, cycles)); }
    }
    let low_f = failures
        .iter()
        .min_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)))
        .copied()
        .unwrap_or((0.0, 0.0));
    let hi_r = runouts.iter().map(|r| r.0).fold(0.0_f64, f64::max);
    json!({
        "kind": "points",
        "mean_MPa": mean,
        "rows": rows,
        "count": rows.len(),
        "failures": failures.len(),
        "runouts": runouts.len(),
        "rows_consistent": consistent,
        "worst_unit_check_MPa": worst,
        "lowest_failure_max_MPa": low_f.0,
        "lowest_failure_cycles": low_f.1,
        "highest_runout_max_MPa": hi_r,
        "where": fat["where"],
        "test": fat["test"],
        "statement": fat["statement"],
        "note": "Test points only. The report prints no fatigue limit for this material, and none is derived here.",
    })
}

fn act_list(lib: &Value) -> Value {
    let mut rows = Map::new();
    for (k, m) in lib["materials"].as_object().unwrap() {
        rows.insert(k.clone(), json!({
            "name": m["name"],
            "condition": m["condition"],
            "form": m.get("form").and_then(Value::as_str).unwrap_or(""),
            "source": m["source"],
            "where": m["where"],
        }));
    }
    json!({
        "materials": rows,
        "count": rows.len(),
        "ok": true,
        "warnings": [],
        "action": "list",
        "sources": lib["sources"],
    })
}

fn act_library(req: &Request, lib: &Value) -> Value {
    let key = req.str("material").unwrap_or_else(|| fail("missing material", None));
    let mats = lib["materials"].as_object().unwrap();
    let m = mats.get(key).unwrap_or_else(|| {
        let keys: Vec<&str> = mats.keys().map(String::as_str).collect();
        fail(&format!("material '{key}' is not in the library"), Some(&format!("choose one of: {}", keys.join(", "))))
    });
    let basis_want = req.str("basis").unwrap_or("A");
    let dir_want = req.str("direction").unwrap_or("L");
    let vals = m["values"].as_array().unwrap();
    let mut seen_props = Vec::new();
    for v in vals {
        let p = v["property"].as_str().unwrap().to_string();
        if !seen_props.contains(&p) {
            seen_props.push(p);
        }
    }
    let mut table = Map::new();
    let mut notes: Vec<String> = m
        .get("notes")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();

    for prop in seen_props {
        let cands: Vec<&Value> = vals.iter().filter(|v| v["property"].as_str() == Some(&prop)).collect();
        let dirs: Vec<&Value> = cands
            .iter()
            .copied()
            .filter(|v| v.get("direction").and_then(Value::as_str).map(|d| d == dir_want).unwrap_or(true))
            .collect();
        let dirs = if dirs.is_empty() { cands } else { dirs };
        let pick: Vec<&Value> = dirs
            .iter()
            .copied()
            .filter(|v| v.get("basis").and_then(Value::as_str).map(|b| b == basis_want).unwrap_or(true))
            .collect();
        let v = if pick.is_empty() { dirs[0] } else { pick[0] };
        let printed = v["printed"].as_f64().unwrap();
        let punit = v["unit"].as_str().unwrap();
        let (val, unit) = to_si(&prop, printed, punit).unwrap_or_else(|(e, h)| fail(&e, h.as_deref()));
        let used_b = v.get("basis").and_then(Value::as_str);
        let used_d = v.get("direction").and_then(Value::as_str);
        if let Some(ub) = used_b {
            if ub != basis_want {
                notes.push(format!("{prop}: {ub} basis (no {basis_want} basis printed)"));
            }
        }
        if let Some(ud) = used_d {
            if ud != dir_want {
                notes.push(format!("{prop}: {ud} direction (no {dir_want} printed)"));
            }
        }
        table.insert(prop, json!({
            "value": val,
            "unit": unit,
            "printed": v["printed"],
            "printed_unit": punit,
            "basis": used_b.unwrap_or("-"),
            "direction": used_d.unwrap_or("-"),
            "source": m["source"],
            "where": v.get("where").unwrap_or(&m["where"]),
        }));
    }

    let mut out = flat_props(m["name"].as_str().unwrap(), m["condition"].as_str().unwrap(), &table);
    out.insert("action".into(), json!("library"));
    out.insert("material".into(), json!(key));
    out.insert("form".into(), json!(m.get("form").and_then(Value::as_str).unwrap_or("")));
    out.insert("spec".into(), json!(m.get("spec").and_then(Value::as_str).unwrap_or("")));
    out.insert("values".into(), Value::Object(table));
    out.insert("basis_asked".into(), json!(basis_want));
    out.insert("direction_asked".into(), json!(dir_want));
    let src_key = m["source"].as_str().unwrap();
    out.insert("source".into(), lib["sources"][src_key].clone());
    out.insert("record".into(), json!(false));
    out.insert("trust".into(), json!("high"));
    out.insert("notes".into(), json!(notes));
    if let Some(fat) = m.get("fatigue") {
        let mut ps = points_summary(fat);
        ps["source"] = lib["sources"][src_key]["title"].clone();
        out.insert("fatigue".into(), ps);
    } else if let Some(fref) = m.get("fatigue_ref").and_then(Value::as_str) {
        let cyc = req.f64("fatigue_cycles").unwrap_or(1e7);
        let r = req.f64("stress_ratio").unwrap_or(-1.0);
        out.insert("fatigue".into(), eval_sn(&lib["fatigue"][fref], cyc, r));
    }
    out.insert("ok".into(), json!(true));
    out.insert("warnings".into(), json!([]));
    Value::Object(out)
}

fn act_record(req: &Request) -> Value {
    let src = req.inputs.get("source").and_then(Value::as_object).unwrap_or_else(|| {
        fail("a record needs a source", Some("give source: {url|document, where, date_read, trust, note}"))
    });
    let has_loc = src.get("url").and_then(Value::as_str).map(|s| !s.trim().is_empty()).unwrap_or(false)
        || src.get("document").and_then(Value::as_str).map(|s| !s.trim().is_empty()).unwrap_or(false);
    let mut missing = Vec::new();
    if !has_loc { missing.push("url or document"); }
    for k in ["where", "date_read", "trust", "note"] {
        if !src.get(k).and_then(Value::as_str).map(|s| !s.trim().is_empty()).unwrap_or(false) {
            missing.push(k);
        }
    }
    if !missing.is_empty() {
        fail(&format!("the source is missing: {}", missing.join(", ")), None);
    }
    let trust = src["trust"].as_str().unwrap();
    if !matches!(trust, "high" | "medium" | "low") {
        fail(&format!("trust '{trust}' is not one of high, medium, low"), None);
    }
    let d = src["date_read"].as_str().unwrap();
    if d.len() != 10 || d.as_bytes()[4] != b'-' || d.as_bytes()[7] != b'-'
        || !d.bytes().enumerate().all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        fail(&format!("date_read '{d}' is not YYYY-MM-DD"), None);
    }
    let props = req.inputs.get("properties").and_then(Value::as_object);
    let fat = req.inputs.get("fatigue").and_then(Value::as_object);
    if props.map(|p| p.is_empty()).unwrap_or(true) && fat.is_none() {
        fail("the record has no properties", None);
    }
    let label = src.get("url").and_then(Value::as_str).or_else(|| src.get("document").and_then(Value::as_str)).unwrap();
    let mut table = Map::new();
    if let Some(p_map) = props {
        for (prop, spec) in p_map {
            let so = spec.as_object().unwrap_or_else(|| fail(&format!("{prop}: give {{\"value\": ..., \"unit\": ...}}"), None));
            let v = so.get("value").and_then(Value::as_f64).unwrap_or_else(|| fail(&format!("{prop}: invalid value"), None));
            let u = so.get("unit").and_then(Value::as_str).unwrap_or_else(|| fail(&format!("{prop}: missing unit"), None));
            let (val, si_u) = to_si(prop, v, u).unwrap_or_else(|(e, h)| fail(&e, h.as_deref()));
            if let Some((lo, hi, ru)) = prop_range(prop) {
                if !(lo..=hi).contains(&val) {
                    fail(&format!("{prop} = {v} {u} is {val:e} {ru}, outside {lo:e} to {hi:e} {ru}"), Some("check the unit as printed"));
                }
            }
            table.insert(prop.clone(), json!({
                "value": val,
                "unit": si_u,
                "printed": v,
                "printed_unit": u,
                "basis": so.get("basis").and_then(Value::as_str).unwrap_or("-"),
                "direction": so.get("direction").and_then(Value::as_str).unwrap_or("-"),
                "source": label,
                "where": so.get("where").and_then(Value::as_str).unwrap_or(src["where"].as_str().unwrap()),
            }));
        }
    }
    if let (Some(yv), Some(uv)) = (table.get("yield"), table.get("ultimate")) {
        if yv["value"].as_f64().unwrap() > uv["value"].as_f64().unwrap() {
            fail("yield is above ultimate", Some("check which value is which"));
        }
    }
    let name = req.str("name").unwrap_or("unnamed");
    let cond = req.str("condition").unwrap_or("condition not given");
    let mut out = flat_props(name, cond, &table);
    let mut warnings = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    if trust == "low" {
        warnings.push(format!("low-trust record: {}", src["note"].as_str().unwrap()));
    } else if trust == "medium" {
        notes.push(format!("medium-trust record: {}", src["note"].as_str().unwrap()));
    }
    if let Some(f) = fat {
        let a = f.get("amplitude").and_then(Value::as_object).unwrap_or_else(|| fail("fatigue.amplitude missing", None));
        let amp = to_si("ultimate", a["value"].as_f64().unwrap(), a["unit"].as_str().unwrap())
            .unwrap_or_else(|(e, h)| fail(&e, h.as_deref())).0 / 1e6;
        let mean = if let Some(mn) = f.get("mean").and_then(Value::as_object) {
            let mv = mn["value"].as_f64().unwrap_or(0.0);
            if mv != 0.0 {
                to_si("ultimate", mv, mn["unit"].as_str().unwrap_or("MPa"))
                    .unwrap_or_else(|(e, h)| fail(&e, h.as_deref())).0 / 1e6
            } else { 0.0 }
        } else { 0.0 };
        let cyc = f.get("cycles").and_then(Value::as_f64).unwrap_or(0.0);
        let surv = f.get("survival").and_then(Value::as_f64).unwrap_or(0.0);
        if !(cyc >= 1e3 && surv > 0.0 && surv < 1.0 && amp > 0.0) {
            fail("fatigue: give amplitude > 0, cycles >= 1000 and survival between 0 and 1", None);
        }
        let loading = f.get("loading").and_then(Value::as_str).unwrap_or("");
        if !matches!(loading, "bending" | "axial" | "torsion") {
            fail("fatigue.loading must be bending, axial or torsion", None);
        }
        let mut ft = json!({
            "amplitude_MPa": amp,
            "mean_MPa": mean,
            "cycles": cyc,
            "survival": surv,
            "loading": loading,
            "conditions": f.get("conditions").and_then(Value::as_str).unwrap_or(""),
            "trust": trust,
            "source": format!("{label}, {}", f.get("where").and_then(Value::as_str).unwrap_or(src["where"].as_str().unwrap())),
        });
        if let Some(uv) = table.get("ultimate") {
            ft["ultimate_MPa"] = json!(uv["value"].as_f64().unwrap() / 1e6);
        }
        out.insert("fatigue_test".into(), ft);
    }
    out.insert("action".into(), json!("record"));
    out.insert("record".into(), json!(true));
    out.insert("values".into(), Value::Object(table));
    out.insert("trust".into(), json!(trust));
    out.insert("low_trust".into(), json!(trust == "low"));
    out.insert("source".into(), json!({
        "url": src.get("url").cloned().unwrap_or(Value::Null),
        "document": src.get("document").cloned().unwrap_or(Value::Null),
        "where": src["where"],
        "date_read": d,
        "trust": trust,
        "note": src["note"],
    }));
    out.insert("ok".into(), json!(warnings.is_empty()));
    out.insert("warnings".into(), json!(warnings));
    out.insert("notes".into(), json!(notes));
    Value::Object(out)
}

fn factor_spec(name: &str, spec: Option<&Value>, su: Option<f64>, unit: &str) -> (f64, String, String, bool) {
    let Some(sp) = spec else {
        return (1.0, "1 (the part is as the test specimen)".into(), "declared by the user".into(), false);
    };
    if sp.is_null() || sp.as_str() == Some("as_tested") {
        return (1.0, "1 (the part is as the test specimen)".into(), "declared by the user".into(), false);
    }
    let obj = sp.as_object().unwrap_or_else(|| fail(&format!("{name}: give {{\"method\": ...}}"), None));
    let meth = obj.get("method").and_then(Value::as_str).unwrap_or("");
    let is_assump = obj.get("assumption").and_then(Value::as_bool).unwrap_or(false);
    if meth == "as_tested" {
        let src = obj.get("source").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("declared by the user");
        return (1.0, "1 (the part is as the test specimen)".into(), src.into(), is_assump);
    }
    if meth == "factor" {
        let v = obj.get("value").and_then(Value::as_f64).unwrap_or_else(|| fail(&format!("{name}: factor needs value"), None));
        let src = obj.get("source").and_then(Value::as_str).filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| fail(&format!("{name}: a factor needs a value and a source"), None));
        if !(v > 0.0 && v <= 2.0) {
            fail(&format!("{name}: factor {v} outside (0, 2]"), None);
        }
        return (v, "given".into(), src.into(), is_assump);
    }
    if name == "surface" && meth == "machined" {
        let su_v = su.unwrap_or_else(|| fail("surface machined: needs ultimate", None));
        let (v, f) = if unit == "ksi" {
            (2.70 * su_v.powf(-0.265), format!("k_a = 2.70 S_ut^-0.265 (S_ut={su_v} kpsi)"))
        } else {
            (4.51 * su_v.powf(-0.265), format!("k_a = 4.51 S_ut^-0.265 (S_ut={su_v} MPa)"))
        };
        return (v, f, "Marin surface factor, machined or cold-drawn (Shigley's MED, 8th ed., eq. 6-19)".into(), is_assump);
    }
    if name == "size" && meth == "round_rotating" {
        let (d_mm, v, f) = if let Some(d_in) = obj.get("d_in").and_then(Value::as_f64) {
            (d_in * 25.4, (d_in / 0.30).powf(-0.107), format!("k_b = ({d_in}/0.30)^-0.107"))
        } else if let Some(dm) = obj.get("d_mm").and_then(Value::as_f64) {
            (dm, (dm / 7.62).powf(-0.107), format!("k_b = ({dm}/7.62)^-0.107"))
        } else {
            fail("size round_rotating: give d_mm or d_in", None)
        };
        if !(2.79..=51.0).contains(&d_mm) {
            fail(&format!("size: d = {d_mm} mm outside [2.79, 51] mm"), None);
        }
        return (v, f, "Marin size factor, rotating round bar (Shigley's MED, 8th ed., eq. 6-20)".into(), is_assump);
    }
    fail(&format!("{name}: unknown method '{meth}'"), None)
}

fn act_endurance(req: &Request) -> Value {
    let unit = req.str("stress_unit").unwrap_or("MPa");
    if unit != "MPa" && unit != "ksi" {
        fail("stress_unit must be MPa or ksi", None);
    }
    let u = if unit == "MPa" { 1.0 } else { to_pa("ksi").unwrap() / 1e6 };
    let mut warnings = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let test_in = req.inputs.get("test");
    let mut su = req.f64("ultimate");
    if su.is_none() {
        if let Some(t) = test_in.and_then(Value::as_object) {
            if let Some(umpa) = t.get("ultimate_MPa").and_then(Value::as_f64) {
                su = Some(umpa / u);
            }
        }
    }

    let (amp, mean, n_test, s_test, trust, test_src) = if test_in.is_none() || test_in == Some(&Value::Null) {
        if !req.bool("estimate_from_ultimate").unwrap_or(false) {
            fail("no test value", Some("give test or estimate_from_ultimate: true"));
        }
        let su_v = su.unwrap_or_else(|| fail("estimate_from_ultimate needs ultimate", None));
        if su_v * u > 1400.0 {
            fail(&format!("ultimate {:.0} MPa is above 1400 MPa", su_v * u), None);
        }
        (
            0.5 * su_v,
            0.0,
            req.f64("estimate_cycles").unwrap_or(1e6),
            0.5,
            "high".to_string(),
            "S'e = 0.5 S_ut, rotating-beam estimate for steels (Shigley's MED, 8th ed., eq. 6-8)".to_string(),
        )
    } else {
        let t = test_in.and_then(Value::as_object).unwrap_or_else(|| fail("test must be an object", None));
        let (a, m) = if let Some(ampa) = t.get("amplitude_MPa").and_then(Value::as_f64) {
            (ampa / u, t.get("mean_MPa").and_then(Value::as_f64).unwrap_or(0.0) / u)
        } else {
            (
                t.get("amplitude").and_then(Value::as_f64).unwrap_or_else(|| fail("test.amplitude is missing", None)),
                t.get("mean").and_then(Value::as_f64).unwrap_or(0.0),
            )
        };
        let cyc = t.get("cycles").and_then(Value::as_f64).unwrap_or_else(|| fail("test.cycles is missing", None));
        let surv = t.get("survival").and_then(Value::as_f64).unwrap_or_else(|| fail("test.survival is missing", None));
        let src = t.get("source").and_then(Value::as_str).unwrap_or_else(|| fail("test.source is missing", None)).to_string();
        let tr = t.get("trust").and_then(Value::as_str).unwrap_or("high").to_string();
        (a, m, cyc, surv, tr, src)
    };

    if trust == "low" {
        warnings.push("the test value is a low-trust record: the design endurance inherits that".into());
    } else if trust == "medium" {
        notes.push("the test value is a medium-trust record".into());
    }

    let mut rows = Map::new();
    // 1. Mean stress
    if mean != 0.0 {
        let su_v = su.unwrap_or_else(|| fail("the test has a mean stress: give ultimate to convert it to fully reversed", None));
        let k = 1.0 / (1.0 - mean / su_v);
        rows.insert("mean_stress".into(), json!({"name": "mean stress", "value": k, "formula": format!("1/(1 - {mean}/{su_v}) (Goodman)"), "source": "modified Goodman relation"}));
    } else {
        rows.insert("mean_stress".into(), json!({"name": "mean stress", "value": 1.0, "formula": "1 (fully reversed test)", "source": "-"}));
    }

    // 2. Life
    let n_part = req.f64("life_cycles").unwrap_or(n_test);
    if (n_part - n_test).abs() == 0.0 {
        rows.insert("life".into(), json!({"name": "life", "value": 1.0, "formula": "1 (the test's life)", "source": "-"}));
    } else {
        let lf = req.inputs.get("life").and_then(Value::as_object).unwrap_or_else(|| {
            fail(&format!("life_cycles {n_part} differs from the test's {n_test} but no life model is given"), None)
        });
        let lsrc = lf.get("source").and_then(Value::as_str).filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| fail("life: say where the S-N slope or the assumption comes from (source)", None));
        let meth = lf.get("method").and_then(Value::as_str).unwrap_or("");
        let (lv, lform) = match meth {
            "basquin" => {
                let kk = lf.get("k").and_then(Value::as_f64).unwrap_or_else(|| fail("life.basquin needs k", None));
                ((n_part / n_test).powf(-1.0 / kk), format!("({n_part}/{n_test})^(-1/{kk})"))
            }
            "flat" => {
                if n_part < n_test { notes.push("flat life model below the test's life: conservative".into()); }
                (1.0, "1 (no decline past the test's life: a true endurance limit)".into())
            }
            "factor" => {
                let v = lf.get("value").and_then(Value::as_f64).unwrap_or_else(|| fail("life.factor needs value", None));
                (v, "given".into())
            }
            _ => fail(&format!("life.method '{meth}': basquin, flat or factor"), None),
        };
        if lf.get("assumption").and_then(Value::as_bool).unwrap_or(false) {
            warnings.push(format!("the life step is an assumption, not a sourced value: {lsrc}"));
        }
        rows.insert("life".into(), json!({"name": "life", "value": lv, "formula": lform, "source": lsrc}));
    }

    // 3-6. Marin factors
    for fname in ["surface", "size", "loading", "temperature", "other"] {
        let (v, mut f, s, is_assump) = factor_spec(fname, req.inputs.get(fname), su, unit);
        if is_assump {
            f.push_str(" (assumption)");
            warnings.push(format!("the {fname} factor is an assumption, not a sourced value: {s}"));
        }
        rows.insert(fname.into(), json!({"name": fname, "value": v, "formula": f, "source": s}));
    }

    // 7. Reliability
    let r_rel = req.f64("reliability").unwrap_or(s_test);
    let cov = req.f64("cov").unwrap_or(0.08);
    if !(r_rel > 0.0 && r_rel < 1.0 && cov > 0.0 && cov < 0.3) {
        fail("reliability must be between 0 and 1, cov between 0 and 0.3", None);
    }
    let z_p = norm_inv_cdf(r_rel);
    let z_t = norm_inv_cdf(s_test);
    let ke_p = 1.0 - cov * z_p;
    let ke_t = 1.0 - cov * z_t;
    rows.insert("reliability".into(), json!({
        "name": "reliability",
        "value": ke_p / ke_t,
        "formula": format!("(1 - {cov} z_R)/(1 - {cov} z_test), z_R = {z_p:.6}"),
        "source": "endurance strength normal with an 8 % coefficient of variation (Shigley's MED, 8th ed., Table 6-6)",
    }));

    let mut total = 1.0;
    for r in rows.values() {
        total *= r["value"].as_f64().unwrap();
    }
    let se = amp * total;
    let mut design = json!({
        "endurance": se,
        "endurance_MPa": se * u,
        "endurance_Pa": se * u * 1e6,
        "life_cycles": n_part,
        "reliability": r_rel,
        "unit": unit,
        "total_factor": total,
        "test_amplitude": amp,
        "test_amplitude_MPa": amp * u,
        "test_cycles": n_test,
        "test_survival": s_test,
        "test_source": test_src,
    });
    if let Some(su_v) = su {
        design["ultimate_MPa"] = json!(su_v * u);
    }
    let mut out = Map::new();
    out.insert("action".into(), json!("endurance"));
    out.insert("design".into(), design);
    for (k, r) in &rows {
        out.insert(format!("k_{k}"), r["value"].clone());
    }
    out.insert("factors".into(), Value::Object(rows));
    out.insert("k_e".into(), json!(ke_p));
    out.insert("z_R".into(), json!(z_p));
    out.insert("trust".into(), json!(trust));
    out.insert("low_trust".into(), json!(trust == "low"));
    out.insert("ok".into(), json!(warnings.is_empty()));
    out.insert("warnings".into(), json!(warnings));
    out.insert("notes".into(), json!(notes));
    out.insert("name".into(), json!(req.str("name").unwrap_or("design endurance")));
    Value::Object(out)
}

fn main() {
    let req = Request::read();
    let action = req.str("action").or_else(|| if req.inputs.contains_key("material") { Some("library") } else { None });
    let out = match action {
        Some("list") => act_list(&load_library()),
        Some("library") => act_library(&req, &load_library()),
        Some("record") => act_record(&req),
        Some("endurance") => act_endurance(&req),
        other => fail(&format!("action '{other:?}' is not known"), Some("action: library (with material), list, record or endurance")),
    };
    done(out);
}

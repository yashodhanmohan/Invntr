# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Bench instrument: a material's properties with the source of every value, and a design
endurance limit derived from a test value as a run.

Actions (input "action"):
  library   a built-in material (library.json: open sources only, values as printed); readings
            in SI with each value's document, table and page.
  list      the built-in materials.
  record    a property set from outside the library, with its source (URL or document, where in
            it, the date read, a trust note): validated, converted exactly, journalled, returned
            as readings, so a design cites this run instead of a typed number.
  endurance an endurance limit for the part as made from a test value: mean-stress conversion,
            life change, surface, size, loading, temperature, reliability and other factors,
            each a ratio part/test with its formula or the source the user gives.

Unit conversions are exact by definition: 1 lbf = 4.4482216152605 N, 1 in = 0.0254 m,
1 lb = 0.45359237 kg.
"""
import json
import math
import os
from statistics import NormalDist

HERE = os.path.dirname(os.path.abspath(__file__))
LBF_N = 4.4482216152605
IN_M = 0.0254
LB_KG = 0.45359237
PSI_PA = LBF_N / IN_M**2
TO_PA = {"Pa": 1.0, "kPa": 1e3, "MPa": 1e6, "GPa": 1e9, "N/mm^2": 1e6, "MN/m2": 1e6, "psi": PSI_PA, "ksi": 1e3 * PSI_PA, "10^3 ksi": 1e6 * PSI_PA, "Msi": 1e6 * PSI_PA}
TO_KG_M3 = {"kg/m^3": 1.0, "kg/m3": 1.0, "g/cm^3": 1e3, "g/cm3": 1e3, "lb/in^3": LB_KG / IN_M**3, "lb/in3": LB_KG / IN_M**3, "lb/ft^3": LB_KG / (12 * IN_M) ** 3}
STRESS_PROPS = ("ultimate", "yield", "E", "Ec", "G")
TRUST = ("high", "medium", "low")
# Plausible ranges for engineering solids, to catch unit slips (a GPa typed as MPa).
RANGE = {"ultimate": (1e6, 1e10, "Pa"), "yield": (1e5, 1e10, "Pa"), "E": (1e7, 1.2e12, "Pa"), "Ec": (1e7, 1.2e12, "Pa"), "G": (1e6, 6e11, "Pa"),
         "density": (10.0, 25000.0, "kg/m^3"), "poisson": (0.0, 0.5, "1"), "elongation": (0.0, 1000.0, "%")}


class Fail(Exception):
    def __init__(self, error, hint=None):
        super().__init__(error)
        self.error, self.hint = error, hint


def fin(x):
    if isinstance(x, float) and not math.isfinite(x):
        return None
    if isinstance(x, dict):
        return {k: fin(v) for k, v in x.items()}
    if isinstance(x, list):
        return [fin(v) for v in x]
    return x


def to_si(prop, value, unit):
    """(value in SI, SI unit). Stresses and moduli to Pa, density to kg/m^3."""
    try:
        v = float(value)
    except (TypeError, ValueError):
        raise Fail(f"{prop}: value {value!r} is not a number")
    if prop in STRESS_PROPS:
        if unit not in TO_PA:
            raise Fail(f"{prop}: unknown unit {unit!r}", f"use one of {', '.join(TO_PA)}")
        return v * TO_PA[unit], "Pa"
    if prop == "density":
        if unit not in TO_KG_M3:
            raise Fail(f"density: unknown unit {unit!r}", f"use one of {', '.join(TO_KG_M3)}")
        return v * TO_KG_M3[unit], "kg/m^3"
    if prop == "poisson":
        if unit not in ("1", "", None, "-"):
            raise Fail("poisson: Poisson's ratio has no unit", "give unit \"1\"")
        return v, "1"
    if prop == "elongation":
        if unit != "%":
            raise Fail("elongation: give it in %")
        return v, "%"
    raise Fail(f"unknown property {prop!r}", "properties: ultimate, yield, E, Ec, G, poisson, density, elongation")


def flat(name, condition, table):
    """Readings other instruments take: E_Pa, yield_MPa, ..., and the arm's material object."""
    out = {"name": name, "condition": condition}
    for prop, row in table.items():
        v = row["value"]
        if prop in STRESS_PROPS:
            out[f"{prop}_Pa"] = v
            if prop in ("E", "Ec", "G"):
                out[f"{prop}_GPa"] = v / 1e9
            else:
                out[f"{prop}_MPa"] = v / 1e6
        elif prop == "density":
            out["density_kg_m3"] = v
        elif prop == "poisson":
            out["poisson"] = v
        elif prop == "elongation":
            out["elongation_pct"] = v
    if all(k in out for k in ("E_Pa", "density_kg_m3", "yield_Pa")):
        out["arm_material"] = {"name": f"{name}, {condition}", "E_Pa": out["E_Pa"], "density_kg_m3": out["density_kg_m3"], "yield_Pa": out["yield_Pa"]}
    return out


def load_library():
    return json.load(open(os.path.join(HERE, "library.json")))


def act_list(req, lib):
    rows = {k: {"name": m["name"], "condition": m["condition"], "form": m.get("form", ""), "source": m["source"], "where": m["where"]} for k, m in lib["materials"].items()}
    return {"materials": rows, "count": len(rows), "ok": True, "warnings": [], "action": "list", "sources": lib["sources"]}


def eval_sn(fat, lib_sources, cycles, R):
    """A library S-N law at a life and a stress ratio: the stress amplitude it gives."""
    if fat["kind"] != "equivalent_stress":
        raise Fail("this fatigue entry has no S-N law")
    if not (1e3 <= cycles <= 1e8):
        raise Fail(f"fatigue_cycles {cycles:g} is outside the tested lives (10^3 to 10^8 cycles)", "ask for a life the curve covers")
    if not (-1.0 <= R <= 0.5):
        raise Fail(f"stress ratio {R} is outside the ratios tested (-1.0 to 0.5)", "the handbook cautions against the model outside them")
    seq = 10 ** ((fat["A"] - math.log10(cycles)) / fat["B"])
    smax = seq / (1 - R) ** fat["m"]
    sa = smax * (1 - R) / 2
    u = TO_PA[fat["unit"]] / 1e6
    return {"cycles": cycles, "stress_ratio": R, "Seq_" + fat["unit"]: seq, "max_MPa": smax * u, "amplitude_MPa": sa * u, "mean_MPa": smax * (1 + R) / 2 * u,
            "basquin_k": fat["B"], "equation": fat["equation"], "A": fat["A"], "B": fat["B"], "m": fat["m"],
            "source": fat["source"], "where": fat["where"], "test": fat["test"], "caution": fat["caution"],
            "test_for_endurance": {"amplitude_MPa": sa * u, "mean_MPa": smax * (1 + R) / 2 * u, "cycles": cycles, "survival": 0.5, "loading": "axial",
                                   "trust": "high", "source": f"{fat['source']}, {fat['where']} (best-fit mean curve)", "basquin_k": fat["B"]}}


def points_summary(fat):
    """A table of test points (no fitted limit: the source prints none)."""
    tu = TO_PA[fat["unit"]] / 1e6
    mean = fat["mean"]["printed"] * TO_PA[fat["mean"]["unit"]] / 1e6
    rows, consistent, worst = [], True, 0.0
    failures, runouts = [], []
    for sheet, smax, check, n in fat["rows"]:
        conv = smax * tu
        dev = abs(conv - check)
        worst = max(worst, dev)
        consistent &= dev <= 1.1  # the report rounds MN/m2 to whole numbers; one row (105 ksi, 725) is 1.05 off
        run = isinstance(n, str)
        cycles = float(str(n).lstrip(">")) * 1e3
        rows.append({"sheet": sheet, "max_MPa": conv, "amplitude_MPa": conv - mean, "cycles": cycles, "runout": run, "printed_ksi": smax, "printed_MN_m2": check})
        (runouts if run else failures).append((conv, cycles))
    return {"kind": "points", "mean_MPa": mean, "rows": rows, "count": len(rows), "failures": len(failures), "runouts": len(runouts),
            "rows_consistent": consistent, "worst_unit_check_MPa": worst,
            "lowest_failure_max_MPa": min(f[0] for f in failures), "lowest_failure_cycles": min((f for f in failures), key=lambda f: (f[0], -f[1]))[1],
            "highest_runout_max_MPa": max(r[0] for r in runouts),
            "where": fat["where"], "test": fat["test"], "statement": fat["statement"],
            "note": "Test points only. The report prints no fatigue limit for this material, and none is derived here."}


def act_library(req, lib):
    key = req.get("material")
    mats = lib["materials"]
    if key not in mats:
        raise Fail(f"material {key!r} is not in the library", f"choose one of: {', '.join(mats)} (or action \"list\")")
    m = mats[key]
    basis_want = req.get("basis", "A")
    dir_want = req.get("direction", "L")
    table, warnings, notes = {}, [], list(m.get("notes", []))
    for prop in dict.fromkeys(v["property"] for v in m["values"]):
        cands = [v for v in m["values"] if v["property"] == prop]
        # Direction: the one asked for, else the only one printed.
        dirs = [v for v in cands if v.get("direction") in (dir_want, None)] or cands
        # Basis: the one asked for, else the only one printed (S-basis or typical tables).
        pick = [v for v in dirs if v.get("basis") in (basis_want, None)] or dirs
        v = pick[0]
        val, unit = to_si(prop, v["printed"], v["unit"])
        used_b, used_d = v.get("basis"), v.get("direction")
        if used_b and used_b != basis_want:
            notes.append(f"{prop}: {used_b} basis (no {basis_want} basis printed)")
        if used_d and used_d != dir_want:
            notes.append(f"{prop}: {used_d} direction (no {dir_want} printed)")
        table[prop] = {"value": val, "unit": unit, "printed": v["printed"], "printed_unit": v["unit"], "basis": used_b or "-", "direction": used_d or "-",
                       "source": m["source"], "where": v.get("where", m["where"])}
    out = flat(m["name"], m["condition"], table)
    out.update({"action": "library", "material": key, "form": m.get("form", ""), "spec": m.get("spec", ""), "values": table,
                "basis_asked": basis_want, "direction_asked": dir_want, "source": lib["sources"][m["source"]], "record": False, "trust": "high",
                "notes": notes})
    fat = None
    if "fatigue" in m:
        fat = m["fatigue"]
        out["fatigue"] = points_summary(fat)
        out["fatigue"]["source"] = lib["sources"][m["source"]]["title"]
    elif "fatigue_ref" in m:
        f = lib["fatigue"][m["fatigue_ref"]]
        cyc = float(req.get("fatigue_cycles", 1e7))
        R = float(req.get("stress_ratio", -1.0))
        out["fatigue"] = eval_sn(f, lib["sources"], cyc, R)
    out["ok"] = not warnings
    out["warnings"] = warnings
    return out


def act_record(req):
    src = req.get("source")
    if not isinstance(src, dict):
        raise Fail("a record needs a source", 'give source: {"url" or "document", "where", "date_read" (YYYY-MM-DD), "trust": high|medium|low, "note"}')
    missing = [k for k in ("where", "date_read", "trust", "note") if not str(src.get(k, "")).strip()]
    if not (src.get("url") or src.get("document")):
        missing.insert(0, "url or document")
    if missing:
        raise Fail(f"the source is missing: {', '.join(missing)}", "say where the values come from, where in it, when it was read and how far to trust them")
    if src["trust"] not in TRUST:
        raise Fail(f"trust {src['trust']!r} is not one of high, medium, low")
    d = str(src["date_read"])
    if len(d) != 10 or d[4] != "-" or d[7] != "-" or not (d[:4] + d[5:7] + d[8:]).isdigit():
        raise Fail(f"date_read {d!r} is not YYYY-MM-DD")
    props = req.get("properties") or {}
    if not props and not req.get("fatigue"):
        raise Fail("the record has no properties", 'give properties: {"E": {"value": 200, "unit": "GPa"}, ...} and/or fatigue')
    table = {}
    for prop, spec in props.items():
        if not isinstance(spec, dict) or "value" not in spec or "unit" not in spec:
            raise Fail(f"{prop}: give {{\"value\": ..., \"unit\": ...}} with the unit as printed in the source")
        val, unit = to_si(prop, spec["value"], spec["unit"])
        lo, hi, u = RANGE[prop]
        if not (lo <= val <= hi):
            raise Fail(f"{prop} = {spec['value']} {spec['unit']} is {val:g} {u}, outside {lo:g} to {hi:g} {u}", "check the unit as printed")
        table[prop] = {"value": val, "unit": unit, "printed": spec["value"], "printed_unit": spec["unit"], "basis": spec.get("basis", "-"),
                       "direction": spec.get("direction", "-"), "source": src.get("url") or src.get("document"), "where": spec.get("where", src["where"])}
    if "yield" in table and "ultimate" in table and table["yield"]["value"] > table["ultimate"]["value"]:
        raise Fail("yield is above ultimate", "check which value is which")
    name = req.get("name") or "unnamed"
    cond = req.get("condition") or "condition not given"
    out = flat(name, cond, table)
    label = src.get("url") or src.get("document")
    warnings, notes = [], []
    if src["trust"] == "low":
        warnings.append(f"low-trust record: {src['note']}")
    elif src["trust"] == "medium":
        notes.append(f"medium-trust record: {src['note']}")
    fat = req.get("fatigue")
    if fat:
        a = fat.get("amplitude")
        if not isinstance(a, dict):
            raise Fail("fatigue.amplitude: give {\"value\": ..., \"unit\": ...}")
        amp = to_si("ultimate", a["value"], a["unit"])[0] / 1e6
        mn = fat.get("mean") or {"value": 0, "unit": "MPa"}
        mean = to_si("ultimate", mn["value"], mn["unit"])[0] / 1e6 if mn["value"] else 0.0
        cyc = float(fat.get("cycles", 0))
        surv = float(fat.get("survival", 0))
        if not (cyc >= 1e3 and 0 < surv < 1 and amp > 0):
            raise Fail("fatigue: give amplitude > 0, cycles >= 1000 and survival between 0 and 1 (0.5 for a median)")
        loading = fat.get("loading", "")
        if loading not in ("bending", "axial", "torsion"):
            raise Fail("fatigue.loading must be bending, axial or torsion")
        out["fatigue_test"] = {"amplitude_MPa": amp, "mean_MPa": mean, "cycles": cyc, "survival": surv, "loading": loading,
                               "conditions": fat.get("conditions", ""), "trust": src["trust"], "source": f"{label}, {fat.get('where', src['where'])}"}
        if "ultimate" in table:
            out["fatigue_test"]["ultimate_MPa"] = table["ultimate"]["value"] / 1e6
    out.update({"action": "record", "record": True, "values": table, "trust": src["trust"], "low_trust": src["trust"] == "low",
                "source": {"url": src.get("url"), "document": src.get("document"), "where": src["where"], "date_read": d, "trust": src["trust"], "note": src["note"]},
                "ok": not warnings, "warnings": warnings, "notes": notes})
    return out


def factor_spec(name, spec, ctx):
    """One Marin-type factor as a ratio part/test: (value, formula, source)."""
    if spec is None or spec == "as_tested" or (isinstance(spec, dict) and spec.get("method") == "as_tested"):
        why = spec.get("source", "") if isinstance(spec, dict) else ""
        return 1.0, "1 (the part is as the test specimen)", why or "declared by the user"
    if not isinstance(spec, dict):
        raise Fail(f"{name}: give {{\"method\": ...}}")
    meth = spec.get("method")
    if meth == "factor":
        if "value" not in spec or not str(spec.get("source", "")).strip():
            raise Fail(f"{name}: a factor needs a value and a source", "say where the number comes from, or that it is an assumption")
        v = float(spec["value"])
        if not (0 < v <= 2):
            raise Fail(f"{name}: factor {v} outside (0, 2]")
        return v, "given", spec["source"]
    if name == "surface" and meth == "machined":
        # k_a = a S_ut^b, machined or cold-drawn: a = 2.70 (kpsi) or 4.51 (MPa), b = -0.265.
        su = ctx["ultimate"]
        if su is None:
            raise Fail("surface machined: needs ultimate (the part's tensile strength)")
        if ctx["unit"] == "ksi":
            v = 2.70 * su ** -0.265
            f = f"k_a = 2.70 S_ut^-0.265 = 2.70 x {su:g}^-0.265 (S_ut in kpsi)"
        else:
            v = 4.51 * (su) ** -0.265
            f = f"k_a = 4.51 S_ut^-0.265 = 4.51 x {su:g}^-0.265 (S_ut in MPa)"
        return v, f, "Marin surface factor, machined or cold-drawn (Budynas and Nisbett, Shigley's Mechanical Engineering Design, 8th ed., eq. 6-19 as used in Example 7-1); relative to a polished rotating-beam specimen"
    if name == "size" and meth == "round_rotating":
        if "d_in" in spec:
            d_mm = float(spec["d_in"]) * 25.4
            f = f"k_b = (d/0.30)^-0.107 = ({float(spec['d_in']):g}/0.30)^-0.107 (d in inches)"
            v = (float(spec["d_in"]) / 0.30) ** -0.107
        elif "d_mm" in spec:
            d_mm = float(spec["d_mm"])
            f = f"k_b = (d/7.62)^-0.107 = ({d_mm:g}/7.62)^-0.107 (d in mm)"
            v = (d_mm / 7.62) ** -0.107
        else:
            raise Fail("size round_rotating: give d_mm or d_in")
        if not (2.79 <= d_mm <= 51):
            raise Fail(f"size: d = {d_mm:g} mm is outside the correlation's range (2.79 to 51 mm)", "give the size factor as a factor with its source")
        return v, f, "Marin size factor, rotating round bar in bending or torsion (Shigley's MED, 8th ed., eq. 6-20 as used in Example 7-1); relative to the 0.30 in (7.62 mm) rotating-beam specimen"
    raise Fail(f"{name}: unknown method {meth!r}", "as_tested, factor (with value and source)" + (", machined" if name == "surface" else "") + (", round_rotating" if name == "size" else ""))


def act_endurance(req):
    unit = req.get("stress_unit", "MPa")
    if unit not in ("MPa", "ksi"):
        raise Fail("stress_unit must be MPa or ksi")
    u = 1.0 if unit == "MPa" else TO_PA["ksi"] / 1e6  # this unit -> MPa
    test = req.get("test")
    warnings, notes = [], []
    su = req.get("ultimate")
    if su is None and isinstance(test, dict) and "ultimate_MPa" in test:
        su = test["ultimate_MPa"] / u
    su = float(su) if su is not None else None
    if test is None:
        if not req.get("estimate_from_ultimate"):
            raise Fail("no test value", 'give test: {"amplitude", "mean", "cycles", "survival", "loading", "source"} (or "@run:fatigue_test" of a record), or estimate_from_ultimate: true for a steel')
        if su is None:
            raise Fail("estimate_from_ultimate needs ultimate")
        if su * u > 1400:
            raise Fail(f"ultimate {su * u:.0f} MPa is above 1400 MPa, where S'e = 0.5 S_ut no longer holds", "give a test value instead")
        test = {"amplitude": 0.5 * su, "mean": 0.0, "cycles": float(req.get("estimate_cycles", 1e6)), "survival": 0.5, "loading": "bending",
                "trust": "high", "source": "S'e = 0.5 S_ut, rotating-beam estimate for steels (Shigley's MED, 8th ed., eq. 6-8 as used in Example 7-1)"}
        test_src = test["source"]
    else:
        if not isinstance(test, dict):
            raise Fail("test must be an object", 'or a reference to a record\'s "fatigue_test"')
        # A record's fatigue_test is in MPa; a hand-given test is in stress_unit.
        if "amplitude_MPa" in test:
            test = dict(test, amplitude=test["amplitude_MPa"] / u, mean=test.get("mean_MPa", 0.0) / u)
        for k in ("amplitude", "cycles", "survival", "source"):
            if k not in test:
                raise Fail(f"test.{k} is missing")
        test_src = test["source"]
    amp, mean = float(test["amplitude"]), float(test.get("mean", 0.0))
    n_test, s_test = float(test["cycles"]), float(test["survival"])
    trust = test.get("trust", "high")
    if trust == "low":
        warnings.append("the test value is a low-trust record: the design endurance inherits that")
    elif trust == "medium":
        notes.append("the test value is a medium-trust record")
    rows = {}
    # 1. Mean stress: the test's (amplitude, mean) to a fully reversed amplitude, Goodman.
    if mean != 0:
        if su is None:
            raise Fail("the test has a mean stress: give ultimate to convert it to fully reversed")
        k = 1 / (1 - mean / su)
        rows["mean_stress"] = {"value": k, "formula": f"1/(1 - S_m/S_ut) = 1/(1 - {mean:g}/{su:g}) (Goodman line)", "source": "modified Goodman relation"}
    else:
        rows["mean_stress"] = {"value": 1.0, "formula": "1 (fully reversed test)", "source": "-"}
    # 2. Life.
    n_part = float(req.get("life_cycles", n_test))
    life = req.get("life")
    if n_part == n_test:
        rows["life"] = {"value": 1.0, "formula": "1 (the test's life)", "source": "-"}
    else:
        if not isinstance(life, dict):
            raise Fail(f"life_cycles {n_part:g} differs from the test's {n_test:g} but no life model is given",
                       'give life: {"method": "basquin", "k": ..., "source": ...} (S-N slope), {"method": "flat", "source": ...} (a true endurance limit) or {"method": "factor", "value": ..., "source": ...}')
        meth = life.get("method")
        if not str(life.get("source", "")).strip():
            raise Fail("life: say where the S-N slope or the assumption comes from (source)")
        if meth == "basquin":
            kk = float(life["k"])
            v = (n_part / n_test) ** (-1 / kk)
            rows["life"] = {"value": v, "formula": f"(N/N_test)^(-1/k) = ({n_part:g}/{n_test:g})^(-1/{kk:g})", "source": life["source"]}
        elif meth == "flat":
            if n_part < n_test:
                notes.append("flat life model below the test's life: conservative")
            rows["life"] = {"value": 1.0, "formula": "1 (no decline past the test's life: a true endurance limit)", "source": life["source"]}
        elif meth == "factor":
            v = float(life["value"])
            rows["life"] = {"value": v, "formula": "given", "source": life["source"]}
        else:
            raise Fail(f"life.method {meth!r}: basquin, flat or factor")
        if life.get("assumption"):
            warnings.append(f"the life step is an assumption, not a sourced value: {life['source']}")
    # 3-6. Surface, size, loading, temperature, other: ratios part/test.
    ctx = {"ultimate": su, "unit": unit}
    for name in ("surface", "size", "loading", "temperature", "other"):
        spec = req.get(name)
        v, f, s = factor_spec(name, spec, ctx)
        rows[name] = {"value": v, "formula": f, "source": s}
        if isinstance(spec, dict) and spec.get("assumption"):
            rows[name]["formula"] += " (assumption)"
            warnings.append(f"the {name} factor is an assumption, not a sourced value: {s}")
    # 7. Reliability: k_e = 1 - C z_R, z from the standard normal distribution, as a ratio part/test.
    R = float(req.get("reliability", s_test))
    cov = float(req.get("cov", 0.08))
    if not (0 < R < 1 and 0 < cov < 0.3):
        raise Fail("reliability must be between 0 and 1 (0.99 for 99 %), cov between 0 and 0.3")
    z_p, z_t = NormalDist().inv_cdf(R), NormalDist().inv_cdf(s_test)
    ke_p, ke_t = 1 - cov * z_p, 1 - cov * z_t
    rows["reliability"] = {"value": ke_p / ke_t, "formula": f"(1 - {cov:g} z_R)/(1 - {cov:g} z_test), z_R = {z_p:.6f} for R = {R:g}, z_test = {z_t:.6f} for {s_test:g}",
                           "source": "endurance strength normal with an 8 % coefficient of variation (Shigley's MED, 8th ed., Table 6-6 via Example 7-1: k_e = 0.814 at 99 %); z from the standard normal distribution"}
    total = math.prod(r["value"] for r in rows.values())
    se = amp * total
    for k, r in rows.items():
        r["name"] = k.replace("_", " ")
    design = {"endurance": se, "endurance_MPa": se * u, "endurance_Pa": se * u * 1e6, "life_cycles": n_part, "reliability": R, "unit": unit,
              "total_factor": total, "test_amplitude": amp, "test_amplitude_MPa": amp * u, "test_cycles": n_test, "test_survival": s_test, "test_source": test_src}
    if su is not None:
        design["ultimate_MPa"] = su * u
    out = {"action": "endurance", "design": design, "factors": rows, "k_e": ke_p, "z_R": z_p, "trust": trust, "low_trust": trust == "low",
           "ok": not warnings, "warnings": warnings, "notes": notes, "name": req.get("name", "design endurance")}
    for k, r in rows.items():
        out[f"k_{k}"] = r["value"]
    return out


def main():
    req = json.load(open("request.json"))["inputs"]
    action = req.get("action") or ("library" if "material" in req else None)
    try:
        if action == "list":
            out = act_list(req, load_library())
        elif action == "library":
            out = act_library(req, load_library())
        elif action == "record":
            out = act_record(req)
        elif action == "endurance":
            out = act_endurance(req)
        else:
            raise Fail(f"action {action!r} is not known", "action: library (with material), list, record or endurance")
        json.dump({"values": fin(out)}, open("result.json", "w"))
    except Fail as e:
        json.dump({"error": e.error, "hint": e.hint}, open("result.json", "w"))


main()

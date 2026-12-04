# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2"]
# ///
"""Bench instrument: a serial robot arm on a weighted base (yaw, then pitch joints, a roll wrist,
a gripper), sized by statics and rigid-body dynamics.

For each joint: the torque it needs in its worst pose (the arm straight out, level, payload at
the fingertips, plus the inertia torque at the given angular acceleration) against the torque its
drive gives (motor torque x usable fraction x gear ratio x efficiency, capped at the gearbox's
rating); the margin is their ratio. For each tube link: its weight, the cantilever sag and root
stress under what it carries. For the whole: reach, mass, the tip's sag, tip-over margin of the
base, joint speeds, the fingertip in the shown pose.

Motor, gearbox and material figures are inputs (assumptions to be replaced by datasheet values),
never readings. Files: parts.csv (bill of materials), joints.csv (torque budget),
shoulder_torque.csv (shoulder torque against shoulder angle), scene.glb (the arm in its pose,
metres, one mesh per part)."""
import csv
import json
import math
import os
import sys

import numpy as np

sys.path.insert(0, os.path.join(os.environ.get("BENCH_INSTRUMENT_DIR", os.path.dirname(__file__)), "..", "_lib"))
from bench_scene import Builder, Scene, box, cylinder  # noqa: E402


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    raise SystemExit(0)


req = json.load(open("request.json"))["inputs"]
G = float(req.get("g", 9.80665))
payload = float(req.get("payload_kg", 1.5))
alpha = math.radians(float(req.get("accel_deg_s2", 90.0)))
need_margin = float(req.get("required_margin", 2.0))
mat = req.get("material", {})
E = float(mat.get("E_Pa", 68.9e9))
rho = float(mat.get("density_kg_m3", 2700.0))
yield_ = float(mat.get("yield_Pa", 276e6))
base = req.get("base", {})
H = float(base.get("height_m", 0.30))
base_r = float(base.get("radius_m", 0.20))
base_m = float(base.get("mass_kg", 30.0))
links = req.get("links", [])
tool = req.get("tool", {})
joints = req.get("joints", [])
pose = [math.radians(float(a)) for a in req.get("pose_deg", [-35, 55, -80, -40, 0])]
payload_offset = float(req.get("payload_offset_m", 0.02))
if not links:
    fail("no links", "pass links: a list of {name, length_m, od_m, wall_m} (or mass_kg)")
pitch = [j for j in joints if j.get("axis") == "pitch"]
if len(pitch) != len(links):
    fail(f"{len(links)} links but {len(pitch)} pitch joints", "one pitch joint at the start of each link")
yaw = [j for j in joints if j.get("axis") == "yaw"]
roll = [j for j in joints if j.get("axis") == "roll"]
warnings = []

# --- Masses along the arm (distances from the shoulder, arm straight) -----------------------------
tool_len = float(tool.get("length_m", 0.0))
tool_m = float(tool.get("mass_kg", 0.0))


def drive_mass(j):
    return float(j.get("motor", {}).get("mass_kg", 0.0)) + float(j.get("gearbox", {}).get("mass_kg", 0.0))


link_info = []
s = 0.0
for i, L in enumerate(links):
    length = float(L["length_m"])
    if "mass_kg" in L:
        m = float(L["mass_kg"])
        od = float(L.get("od_m", 0.0))
        wall = float(L.get("wall_m", 0.0))
    else:
        od, wall = float(L["od_m"]), float(L["wall_m"])
        if not 0 < wall < od / 2:
            fail(f"link {L.get('name', i)}: wall must be between 0 and half the diameter")
        m = rho * math.pi / 4 * (od ** 2 - (od - 2 * wall) ** 2) * length
    I_area = math.pi / 64 * (od ** 4 - (od - 2 * wall) ** 4) if od > 0 else 0.0
    link_info.append({"name": L.get("name", f"link {i + 1}"), "start": s, "length": length, "mass": m, "od": od, "wall": wall, "I": I_area})
    s += length
tool_start = s
reach_arm = s + tool_len
tip = reach_arm  # the fingertips, where the payload is held

# Point masses (position from the shoulder, mass, label) and rods (start, length, mass).
points, rods = [], []
for i, li in enumerate(link_info):
    rods.append((li["start"], li["length"], li["mass"], li["name"]))
    if i > 0:
        # The drive of the pitch joint at this link's start rides on the arm.
        points.append((li["start"], drive_mass(pitch[i]), pitch[i]["name"] + " drive"))
for j in roll:
    points.append((tool_start, drive_mass(j), j["name"] + " drive"))
if tool_len > 0 or tool_m > 0:
    rods.append((tool_start, tool_len, tool_m, tool.get("name", "tool")))
points.append((tip, payload, "payload"))


def beyond(x0):
    """Static moment (kg m) and inertia (kg m^2) about a pitch axis at x0, of everything past it."""
    mom, inertia = 0.0, 0.0
    for x, m, _ in points:
        if x >= x0 - 1e-12 and m > 0:
            d = x - x0
            mom += m * d
            inertia += m * d * d
    for a, length, m, _ in rods:
        if a >= x0 - 1e-12 and m > 0:
            d0 = a - x0
            mom += m * (d0 + length / 2)
            inertia += m * (length ** 2 / 12 + (d0 + length / 2) ** 2)
    return mom, inertia


def available(j):
    mo, gb = j.get("motor", {}), j.get("gearbox", {})
    t = float(mo.get("torque_Nm", 0.0)) * float(mo.get("usable_fraction", 1.0)) * float(gb.get("ratio", 1.0)) * float(gb.get("efficiency", 1.0))
    cap = gb.get("rated_output_Nm")
    capped = cap is not None and t > float(cap)
    return (min(t, float(cap)) if capped else t), capped


def speed_deg_s(j):
    return float(j.get("motor", {}).get("speed_rpm", 0.0)) * 6.0 / float(j.get("gearbox", {}).get("ratio", 1.0))


budget = {}
rows = []
for i, j in enumerate(pitch):
    x0 = link_info[i]["start"]
    mom, inertia = beyond(x0)
    t_static = G * mom
    t_dyn = inertia * alpha
    req_t = t_static + t_dyn
    avail, capped = available(j)
    budget[j["key"]] = {"name": j["name"], "required_Nm": req_t, "static_Nm": t_static, "dynamic_Nm": t_dyn, "available_Nm": avail, "margin": avail / req_t if req_t > 0 else math.inf, "speed_deg_s": speed_deg_s(j), "limited_by": "gearbox rating" if capped else "motor"}
# Yaw: inertia about the vertical axis of everything on the turntable, arm straight out level.
for j in yaw:
    _, inertia = beyond(0.0)
    req_t = inertia * alpha
    avail, capped = available(j)
    budget[j["key"]] = {"name": j["name"], "required_Nm": req_t, "static_Nm": 0.0, "dynamic_Nm": req_t, "available_Nm": avail, "margin": avail / req_t if req_t > 0 else math.inf, "speed_deg_s": speed_deg_s(j), "limited_by": "gearbox rating" if capped else "motor"}
# Roll: the payload held off the roll axis, plus spinning the tool and payload.
for j in roll:
    r_tool = float(tool.get("radius_m", 0.04))
    t_static = G * payload * payload_offset
    t_dyn = (0.5 * tool_m * r_tool ** 2 + payload * payload_offset ** 2) * alpha
    req_t = t_static + t_dyn
    avail, capped = available(j)
    budget[j["key"]] = {"name": j["name"], "required_Nm": req_t, "static_Nm": t_static, "dynamic_Nm": t_dyn, "available_Nm": avail, "margin": avail / req_t if req_t > 0 else math.inf, "speed_deg_s": speed_deg_s(j), "limited_by": "gearbox rating" if capped else "motor"}
for k, b in budget.items():
    b["ok"] = b["margin"] >= need_margin
    if not b["ok"]:
        warnings.append(f"{b['name']}: torque margin {b['margin']:.2f} is below the required {need_margin:g} ({b['required_Nm']:.1f} N m needed, {b['available_Nm']:.1f} N m available)")

# --- Links: sag and stress, each a cantilever from its proximal joint ----------------------------
sag = {}
tip_sag = 0.0
for i, li in enumerate(link_info):
    if li["I"] <= 0:
        continue
    L = li["length"]
    # What the link carries at its end: everything past it, as one force and one moment.
    mom_end, _ = beyond(li["start"] + L)
    mass_end = sum(m for x, m, _ in points if x >= li["start"] + L - 1e-12) + sum(m for a, _, m, _ in rods if a >= li["start"] + L - 1e-12)
    P = G * mass_end
    # Loads further out act at their own distances: about this link's end they are the force P
    # and the couple below, beyond what P accounts for at the end itself.
    M_end = G * mom_end
    w = G * li["mass"] / L
    EI = E * li["I"]
    # Tip deflection and slope: end force P, end moment M_end (from loads further out), own weight w.
    d_P = P * L ** 3 / (3 * EI)
    d_M = M_end * L ** 2 / (2 * EI)
    d_w = w * L ** 4 / (8 * EI)
    slope = P * L ** 2 / (2 * EI) + M_end * L / EI + w * L ** 3 / (6 * EI)
    # Root moment: this link's own weight and everything beyond it.
    M_root = M_end + P * L + w * L ** 2 / 2
    sigma = M_root * (li["od"] / 2) / li["I"]
    downstream = reach_arm - (li["start"] + L)
    contribution = d_P + d_M + d_w + slope * downstream
    tip_sag += contribution
    key = li["name"].replace(" ", "_")
    sag[key] = {"tip_deflection_m": d_P + d_M + d_w, "end_slope_rad": slope, "root_moment_Nm": M_root, "root_stress_MPa": sigma / 1e6, "stress_margin": yield_ / sigma if sigma > 0 else math.inf,
                "end_force_N": P, "end_moment_Nm": M_end, "own_weight_N_per_m": w, "I_m4": li["I"], "point_load_deflection_m": d_P, "tip_sag_contribution_m": contribution}
    if sigma > 0 and yield_ / sigma < need_margin:
        warnings.append(f"{li['name']}: stress margin {yield_ / sigma:.2f} is below {need_margin:g}")

# --- Tip-over: the base's weight about its rim against the arm straight out ----------------------
# Overturning about the rim under the arm (base_r out from the axis); what sits on the axis (the
# base, the yaw drive, the shoulder drive) holds it down with the lever base_r.
mom_all, _ = beyond(0.0)
arm_mass = sum(m for _, m, _ in points) + sum(m for _, _, m, _ in rods)
overturn = G * (mom_all - arm_mass * base_r)
restoring = G * (base_m + sum(drive_mass(j) for j in yaw) + drive_mass(pitch[0])) * base_r
tip_margin = restoring / overturn if overturn > 0 else math.inf
if tip_margin < 1.5:
    warnings.append(f"base: tip-over margin {tip_margin:.2f} is below 1.5; add base mass or widen it")

# --- Forward kinematics of the shown pose (Y up; the arm's plane turned by the base yaw) ---------
psi = pose[0] if yaw else 0.0
fwd = np.array([math.cos(psi), 0.0, -math.sin(psi)])
up = np.array([0.0, 1.0, 0.0])
side = np.cross(fwd, up)  # pitch axes
pts = [np.array([0.0, H, 0.0])]
theta = 0.0
frames = []
for i, li in enumerate(link_info):
    theta += pose[1 + i] if 1 + i < len(pose) else 0.0
    d = math.cos(theta) * fwd + math.sin(theta) * up
    frames.append((pts[-1].copy(), d, theta))
    pts.append(pts[-1] + li["length"] * d)
tool_dir = frames[-1][1]
fingertip = pts[-1] + tool_len * tool_dir
roll_angle = pose[1 + len(link_info)] if 1 + len(link_info) < len(pose) else 0.0

# --- Mass budget and parts -----------------------------------------------------------------------
parts = []


def part(name, qty, what, spec, mass, note=""):
    parts.append({"part": name, "qty": qty, "what": what, "spec": spec, "mass_kg": round(mass, 4), "note": note})


part("base", 1, "weighted base", f"steel drum {2 * base_r * 1000:.0f} mm x {H * 1000:.0f} mm, filled", base_m, "ballast against tip-over")
for j in joints:
    mo, gb = j.get("motor", {}), j.get("gearbox", {})
    part(j["name"] + " motor", 1, mo.get("kind", "motor"), f"{mo.get('torque_Nm', 0)} N m, {mo.get('speed_rpm', 0)} rpm", float(mo.get("mass_kg", 0.0)), "assumed figures: replace with the datasheet")
    part(j["name"] + " gearbox", 1, gb.get("kind", "gearbox"), f"{gb.get('ratio', 1)}:1, {100 * float(gb.get('efficiency', 1)):.0f} %, rated {gb.get('rated_output_Nm', '-')} N m", float(gb.get("mass_kg", 0.0)), "assumed figures: replace with the datasheet")
for li in link_info:
    part(li["name"], 1, "tube", f"{mat.get('name', 'aluminium')} {li['od'] * 1000:.0f} x {li['wall'] * 1000:.1f} mm, {li['length'] * 1000:.0f} mm long", li["mass"])
part(tool.get("name", "gripper"), 1, "gripper", f"stroke {float(tool.get('stroke_m', 0)) * 1000:.0f} mm, grip {tool.get('grip_force_N', '-')} N", tool_m)
total_mass = sum(p["mass_kg"] * p["qty"] for p in parts)

os.makedirs("out", exist_ok=True)
with open("out/parts.csv", "w", newline="") as fh:
    w = csv.DictWriter(fh, fieldnames=["part", "qty", "what", "spec", "mass_kg", "note"])
    w.writeheader()
    w.writerows(parts)
with open("out/joints.csv", "w", newline="") as fh:
    w = csv.writer(fh)
    w.writerow(["joint", "required_Nm", "static_Nm", "dynamic_Nm", "available_Nm", "margin", "limited_by", "speed_deg_s", "ok"])
    for k, b in budget.items():
        w.writerow([b["name"], f"{b['required_Nm']:.4f}", f"{b['static_Nm']:.4f}", f"{b['dynamic_Nm']:.4f}", f"{b['available_Nm']:.4f}", f"{b['margin']:.4f}", b["limited_by"], f"{b['speed_deg_s']:.3f}", b["ok"]])
# Shoulder torque as the shoulder turns from level (0) to straight up (90), the rest straight.
shoulder_key = pitch[0]["key"]
mom0, _ = beyond(0.0)
with open("out/shoulder_torque.csv", "w", newline="") as fh:
    w = csv.writer(fh)
    w.writerow(["shoulder_deg", "static_Nm", "available_Nm"])
    for a in range(0, 91, 5):
        w.writerow([a, f"{G * mom0 * math.cos(math.radians(a)):.4f}", f"{budget[shoulder_key]['available_Nm']:.4f}"])

# --- The scene -----------------------------------------------------------------------------------
ALU = (196, 200, 206)
DARK = (46, 48, 52)
YELLOW = (238, 178, 34)
STEEL = (165, 168, 172)
scene = Scene("robot arm", "m")
edges = []


def frame_axes(d):
    """Unit axes for a part along d: (d, the in-plane normal, the pitch axis)."""
    n = np.cross(side, d)
    return np.array([d, n / np.linalg.norm(n), side])


def add_box(name, center, axes, half, color, finish):
    b = Builder()
    prim, e = box(center, axes, half, color)
    b.add(prim)
    b.into(scene, name, finish)
    edges.append(e)


def add_cyl(name, a, b_, r, color, finish, segments=40):
    b = Builder()
    b.add(cylinder(a, b_, r, color, segments, caps=True))
    b.into(scene, name, finish)


# Floor and base.
add_box("floor", [0, -0.01, 0], np.eye(3), [0.75, 0.01, 0.75], (214, 214, 210), None)
add_cyl("base", [0, 0, 0], [0, H * 0.82, 0], base_r, (58, 62, 70), (0.2, 0.55))
add_cyl("turntable", [0, H * 0.82, 0], [0, H * 0.9, 0], base_r * 0.92, YELLOW, (0.0, 0.4))
for j in yaw:
    add_cyl(j["name"] + " motor", [base_r * 0.55, H * 0.25, 0], [base_r * 0.55, H * 0.82, 0], 0.035, DARK, (0.6, 0.45))
# Shoulder pedestal and clevis.
sh = pts[0]
add_box("shoulder pedestal", sh - up * (H * 0.05), np.array([fwd, up, side]), [0.07, H * 0.06, 0.07], YELLOW, (0.0, 0.4))

for i, li in enumerate(link_info):
    a, d, _ = frames[i]
    b_ = a + li["length"] * d
    r = max(li["od"] / 2, 0.012)
    # Joint housing on the pitch axis, the drive outboard of it.
    hw = r * 1.35
    jname = pitch[i]["name"]
    add_cyl(jname + " housing", a - side * hw, a + side * hw, r * 1.25, YELLOW, (0.0, 0.4))
    mo = pitch[i].get("motor", {})
    frame = float(mo.get("frame_m", 0.057))
    body = float(mo.get("body_length_m", 0.08))
    gbl = float(pitch[i].get("gearbox", {}).get("length_m", 0.06))
    g0 = a + side * hw
    add_cyl(jname + " gearbox", g0, g0 + side * gbl, frame * 0.45, STEEL, (1.0, 0.32))
    add_box(jname + " motor", g0 + side * (gbl + body / 2), np.array([side, fwd, up]), [body / 2, frame / 2, frame / 2], DARK, (0.3, 0.5))
    add_cyl(li["name"], a + d * r * 1.1, b_, r, ALU, (1.0, 0.28))
# Roll wrist and gripper.
w0 = pts[-1]
ax = frame_axes(tool_dir)
for j in roll:
    mo = j.get("motor", {})
    frame = float(mo.get("frame_m", 0.042))
    add_box(j["name"] + " motor", w0 + tool_dir * frame * 0.6, ax, [frame * 0.6, frame / 2, frame / 2], DARK, (0.3, 0.5))
palm_len = tool_len * 0.35
c_roll, s_roll = math.cos(roll_angle), math.sin(roll_angle)
open_dir = c_roll * ax[2] + s_roll * ax[1]
palm_c = w0 + tool_dir * (tool_len * 0.15 + palm_len / 2)
tname = tool.get("name", "gripper")
add_box(f"{tname} palm", palm_c, np.array([tool_dir, np.cross(open_dir, tool_dir), open_dir]), [palm_len / 2, 0.022, 0.05], YELLOW, (0.0, 0.4))
stroke = float(tool.get("stroke_m", 0.08))
grip_w = min(stroke, float(req.get("payload_size_m", 0.06)))
f_len = tool_len - tool_len * 0.15 - palm_len
for sgn, nm in ((1, f"{tname} finger left"), (-1, f"{tname} finger right")):
    fc = w0 + tool_dir * (tool_len - f_len / 2) + open_dir * sgn * (grip_w / 2 + 0.008)
    add_box(nm, fc, np.array([tool_dir, np.cross(open_dir, tool_dir), open_dir]), [f_len / 2, 0.016, 0.007], DARK, (0.3, 0.5))
if payload > 0:
    size = grip_w
    add_box("payload", w0 + tool_dir * (tool_len - size * 0.55), np.array([tool_dir, np.cross(open_dir, tool_dir), open_dir]), [size / 2, size / 2, size / 2 - 0.001], (190, 70, 40), (0.0, 0.6))
scene.line_set("edges", np.concatenate(edges), (28, 30, 34))
open("out/scene.glb", "wb").write(scene.to_glb())

# --- Readings ------------------------------------------------------------------------------------
values = {
    "reach_m": reach_arm,
    "max_height_m": H + reach_arm,
    "payload_kg": payload,
    "total_mass_kg": total_mass,
    "moving_mass_kg": arm_mass - payload,
    "fingertip_m": [float(x) for x in fingertip],
    "tip_sag_m": tip_sag,
    "tipover_margin": tip_margin,
    "min_torque_margin": min((b["margin"] for b in budget.values() if math.isfinite(b["margin"])), default=None),
    "all_ok": all(b["ok"] for b in budget.values()) and tip_margin >= 1.5,
    "joints": budget,
    "links": sag,
    "parts": {p["part"].replace(" ", "_"): {"qty": p["qty"], "what": p["what"], "spec": p["spec"], "mass_kg": p["mass_kg"], **({"note": p["note"]} if p["note"] else {})} for p in parts},
    "scene": {"meshes": len(scene.meshes), "triangles": scene.triangles()},
    "warnings": warnings,
}
# Flat keys for chaining into other instruments (`@run:key`).
first = link_info[0]["name"].replace(" ", "_")
if first in sag:
    values["upper_arm_length_m"] = link_info[0]["length"]
    values["upper_arm_I_m4"] = sag[first]["I_m4"]
    values["upper_arm_end_force_N"] = sag[first]["end_force_N"]
    values["upper_arm_point_deflection_m"] = sag[first]["point_load_deflection_m"]
    values["E_Pa"] = E


def finite(v):
    """JSON has no infinity: an unloaded joint's or link's margin (nothing to carry) is null."""
    if isinstance(v, float) and not math.isfinite(v):
        return None
    if isinstance(v, dict):
        return {k: finite(x) for k, x in v.items()}
    if isinstance(v, list):
        return [finite(x) for x in v]
    return v


json.dump({"values": finite(values)}, open("result.json", "w"), allow_nan=False)

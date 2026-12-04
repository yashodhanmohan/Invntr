# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "matplotlib==3.10.0"]
# ///
"""Bench instrument: an electrical circuit, simulated by ngspice (release 47, built by install.sh).

The circuit comes as a small JSON netlist (named nodes, named parts); this program writes the SPICE
deck, runs ngspice in batch mode, reads its binary raw file and computes the measures itself from
the simulator's own time points (trapezoidal integrals, time-weighted means). The simulator does
the physics; nothing here solves the circuit.

Netlist ("circuit"):
  {"ground": "0", "parts": [part, ...]}   node "0" (also "gnd", or the stated ground) is ground.
  part, every one with a "name" (letters, digits, _; unique, case-insensitive as in SPICE):
    {"type": "resistor"|"capacitor"|"inductor", "between": [n1, n2], "value": ohm|F|H, "ic"?: V|A}
    {"type": "diode", "anode": n, "cathode": n, "part"?: library name, "model"?: {SPICE diode
       parameters IS N RS CJO VJ M FC TT BV IBV EG XTI ISR NR ...}, "leak_ohm"?: a resistor across
       the diode (reverse leakage that grows with voltage), "source"?: where the figures come from}
    {"type": "switch", "between": [n1, n2], "closed": [[t_on, t_off], ...] or "wave": a wave
       (closed while > 0.5), "r_on"?: 0.001 ohm, "r_off"?: 1e12 ohm}
    {"type": "voltage_source", "plus": n, "minus": n, "wave": wave, "ac"?: magnitude}
    {"type": "current_source", "from": n, "to": n, "wave": wave, "ac"?: magnitude}
       (the current leaves the source at "to": it pushes current into node "to")
    {"type": "spice", "lines": ["raw SPICE lines"]}   the escape hatch: written verbatim
  wave: {"dc": x} | {"sine": {"amplitude", "frequency_Hz", "offset"?, "phase_deg"?, "delay_s"?}}
      | {"pulse": {"low", "high", "delay_s"?, "rise_s"?, "fall_s"?, "width_s", "period_s"?}}
      | {"pwl": [[t, x], ...], "repeat"?: false} | {"csv": {"time": column, "value": column,
         "scale"?: 1, "time_from_zero"?: true, "repeat"?: false}} (the file is input `wave_file`)
  Any number may instead be a string: the name of an entry of `params`, or an arithmetic
  expression over them ("2 * Vs", "1 / (2 * pi * f * C)").

Currents: every two-terminal part gets a 0 V sense source in series at its first terminal
(between[0], anode, plus, from), so i(part) is the current into that terminal through the part,
and p(part) = (v(first) - v(second)) i(part) is the power the part absorbs (a source delivering
power has p < 0).

Measures: [{"name", "of": "v(node)" | "v(a,b)" | "i(part)" | "p(part)", "stat": ..., ...}]
  transient: mean, rms, max, min, peak (largest |x|), peak_to_peak, final, initial, at (time_s),
    time_to (level, direction rise|fall|either, after_s), integral (energy for p(): J);
    a window "from_s"/"to_s", or "last_s" (the last seconds of the run) limits every stat.
  ac (magnitude of the phasor): peak, peak_frequency, bandwidth (-3 dB around the peak), q
    (peak frequency / bandwidth), at (frequency_Hz), phase_at (frequency_Hz, degrees).
  op: value.
Energy balance (transient, on unless energy_balance=false): the energy the sources deliver
against what the resistors, diodes and switches dissipate plus the change in what the
capacitors (C v^2 / 2) and inductors (L i^2 / 2) store, from their end states.
"""
import ast
import csv
import json
import math
import os
import re
import subprocess
import sys

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
NGSPICE = os.path.join(HERE, "bin", "ngspice")

# Named parts. Every entry says where its figures come from.
DIODES = {
    "ideal": {
        "model": {"IS": 1e-12, "N": 0.05},
        "source": "not a real part: an exponential diode with emission coefficient 0.05 (forward drop about 0.01 V at 1 uA, 0.03 V at 0.1 A; 1 pA reverse current)",
    },
    "BAS70": {
        "model": {"IS": 3.22e-9, "N": 1.018, "BV": 77, "IBV": 10e-6, "RS": 20.89, "CJO": 1.655e-12, "VJ": 0.349,
                  "M": 0.3583, "FC": 0.5, "TT": 0, "EG": 0.69, "XTI": 2},
        "leak_ohm": 1.409e9,
        "source": "70 V small-signal Schottky diode; model card and its 1.409 Gohm reverse-mode resistor as shipped in ngspice-47 examples/tclspice/tcl-testbench3/FB14.cir (bas70.mod), Modified BSD tree, believed to come from the part maker's model",
    },
}

UNITS = {"v": "V", "i": "A", "p": "W"}


class InputError(Exception):
    def __init__(self, error, hint=None):
        super().__init__(error)
        self.error, self.hint = error, hint


def fail(error, hint=None):
    json.dump({"error": error, "hint": hint}, open("result.json", "w"))
    sys.exit(0)


def clean(x):
    if isinstance(x, float):
        return x if math.isfinite(x) else None
    if isinstance(x, (np.floating, np.integer)):
        return clean(x.item())
    if isinstance(x, dict):
        return {k: clean(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [clean(v) for v in x]
    return x


# ---------------------------------------------------------------- numbers and expressions

SAFE_FUNCS = {k: getattr(math, k) for k in ("sqrt", "exp", "log", "log10", "sin", "cos", "tan", "pi", "e", "atan", "asin", "acos")}


def evaluate(x, params, where):
    if isinstance(x, bool):
        raise InputError(f"{where}: {x!r} is not a number")
    if isinstance(x, (int, float)):
        if not math.isfinite(x):
            raise InputError(f"{where}: {x} is not finite")
        return float(x)
    if isinstance(x, str):
        env = dict(SAFE_FUNCS)
        env.update(params)
        try:
            tree = ast.parse(x, mode="eval")
        except SyntaxError:
            raise InputError(f"{where}: {x!r} is neither a number nor an expression", "write a number (1e-6, not 1u) or an expression over params")
        for node in ast.walk(tree):
            if isinstance(node, ast.Name) and node.id not in env:
                raise InputError(f"{where}: {x!r} names {node.id!r}, which is not in params", f"params holds: {sorted(params)}")
            if not isinstance(node, (ast.Expression, ast.BinOp, ast.UnaryOp, ast.Constant, ast.Name, ast.Load, ast.Call,
                                     ast.Add, ast.Sub, ast.Mult, ast.Div, ast.Pow, ast.USub, ast.UAdd, ast.Mod)):
                raise InputError(f"{where}: {x!r} uses something other than arithmetic")
        try:
            v = float(eval(compile(tree, "<expr>", "eval"), {"__builtins__": {}}, env))
        except Exception as e:  # noqa: BLE001
            raise InputError(f"{where}: {x!r} could not be worked out ({e})")
        if not math.isfinite(v):
            raise InputError(f"{where}: {x!r} is not finite")
        return v
    raise InputError(f"{where}: {x!r} is not a number")


def num(v):
    """A float as SPICE reads it: plain exponent form, never a scale suffix (M is milli in SPICE)."""
    return repr(float(v)) if v != 0 else "0"


NAME_RE = re.compile(r"^[A-Za-z0-9_]+$")


# ---------------------------------------------------------------- the deck

class Deck:
    def __init__(self, circuit, params, wave_file):
        self.params = params
        self.wave_file = wave_file
        self.ground = str(circuit.get("ground", "0"))
        self.lines, self.models = [], []
        self.parts = {}  # name.lower() -> info
        self.nodes = {}  # spice name -> user name
        self.raw_spice = False
        parts = circuit.get("parts")
        if not isinstance(parts, list) or not parts:
            raise InputError("circuit.parts must be a non-empty list of parts", "e.g. {\"parts\": [{\"name\": \"R1\", \"type\": \"resistor\", \"between\": [\"in\", \"out\"], \"value\": 1000}]}")
        for i, p in enumerate(parts):
            if not isinstance(p, dict):
                raise InputError(f"circuit.parts.{i} is not an object")
            self.add(p, i)
        if len([n for n in self.nodes if n != "0"]) == 0:
            raise InputError("the circuit has no node besides ground")

    def node(self, n, where):
        if n is None or isinstance(n, (dict, list, bool)):
            raise InputError(f"{where}: a node name is missing or not a name (got {n!r})", "nodes are strings such as \"in\", \"out\" or \"0\" for ground")
        n = str(n)
        if n in ("0", "gnd", "GND", self.ground):
            return "0"
        if not NAME_RE.match(n):
            raise InputError(f"{where}: node name {n!r} may hold only letters, digits and _")
        s = n.lower()
        if s in self.nodes and self.nodes[s] != n:
            raise InputError(f"{where}: nodes {self.nodes[s]!r} and {n!r} differ only in case; SPICE takes them as one", "rename one of them")
        if s.startswith("s__"):
            raise InputError(f"{where}: node names starting s__ are kept for sense nodes")
        self.nodes[s] = n
        return s

    def lookup(self, n, where):
        """A node of the circuit by its user name (never adds one)."""
        n = str(n)
        if n in ("0", "gnd", "GND", self.ground):
            return "0"
        s = n.lower()
        if s not in self.nodes:
            raise InputError(f"{where}: node {n!r} is not in the circuit", f"nodes: {sorted(self.nodes.values())}")
        return s

    def val(self, x, where):
        return evaluate(x, self.params, where)

    def wave(self, w, where, kind):
        if not isinstance(w, dict) or len([k for k in w if k in ("dc", "sine", "pulse", "pwl", "csv")]) != 1:
            raise InputError(f"{where}: give exactly one of dc, sine, pulse, pwl, csv", "e.g. {\"sine\": {\"amplitude\": 1, \"frequency_Hz\": 50}}")
        if "dc" in w:
            v = self.val(w["dc"], where + ".dc")
            return f"DC {num(v)}", {"kind": "dc", "value": v}
        if "sine" in w:
            s = w["sine"]
            a = self.val(s.get("amplitude"), where + ".sine.amplitude")
            f = self.val(s.get("frequency_Hz"), where + ".sine.frequency_Hz")
            if f <= 0:
                raise InputError(f"{where}.sine.frequency_Hz must be > 0")
            o = self.val(s.get("offset", 0), where + ".sine.offset")
            d = self.val(s.get("delay_s", 0), where + ".sine.delay_s")
            ph = self.val(s.get("phase_deg", 0), where + ".sine.phase_deg")
            return f"SIN({num(o)} {num(a)} {num(f)} {num(d)} 0 {num(ph)})", {"kind": "sine", "frequency_Hz": f, "amplitude": a}
        if "pulse" in w:
            s = w["pulse"]
            lo = self.val(s.get("low", 0), where + ".pulse.low")
            hi = self.val(s.get("high"), where + ".pulse.high")
            d = self.val(s.get("delay_s", 0), where + ".pulse.delay_s")
            pw = self.val(s.get("width_s"), where + ".pulse.width_s")
            per = self.val(s.get("period_s", 1e30), where + ".pulse.period_s")
            edge = min(pw, per) * 1e-3
            tr = self.val(s.get("rise_s", edge), where + ".pulse.rise_s")
            tf = self.val(s.get("fall_s", edge), where + ".pulse.fall_s")
            if tr <= 0 or tf <= 0 or pw <= 0:
                raise InputError(f"{where}.pulse: width_s, rise_s, fall_s must be > 0")
            return f"PULSE({num(lo)} {num(hi)} {num(d)} {num(tr)} {num(tf)} {num(pw)} {num(per)})", {"kind": "pulse"}
        if "pwl" in w or "csv" in w:
            if "pwl" in w:
                pts = w["pwl"]
                if not isinstance(pts, list) or len(pts) < 2:
                    raise InputError(f"{where}.pwl needs at least two [t, x] points")
                pts = [(self.val(t, f"{where}.pwl.{i}.0"), self.val(x, f"{where}.pwl.{i}.1")) for i, (t, x) in enumerate(pts)]
                repeat = bool(w.get("repeat", False))
            else:
                c = w["csv"]
                if not self.wave_file:
                    raise InputError(f"{where}.csv: no file given", "give the CSV as input wave_file (a path or @rNNNN/name.csv)")
                pts = read_csv_wave(self.wave_file, c, where)
                repeat = bool(c.get("repeat", False))
            ts = [t for t, _ in pts]
            if any(b <= a for a, b in zip(ts, ts[1:])):
                raise InputError(f"{where}: the times must rise strictly")
            body = " ".join(f"{num(t)} {num(x)}" for t, x in pts)
            return f"PWL({body})" + (" r=0" if repeat else ""), {"kind": "pwl", "points": len(pts), "end_s": ts[-1]}
        raise AssertionError

    def sense(self, name, n1):
        """A 0 V source in series at the first terminal: returns the node the part connects to."""
        s = f"s__{name}"
        self.lines.append(f"V_s__{name} {n1} {s} DC 0")
        return s

    def add(self, p, i):
        where = f"circuit.parts.{i}"
        typ = p.get("type")
        if typ == "spice":
            lines = p.get("lines")
            if isinstance(lines, str):
                lines = [lines]
            if not isinstance(lines, list) or not all(isinstance(x, str) for x in lines):
                raise InputError(f"{where}.lines must be a list of SPICE lines")
            for x in lines:
                if x.strip().lower().startswith((".control", ".end", ".tran", ".ac", ".op")):
                    raise InputError(f"{where}: raw SPICE line {x!r} sets an analysis or ends the deck", "set the analysis with input analysis; raw lines are for parts and models")
            self.lines += ["* raw SPICE from " + where] + lines
            self.raw_spice = True
            return
        name = p.get("name")
        if not isinstance(name, str) or not NAME_RE.match(name):
            raise InputError(f"{where}.name must be letters, digits and _ (got {name!r})")
        key = name.lower()
        if key in self.parts:
            raise InputError(f"{where}: two parts are named {name!r} (names are case-insensitive, as in SPICE)")
        where = f"part {name}"
        info = {"name": name, "type": typ}
        if typ in ("resistor", "capacitor", "inductor", "switch"):
            b = p.get("between")
            if not isinstance(b, list) or len(b) != 2:
                raise InputError(f"{where}.between must be two nodes")
            n1, n2 = self.node(b[0], where), self.node(b[1], where)
        elif typ == "diode":
            n1, n2 = self.node(p.get("anode"), where + ".anode"), self.node(p.get("cathode"), where + ".cathode")
        elif typ == "voltage_source":
            n1, n2 = self.node(p.get("plus"), where + ".plus"), self.node(p.get("minus"), where + ".minus")
        elif typ == "current_source":
            n1, n2 = self.node(p.get("from"), where + ".from"), self.node(p.get("to"), where + ".to")
        else:
            raise InputError(f"{where}.type {typ!r} is not one of resistor, capacitor, inductor, diode, switch, voltage_source, current_source, spice")
        if n1 == n2:
            raise InputError(f"{where}: both terminals on the same node ({self.nodes.get(n1, n1)!r})", "a part must join two different nodes")
        info.update(n1=n1, n2=n2)
        s = self.sense(key, n1)
        if typ in ("resistor", "capacitor", "inductor"):
            v = self.val(p.get("value"), where + ".value")
            if v <= 0:
                raise InputError(f"{where}.value must be > 0 (got {v})", "ohm, farad or henry, as a plain number: 1e-6 for 1 uF")
            letter = {"resistor": "R", "capacitor": "C", "inductor": "L"}[typ]
            line = f"{letter}_{key} {s} {n2} {num(v)}"
            if "ic" in p and typ != "resistor":
                ic = self.val(p["ic"], where + ".ic")
                line += f" IC={num(ic)}"
                info["ic"] = ic
            self.lines.append(line)
            info["value"] = v
        elif typ == "diode":
            if "part" in p:
                lib = DIODES.get(p["part"])
                if lib is None:
                    raise InputError(f"{where}.part {p['part']!r} is not in the library", f"library: {sorted(DIODES)}; or give model: {{IS, N, RS, ...}} with a source")
                model = dict(lib["model"])
                leak = lib.get("leak_ohm")
                info["source"] = lib["source"]
                info["part"] = p["part"]
            else:
                model, leak = {}, None
            if "model" in p:
                if not isinstance(p["model"], dict):
                    raise InputError(f"{where}.model must be an object of SPICE diode parameters")
                model.update(p["model"])
                info["source"] = p.get("source", info.get("source", "not stated"))
            if "part" not in p and "model" not in p:
                raise InputError(f"{where}: name a part ({sorted(DIODES)}) or give a model {{IS, N, RS, ...}}")
            if "leak_ohm" in p:
                leak = p["leak_ohm"]
            allowed = {"IS", "N", "RS", "CJO", "CJ0", "VJ", "M", "FC", "TT", "BV", "IBV", "EG", "XTI", "ISR", "NR", "IKF", "KF", "AF", "TNOM", "NBV", "IBVL", "NBVL"}
            mtext = []
            for k, x in model.items():
                if k.upper() not in allowed:
                    raise InputError(f"{where}.model: {k!r} is not a diode parameter here", f"allowed: {sorted(allowed)}")
                mtext.append(f"{k.upper()}={num(self.val(x, f'{where}.model.{k}'))}")
            self.models.append(f".model DM_{key} D({' '.join(mtext)})")
            self.lines.append(f"D_{key} {s} {n2} DM_{key}")
            if leak is not None:
                leak = self.val(leak, where + ".leak_ohm")
                self.lines.append(f"R_leak__{key} {s} {n2} {num(leak)}")
            info["model"] = {k.upper(): self.val(x, where) for k, x in model.items()}
            info["leak_ohm"] = leak
        elif typ == "switch":
            ron = self.val(p.get("r_on", 1e-3), where + ".r_on")
            roff = self.val(p.get("r_off", 1e12), where + ".r_off")
            if "closed" in p:
                spans = p["closed"]
                if not isinstance(spans, list) or not spans:
                    raise InputError(f"{where}.closed must be a list of [t_on, t_off]")
                pts, edge = [(0.0, 0.0)], None
                spans = [(self.val(a, where + ".closed"), self.val(b, where + ".closed")) for a, b in spans]
                width = min(b - a for a, b in spans)
                if width <= 0:
                    raise InputError(f"{where}.closed: every span needs t_off > t_on")
                edge = 1e-6 * (min(width, spans[0][0]) if spans[0][0] > 0 else width)
                for a, b in spans:
                    if a <= pts[-1][0] and a > 0:
                        raise InputError(f"{where}.closed: spans must be in order and apart")
                    if a == 0:
                        pts = [(0.0, 1.0)]
                    else:
                        pts += [(a, 0.0), (a + edge, 1.0)]
                    pts += [(b, 1.0), (b + edge, 0.0)]
                ctrl = "PWL(" + " ".join(f"{num(t)} {num(x)}" for t, x in pts) + ")"
            elif "wave" in p:
                ctrl, _ = self.wave(p["wave"], where + ".wave", "v")
            else:
                raise InputError(f"{where}: give closed: [[t_on, t_off], ...] or a control wave")
            c = f"c__{key}"
            self.lines.append(f"V_c__{key} {c} 0 {ctrl}")
            self.models.append(f".model SM_{key} SW(VT=0.5 VH=0 RON={num(ron)} ROFF={num(roff)})")
            self.lines.append(f"S_{key} {s} {n2} {c} 0 SM_{key}")
            info.update(r_on=ron, r_off=roff)
        else:  # sources
            spec, wi = self.wave(p.get("wave", {"dc": 0}), where + ".wave", "v" if typ == "voltage_source" else "i")
            ac = f" AC {num(self.val(p['ac'], where + '.ac'))}" if "ac" in p else ""
            letter = "V" if typ == "voltage_source" else "I"
            self.lines.append(f"{letter}_{key} {s} {n2} {spec}{ac}")
            info["wave"] = wi
        self.parts[key] = info

    def text(self, analysis, options, saves, raw_path):
        out = ["* Bench circuit instrument deck"]
        out += self.lines + self.models
        opt = [f"{k}={num(v)}" for k, v in options.items() if k != "method"]
        if options.get("method"):
            opt.append(f"method={options['method']}")
        if opt:
            out.append(".options " + " ".join(opt))
        out.append(".control")
        out.append("set filetype=binary")
        if saves is not None:
            out.append("save " + " ".join(saves))
        out.append(analysis)
        out.append(f"write {raw_path}")
        out.append("quit")
        out.append(".endc")
        out.append(".end")
        return "\n".join(out) + "\n"


def read_csv_wave(path, c, where):
    try:
        rows = list(csv.DictReader(open(path, newline="")))
    except OSError as e:
        raise InputError(f"{where}.csv: cannot read the file ({e})")
    if not rows:
        raise InputError(f"{where}.csv: the file has no rows")
    tc, vc = c.get("time"), c.get("value")
    for col in (tc, vc):
        if col not in rows[0]:
            raise InputError(f"{where}.csv: no column {col!r}", f"columns: {list(rows[0])}")
    scale = float(c.get("scale", 1.0))
    pts = []
    for r in rows:
        try:
            pts.append((float(r[tc]), float(r[vc]) * scale))
        except ValueError:
            raise InputError(f"{where}.csv: a row is not numbers: {r}")
    if c.get("time_from_zero", True):
        t0 = pts[0][0]
        pts = [(t - t0, x) for t, x in pts]
    return pts


# ---------------------------------------------------------------- ngspice raw file

def read_raw(path):
    """ngspice binary raw file (one plot): {name: array}, flags."""
    data = open(path, "rb").read()
    pos = data.index(b"Binary:\n")
    head = data[:pos].decode("latin-1").splitlines()
    nvars = npts = None
    names, flags = [], "real"
    in_vars = False
    for ln in head:
        if ln.startswith("No. Variables:"):
            nvars = int(ln.split(":")[1])
        elif ln.startswith("No. Points:"):
            npts = int(ln.split(":")[1])
        elif ln.startswith("Flags:"):
            flags = ln.split(":")[1].strip()
        elif ln.startswith("Variables:"):
            in_vars = True
        elif in_vars and ln.strip():
            parts = ln.split()
            names.append(parts[1])
    body = data[pos + len(b"Binary:\n"):]
    if "complex" in flags:
        arr = np.frombuffer(body, dtype=np.float64, count=npts * nvars * 2).reshape(npts, nvars, 2)
        arr = arr[..., 0] + 1j * arr[..., 1]
    else:
        arr = np.frombuffer(body, dtype=np.float64, count=npts * nvars).reshape(npts, nvars)
    return {n.lower(): arr[:, k] for k, n in enumerate(names)}, flags


def vec(raw, deck, q, where):
    """A quantity: v(node), v(a,b), i(part), p(part) -> (array, unit)."""
    m = re.match(r"^\s*([vipVIP])\(\s*([A-Za-z0-9_]+)\s*(?:,\s*([A-Za-z0-9_]+)\s*)?\)\s*$", q or "")
    if not m:
        raise InputError(f"{where}: {q!r} is not v(node), v(a,b), i(part) or p(part)")
    k, a, b = m.group(1).lower(), m.group(2), m.group(3)

    def volt(n):
        s = deck.lookup(n, where)
        if s == "0":
            return 0.0
        x = raw.get(f"v({s})", raw.get(s))
        if x is None:
            raise InputError(f"{where}: node {n!r} is not in the circuit", f"nodes: {sorted(deck.nodes.values())}")
        return x

    if k == "v":
        return (volt(a) - (volt(b) if b else 0.0)), "V"
    if b:
        raise InputError(f"{where}: {q!r}: i() and p() take one part name")
    key = a.lower()
    if key not in deck.parts:
        raise InputError(f"{where}: no part named {a!r}", f"parts: {[p['name'] for p in deck.parts.values()]}")
    i = raw.get(f"i(v_s__{key})", raw.get(f"v_s__{key}#branch"))
    if i is None:
        raise InputError(f"{where}: the current of {a!r} was not saved")
    if k == "i":
        return i, "A"
    info = deck.parts[key]
    v = volt_s(raw, info["n1"]) - volt_s(raw, info["n2"])
    return v * i, "W"


def volt_s(raw, s):
    return 0.0 if s == "0" else raw[f"v({s})"] if f"v({s})" in raw else raw[s]


# ---------------------------------------------------------------- statistics

def trapz(y, t):
    return float(np.sum(0.5 * (y[1:] + y[:-1]) * np.diff(t)))


def interp_at(t, y, at):
    return float(np.interp(at, t, y))


def window(t, y, lo, hi):
    """The samples in [lo, hi], with the end points interpolated in."""
    lo, hi = max(lo, t[0]), min(hi, t[-1])
    if hi <= lo:
        return None, None
    k = (t > lo) & (t < hi)
    tw = np.concatenate([[lo], t[k], [hi]])
    yw = np.concatenate([[interp_at(t, y, lo)], y[k], [interp_at(t, y, hi)]])
    return tw, yw


def tran_stat(t, y, m, where):
    stat = m.get("stat")
    end = float(t[-1])
    lo = float(m.get("from_s", t[0]))
    hi = float(m.get("to_s", end))
    if "last_s" in m:
        lo = end - float(m["last_s"])
    if stat == "at":
        if "time_s" not in m:
            raise InputError(f"{where}: stat at needs time_s")
        return interp_at(t, y, float(m["time_s"])), None
    if stat == "time_to":
        if "level" not in m:
            raise InputError(f"{where}: stat time_to needs level")
        level = float(m["level"])
        d = m.get("direction", "either")
        after = float(m.get("after_s", lo))
        k0 = np.searchsorted(t, after)
        tt, yy = t[k0:], y[k0:] - level
        if len(tt) < 2:
            return None, "the run ends before after_s"
        s0, s1 = yy[:-1], yy[1:]
        if d == "rise":
            hit = np.nonzero((s0 < 0) & (s1 >= 0))[0]
        elif d == "fall":
            hit = np.nonzero((s0 > 0) & (s1 <= 0))[0]
        else:
            hit = np.nonzero(((s0 < 0) & (s1 >= 0)) | ((s0 > 0) & (s1 <= 0)))[0]
        if not len(hit):
            return None, f"{m['name']}: the level {level:g} is never reached ({d}) by {end:g} s"
        j = hit[0]
        return float(tt[j] + (tt[j + 1] - tt[j]) * (0 - yy[j]) / (yy[j + 1] - yy[j])), None
    tw, yw = window(t, y, lo, hi)
    if tw is None:
        raise InputError(f"{where}: the window {lo:g} to {hi:g} s holds no time")
    span = tw[-1] - tw[0]
    if stat == "mean":
        return trapz(yw, tw) / span, None
    if stat == "rms":
        return math.sqrt(max(trapz(yw * yw, tw) / span, 0.0)), None
    if stat == "integral":
        return trapz(yw, tw), None
    if stat == "max":
        return float(np.max(yw)), None
    if stat == "min":
        return float(np.min(yw)), None
    if stat == "peak":
        return float(np.max(np.abs(yw))), None
    if stat == "peak_to_peak":
        return float(np.max(yw) - np.min(yw)), None
    if stat == "final":
        return float(yw[-1]), None
    if stat == "change":
        return float(yw[-1] - yw[0]), None
    if stat == "initial":
        return float(yw[0]), None
    raise InputError(f"{where}: stat {stat!r} is not one of mean, rms, max, min, peak, peak_to_peak, final, initial, change, at, time_to, integral (transient)")


def ac_stat(f, z, m, where):
    stat = m.get("stat")
    mag = np.abs(z)
    if stat == "at":
        return float(np.exp(np.interp(math.log(float(m["frequency_Hz"])), np.log(f), np.log(mag)))), None
    if stat == "phase_at":
        ph = np.degrees(np.unwrap(np.angle(z)))
        return float(np.interp(math.log(float(m["frequency_Hz"])), np.log(f), ph)), None
    k = int(np.argmax(mag))
    # The peak: a parabola through three points in (log f, log |z|).
    if 0 < k < len(f) - 1:
        x, y = np.log(f[k - 1:k + 2]), np.log(mag[k - 1:k + 2])
        a, b, c = np.polyfit(x - x[1], y, 2)
        xp = -b / (2 * a) if a < 0 else 0.0
        fpk, mpk = float(f[k] * math.exp(xp)), float(math.exp(a * xp * xp + b * xp + c))
    else:
        fpk, mpk = float(f[k]), float(mag[k])
    if stat == "peak":
        return mpk, None
    if stat == "peak_frequency":
        return fpk, None
    if stat in ("bandwidth", "q"):
        lvl = mpk / math.sqrt(2)
        lo = hi = None
        for j in range(k, 0, -1):
            if mag[j - 1] < lvl <= mag[j]:
                lo = float(np.exp(np.interp(lvl, [mag[j - 1], mag[j]], np.log([f[j - 1], f[j]]))))
                break
        for j in range(k, len(f) - 1):
            if mag[j + 1] < lvl <= mag[j]:
                hi = float(np.exp(np.interp(lvl, [mag[j + 1], mag[j]], np.log([f[j + 1], f[j]]))))
                break
        if lo is None or hi is None:
            return None, f"{m['name']}: the -3 dB points are not both inside the sweep"
        return (hi - lo, None) if stat == "bandwidth" else (fpk / (hi - lo), None)
    raise InputError(f"{where}: stat {stat!r} is not one of peak, peak_frequency, bandwidth, q, at, phase_at (ac)")


def stat_unit(stat, base, kind):
    if stat in ("time_to",):
        return "s"
    if stat in ("peak_frequency", "bandwidth"):
        return "Hz"
    if stat == "q":
        return ""
    if stat == "phase_at":
        return "deg"
    if stat == "integral":
        return {"W": "J", "A": "C", "V": "V s"}[base]
    return base


# ---------------------------------------------------------------- the run

def main():
    req = json.load(open("request.json"))
    inp = req.get("inputs", {})
    # Params in dependency order (the kernel does not keep the order of an object's keys).
    params, todo = {}, dict(inp.get("params") or {})
    for k in todo:
        if not NAME_RE.match(k) or k in SAFE_FUNCS:
            raise InputError(f"params: {k!r} must be letters, digits and _, and not a function name")
    while todo:
        done = []
        for k, v in todo.items():
            try:
                names = {n.id for n in ast.walk(ast.parse(v, mode="eval")) if isinstance(n, ast.Name)} if isinstance(v, str) else set()
            except SyntaxError:
                names = set()  # evaluate() names the fault
            names -= set(SAFE_FUNCS) | set(params)
            if not names:
                params[k] = evaluate(v, params, f"params.{k}")
                done.append(k)
        if not done:
            k = sorted(todo)[0]
            evaluate(todo[k], params, f"params.{k}")  # raises with the missing name
            raise InputError(f"params: {sorted(todo)} refer to each other in a circle")
        for k in done:
            del todo[k]
    circuit = inp.get("circuit")
    if inp.get("circuit_file"):
        try:
            circuit = json.load(open(inp["circuit_file"]))
        except (OSError, json.JSONDecodeError) as e:
            raise InputError(f"circuit_file: not a JSON netlist ({e})")
    if not isinstance(circuit, dict):
        raise InputError("give the circuit as input circuit (an object) or circuit_file", "see the manifest's description of circuit; e.g. {\"parts\": [{\"name\": \"V1\", \"type\": \"voltage_source\", \"plus\": \"in\", \"minus\": \"0\", \"wave\": {\"dc\": 1}}, {\"name\": \"R1\", \"type\": \"resistor\", \"between\": [\"in\", \"0\"], \"value\": 1000}]}")
    deck = Deck(circuit, params, inp.get("wave_file"))

    an = inp.get("analysis") or {"type": "op"}
    typ = an.get("type")
    uic = False
    if typ == "op":
        analysis = "op"
    elif typ == "tran":
        dur = evaluate(an.get("duration_s"), params, "analysis.duration_s")
        step = evaluate(an.get("step_s", dur / 1000), params, "analysis.step_s")
        if dur <= 0 or step <= 0 or step > dur:
            raise InputError("analysis: need 0 < step_s <= duration_s", "step_s is the largest step the simulator may take (and the print step)")
        maxstep = evaluate(an.get("max_step_s", step), params, "analysis.max_step_s")
        start = an.get("start", "auto")
        has_ic = any("ic" in p for p in deck.parts.values())
        if start not in ("auto", "op", "zero"):
            raise InputError("analysis.start must be auto, op or zero", "zero: every capacitor and inductor starts empty unless it has ic (SPICE uic); op: start from the operating point")
        uic = start == "zero" or (start == "auto" and has_ic)
        if start == "op" and has_ic:
            raise InputError("analysis.start op ignores the parts' ic", "use start zero (or auto) when parts have ic")
        tsave = evaluate(an.get("save_from_s", 0), params, "analysis.save_from_s")
        analysis = f"tran {num(step)} {num(dur)} {num(tsave)} {num(maxstep)}" + (" uic" if uic else "")
    elif typ == "ac":
        f1 = evaluate(an.get("from_Hz"), params, "analysis.from_Hz")
        f2 = evaluate(an.get("to_Hz"), params, "analysis.to_Hz")
        ppd = int(an.get("points_per_decade", 100))
        if not (0 < f1 < f2) or ppd < 1:
            raise InputError("analysis: need 0 < from_Hz < to_Hz and points_per_decade >= 1")
        if not any("ac" in str(p.get("type")) or True for p in deck.parts.values()):
            pass
        analysis = f"ac dec {ppd} {num(f1)} {num(f2)}"
    else:
        raise InputError("analysis.type must be op, tran or ac", "e.g. {\"type\": \"tran\", \"duration_s\": 0.01, \"step_s\": 1e-6}")

    opts = dict(inp.get("options") or {})
    options = {}
    for k in ("reltol", "abstol", "vntol", "gmin", "temp", "chgtol", "itl4"):
        if k in opts:
            options[k] = evaluate(opts[k], params, f"options.{k}")
    if "temperature_C" in inp:
        options["temp"] = evaluate(inp["temperature_C"], params, "temperature_C")
        options["tnom"] = 27.0 if "tnom" not in opts else evaluate(opts["tnom"], params, "options.tnom")
    if "temp" in options and abs(options["temp"] - 27.0) > 1e-9:
        ideal = [p["name"] for p in deck.parts.values() if p.get("part") == "ideal"]
        if ideal:
            raise InputError(f"the ideal diode has no temperature behaviour (its emission coefficient 0.05 makes SPICE's temperature scaling explode): {ideal}",
                             "leave temperature_C out, or use a real part (BAS70) or a model with EG and XTI")
    if opts.get("method"):
        if opts["method"] not in ("trap", "gear"):
            raise InputError("options.method must be trap or gear")
        options["method"] = opts["method"]
    unknown = set(opts) - {"reltol", "abstol", "vntol", "gmin", "temp", "chgtol", "itl4", "method", "tnom"}
    if unknown:
        raise InputError(f"options: {sorted(unknown)} not known", "known: reltol abstol vntol gmin chgtol itl4 method tnom")

    keep = inp.get("keep", "all")
    measures = inp.get("measures") or []
    if not isinstance(measures, list):
        raise InputError("measures must be a list")
    for j, m in enumerate(measures):
        if not isinstance(m, dict) or not isinstance(m.get("name"), str) or not NAME_RE.match(m["name"]):
            raise InputError(f"measures.{j}: needs a name (letters, digits, _), of and stat")
    saves = None
    if keep == "measured" and not deck.raw_spice:
        saves = set()
        for m in measures + [{"of": q} for q in (inp.get("plot") or [])]:
            mm = re.match(r"^\s*([vipVIP])\(\s*([A-Za-z0-9_]+)\s*(?:,\s*([A-Za-z0-9_]+)\s*)?\)", m.get("of", ""))
            if not mm:
                continue
            k = mm.group(1).lower()
            if k == "v":
                for n in (mm.group(2), mm.group(3)):
                    if n and deck.lookup(n, "measures") != "0":
                        saves.add(f"v({deck.lookup(n, 'measures')})")
            else:
                key = mm.group(2).lower()
                if key in deck.parts:
                    info = deck.parts[key]
                    saves.add(f"i(v_s__{key})")
                    for s in (info["n1"], info["n2"]):
                        if s != "0":
                            saves.add(f"v({s})")
        if not saves:
            saves = None
        else:
            saves = sorted(saves)
    elif keep not in ("all", "measured"):
        raise InputError("keep must be all or measured", "measured saves only what measures and plot need (long runs)")
    balance_on = typ == "tran" and inp.get("energy_balance", True) and saves is None and not deck.raw_spice

    text = deck.text(analysis, options, saves, "sim.raw")
    os.makedirs("out", exist_ok=True)
    open("out/deck.cir", "w").write(text)
    if not os.path.exists(NGSPICE):
        raise InputError("ngspice is not installed", "run sh instruments/circuit/install.sh once")
    env = dict(os.environ, SPICE_ASCIIRAWFILE="0")
    proc = subprocess.run([NGSPICE, "-n", "-b", "out/deck.cir"], capture_output=True, text=True, env=env,
                          timeout=float(inp.get("timeout_s", 3000)))
    log = proc.stdout + proc.stderr
    open("ngspice.log", "w").write(log)
    sys.stdout.write(log[-4000:])
    aborted = re.search(r"simulation\(s\) aborted|Timestep too small", log)
    if not os.path.exists("sim.raw") or aborted:
        errs = [ln for ln in log.splitlines() if re.search(r"error|too small|singular|abort", ln, re.I)]
        hint = "read the deck (out/deck.cir) and the log"
        if any("too small" in e for e in errs):
            hint = "the simulator could not converge: lower step_s or max_step_s, give diodes some RS, try options.method gear"
        elif any("singular" in e.lower() for e in errs):
            hint = "a node has no DC path to ground (a capacitor or current source alone on a node): add a large resistor to ground"
        raise InputError("ngspice did not finish: " + ("; ".join(errs[:4]) or log[-300:]), hint)
    raw, flags = read_raw("sim.raw")
    warnings = []
    for ln in log.splitlines():
        if re.search(r"warning", ln, re.I) and "init file" not in ln.lower() and "spinit" not in ln:
            warnings.append("ngspice: " + ln.strip())
    warnings = warnings[:10]

    values = {"analysis": typ, "simulator": "ngspice-47", "uic": uic}
    figures, munits, measures_out = {}, {}, {}
    if typ == "tran":
        t = np.real(raw["time"])
        values["points"] = int(len(t))
        values["duration_s"] = float(t[-1])
    elif typ == "ac":
        t = np.real(raw["frequency"])
        values["points"] = int(len(t))
    for j, m in enumerate(measures):
        where = f"measures.{j} ({m['name']})"
        m = dict(m)
        for k in ("time_s", "level", "after_s", "from_s", "to_s", "last_s", "frequency_Hz"):
            if k in m:
                m[k] = evaluate(m[k], params, f"{where}.{k}")
        y, base = vec(raw, deck, m.get("of"), where)
        stat = m.get("stat", "value" if typ == "op" else None)
        if typ == "op":
            if stat != "value":
                raise InputError(f"{where}: an operating point has only stat value")
            x, note = float(np.real(np.atleast_1d(y))[0]), None
        elif typ == "tran":
            x, note = tran_stat(t, np.real(np.broadcast_to(y, t.shape)).astype(float), m, where)
        else:
            x, note = ac_stat(t, np.broadcast_to(y, t.shape), m, where)
        if note:
            warnings.append(note)
        u = stat_unit(stat, base, typ)
        measures_out[m["name"]] = x
        munits[m["name"]] = u
        figures[m["name"]] = {"value": x, "unit": u, "of": m.get("of"), "stat": stat}
    values["measures"] = measures_out
    values["measure_units"] = munits
    values["figures"] = figures

    if typ == "op":
        values["op"] = {
            "nodes": {deck.nodes[s]: float(np.real(raw[f"v({s})"])[0]) for s in deck.nodes if f"v({s})" in raw},
            "currents": {p["name"]: float(np.real(raw[f"i(v_s__{k})"])[0]) for k, p in deck.parts.items() if f"i(v_s__{k})" in raw},
        }

    if balance_on:
        src = diss = 0.0
        stored = 0.0
        for k, p in deck.parts.items():
            pw, _ = vec(raw, deck, f"p({p['name']})", "balance")
            e = trapz(np.real(pw), t)
            if p["type"] in ("voltage_source", "current_source"):
                src += -e
            elif p["type"] in ("resistor", "diode", "switch"):
                diss += e
            elif p["type"] == "capacitor":
                v = volt_s(raw, p["n1"]) - volt_s(raw, p["n2"])
                v = np.broadcast_to(v, t.shape)
                stored += 0.5 * p["value"] * (v[-1] ** 2 - v[0] ** 2)
            elif p["type"] == "inductor":
                i = raw[f"i(v_s__{k})"]
                stored += 0.5 * p["value"] * (i[-1] ** 2 - i[0] ** 2)
        scale = max(abs(src), abs(diss) + abs(stored), 1e-300)
        err = (src - diss - stored) / scale
        values["energy_balance"] = {"source_J": src, "dissipated_J": diss, "stored_change_J": stored, "error": err}
        values["energy_balance_error"] = abs(err)
        if abs(err) > 1e-3:
            warnings.append(f"energy balance error {err:.2e}: the step is too coarse for this circuit (lower step_s or max_step_s)")

    crit = inp.get("criterion")
    if crit:
        name = crit.get("measure")
        if name not in measures_out:
            raise InputError(f"criterion.measure {name!r} is not one of the measures", f"measures: {list(measures_out)}")
        x = measures_out[name]
        ok = x is not None
        if ok and "at_least" in crit:
            ok &= x >= evaluate(crit["at_least"], params, "criterion.at_least")
        if ok and "at_most" in crit:
            ok &= x <= evaluate(crit["at_most"], params, "criterion.at_most")
        if ok and "within" in crit:
            lo, hi = crit["within"]
            ok &= evaluate(lo, params, "criterion.within") <= x <= evaluate(hi, params, "criterion.within")
        text_c = crit.get("text") or f"{name} {json.dumps({k: v for k, v in crit.items() if k != 'measure'})}"
        values["ok"] = bool(ok)
        values["criterion"] = text_c
        values["criterion_value"] = x
        values["verdict_text"] = ("meets: " if ok else "does not meet: ") + text_c

    values["parts"] = {p["name"]: {k: v for k, v in p.items() if k not in ("n1", "n2", "name")} for p in deck.parts.values()}
    values["nodes"] = sorted(deck.nodes.values())
    values["warnings"] = warnings

    # Files: waveforms.csv and plot.png.
    write_files(typ, raw, deck, t if typ != "op" else None, measures, inp, values)
    if os.path.exists("sim.raw"):
        os.remove("sim.raw")
    json.dump({"values": clean(values)}, open("result.json", "w"), allow_nan=False)


def series(raw, deck):
    """Every node voltage and every part current, by user name."""
    out = {}
    for s, n in sorted(deck.nodes.items(), key=lambda kv: kv[1]):
        if f"v({s})" in raw:
            out[f"v({n})"] = raw[f"v({s})"]
    for k, p in deck.parts.items():
        if f"i(v_s__{k})" in raw:
            out[f"i({p['name']})"] = raw[f"i(v_s__{k})"]
    return out


def write_files(typ, raw, deck, t, measures, inp, values):
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    cols = series(raw, deck)
    max_rows = int(inp.get("csv_max_rows", 20000))
    if typ == "op":
        with open("out/waveforms.csv", "w", newline="") as fh:
            w = csv.writer(fh)
            w.writerow(["quantity", "value"])
            for k, v in cols.items():
                w.writerow([k, f"{float(np.real(v)[0]):.9g}"])
    elif typ == "ac":
        with open("out/waveforms.csv", "w", newline="") as fh:
            w = csv.writer(fh)
            names = list(cols)
            w.writerow(["frequency_Hz"] + [f"|{n}|" for n in names] + [f"phase_deg {n}" for n in names])
            for j in range(len(t)):
                w.writerow([f"{t[j]:.9g}"] + [f"{abs(cols[n][j]):.9g}" for n in names] + [f"{math.degrees(np.angle(cols[n][j])):.6g}" for n in names])
    else:
        names = list(cols)
        n = len(t)
        with open("out/waveforms.csv", "w", newline="") as fh:
            w = csv.writer(fh)
            w.writerow(["t_s"] + names)
            if n <= max_rows:
                for j in range(n):
                    w.writerow([f"{t[j]:.12g}"] + [f"{cols[c][j]:.9g}" for c in names])
            else:
                # Envelope: per bucket two rows, the minimum then the maximum of every column
                # (rows are not simultaneous inside a bucket), at the bucket's start and end time.
                nb = max_rows // 2
                edges = np.linspace(0, n, nb + 1).astype(int)
                for a, b in zip(edges[:-1], edges[1:]):
                    if b <= a:
                        continue
                    w.writerow([f"{t[a]:.12g}"] + [f"{np.min(cols[c][a:b]):.9g}" for c in names])
                    w.writerow([f"{t[b - 1]:.12g}"] + [f"{np.max(cols[c][a:b]):.9g}" for c in names])
                values["csv_decimated"] = True
        values["csv_note"] = "t_s and every node voltage v(node) and part current i(part) (A, into the part's first terminal)" + (
            "; decimated: each bucket of time points gives two rows, every column's minimum then its maximum" if n > max_rows else "")

    wanted = list(inp.get("plot") or [])
    if not wanted:
        seen = []
        for m in measures:
            q = m.get("of")
            if q and q not in seen:
                seen.append(q)
        wanted = seen[:6]
    fig = plt.figure(figsize=(8, 5), dpi=110)
    if typ == "op":
        ax = fig.add_subplot(111)
        nodes = values["op"]["nodes"]
        ax.barh(list(nodes), list(nodes.values()), color="#2c6fb7")
        ax.set_xlabel("node voltage (V)")
        ax.set_title("Operating point")
    elif typ == "ac":
        ax = fig.add_subplot(211)
        ax2 = fig.add_subplot(212, sharex=ax)
        for q in wanted or list(cols)[:4]:
            y, u = vec(raw, deck, q, "plot")
            y = np.broadcast_to(y, t.shape)
            ax.semilogx(t, 20 * np.log10(np.maximum(np.abs(y), 1e-300)), label=q)
            ax2.semilogx(t, np.degrees(np.unwrap(np.angle(y))), label=q)
        ax.set_ylabel("magnitude (dB)")
        ax2.set_ylabel("phase (deg)")
        ax2.set_xlabel("frequency (Hz)")
        ax.legend(fontsize=8)
        ax.grid(True, which="both", alpha=0.3)
        ax2.grid(True, which="both", alpha=0.3)
    else:
        groups = {}
        for q in wanted:
            y, u = vec(raw, deck, q, "plot")
            groups.setdefault(u, []).append((q, np.real(np.broadcast_to(y, t.shape))))
        axes = fig.subplots(max(len(groups), 1), 1, sharex=True, squeeze=False)[:, 0]
        n = len(t)
        for ax, (u, items) in zip(axes, groups.items()):
            for q, y in items:
                if n > 8000:
                    nb = 4000
                    edges = np.linspace(0, n, nb + 1).astype(int)
                    tm = np.array([t[a] for a in edges[:-1]])
                    lo = np.array([np.min(y[a:b]) for a, b in zip(edges[:-1], edges[1:])])
                    hi = np.array([np.max(y[a:b]) for a, b in zip(edges[:-1], edges[1:])])
                    line, = ax.plot(tm, 0.5 * (lo + hi), linewidth=1, label=q + " (band: min to max)")
                    ax.fill_between(tm, lo, hi, alpha=0.35, color=line.get_color(), linewidth=0)
                else:
                    ax.plot(t, y, label=q, linewidth=1)
            ax.set_ylabel({"V": "voltage (V)", "A": "current (A)", "W": "power (W)"}.get(u, u))
            ax.legend(fontsize=8, loc="best")
            ax.grid(True, alpha=0.3)
        axes[-1].set_xlabel("time (s)")
    title = inp.get("title") or values.get("verdict_text") or "circuit"
    fig.suptitle(title, fontsize=10)
    fig.tight_layout()
    fig.savefig("out/plot.png", metadata={"Software": None})


if __name__ == "__main__":
    try:
        main()
    except InputError as e:
        fail(e.error, e.hint)
    except subprocess.TimeoutExpired:
        fail("ngspice ran past timeout_s", "shorten duration_s, coarsen step_s, or raise timeout_s")
    except (KeyError, TypeError, ValueError, IndexError) as e:
        fail(f"an input is missing or of the wrong shape ({type(e).__name__}: {e})",
             "check the netlist, analysis and measures against the manifest's descriptions (a wave needs its fields: sine needs amplitude and frequency_Hz; within is [lo, hi]; closed is [[t_on, t_off], ...])")

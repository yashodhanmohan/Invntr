# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.2", "scipy==1.16.1", "matplotlib==3.10.0"]
# ///
"""Bench instrument `measure`: a measured time series (base and response accelerations) turned into
quantities a model can be compared with.

A shaker moves a base; one accelerometer is on the base (b), one on the structure (y). Three kinds of
test, three analyses:

random   H1 = S_by / S_bb (Welch: Hann window, `nperseg` samples, `overlap`), the transmissibility
         T = Y/B with its coherence |S_by|^2 / (S_bb S_yy), and the relative-motion FRF
         R = (T - 1) / (-w^2): the motion of the sensor relative to the base per unit base
         acceleration (m per m/s^2, written in mm). Readings: the peak of |R| (parabolic between
         bins), the half-power damping (f2 - f1) / (2 f_peak), and a single-mode fit of the complex R
         near the peak, R = -G / (wn^2 - w^2 + 2 i zeta wn w) (least squares, real and imaginary
         parts): wn, zeta and G. The relative displacement in time (the relative acceleration
         integrated twice in the frequency domain above `highpass_Hz`): its RMS, its peak, and the
         share of time it spends beyond `gap_check_mm` (does the motion reach the stops?).

sweep    A slow sine sweep up and then down (or down then up). The frequency is measured from the
         base signal itself, never from a label: the phase of the analytic signal of the band-passed
         base, differentiated by a least-squares line over `freq_window_s`. The record is split at
         the frequency's turning point. In bins of `bin_Hz` per direction, a Hann-weighted lock-in on
         the base's own phase gives the fundamental of the base, the tip and the relative
         acceleration (complex); the relative displacement amplitude is |relative| / w^2.
         Jumps: adjacent bins whose relative displacement differs by more than `jump_ratio`.

stepped  A fixed-frequency sine at increasing levels. Levels are found from the base's RMS in
         windows of `window_s` (a change of more than `level_change` starts a new level); each
         level's first `settle_fraction` is dropped (transient) and the rest is locked in on the
         base's phase as above. Per level: base RMS, relative displacement amplitude,
         transmissibility, phase, and the drift between the halves of the kept part (steadiness).

Known answers for admission come from `synthetic` signals generated here by an independent route:
the exact response of a linear oscillator z'' + 2 zeta wn z' + wn^2 z = -a(t) (SciPy lsim, the input
linear between samples, for which the discrete solution is exact), the sensor reading a + G z''; or
a prescribed envelope with jumps; never from the dataset.
"""
import csv
import json
import math
import os
import sys

import numpy as np
from scipy import optimize, signal


def fail(error, hint=None):
    out = {"error": error}
    if hint:
        out["hint"] = hint
    json.dump(out, open("result.json", "w"))
    sys.exit(0)


def clean(v):
    """JSON-safe: NaN and infinity become null, numpy numbers plain numbers."""
    if isinstance(v, dict):
        return {k: clean(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [clean(x) for x in v]
    if isinstance(v, (np.floating, float)):
        f = float(v)
        return f if math.isfinite(f) else None
    if isinstance(v, (np.integer,)):
        return int(v)
    if isinstance(v, np.bool_):
        return bool(v)
    return v


req = json.load(open("request.json"))["inputs"]
os.makedirs("out", exist_ok=True)
kind = req.get("kind")
if kind not in ("random", "sweep", "stepped"):
    fail("kind must be random, sweep or stepped", "random: a broadband test (H1 and coherence); sweep: a slow sine sweep up and down; stepped: a fixed sine at increasing levels")
warnings = []


def num(key, default=None, positive=False, minimum=None, maximum=None):
    v = req.get(key, default)
    if v is None:
        return None
    try:
        v = float(v)
    except (TypeError, ValueError):
        fail(f"{key} must be a number, got {v!r}")
    if positive and not v > 0:
        fail(f"{key} must be above 0, got {v}")
    if minimum is not None and v < minimum:
        fail(f"{key} must be at least {minimum}, got {v}")
    if maximum is not None and v > maximum:
        fail(f"{key} must be at most {maximum}, got {v}")
    return v


# ---------------------------------------------------------------------------------------------
# The signals: a file, or a synthetic test signal with a known answer.


def oscillator(a, fs, fn, zeta, gain):
    """The exact sampled response of z'' + 2 zeta wn z' + wn^2 z = -a(t), a linear between samples
    (lsim's first-order hold is exact for such an input); returns the sensor's absolute
    acceleration a + gain z''."""
    wn = 2 * math.pi * fn
    A = np.array([[0.0, 1.0], [-wn * wn, -2 * zeta * wn]])
    B = np.array([[0.0], [-1.0]])
    t = np.arange(len(a)) / fs
    _, yy, _ = signal.lsim((A, B, np.eye(2), np.zeros((2, 1))), a, t, interp=True)
    zdd = -a - 2 * zeta * wn * yy[:, 1] - wn * wn * yy[:, 0]
    return a + gain * zdd


def rel_frf(f, fn, zeta, gain):
    """The closed-form relative-motion FRF of the synthetic oscillator, m per m/s^2."""
    wn, w = 2 * math.pi * fn, 2 * math.pi * f
    return -gain / (wn * wn - w * w + 2j * zeta * wn * w)


def sweep_phase(fs, n, f0, f1, rate_Hz_s, order):
    """Phase of a linear sweep f0 -> f1 -> f0 (order 'updown') or f1 -> f0 -> f1 ('downup')."""
    t = np.arange(n) / fs
    half = abs(f1 - f0) / rate_Hz_s
    if order == "updown":
        f = np.where(t < half, f0 + rate_Hz_s * t, f1 - rate_Hz_s * (t - half))
    else:
        f = np.where(t < half, f1 - rate_Hz_s * t, f0 + rate_Hz_s * (t - half))
    # Exact integral of the piecewise-linear frequency.
    th = np.empty(n)
    if order == "updown":
        th1 = 2 * math.pi * (f0 * t + 0.5 * rate_Hz_s * t * t)
        tt = t - half
        th2 = 2 * math.pi * (f0 * half + 0.5 * rate_Hz_s * half * half + f1 * tt - 0.5 * rate_Hz_s * tt * tt)
    else:
        th1 = 2 * math.pi * (f1 * t - 0.5 * rate_Hz_s * t * t)
        tt = t - half
        th2 = 2 * math.pi * (f1 * half - 0.5 * rate_Hz_s * half * half + f0 * tt + 0.5 * rate_Hz_s * tt * tt)
    th[:] = np.where(t < half, th1, th2)
    return t, f, th, half


def synthetic(s):
    fs = float(s.get("fs_Hz", 1024.0))
    fn, zeta, gain = float(s.get("f_n_Hz", 13.3)), float(s.get("zeta", 0.014)), float(s.get("gain", 1.0))
    rng = np.random.default_rng(int(s.get("seed", 1)))
    noise = float(s.get("noise_rms_mps2", 0.0))
    sig = s.get("signal")
    if sig == "random":
        n = int(float(s.get("duration_s", 100.0)) * fs)
        lo, hi = s.get("band_Hz", [2.0, 30.0])
        sos = signal.butter(4, [lo, hi], btype="band", fs=fs, output="sos")
        w = rng.standard_normal(n + 8192)
        a = signal.sosfilt(sos, w)[8192:]
        a *= float(s.get("level_rms_mps2", 0.3)) / a.std()
        y = oscillator(a, fs, fn, zeta, gain)
    elif sig == "chirp":
        f0, f1 = float(s.get("f0_Hz", 10.0)), float(s.get("f1_Hz", 16.0))
        rate = float(s.get("rate_Hz_per_min", 1.17)) / 60.0
        n = int(2 * abs(f1 - f0) / rate * fs)
        t, f, th, _ = sweep_phase(fs, n, f0, f1, rate, s.get("order", "updown"))
        a = float(s.get("amp_mps2", 0.17)) * np.sin(th)
        y = oscillator(a, fs, fn, zeta, gain)
    elif sig == "envelope":
        # A prescribed relative displacement amplitude with jumps: on the way up it is d_hi (mm)
        # below jump_up_Hz and d_lo above; on the way down d_lo above jump_down_Hz, d_hi below.
        f0, f1 = float(s.get("f0_Hz", 12.0)), float(s.get("f1_Hz", 15.0))
        rate = float(s.get("rate_Hz_per_min", 1.17)) / 60.0
        n = int(2 * abs(f1 - f0) / rate * fs)
        t, f, th, half = sweep_phase(fs, n, f0, f1, rate, "updown")
        ju, jd = float(s["jump_up_Hz"]), float(s["jump_down_Hz"])
        dhi, dlo = float(s.get("d_hi_mm", 1.0)), float(s.get("d_lo_mm", 0.3))
        up = t < half
        d = np.where(up, np.where(f < ju, dhi, dlo), np.where(f > jd, dlo, dhi)) / 1000.0
        amp = float(s.get("amp_mps2", 0.12))
        a = amp * np.sin(th)
        w = 2 * math.pi * f
        y = a - d * w * w * np.sin(th + float(s.get("phase_rad", -1.0)))
    elif sig == "steps":
        f = float(s.get("freq_Hz", 13.0))
        levels = [float(x) for x in s.get("levels_mps2", [0.05, 0.1, 0.2, 0.4])]
        ls = float(s.get("level_s", 10.0))
        ramp = float(s.get("ramp_s", 0.2))
        n = int(len(levels) * ls * fs)
        t = np.arange(n) / fs
        env = np.zeros(n)
        for k, lv in enumerate(levels):
            prev = levels[k - 1] if k else 0.0
            t0 = k * ls
            seg = (t >= t0) & (t < t0 + ls)
            frac = np.clip((t[seg] - t0) / ramp, 0, 1)
            env[seg] = prev + (lv - prev) * frac
        a = env * math.sqrt(2) * np.sin(2 * math.pi * f * t)
        y = oscillator(a, fs, fn, zeta, gain)
    else:
        fail("synthetic.signal must be random, chirp, envelope or steps")
    if noise > 0:
        y = y + noise * rng.standard_normal(len(y))
    t = np.arange(len(a)) / fs
    return t, a, y, fs, {"signal": sig, "f_n_Hz": fn, "zeta": zeta, "gain": gain}


def load():
    if req.get("synthetic") is not None:
        return synthetic(req["synthetic"])
    path = req.get("data")
    if not path:
        fail("give data: a CSV of the time series (\"@rNNNN/01_random.csv\" from bench import), or synthetic",
             "columns time, base acceleration and response acceleration; name them with time_column, base_column, response_column")
    cols = [req.get("time_column", "time_s"), req.get("base_column", "acc_base_ms2"), req.get("response_column", "acc_tip_ms2")]
    with open(path) as fh:
        head = [h.strip() for h in fh.readline().strip().split(",")]
    idx = []
    for c in cols:
        if c not in head:
            fail(f"the file has no column {c!r}; it has: {', '.join(head)}", "set time_column, base_column and response_column")
        idx.append(head.index(c))
    d = np.loadtxt(path, delimiter=",", skiprows=1, usecols=idx, dtype=float)
    if d.ndim != 2 or len(d) < 1000:
        fail("the file holds fewer than 1000 samples")
    t, b, y = d[:, 0], d[:, 1], d[:, 2]
    if not np.all(np.isfinite(d)):
        fail("the file holds values that are not numbers")
    dt = np.diff(t)
    fs = 1.0 / float(np.median(dt))
    if np.max(np.abs(dt * fs - 1)) > 1e-3:
        warnings.append("the time step is not uniform to 0.1 %: the median step is used")
    return t, b, y, fs, None


t, b, y, fs, truth = load()
values = {"kind": kind, "samples": len(t), "sample_rate_Hz": fs, "duration_s": len(t) / fs,
          "base_rms_mps2": float(np.std(b)), "response_rms_mps2": float(np.std(y))}
if truth:
    values["synthetic"] = truth

plot_rows = []  # (title, x, [(label, y)], xlabel, ylabel, logy)


def lock_in(x, theta, w=None):
    """Complex amplitude of x's component at the phase theta: 2 sum(w x e^-i theta) / sum(w)."""
    if w is None:
        w = np.hanning(len(x) + 2)[1:-1]
    return 2.0 * np.sum(w * x * np.exp(-1j * theta)) / np.sum(w)


def base_phase(sig, lo, hi, win_s):
    """The base's phase (analytic signal of the band-passed base, unwrapped) and its instantaneous
    frequency, the slope of a least-squares line over win_s (Savitzky-Golay, order 1)."""
    sos = signal.butter(4, [lo, hi], btype="band", fs=fs, output="sos")
    bf = signal.sosfiltfilt(sos, sig)
    th = np.unwrap(np.angle(signal.hilbert(bf)))
    n = max(int(win_s * fs) // 2 * 2 + 1, 5)
    finst = signal.savgol_filter(th, n, 1, deriv=1, delta=1.0 / fs) / (2 * math.pi)
    return th, finst, bf


# ---------------------------------------------------------------------------------------------
# random


def analyse_random():
    nper = int(num("nperseg", 32768, positive=True))
    ov = num("overlap", 0.75, minimum=0, maximum=0.95)
    if nper > len(t):
        nper = 2 ** int(math.floor(math.log2(len(t))))
        warnings.append(f"the record is shorter than nperseg: {nper} samples used per segment")
    nov = int(nper * ov)
    f, Pbb = signal.welch(b, fs, window="hann", nperseg=nper, noverlap=nov)
    _, Pby = signal.csd(b, y, fs, window="hann", nperseg=nper, noverlap=nov)
    _, Pyy = signal.welch(y, fs, window="hann", nperseg=nper, noverlap=nov)
    with np.errstate(divide="ignore", invalid="ignore"):
        H = Pby / Pbb
        coh = np.abs(Pby) ** 2 / (Pbb * Pyy)
        om = 2 * math.pi * f
        R = (H - 1.0) / (-(om ** 2))
    lo, hi = num("f_lo_Hz", 2.0, positive=True), num("f_hi_Hz", 40.0, positive=True)
    keep = (f >= lo) & (f <= hi)
    s_lo, s_hi = req.get("peak_search_Hz", [lo, hi])
    srch = (f >= float(s_lo)) & (f <= float(s_hi)) & keep
    if srch.sum() < 5:
        fail("fewer than 5 frequency bins in the search band", "widen peak_search_Hz or f_lo_Hz/f_hi_Hz, or use a shorter nperseg")
    mag = np.abs(R)
    idx = np.flatnonzero(srch)
    i = idx[np.argmax(mag[idx])]
    df = f[1] - f[0]
    # Parabolic interpolation of |R| through the peak bin and its neighbours.
    fp, peak = f[i], mag[i]
    if 0 < i < len(f) - 1:
        a_, b_, c_ = mag[i - 1], mag[i], mag[i + 1]
        den = a_ - 2 * b_ + c_
        if den < 0:
            dx = 0.5 * (a_ - c_) / den
            fp = f[i] + dx * df
            peak = b_ - 0.25 * (a_ - c_) * dx
    # Half-power points, linear between bins.
    hp = peak / math.sqrt(2)
    j = i
    while j > 0 and mag[j] > hp:
        j -= 1
    k = i
    while k < len(f) - 1 and mag[k] > hp:
        k += 1
    f1 = f[j] + (hp - mag[j]) / (mag[j + 1] - mag[j]) * df if j < i else None
    f2 = f[k - 1] + (mag[k - 1] - hp) / (mag[k - 1] - mag[k]) * df if k > i else None
    zeta_hp = (f2 - f1) / (2 * fp) if f1 is not None and f2 is not None else None
    # Single-mode fit of the complex R near the peak.
    halfw = num("fit_halfwidth_Hz", None)
    if halfw is None:
        halfw = max(4 * (f2 - f1) if f1 is not None and f2 is not None else 1.5, 8 * df)
    band = (f >= fp - halfw) & (f <= fp + halfw) & keep
    Rb, ob = R[band], om[band]
    scale = np.max(np.abs(Rb))

    def res(p):
        f0, z0, g0 = p
        w0 = 2 * math.pi * f0
        r = (-g0 / (w0 * w0 - ob * ob + 2j * z0 * w0 * ob) - Rb) / scale
        return np.r_[r.real, r.imag]

    z_start = zeta_hp if zeta_hp and zeta_hp > 0 else 0.02
    g_start = peak * 2 * z_start * (2 * math.pi * fp) ** 2
    fit = optimize.least_squares(res, [fp, z_start, g_start], bounds=([fp - halfw, 1e-5, 0], [fp + halfw, 0.5, np.inf]), x_scale=[1.0, z_start, g_start])
    fn_fit, z_fit, g_fit = fit.x
    resid = float(np.sqrt(np.mean(fit.fun ** 2)))
    # Bias of the spectral window: the Hann main lobe (1.5 / T) against the half-power bandwidth.
    Be = 1.5 * fs / nper
    Br = 2 * z_fit * fn_fit
    values.update({
        "nperseg": nper, "overlap": ov, "averages": int((len(t) - nper) // (nper - nov) + 1), "resolution_Hz": df,
        "peak_frequency_Hz": fp, "peak_rel_mm_per_mps2": 1000 * peak, "peak_transmissibility": float(np.abs(H[i])),
        "coherence_at_peak": float(coh[i]), "coherence_min_in_fit_band": float(np.min(coh[band])),
        "half_power_zeta": zeta_hp, "half_power_Hz": [f1, f2],
        "fit": {"f_n_Hz": fn_fit, "zeta": z_fit, "gain": g_fit, "band_Hz": [fp - halfw, fp + halfw], "bins": int(band.sum()), "residual_rel": resid},
        "window_bandwidth_ratio": Be / Br,
    })
    if Be / Br > 0.35:
        warnings.append(f"the spectral window's bandwidth ({Be:.3g} Hz) is {Be / Br:.2f} of the resonance's half-power bandwidth ({Br:.3g} Hz): the peak is smoothed and the damping read high; use a longer nperseg")
    if coh[i] < 0.9:
        warnings.append(f"coherence at the peak is {coh[i]:.2f}: noise, leakage or a nonlinear response (contact): the H1 is the best linear fit, not the system")
    # The relative displacement in time.
    hpf = num("highpass_Hz", 3.0, positive=True)
    gap = num("gap_check_mm", 0.5, positive=True)
    r = y - b
    F = np.fft.rfft(r - r.mean())
    fr = np.fft.rfftfreq(len(r), 1 / fs)
    with np.errstate(divide="ignore", invalid="ignore"):
        Z = np.where(fr >= hpf, F / (-(2 * math.pi * fr) ** 2), 0)
    z = np.fft.irfft(Z, len(r)) * 1000  # mm
    values["rel_disp_rms_mm"] = float(np.std(z))
    values["rel_disp_peak_mm"] = float(np.max(np.abs(z)))
    values["gap_check_mm"] = gap
    values["time_beyond_gap_fraction"] = float(np.mean(np.abs(z) > gap))
    with open("out/frf.csv", "w", newline="") as fh:
        w_ = csv.writer(fh)
        w_.writerow(["frequency_Hz", "transmissibility", "phase_deg", "coherence", "rel_mm_per_mps2", "rel_phase_deg"])
        for q in np.flatnonzero(keep):
            w_.writerow([f"{f[q]:.6g}", f"{abs(H[q]):.8g}", f"{math.degrees(np.angle(H[q])):.6g}", f"{coh[q]:.6g}", f"{1000 * abs(R[q]):.8g}", f"{math.degrees(np.angle(R[q])):.6g}"])
    model = 1000 * np.abs(-g_fit / ((2 * math.pi * fn_fit) ** 2 - om[keep] ** 2 + 2j * z_fit * 2 * math.pi * fn_fit * om[keep]))
    plot_rows.append(("Relative motion per base acceleration (H1)", f[keep], [("measured", 1000 * mag[keep]), ("single-mode fit", model)], "frequency (Hz)", "mm per m/s²", True))
    plot_rows.append(("Coherence", f[keep], [("coherence", coh[keep])], "frequency (Hz)", "", False))
    if truth:
        values["truth_peak_Hz"] = truth["f_n_Hz"] * math.sqrt(1 - 2 * truth["zeta"] ** 2)


# ---------------------------------------------------------------------------------------------
# sweep


def analyse_sweep():
    lo, hi = req.get("bandpass_Hz", [3.0, 40.0])
    th, finst, _ = base_phase(b, float(lo), float(hi), num("freq_window_s", 1.0, positive=True))
    edge = int(num("edge_s", 2.0, minimum=0) * fs)
    ok = np.zeros(len(t), bool)
    ok[edge:len(t) - edge] = True
    # The turning point, from a heavily smoothed frequency.
    sm = signal.savgol_filter(finst, max(int(20 * fs) // 2 * 2 + 1, 5), 1) if len(t) > 40 * fs else finst
    first_up = sm[int(len(t) * 0.25)] > sm[edge + int(fs)]
    turn = int(np.argmax(sm[edge:len(t) - edge]) + edge) if first_up else int(np.argmin(sm[edge:len(t) - edge]) + edge)
    order = "up then down" if first_up else "down then up"
    parts = {"up": slice(edge, turn) if first_up else slice(turn, len(t) - edge),
             "down": slice(turn, len(t) - edge) if first_up else slice(edge, turn)}
    rate_part = parts["up"]
    tt, ff = t[rate_part], finst[rate_part]
    rate = float(np.polyfit(tt, ff, 1)[0]) * 60 if len(tt) > 10 else None
    bw = num("bin_Hz", 0.05, positive=True)
    fmin, fmax = float(np.min(finst[ok])), float(np.max(finst[ok]))
    jr = num("jump_ratio", 1.25, positive=True)
    rows = []
    summary = {}
    for d in ("up", "down"):
        sl = parts[d]
        fi, thi, bi, yi, ti = finst[sl], th[sl], b[sl], y[sl], t[sl]
        if len(fi) < fs:
            summary[d] = None
            continue
        edges = np.arange(math.floor(fi.min() / bw) * bw, fi.max() + bw, bw)
        drow = []
        for k in range(len(edges) - 1):
            m = (fi >= edges[k]) & (fi < edges[k + 1])
            cnt = int(m.sum())
            if cnt < 2 * fs / max(edges[k], 1) * 4:  # at least ~8 cycles
                continue
            idx = np.flatnonzero(m)
            # Contiguous: a sweep passes each bin once; keep the longest run of samples.
            splits = np.flatnonzero(np.diff(idx) > 1)
            runs = np.split(idx, splits + 1)
            idx = max(runs, key=len)
            if len(idx) < 8 * fs / max(edges[k], 1):
                continue
            wgt = np.hanning(len(idx) + 2)[1:-1]
            B = lock_in(bi[idx], thi[idx], wgt)
            Y = lock_in(yi[idx], thi[idx], wgt)
            Rr = Y - B
            fb = float(np.sum(wgt * fi[idx]) / np.sum(wgt))
            w = 2 * math.pi * fb
            drow.append({"direction": d, "frequency_Hz": fb, "time_s": float(np.mean(ti[idx])), "cycles": float(len(idx) / fs * fb),
                         "base_accel_amp_mps2": abs(B), "base_accel_rms_mps2": abs(B) / math.sqrt(2), "tip_accel_amp_mps2": abs(Y),
                         "rel_accel_amp_mps2": abs(Rr), "rel_disp_amp_mm": 1000 * abs(Rr) / (w * w),
                         "transmissibility": abs(Y) / abs(B) if abs(B) > 0 else None,
                         "rel_phase_deg": math.degrees(np.angle(-Rr / B)) if abs(B) > 0 else None})
        # Order along the sweep.
        drow.sort(key=lambda r_: r_["frequency_Hz"], reverse=(d == "down"))
        for n_, r_ in enumerate(drow):
            r_["n"] = n_ + 1
        rows.extend(drow)
        if not drow:
            summary[d] = None
            continue
        pk = max(drow, key=lambda r_: r_["rel_disp_amp_mm"])
        jumps = []
        for a_, c_ in zip(drow, drow[1:]):
            q = c_["rel_disp_amp_mm"] / max(a_["rel_disp_amp_mm"], 1e-30)
            if q > jr or q < 1 / jr:
                jumps.append({"from_Hz": a_["frequency_Hz"], "to_Hz": c_["frequency_Hz"], "at_Hz": 0.5 * (a_["frequency_Hz"] + c_["frequency_Hz"]),
                              "before_mm": a_["rel_disp_amp_mm"], "after_mm": c_["rel_disp_amp_mm"], "ratio": q})
        big = max(jumps, key=lambda j_: abs(math.log(j_["ratio"]))) if jumps else None
        summary[d] = {"peak_mm": pk["rel_disp_amp_mm"], "peak_Hz": pk["frequency_Hz"], "bins": len(drow),
                      "from_Hz": drow[0]["frequency_Hz"], "to_Hz": drow[-1]["frequency_Hz"],
                      "jump_Hz": big["at_Hz"] if big else None, "jump_from_mm": big["before_mm"] if big else None,
                      "jump_to_mm": big["after_mm"] if big else None, "jumps": len(jumps),
                      "base_rms_mps2": float(np.median([r_["base_accel_rms_mps2"] for r_ in drow]))}
        plot_rows.append((f"Sweep {d}", np.array([r_["frequency_Hz"] for r_ in drow]), [("relative displacement", np.array([r_["rel_disp_amp_mm"] for r_ in drow]))], "frequency (Hz)", "mm (amplitude)", False))
    values.update({"order": order, "turnaround_s": float(t[turn]), "f_min_Hz": fmin, "f_max_Hz": fmax, "sweep_rate_Hz_per_min": rate,
                   "up": summary.get("up"), "down": summary.get("down"), "bins": len(rows), "bin_Hz": bw,
                   "jump_up_Hz": (summary.get("up") or {}).get("jump_Hz"), "jump_down_Hz": (summary.get("down") or {}).get("jump_Hz"),
                   "base_rms_mps2": float(np.median([r_["base_accel_rms_mps2"] for r_ in rows])) if rows else None})
    if summary.get("up") and summary.get("down"):
        values["peak_mean_Hz"] = 0.5 * (summary["up"]["peak_Hz"] + summary["down"]["peak_Hz"])
    lab = req.get("label_range_Hz")
    if lab and (abs(fmin - float(lab[0])) > 0.5 or abs(fmax - float(lab[1])) > 0.5):
        warnings.append(f"the frequency measured from the base runs {fmin:.2f} to {fmax:.2f} Hz, not the {lab[0]}-{lab[1]} Hz the label gives: the measured one is used")
    bl = [r_["base_accel_rms_mps2"] for r_ in rows]
    if bl and (max(bl) - min(bl)) / np.median(bl) > 0.2:
        warnings.append(f"the base level is not steady across the sweep ({min(bl):.3g} to {max(bl):.3g} m/s² RMS): compare per bin, not at one level")
    probes = {}
    for pf in req.get("probe_Hz", []) or []:
        for d in ("up", "down"):
            cand = [r_ for r_ in rows if r_["direction"] == d]
            if not cand:
                continue
            r_ = min(cand, key=lambda r__: abs(r__["frequency_Hz"] - float(pf)))
            if abs(r_["frequency_Hz"] - float(pf)) <= bw:
                key = f"{d}_{str(pf).replace('.', 'p')}"
                probes[key] = {k: r_[k] for k in ("frequency_Hz", "rel_disp_amp_mm", "transmissibility", "base_accel_amp_mps2")}
                if truth and truth["signal"] == "chirp":
                    probes[key]["truth_rel_disp_amp_mm"] = 1000 * abs(rel_frf(r_["frequency_Hz"], truth["f_n_Hz"], truth["zeta"], truth["gain"])) * r_["base_accel_amp_mps2"]
    if probes:
        values["probe"] = probes
    cols = ["direction", "n", "frequency_Hz", "time_s", "cycles", "base_accel_amp_mps2", "base_accel_rms_mps2", "tip_accel_amp_mps2", "rel_accel_amp_mps2", "rel_disp_amp_mm", "transmissibility", "rel_phase_deg"]
    with open("out/sweep.csv", "w", newline="") as fh:
        w_ = csv.writer(fh)
        w_.writerow(cols)
        for r_ in rows:
            w_.writerow([r_[c] if isinstance(r_[c], (str, int)) else ("" if r_[c] is None else f"{r_[c]:.8g}") for c in cols])
    dec = max(1, len(t) // 4000)
    plot_rows.insert(0, ("Frequency measured from the base", t[::dec], [("frequency", finst[::dec])], "time (s)", "Hz", False))


# ---------------------------------------------------------------------------------------------
# stepped


def analyse_stepped():
    win = num("window_s", 0.5, positive=True)
    chg = num("level_change", 0.1, positive=True)
    minlev = num("min_level_s", 3.0, positive=True)
    settle = num("settle_fraction", 0.4, minimum=0, maximum=0.9)
    lo, hi = req.get("bandpass_Hz", [3.0, 40.0])
    th, finst, bf = base_phase(b, float(lo), float(hi), num("freq_window_s", 1.0, positive=True))
    nw = int(win * fs)
    nwin = len(t) // nw
    rms = np.array([np.std(bf[k * nw:(k + 1) * nw]) for k in range(nwin)])
    segs = []
    cur = [0]
    for k in range(1, nwin):
        ref = np.median(rms[cur])
        if ref > 0 and abs(math.log(max(rms[k], 1e-30) / ref)) > chg:
            # A change confirmed by the next window too starts a new level.
            nxt = rms[k + 1] if k + 1 < nwin else rms[k]
            if abs(math.log(max(nxt, 1e-30) / ref)) > chg:
                segs.append(cur)
                cur = [k]
                continue
        cur.append(k)
    segs.append(cur)
    steps = {}
    rows = []
    for sg in segs:
        if len(sg) * win < minlev:
            continue
        i0, i1 = sg[0] * nw, min((sg[-1] + 1) * nw, len(t) - int(0.5 * fs))
        i0 = i0 + int((i1 - i0) * settle)
        if i1 - i0 < 2 * fs:
            continue
        idx = np.arange(i0, i1)
        half = len(idx) // 2
        B = lock_in(b[idx], th[idx])
        Y = lock_in(y[idx], th[idx])
        Rr = Y - B
        fb = float(np.mean(finst[idx]))
        w = 2 * math.pi * fb
        a1 = abs(lock_in((y - b)[idx[:half]], th[idx[:half]]))
        a2 = abs(lock_in((y - b)[idx[half:]], th[idx[half:]]))
        n_ = len(rows) + 1
        row = {"level": n_, "start_s": float(t[sg[0] * nw]), "end_s": float(t[min(i1, len(t) - 1)]), "used_from_s": float(t[i0]),
               "frequency_Hz": fb, "base_accel_amp_mps2": abs(B), "base_accel_rms_mps2": abs(B) / math.sqrt(2),
               "tip_accel_amp_mps2": abs(Y), "rel_disp_amp_mm": 1000 * abs(Rr) / (w * w), "transmissibility": abs(Y) / abs(B) if abs(B) else None,
               "rel_phase_deg": math.degrees(np.angle(-Rr / B)) if abs(B) else None, "drift_pct": 100 * (a2 - a1) / max(a1, 1e-30)}
        rows.append(row)
        steps[f"l{n_:02d}"] = row
    if not rows:
        fail("no steady level found", "lower min_level_s or level_change, or check that the file holds a stepped sine")
    for r_ in rows:
        if abs(r_["drift_pct"]) > 2:
            warnings.append(f"level {r_['level']}: the response drifts {r_['drift_pct']:.1f} % between the halves of the part used: not steady")
    values.update({"frequency_Hz": float(np.median([r_["frequency_Hz"] for r_ in rows])), "levels": len(rows), "steps": steps,
                   "max_rel_disp_mm": max(r_["rel_disp_amp_mm"] for r_ in rows)})
    if truth:
        for r_ in rows:
            r_["truth_rel_disp_amp_mm"] = 1000 * abs(rel_frf(r_["frequency_Hz"], truth["f_n_Hz"], truth["zeta"], truth["gain"])) * r_["base_accel_amp_mps2"]
    cols = ["level", "start_s", "end_s", "used_from_s", "frequency_Hz", "base_accel_amp_mps2", "base_accel_rms_mps2", "tip_accel_amp_mps2", "rel_disp_amp_mm", "transmissibility", "rel_phase_deg", "drift_pct"]
    with open("out/steps.csv", "w", newline="") as fh:
        w_ = csv.writer(fh)
        w_.writerow(cols)
        for r_ in rows:
            w_.writerow([r_[c] if isinstance(r_[c], int) else f"{r_[c]:.8g}" for c in cols])
    dec = max(1, len(t) // 4000)
    plot_rows.append(("Base RMS in windows", np.arange(nwin) * win, [("base RMS", rms)], "time (s)", "m/s²", False))
    plot_rows.append(("Relative displacement per level", np.array([r_["base_accel_rms_mps2"] for r_ in rows]), [("amplitude", np.array([r_["rel_disp_amp_mm"] for r_ in rows]))], "base RMS (m/s²)", "mm", False))


{"random": analyse_random, "sweep": analyse_sweep, "stepped": analyse_stepped}[kind]()

# ---------------------------------------------------------------------------------------------
# Plot

try:
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    n = len(plot_rows)
    if n:
        fig, axs = plt.subplots(n, 1, figsize=(8, 2.8 * n), squeeze=False)
        for ax, (title, x, series, xl, yl, logy) in zip(axs[:, 0], plot_rows):
            for lab, yy in series:
                ax.plot(x, yy, lw=1.1, label=lab, marker="." if len(x) < 400 else None, ms=3)
            if logy:
                ax.set_yscale("log")
            ax.set_title(title, fontsize=10)
            ax.set_xlabel(xl)
            ax.set_ylabel(yl)
            ax.grid(alpha=0.3)
            if len(series) > 1:
                ax.legend(fontsize=8)
        fig.tight_layout()
        fig.savefig("out/plot.png", dpi=110)
except Exception as e:  # a picture never fails a measurement
    warnings.append(f"no plot: {e}")

values["warnings"] = warnings
values["ok"] = not warnings
json.dump({"values": clean(values)}, open("result.json", "w"), indent=1)

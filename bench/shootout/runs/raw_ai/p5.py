import cmath
import json
import math
import numpy as np


def polar(mag, deg):
    return mag * cmath.exp(1j * math.radians(deg))


def s_to_t(S):
    S11, S12 = S[0, 0], S[0, 1]
    S21, S22 = S[1, 0], S[1, 1]
    delta = S11 * S22 - S12 * S21
    return (1.0 / S21) * np.array([[-delta, S11], [-S22, 1.0 + 0j]], dtype=complex)


def t_to_s(T):
    T11, T12 = T[0, 0], T[0, 1]
    T21, T22 = T[1, 0], T[1, 1]
    det_t = T11 * T22 - T12 * T21
    return np.array(
        [
            [T12 / T22, det_t / T22],
            [1.0 / T22, -T21 / T22],
        ],
        dtype=complex,
    )


def main():
    Z0 = 50.0
    Z_S = 50.0 + 0.0j
    Z_L = 35.0 + 15.0j

    S_stage = np.array(
        [
            [polar(0.38, -55.0), polar(0.085, 35.0)],
            [polar(3.20, 115.0), polar(0.42, -40.0)],
        ],
        dtype=complex,
    )

    att_lin = 10.0 ** (-0.30 / 20.0)
    S_tl_21 = att_lin * cmath.exp(-1j * math.radians(65.0))
    S_tl = np.array([[0.0j, S_tl_21], [S_tl_21, 0.0j]], dtype=complex)

    T_casc = s_to_t(S_stage) @ s_to_t(S_tl) @ s_to_t(S_stage)
    S_casc = t_to_s(T_casc)

    S11 = S_casc[0, 0]
    S12 = S_casc[0, 1]
    S21 = S_casc[1, 0]
    S22 = S_casc[1, 1]

    s21_mag = abs(S21)
    s21_deg = math.degrees(cmath.phase(S21))
    if s21_deg <= -180.0:
        s21_deg += 360.0

    s11_mag = abs(S11)
    delta = S11 * S22 - S12 * S21
    delta_mag = abs(delta)
    rollett_k = (1.0 - abs(S11) ** 2 - abs(S22) ** 2 + delta_mag ** 2) / (
        2.0 * abs(S12 * S21)
    )

    Gamma_S = (Z_S - Z0) / (Z_S + Z0)
    Gamma_L = (Z_L - Z0) / (Z_L + Z0)

    Gamma_in = S11 + (S12 * S21 * Gamma_L) / (1.0 - S22 * Gamma_L)
    gamma_in_mag = abs(Gamma_in)
    input_vswr = (1.0 + gamma_in_mag) / (1.0 - gamma_in_mag)

    denom = (1.0 - S11 * Gamma_S) * (1.0 - S22 * Gamma_L) - S12 * S21 * Gamma_S * Gamma_L
    gt = (
        (1.0 - abs(Gamma_S) ** 2)
        * (abs(S21) ** 2)
        * (1.0 - abs(Gamma_L) ** 2)
        / (abs(denom) ** 2)
    )
    gt_db = 10.0 * math.log10(gt)

    out = {
        "cascade_s21_mag": float(s21_mag),
        "cascade_s21_deg": float(s21_deg),
        "cascade_s11_mag": float(s11_mag),
        "rollett_k": float(rollett_k),
        "delta_mag": float(delta_mag),
        "gt_db": float(gt_db),
        "gamma_in_mag": float(gamma_in_mag),
        "input_vswr": float(input_vswr),
    }
    print(json.dumps(out, indent=2))


if __name__ == "__main__":
    main()

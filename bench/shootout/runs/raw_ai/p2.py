import json
import math
import numpy as np
import scipy.linalg


def hermite_element_matrices(EI, m, h):
    Ke = (EI / (h ** 3)) * np.array(
        [
            [12.0, 6.0 * h, -12.0, 6.0 * h],
            [6.0 * h, 4.0 * h * h, -6.0 * h, 2.0 * h * h],
            [-12.0, -6.0 * h, 12.0, -6.0 * h],
            [6.0 * h, 2.0 * h * h, -6.0 * h, 4.0 * h * h],
        ],
        dtype=float,
    )
    Me = (m * h / 420.0) * np.array(
        [
            [156.0, 22.0 * h, 54.0, -13.0 * h],
            [22.0 * h, 4.0 * h * h, 13.0 * h, -3.0 * h * h],
            [54.0, 13.0 * h, 156.0, -22.0 * h],
            [-13.0 * h, -3.0 * h * h, -22.0 * h, 4.0 * h * h],
        ],
        dtype=float,
    )
    return Ke, Me


def main():
    # Geometry and materials (SI units)
    L = 38.14087751997931e-3
    L_p = 10.0e-3
    b = 10.0e-3

    t_s = 0.40e-3
    E_s = 185.0e9
    rho_s = 7900.0

    t_p = 0.127e-3
    s_11_E = 16.4e-12
    E_p = 1.0 / s_11_E
    d_31 = -171.0e-12
    eps_33_T = 1.50e-8
    rho_p = 7750.0

    # Tip mass
    M_t = 0.017174
    c_t = 0.006
    I_t = 2.494e-7

    # Excitation and load
    f = 24.667
    omega = 2.0 * math.pi * f
    v_rms = 2.8e-3
    v_peak = math.sqrt(2.0) * v_rms
    a_base = omega * v_peak
    zeta_mech = 0.01
    R_L = 220000.0

    # Fatigue limits (MPa)
    S_e_MPa = 220.0
    S_ut_MPa = 620.0

    # Cross-section properties: Region 1 (composite, 0 <= x <= L_p)
    z_n = (E_s * t_s * (0.5 * t_s) + E_p * t_p * (t_s + 0.5 * t_p)) / (
        E_s * t_s + E_p * t_p
    )
    EI_1 = b * (
        E_s * ((t_s ** 3) / 12.0 + t_s * (0.5 * t_s - z_n) ** 2)
        + E_p * ((t_p ** 3) / 12.0 + t_p * (t_s + 0.5 * t_p - z_n) ** 2)
    )
    m_1 = b * (rho_s * t_s + rho_p * t_p)
    h_pc = t_s + 0.5 * t_p - z_n
    y_steel_1 = max(z_n, t_s - z_n)

    # Region 2 (steel only, L_p < x <= L)
    EI_2 = E_s * b * (t_s ** 3) / 12.0
    m_2 = b * rho_s * t_s
    y_steel_2 = 0.5 * t_s

    # Piezoelectric parameters
    e_31 = d_31 / s_11_E
    eps_33_S = eps_33_T - (d_31 ** 2) / s_11_E
    C_p = eps_33_S * b * L_p / t_p
    theta_p = -b * e_31 * h_pc

    # Euler-Bernoulli beam FE mesh
    N1 = 30
    N2 = 90
    N_el = N1 + N2
    h1 = L_p / N1
    h2 = (L - L_p) / N2

    ndof_full = 2 * (N_el + 1)
    K_full = np.zeros((ndof_full, ndof_full), dtype=float)
    M_full = np.zeros((ndof_full, ndof_full), dtype=float)

    Ke1, Me1 = hermite_element_matrices(EI_1, m_1, h1)
    Ke2, Me2 = hermite_element_matrices(EI_2, m_2, h2)

    for e in range(N_el):
        i0 = 2 * e
        sl = slice(i0, i0 + 4)
        if e < N1:
            K_full[sl, sl] += Ke1
            M_full[sl, sl] += Me1
        else:
            K_full[sl, sl] += Ke2
            M_full[sl, sl] += Me2

    # Tip mass contribution at x = L
    M_tip = np.array(
        [
            [M_t, M_t * c_t],
            [M_t * c_t, I_t + M_t * (c_t ** 2)],
        ],
        dtype=float,
    )
    M_full[-2:, -2:] += M_tip

    # Base translation rigid-body mode vector (computed before clamping BC)
    r_full = np.zeros(ndof_full, dtype=float)
    r_full[0::2] = 1.0
    F_base = -(M_full @ r_full)[2:] * a_base

    # Apply clamped BC at x = 0 (w_0 = 0, theta_0 = 0)
    K_sc = K_full[2:, 2:]
    M = M_full[2:, 2:]

    # Coupling vector for theta(L_p) at node N1 (full index 2*N1 + 1 -> sliced 2*N1 - 1)
    theta_vec = np.zeros(ndof_full - 2, dtype=float)
    theta_vec[2 * N1 - 1] = theta_p
    K_oc = K_sc + np.outer(theta_vec, theta_vec) / C_p

    # Natural frequencies
    evals_sc = scipy.linalg.eigvalsh(K_sc, M)
    omega_sc = math.sqrt(float(evals_sc[0]))
    sc_frequency_Hz = omega_sc / (2.0 * math.pi)

    evals_oc = scipy.linalg.eigvalsh(K_oc, M)
    omega_oc = math.sqrt(float(evals_oc[0]))
    oc_frequency_Hz = omega_oc / (2.0 * math.pi)

    # Stiffness-proportional damping matching zeta_mech at omega_sc
    C_mech = (2.0 * zeta_mech / omega_sc) * K_sc

    # Harmonic steady-state response at f = 24.667 Hz
    z_elec = 1j * omega * R_L / (1.0 + 1j * omega * C_p * R_L)
    K_dyn = (
        -(omega ** 2) * M
        + 1j * omega * C_mech
        + K_sc
        + z_elec * np.outer(theta_vec, theta_vec)
    )
    Q = np.linalg.solve(K_dyn, F_base)

    V = z_elec * float(np.real(theta_vec @ Q)) + 1j * 0.0
    V = z_elec * (theta_vec @ Q)
    power_uW = ((abs(V) ** 2) / (2.0 * R_L)) * 1e6
    swing_mm = abs(Q[-2]) * 1e3

    # Peak alternating bending stress in steel shim across all elements
    Q_full = np.concatenate([np.zeros(2, dtype=complex), Q])
    max_stress_Pa = 0.0
    for e in range(N_el):
        h_e = h1 if e < N1 else h2
        y_steel = y_steel_1 if e < N1 else y_steel_2
        q_e = Q_full[2 * e : 2 * e + 4]
        kappa_0 = (
            (-6.0 / (h_e ** 2)) * q_e[0]
            + (-4.0 / h_e) * q_e[1]
            + (6.0 / (h_e ** 2)) * q_e[2]
            + (-2.0 / h_e) * q_e[3]
        )
        kappa_1 = (
            (6.0 / (h_e ** 2)) * q_e[0]
            + (2.0 / h_e) * q_e[1]
            + (-6.0 / (h_e ** 2)) * q_e[2]
            + (4.0 / h_e) * q_e[3]
        )
        kappa_max = max(abs(kappa_0), abs(kappa_1))
        stress_Pa = E_s * y_steel * kappa_max
        if stress_Pa > max_stress_Pa:
            max_stress_Pa = stress_Pa

    alternating_stress_MPa = max_stress_Pa * 1e-6
    sigma_m_MPa = 0.0
    goodman_factor = 1.0 / (
        alternating_stress_MPa / S_e_MPa + sigma_m_MPa / S_ut_MPa
    )

    out = {
        "sc_frequency_Hz": float(sc_frequency_Hz),
        "oc_frequency_Hz": float(oc_frequency_Hz),
        "power_uW": float(power_uW),
        "swing_mm": float(swing_mm),
        "alternating_stress_MPa": float(alternating_stress_MPa),
        "goodman_factor": float(goodman_factor),
    }
    print(json.dumps(out, indent=2))


if __name__ == "__main__":
    main()

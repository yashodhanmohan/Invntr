# `rf_sparam_network` — Design Notes, Conventions, and Sources

## Overview

`rf_sparam_network` is a clean-room, pure-Rust (MIT OR Apache-2.0, `serde_json` and `libm`) two-port RF and microwave network analyzer with four modes:

1. `convert`: Exact $S \leftrightarrow Z \leftrightarrow Y \leftrightarrow ABCD \leftrightarrow T$ two-port conversions and arbitrary complex port-impedance renormalization.
2. `cascade`: Redheffer star-product ($S_A \star S_B$) cascade of arbitrary two-port chains (`s_matrix`, `tline`, `series_z`, `shunt_y`, `attenuator_t`, `attenuator_pi`, `transformer`) with passivity/unitarity diagnostics.
3. `stability_gain`: Rollett $K$, $|\Delta|$, $B_1$, $B_2$, Edwards–Sinsky $\mu$ and $\mu'$, source/load stability circles, MAG vs. MSG, simultaneous conjugate match $(\Gamma_{Ms}, \Gamma_{ML})$, transducer/operating/available power gains, constant gain circles, and noise figure circles.
4. `match`: Lumped reactive $L$-section conjugate matching, single-stub shunt/series tuners, and double-stub shunt tuners with forbidden-region detection.

---

## Primary References

- **K. Kurokawa**, "Power Waves and the Scattering Matrix," *IEEE Trans. Microwave Theory Tech.*, vol. MTT-13, no. 2, pp. 194–202, Mar. 1965. (Power-wave definitions, unequal complex $Z_{0k}$ transformations, reciprocity $Z_{12}=Z_{21} \implies S_{12}=S_{21}$, renormalization.)
- **D. A. Frickey**, "Conversions Between S, Z, Y, h, ABCD, and T Parameters Which Are Valid for Complex Source and Load Impedances," *IEEE Trans. Microwave Theory Tech.*, vol. 42, no. 2, pp. 205–211, Feb. 1994. (Complex-$Z_0$ power-wave two-port parameter conversions used in `convert.rs`.)
- **R. B. Marks and D. F. Williams**, "Comments on 'Conversions Between S, Z, Y, h, ABCD, and T Parameters Which Are Valid for Complex Source and Load Impedances'," *IEEE Trans. Microwave Theory Tech.*, vol. 43, no. 4, pp. 914–915, Apr. 1995; and "A General Waveguide Circuit Theory," *J. Res. Natl. Inst. Stand. Technol.*, vol. 97, no. 5, pp. 533–562, 1992. (Critique and caution distinguishing Kurokawa power waves from traveling/pseudo-waves and showing that direct $S$-parameter cascading with complex $Z_0$ requires conjugate interface impedances.)
- **S. J. Orfanidis**, *Electromagnetic Waves and Antennas* (Rutgers Univ., 1999–2010; Copyright © 1999–2010 by Sophocles J. Orfanidis, Preface Aug. 2010), Ch. 10–13:
  - Ch. 12: Single-stub (`stub1`, Sec. 12.8, Ex. 12.8.1, pp. 504–505), double-stub (`stub2`, Sec. 12.10, pp. 507–509), and $L$-section conjugate matching (Sec. 12.11, Ex. 12.11.1, pp. 511–512: $X_1 = 172.4745\,\Omega$, $X_2 = -71.2372\,\Omega$, $L = 54.90\,\mathrm{nH}$, $C = 4.47\,\mathrm{pF}$; second solution $X_1 = -72.4745\,\Omega$, $X_2 = 51.2372\,\Omega$).
  - Ch. 13: Two-port S-parameters, stability circles & $\mu$-test (Sec. 13.5, Ex. 13.5.1, pp. 538–539), power gains & simultaneous match (Sec. 13.6, Ex. 13.6.1, pp. 544–545; Sec. 13.8, Ex. 13.8.1, pp. 550–554), unilateral gain circles (Sec. 13.10, Ex. 13.10.1, pp. 555–557), operating/available gain circles (Sec. 13.11, Ex. 13.11.1, pp. 559–561), and noise figure circles (Sec. 13.12, Ex. 13.12.1, pp. 565–567).
- **D. M. Pozar**, *Microwave Engineering*, 4th ed. (Wiley, 2012), Ch. 4–5 & 12: Two-port network matrices, matched T/$\pi$ attenuators, quarter-wave lines, double-stub open shunt tuning (Ex. 5.3: $Z_L = 60 - 80j\,\Omega$, $Z_0 = 50\,\Omega$, $d = \lambda/8$, printed 3-significant-figure stub lengths $l_1/\lambda = 0.146$, $l_2/\lambda = 0.204$ and $l_1'/\lambda = 0.482$, $l_2'/\lambda = 0.350$), stability, gain, and noise circles.
- **M. L. Edwards and J. H. Sinsky**, "A New Criterion for Linear 2-Port Stability Using a Single Geometrically Derived Parameter," *IEEE Trans. Microwave Theory Tech.*, vol. 40, no. 12, pp. 2303–2311, Dec. 1992.
- **R. M. Redheffer**, "On the Relation of Transmission-Line Theory to Scattering and Transfer," *J. Math. Phys.*, vol. 41, pp. 1–41, 1962.

---

## Sign and Matrix Conventions

### 1. Kurokawa Power Waves vs. Traveling / Pseudo-Waves (`convert`)

For port $k \in \{1, 2\}$ with reference impedance $Z_{0k}$ satisfying $R_{0k} = \mathrm{Re}(Z_{0k}) > 0$:

$$a_k = \frac{V_k + Z_{0k} I_k}{2\sqrt{R_{0k}}}, \qquad b_k = \frac{V_k - Z_{0k}^* I_k}{2\sqrt{R_{0k}}}$$

Consequences (Kurokawa 1965; Frickey 1994; critique in Marks & Williams 1995):
- Net power entering port $k$ is exactly $\frac{1}{2}(|a_k|^2 - |b_k|^2)$ even when $\mathrm{Im}(Z_{0k}) \ne 0$.
- $S_{kk} = 0$ corresponds to the **conjugate match** $Z_L = Z_{0k}^*$ (not $Z_L = Z_{0k}$, which is the traveling-wave / pseudo-wave convention).
- Reciprocal networks ($Z_{12} = Z_{21}$) strictly satisfy $S_{12} = S_{21}$ for arbitrary complex unequal $(Z_{01}, Z_{02})$.
- Port-impedance renormalization from $(Z_{01}, Z_{02})$ to $(Z'_{01}, Z'_{02})$ uses the direct wave transform $S' = (D_{ba} + D_{bb} S)(D_{aa} + D_{ab} S)^{-1}$, avoiding artificial singularities when $Z$ or $Y$ does not exist (e.g., thru, series, or shunt elements).
- When $\mathrm{Im}(Z_{0k}) \ne 0$, a warning is emitted in both `convert` and `cascade` (for `s_matrix` blocks with complex `z0_port1`/`z0_port2`) reminding the user of the Kurokawa/Frickey power-wave convention and the Marks & Williams (1995) caveat that direct $S$-parameter cascading requires conjugate interface impedances.

### 2. Scattering Transfer Matrix $T$

`rf_sparam_network` uses the standard microwave transfer convention:

$$\begin{bmatrix} b_1 \\ a_1 \end{bmatrix} = T \begin{bmatrix} a_2 \\ b_2 \end{bmatrix}, \qquad T = \frac{1}{S_{21}} \begin{bmatrix} -\Delta & S_{11} \\ -S_{22} & 1 \end{bmatrix}, \quad \Delta = S_{11} S_{22} - S_{12} S_{21}$$

Undefined ($T = \text{null}$ with warning) when $|S_{21}| = 0$.

### 3. $ABCD$ Chain Matrix

$$\begin{bmatrix} V_1 \\ I_1 \end{bmatrix} = \begin{bmatrix} A & B \\ C & D \end{bmatrix} \begin{bmatrix} V_2 \\ -I_2 \end{bmatrix}$$

where $I_1$ enters port 1 and $I_2$ enters port 2 (so $-I_2$ exits port 2). Undefined ($ABCD = \text{null}$ with warning) when $|S_{21}| = 0$.

### 4. Redheffer Star Product (`cascade`)

For blocks $A$ and $B$ referenced to the same real system impedance $Z_0 > 0$:

$$S_{11} = S_{A11} + S_{A12} (1 - S_{B11} S_{A22})^{-1} S_{B11} S_{A21}$$
$$S_{12} = S_{A12} (1 - S_{B11} S_{A22})^{-1} S_{B12}$$
$$S_{21} = S_{B21} (1 - S_{A22} S_{B11})^{-1} S_{A21}$$
$$S_{22} = S_{B22} + S_{B21} (1 - S_{A22} S_{B11})^{-1} S_{A22} S_{B12}$$

Unlike $T$-matrix multiplication, the Redheffer star product remains well-defined when a block has $S_{21} = 0$ (e.g., an ideal isolator or open-circuit section).

### 5. $L$-Section Topology Naming (`match`)

- `shunt_first` (Orfanidis "normal"): shunt reactance across the source port, series reactance toward the load.
- `series_first` (Orfanidis "reversed"): series reactance toward the source, shunt reactance across the load.

---

## Units

All manifest units adhere strictly to Invntr's `units.rs` table:
- Impedance/reactance: `ohm`
- Admittance/susceptance: `1/ohm`
- Frequency: `Hz`
- Phase/electrical length: `deg`
- Physical length: `m`
- Phase velocity: `m/s`
- Capacitance: `F`
- Inductance: `ohm s` ($1\,\mathrm{H} = 1\,\Omega\cdot\mathrm{s}$, since `H` is not a primitive symbol in `units.rs`)
- Dimensionless quantities, reflection magnitudes, dB gains/losses/noise figures, Nepers, and electrical lengths in wavelengths: `1`

---

## Refusals and Warnings

### Hard Refusals (`status: "error"`)
- Non-positive real reference impedance ($\mathrm{Re}(Z_{0k}) \le 0$ or $Z_0 \le 0$).
- Non-positive real load/source resistance in `match` ($\mathrm{Re}(Z_L) \le 0$ or $\mathrm{Re}(Z_S) \le 0$).
- Active termination in `stability_gain` ($|\Gamma_S| \ge 1$ or $|\Gamma_L| \ge 1$) or $|\Gamma_{\mathrm{opt}}| \ge 1$.
- `require_unconditional_mag: true` on a conditionally unstable network ($K \le 1$ or $|\Delta| \ge 1$ or $\mu \le 1$).
- Unachievable constant gain circle (target gain exceeds MAG or unilateral stage maximum) or noise figure target $F_{\mathrm{target}} < F_{\min}$.
- Double-stub forbidden region: normalized load conductance $g_L > g_{\max} = 1 / \sin^2(2\pi d_{\mathrm{sep}}/\lambda)$, or $d_{\mathrm{sep}}/\lambda$ is an integer multiple of $0.5$.
- Singular Redheffer feedback loop ($1 - S_{A22} S_{B11} = 0$) or singular $L$-section / input reflection denominator.
- Ambiguous / conflicting parameters (e.g., specifying both `rn_ohm` and `rn_norm`, both `phase_velocity_mps` and `er_eff`, or both `theta_deg` and `length_m` on a `tline`).

### Non-Fatal Warnings (`warnings: [...]`)
- Complex reference impedance in `convert` or on an `s_matrix` block in `cascade` (Kurokawa 1965 / Frickey 1994 power-wave convention and Marks & Williams 1995 cascading caveat).
- Singular derived representation ($Z$, $Y$, $ABCD$, or $T$ returned as `null` while remaining valid representations are still produced).
- Active network ($\lambda_{\min}(I - S^\dagger S) < 0$) in `convert` or `cascade`.
- Conditionally unstable two-port in `stability_gain` (MAG set to `null`; MSG still reported).
- Unilateral gain circle requested on a bilateral device ($|S_{12}| > 10^{-10}$).
- `l_section` matching without `frequency_hz` (reactances/susceptances returned, concrete $L$/$C$ set to `null`).
- Double-stub load sitting on the forbidden-region boundary ($g_L \approx g_{\max}$).

---

## Limitations

- Single-frequency steady-state linear two-port analysis only; multi-port ($N > 2$) networks, Touchstone (`.s2p`) file parsing, and broadband/multi-section Chebyshev or Bode–Fano synthesis are outside scope.
- `cascade` assumes a uniform real system impedance $Z_0 > 0$ across all internal interfaces; blocks with unequal or complex port impedances must be renormalized via `convert` first.
- `stability_gain` assumes a common real reference impedance $Z_0 > 0$ at both ports (standard transistor datasheet S-parameters) and evaluates passive stability ($|\Gamma_S| < 1, |\Gamma_L| < 1$).
- `match` synthesizes lossless ideal reactive components and lossless TEM transmission-line stubs at a single frequency (no parasitic Q, dispersion, or discontinuity parasitics).

# transducer: notes

The program is `packs/core/src/bin/bench-transducer.rs` (Rust). The manifest runs the compiled
binary `bin/bench-transducer`. That binary is the only file in `hash_files`.

## What it does

It takes a cantilever with a mass at its tip and piezoelectric patches bonded to it. It returns
the numbers a one-mass model needs. All of them refer to the motion of the tip mass's centre.

- Force per volt $\theta$, clamped capacitance $C$, short-circuit stiffness $K$, effective mass,
  forcing mass, coupling $k^2$, short- and open-circuit frequencies.
- The beam's worst bending stress and each patch's peak strain, per mm of motion. With `swing_mm`
  and `strain_limit` it also gives the values at that swing and a pass or fail.
- The same numbers in two blocks that another instrument can take by reference:
  `dynamics.stiffness_N_per_m`, `dynamics.mass_kg`, `dynamics.theta_N_per_V` and
  `dynamics.capacitance_F` (these two only when there is a patch), `dynamics.velocity_rms_mmps`
  (only when `base_velocity_rms_mmps` is given), and `fatigue.alternating_per_mm_MPa` with
  `fatigue.alternating_per_mm_bonded_MPa`.
- `tune_length_to_Hz` finds the free length that gives a short-circuit frequency.

Files written:

- `shape.csv`: one row per element. Position, deflection and slope at the element's start (per
  unit motion of the mass), curvature at both ends, beam stress per mm.
- `scene.glb`: the beam and patches, bent and coloured by surface strain, with a grey clamp and
  tip mass. It is drawn at `swing_mm`, or at 10 % of the free length when no swing is given.

## Method

**Sections.** The beam is a stepped Euler-Bernoulli beam. It is cut at every patch edge. Each piece
gets its own composite section, with $z$ measured from the beam's bottom face:

- neutral axis $z_n = \sum E_i A_i z_i / \sum E_i A_i$;
- $EI = \sum E_i \left( b_i h_i^3/12 + b_i h_i (z_i - z_n)^2 \right)$;
- mass per length $= \sum \rho_i b_i h_i$.

A patch layer's width is `count` times the patch width. A bond layer, if given, has the same width
and carries load.

**Mesh.** Two-node elements with cubic Hermite shapes. `elements` (default 240, at least 20) is
shared out by piece length. Each piece gets its share rounded up, and at least one element.

**Mass.** The consistent Hermite mass matrix. The tip mass is rigid. Its centre sits
`tip_offset_m` ($e$) beyond the end, so it moves $w(L) + e\,w'(L)$. It adds $M_t$, $M_t e$ and
$M_t e^2 + J$ at the end node, where $J$ is `tip_inertia_kg_m2`.

**Stiffness.** No stiffness matrix is assembled.

- A static solve adds up shear and bending moment from the tip back to the clamp. It then
  integrates slope and deflection from the clamp outwards, one element at a time, with the
  end-load formulas of a uniform beam piece.
- Stiffness energies are $\int EI\,w''^2\,dx$, summed element by element from the curvature at the
  two ends of each element.

**Modes.** The two lowest modes come from inverse subspace iteration with 8 vectors. Each pass
applies the static solve to the mass matrix times the vectors, makes them orthonormal
(Gram-Schmidt, twice), and solves the small problem in that subspace (Cholesky, then a Jacobi
eigenvalue solver). It stops when both eigenvalues change by less than $10^{-14}$ of their value,
or after 60 passes. The second mode is reported only as `second_mode_Hz`.

**Shape.** By default the first mode with the tip mass. With `shape=static`, the static shape under
a force at the mass's centre. The constants over the other shape are always in `other_shape`. The
shape $\phi$ is scaled so the mass's centre moves by 1.

**Lumped constants** over $\phi$:

- $K = \int EI\,\phi''^2\,dx$ (short circuit; patches and bond stiffen the beam);
- $M = \phi^T M \phi$ (beam, patches, bond, tip mass);
- forcing mass $= \int \rho A\,\phi\,dx + M_t$;
- $\theta$ per patch layer $= \left| e_{31}\, n\, b_p \sum_{\text{pieces}} (z_p - z_n)\,[\phi'(x_b) - \phi'(x_a)] \right|$,
  with $e_{31} = d_{31} E_p$, $n$ = `count`, and $z_p$ the middle of the patch layer;
- $C$ per patch layer $= \varepsilon_{33}^S\, n\, b_p\, l_p / h_p$, with
  $\varepsilon_{33}^S = \varepsilon_{33}^T - d_{31}^2 E_p$, or $\varepsilon_{33}^S$ given directly.

**Wiring.** Each layer's $\theta$ is taken as positive, so polarities add.

- Parallel: $\theta = \sum \theta_i$, $C = \sum C_i$.
- Series: $C = 1/\sum (1/C_i)$, $\theta = C \sum (\theta_i / C_i)$.

**Frequencies.** $f_{sc} = \sqrt{K/M}/2\pi$, $k^2 = \theta^2/(K C)$, $f_{oc} = f_{sc}\sqrt{1 + k^2}$.

**Stress and strain.** All per mm of the mass's motion.

- Beam stress: $E_{beam}\,|\kappa|$ times the distance from the neutral axis to the farther beam
  face, at the worst element end.
- Patch strain: $|\kappa|$ times the distance from the neutral axis to the patch's outer face.
- `stress_per_mm_bare_MPa`: the same bending moment $EI\,\kappa$ put on the bare beam section, as
  if the patch carried none. `fatigue.alternating_per_mm_MPa` is this figure. The reason: the
  model assumes a perfect bond, but a real bond line picks up load over some distance from a patch
  end. The beam next to a patch end or the clamp can then carry the whole moment alone.

**Forcing mass.** `dynamics` uses one mass for inertia and for base forcing. A beam's own mass is
forced by $\int \rho A \phi$, not $\int \rho A \phi^2$. `forcing_ratio` is forcing mass over
effective mass. With `base_velocity_rms_mmps`, `dynamics.velocity_rms_mmps` is that velocity times
the ratio. A warning is given when the ratio is more than 2 % from 1.

**Length tuning.** Brent's method (bisection, secant and inverse quadratic steps), implemented in
the source file, on $f_{sc}(L)$ minus the target. The range is `tune_length_range_m`, or half to
twice `length_m`. Its lower end is raised to the far end of the last patch. Tolerances:
$10^{-12}$ m absolute, $10^{-13}$ relative, at most 200 steps. The run fails if the range does not
bracket the target. Patches stay where they are.

**Patch edges.** An edge closer than $2 \times 10^{-4} L$ to the clamp, the beam's end or another
patch's edge is moved onto it. Each move is listed in `warnings`. A patch that runs past the free
length, or two patches that overlap on one face, fail the run.

**Built-in patch materials** (constants in the source; any patch field overrides them):

| | $d_{31}$ | Stiffness | $\varepsilon_{33}^T$ | Density |
|---|---|---|---|---|
| PZT-5A | $-171$ pC/N | $s_{11}^E = 16.4 \times 10^{-12}$ m²/N | $1.50 \times 10^{-8}$ F/m | 7750 kg/m³ |
| PVDF | 23 pC/N | $E = 3$ GPa | $12\,\varepsilon_0$ | 1780 kg/m³ |

## Known answers (9 cases in the manifest)

| Case | Known answer | Tolerance |
|---|---|---|
| Bare cantilever, static shape | $K = 3EI/L^3 = 500$ N/m; effective mass $M_t + \frac{33}{140} mL$; forcing mass $M_t + \frac{3}{8} mL$; root stress 30 MPa/mm, bonded and bare | $10^{-6}$ |
| Bare cantilever, first mode, no tip mass | $f = 1.87510407^2/(2\pi)\,\sqrt{EI/(mL^4)} = 81.799$ Hz; modal mass at the tip $mL/4$ | $10^{-5}$ |
| Point tip mass, first mode | root of $1 + \cos\lambda\cosh\lambda + \mu\lambda(\cos\lambda\sinh\lambda - \sin\lambda\cosh\lambda) = 0$ with $\mu = 1.282$: 32.6967 Hz | $10^{-6}$ |
| Two-layer section over the whole length, static | $z_n$ and $EI$ of the section; $K = 3EI/L^3$; $\theta = \lvert e_{31}\rvert\,b\,(z_p - z_n)\cdot 3/(2L)$; $C = \varepsilon_{33}^S b L/h_p$ | $z_n$, $EI$, $C$: $10^{-12}$; $K$, $\theta$: $10^{-6}$ |
| Stepped beam: built-in PZT-5A patch, $8 \times 15 \times 0.2$ mm from 5 mm, on 0.5 mm steel, static | compliance and the patch's slope difference from $M/EI$ integrated piece by piece; $\theta$, $C$ and the section by hand; root stress $K \cdot 1\,\mathrm{mm} \cdot L\,(h/2)/I$ | section, $C$: $10^{-12}$; rest: $10^{-6}$ |
| PZT-5A bimorph on brass, 12 g tip mass, parallel | $C = 2\,\varepsilon_{33}^S b L/h_p$. $k^2$ and $f_{sc}$ are pinned to an earlier run of this instrument in series wiring, not to a closed form | $C$: $10^{-12}$; pinned values: $10^{-9}$ |
| Tune a bare cantilever to 100 Hz | $L = \sqrt{1.8751^2/(2\pi f)\,\sqrt{EI/m}} = 90.4428$ mm | $L$: $10^{-5}$; frequency: $10^{-7}$ |
| Tip mass centre 20 mm beyond the end, static | $K = 3EI/((L+e)^3 - e^3) = 290.698$ N/m; root moment $F(L+e)$: 20.930 MPa/mm | $10^{-6}$ |
| PVDF unimorph on steel, 2.6 g tip mass, taken as a point on a rigid 2 mm arm | measured first resonance 18.7 Hz | 3 % |

No case checks these features: the tip mass's rotary inertia, the bond layer, `count`, series
wiring, edge snapping, the strain judgement (`swing_mm` with `strain_limit`), the built-in PVDF
constants, and `dynamics.velocity_rms_mmps`.

## Sources

Only numbers were taken from the papers below. No code came from them.

| What | Source | Licence |
|---|---|---|
| PZT-5A $s_{11}^E$, $d_{31}$, $\varepsilon_{33}^T$ and density (Tables 2 and 5) | Sensors 11 (2011) 7285, doi 10.3390/s110707285 | CC BY |
| PVDF $d_{31}$, $E$, density (Table 2) | Micromachines 15 (2024) 274, doi 10.3390/mi15020274 | CC BY |
| PVDF relative permittivity 12 | J. Mater. Chem. A (2017), doi 10.1039/c6ta09590a | not checked |
| Bimorph and PVDF unimorph inputs (Tables 1 and 2); the unimorph's measured 18.7 Hz (section 3.3) | Z. Machu, O. Rubes, O. Sevecek, Z. Hadas, Sensors 21 (2021) 6759, doi 10.3390/s21206759 | CC BY 4.0 |
| The bimorph's published resonances: compared with, read only, not stored | A. Erturk, D. J. Inman, Smart Mater. Struct. 18 (2009) 025009, doi 10.1088/0964-1726/18/2/025009 | read only |

The closed forms in the cases are Euler-Bernoulli beam results. The manifest names no book for
them.

The numerical routines (static solve, subspace iteration, Cholesky, Jacobi, Gram-Schmidt, Brent)
are written in the source file. The file records no outside origin for them.

## Third-party code

- `serde_json` (MIT OR Apache-2.0): reads the request, writes the result.
- `bench-protocol` and `bench-scene`: crates of this repository. `bench-protocol` depends on
  `libm` (MIT) through `bench-portable-math`. `bench-scene` depends on `gltf`
  (MIT OR Apache-2.0).
- The pack also lists `image` and `serde`. This program does not call them directly.

## What the model does not cover

1. **Bending in one plane only, with $E$, not the plate modulus $E/(1-\nu^2)$.** No shear and no
   rotary inertia of the beam. A wide strip is held flat across its width by the clamp, which
   stiffens it near the root. That is not modelled.
2. **Perfect bond.** Plane sections stay plane through the whole stack. No shear lag, no peel at
   patch ends, no stress concentration there. The bare-section stress is the bound for the beam.
3. **31 mode only.** Electrodes cover each whole patch, the field is through the thickness, the
   piezoelectricity is linear. No dielectric or mechanical loss. Damping belongs to `dynamics`.
4. **Polarities add.** If the curvature changes sign under a patch, its charge partly cancels.
   $\theta$ counts the net and a warning is given.
5. **The clamp is rigid.** Its compliance and the stress at its edge are not modelled. A warning
   is given when a patch starts at the clamp.
6. **The tip mass is rigid and is a point at its centre**, unless a rotary inertia is given. The
   scene draws it as a cube of density 7900 kg/m³, for looks only.
7. **One mode.** The open-circuit frequency is the single-mode estimate $f_{sc}\sqrt{1+k^2}$.
8. **No stacked patches.** Two patches on the same face at the same place are refused.
9. **No strain limit of its own.** `strain_limit` is whatever the user gives.

## `hv2/runs.sh`

The folder `hv2/` holds one file, the zsh script `runs.sh`. It chains `transducer` and `dynamics`
for one candidate spring. It was written for the `bench` command line and needs `BENCH_LAB`,
`BENCH_INSTRUMENTS` and `BENCH_BIN_DIR` set, both instruments admitted, and `python3` to read run
ids out of the JSON replies.

Inputs in the script:

- Beam: $E$ 185 GPa, $0.40 \times 10$ mm, 7900 kg/m³, free length 42 mm, tip mass 16.7 g.
- Patch, $10 \times 10$ mm at the root: PZT-5A 0.127 mm on one face, the same on both faces, or PVDF
  0.052 mm on one face.

Steps in the script:

1. Four single runs at 42 mm: one PZT-5A patch; the same with the mass's centre 5 mm beyond the
   end; two patches; one patch with the static shape.
2. For each of the three designs: tune the length to 24.667 Hz within 30 to 80 mm, with a base
   velocity of 2.8 mm/s RMS.
3. Run `dynamics` (sine, $\zeta = 0.01$) at 24.667 Hz with the best load, then at 24.371 and
   24.963 Hz with that load, then at 24.667 Hz with the base velocity scaled by the forcing ratio.
4. Run `transducer` again at the tuned length with the swing from `dynamics`.
5. A tolerance sweep on the tuned one-patch design, 200 draws, seed 1: thickness normal with
   sd 0.01 mm, length normal with sd 0.1 mm, patch start uniform from 0 to 0.3 mm. Then each of
   the three alone, 100 draws, seed 2.

**The patch strain limit in the script, `strain_limit=5e-4` (500 µε), is an assumption. It has no
source.** A limit for a PZT-5A sheet under cyclic load should come from the supplier. The PVDF
design is run without a limit.

No results are given here. The results once written in this file came from the earlier Python
version and have not been run again with this program.

## History

The first version of this instrument was a Python script, `run.py`, on NumPy and SciPy
(`scipy.linalg.eigh` for the modes, `scipy.optimize.brentq` for the length). That file is deleted.
The comparison with the bimorph's published resonances (agreement within 0.4 %, as the manifest's
bimorph case says) was made with that version. It has not been repeated with this program.

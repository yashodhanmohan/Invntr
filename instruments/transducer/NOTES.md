# transducer: notes for the master (W7)

## What it is

`instruments/transducer/` holds `run.py`, `instrument.json`, `hv2/runs.sh` (the named case as a
script) and this file. It is Python, run with `uv run --script`, pinned `numpy==2.3.2` and
`scipy==1.16.1`, the same pins as `dynamics`. It uses `_lib/bench_scene.py` (listed in
`hash_files`) and nothing outside its folder.

It takes a cantilever with a mass at its tip and piezoelectric patches bonded to it. It returns the
numbers a one-mass model needs, referred to the motion of the tip mass's centre:

- force per volt θ, the clamped capacitance, the short-circuit stiffness (beam and patches),
  the effective mass, the forcing mass, the coupling k², and the short- and open-circuit frequencies;
- the beam's worst bending stress and each patch's peak strain, per mm of motion, with a pass/fail
  at a given swing against a given strain limit;
- the same numbers in blocks a reference reaches: `@run:dynamics.theta_N_per_V`,
  `dynamics.capacitance_F`, `dynamics.stiffness_N_per_m`, `dynamics.mass_kg`,
  `dynamics.velocity_rms_mmps` (see the forcing mass below), and
  `@run:fatigue.alternating_per_mm_MPa`.

`tune_length_to_Hz` finds the free length that gives a short-circuit frequency, as a run.
`swing_mm` accepts `@run:swing_mm` from `dynamics` and returns stress and strain at that swing.
Files written: `shape.csv` (the shape, slope, curvature and stress along the beam) and `scene.glb`
(the beam, patches and mass, bent by the swing and coloured by surface strain, with grey metal
clamp and mass).

## Method, and why

**The beam.** A stepped Euler-Bernoulli beam. It is cut wherever the layup changes. Each piece
gets its own composite section:

- neutral axis z_n = Σ E_i A_i z_i / Σ E_i A_i;
- EI = Σ E_i (b_i h_i³/12 + b_i h_i (z_i − z_n)²);
- mass per length = Σ ρ_i b_i h_i.

The beam is meshed with cubic Hermite elements, about 240 over the length plus every piece
boundary.

- **Why finite elements and not a closed form:** a patch at the root makes the beam stepped. A
  tip mass whose centre sits beyond the end, and two patches of different length, are the cases a
  builder will try next. One method covers them all and stays exact where closed forms exist.
  Cubic elements give the static tip-load shape of a stepped beam exactly; the first mode
  converges as h⁴.

**The tip mass** is rigid. Its centre sits `tip_offset_m` beyond the end, so it moves
w(L) + e·w′(L). A rotary inertia about its centre is optional.

**The shape.** By default, the first mode of the beam with the tip mass. On request, the static
shape under a force at the mass's centre. Both are always reported (`other_shape`).

- For HV-2 the choice does not matter: the two frequencies differ by 0.0005 %. The tip mass
  (16.7 g) is 12 times the beam with patch (1.43 g).
- It matters for Erturk and Inman's bimorph (8.59 g of beam against a 12 g mass): 45.703 Hz by
  the mode, 45.717 Hz by the static shape.

The shape is scaled so the mass's centre moves 1 m. The lumped constants are energy-consistent
over that shape:

- K = φᵀKφ (short circuit, patches stiffening included);
- M = φᵀMφ;
- forcing mass = ∫ρAφ dx + M_tip;
- θ per patch layer = e31 · b_p · Σ_pieces (z_p − z_n) · [φ′(x_b) − φ′(x_a)], with e31 = d31·E_p
  (beam theory, stress along the beam only);
- C per patch layer = ε33S · b_p · l_p / h_p, with ε33S = ε33T − d31²·E_p (the beam's clamped
  value), or ε33S given directly.

Wiring:

- parallel: θ = Σθ_i, C = ΣC_i;
- series: C = 1/Σ(1/C_i), θ = C·Σ(θ_i/C_i).

Polarities are taken to add. The frequencies and k²:

- f_sc = √(K/M)/2π;
- f_oc = f_sc·√(1+k²);
- k² = θ²/(K·C), which is `dynamics`' `coupling_k2` convention.

**Stress.** The bending stress at the beam's outer fibre is E_s·κ·(z − z_n), taken at its worst
point along the beam. The patch strain is taken at its outer face. Both are per mm of the mass's
motion.

A second beam stress, `stress_per_mm_bare_MPa`, puts the same bending moment on the bare beam
section, as if the patch carried none. **That bound is what the `fatigue` block passes on.** The
reason, found in the sweep:

- With a perfect bond and the patch starting exactly at the clamp, the steel under the patch is
  relieved: 52.97 MPa/mm, peaking at the patch's far end.
- Move the patch 10 µm away from the clamp and the bare steel at the root carries the full root
  moment: about 66–68 MPa/mm.
- A real bond line has shear lag: the patch takes up its load over a few patch thicknesses. So the
  steel near the clamp is effectively bare whatever the drawing says. The bonded figure is
  optimistic; the bare figure is the safe one.

**Why the forcing mass matters.** `dynamics` uses one mass for inertia and for the base forcing.
A beam's own mass is forced by more than its effective share (∫ρAφ against ∫ρAφ²).

- `forcing_ratio` = forcing / effective mass: 1.011 for HV-2, 1.085 for Erturk and Inman.
- Given `base_velocity_rms_mmps`, the instrument returns `dynamics.velocity_rms_mmps` scaled by
  that ratio, so the one mass is forced as the beam is. For HV-2 that is 2.8 → 2.83 mm/s, and
  +2.3 % in power.
- It warns when the ratio is more than 2 % from 1.

## Assumptions a builder would trip on

1. **Euler-Bernoulli bending in one plane, with E (not the plate modulus E/(1−ν²)); no shear or
   rotary inertia of the beam.** The strip is 10 mm wide, 0.4 mm thick and about 4.4 widths long,
   so it sits between a beam and a plate.
   - Free edges far from the clamp bend as a beam. Near the clamp, though, the clamp stops the
     strip curling across its width, which stiffens it.
   - That is not modelled. The upper bound (by hand) is a stiffness up to 1/(1−ν²) ≈ 1.10 times
     higher and a frequency up to about 5 % higher. The likely effect is a few percent at most,
     not checked against cantilever-plate tables.
   - The Erturk and Inman bimorph (31.8 mm wide, 50.8 mm long, so wider for its length than HV-2)
     came out 0.2 % from its measured frequency with E. That suggests the effect is small, but it
     does not prove it.
   - It is bigger than the motor's ±1.2 % band, so the length must be trimmed on the real part
     anyway (see the sweep).
2. **Perfect bond. The patch and any bond layer carry load** (plane sections stay plane through
   the whole stack). There is no shear lag and no peel at the patch ends. The bare-section stress
   above is the bound for that.
3. **Patch stiffness and mass are included** in K and M. The effective mass counts them.
4. **31 mode only, electrodes covering each whole patch,** field through the thickness, linear
   piezoelectricity, no dielectric or mechanical loss. The mechanical damping belongs to
   `dynamics` (ζ = 0.01 is assumed in the named case).
5. **Polarities add.** If the curvature changed sign under a patch, its charge would partly
   cancel; this is warned. It does not happen in a first mode with a tip mass.
6. **The clamp is rigid at the clamp line.** Clamp compliance would lower the frequency; a real
   clamp edge concentrates stress. Neither is modelled; a warning is given when a patch starts at
   the clamp.
7. **The tip mass is rigid, a point at its centre** unless a rotary inertia is given. The scene
   draws it as a cube of steel density, for looks only.
8. **One mode.** The open-circuit frequency is the single-mode estimate √(1+k²)·f_sc. The second
   mode is reported (about 710 Hz for HV-2), far from the drive.
9. **Patch edges closer than 2e-4·L** (about 9 µm on HV-2) to the clamp, the end or another edge
   are moved onto it, and this is warned. A sliver of a few micrometres made the stiffness matrix
   singular in practice; the first sweep crashed once on a 0.5 µm sliver before this was fixed.

## Admission (all pass; agent lab `lab/agents/transducer`)

| Case | Known answer | Tolerance, why |
|---|---|---|
| Bare cantilever, static shape | K = 3EI/L³ = 500 N/m; effective mass M_t + 33/140·mL; forcing mass M_t + 3/8·mL; root stress 30 MPa/mm (bonded and bare) | 1e-6: round-off in the stiffness solve at 240 elements (the shape itself is exact) |
| Bare cantilever, first mode, no tip mass | f = 1.87510²/2π·√(EI/mL⁴) = 81.799 Hz; modal mass at the tip mL/4 | 1e-5: mesh |
| Cantilever with a point tip mass, first mode | root of 1 + cos λ cosh λ + μλ(cos λ sinh λ − sin λ cosh λ) = 0, μ = 1.282: 32.6967 Hz | 1e-6 |
| Two-layer section (steel 1 mm + piezo 0.5 mm, whole length), static | z_n, EI of the two-layer section; K = 3EI/L³; θ = \|e31\|·b·(z_p − z_n)·3/(2L) from the tip-load shape's slope; C = ε33S·b·L/h_p | z_n, EI, C 1e-12; K, θ 1e-6 |
| Stepped beam: PZT-5A (built-in) 8 × 15 × 0.2 mm from 5 mm on 0.5 mm steel, static | compliance and the patch's slope difference by integrating M/EI piecewise (SciPy quad, by hand); θ, C, piece section; root stress K·1 mm·L·(h/2)/I | 1e-6 |
| A published PZT-5A bimorph with a tip mass (Erturk and Inman 2009), model and measurement | **not an admission case any more** (master, 2026-11-22): the published resonances are in a free-to-read copy only, so they are compared, not kept. In the agent's lab the instrument came within 0.05 % of the paper's model and 0.4 % of its measurement | |
| Same bimorph in parallel | C = 2·ε33S·b·L/h_p; k² and frequencies equal to the series case | 1e-12, 1e-9 (an invariant: wiring cannot change the coupling) |
| Tune the length of a bare cantilever to 100 Hz | L = √(1.8751²/(2πf)·√(EI/m)) = 90.4428 mm | 1e-5 mesh; the frequency hit to 1e-7 (eigenvalue round-off) |
| Tip mass centre 20 mm beyond the end of a bare cantilever, static | the centre moves F((L+e)³ − e³)/(3EI): K = 290.698 N/m; root moment F(L+e): 20.930 MPa/mm | 1e-6 |
| PVDF unimorph on steel, 2.6 g tip mass over its last 4 mm (Sensors 21 (2021) 6759, CC BY, Tables 1–2, section 3.3) | measured first resonance 18.7 Hz | 3 %: the mass's shape is not given. As a point on a rigid 2 mm arm we get 19.11 Hz (+2.2 %); as a point at the end of a 69.9 mm beam, 18.96 Hz (+1.4 %, a scratch run, not journalled). Their own model is also "slightly higher" |

**Implemented but not admitted on any case:** rotary inertia of the tip mass, the bond layer,
`count` (patches side by side), series wiring of unequal patches, edge snapping, and the scaled
`dynamics.velocity_rms_mmps`.

**The published bimorph, what we get (our numbers only):**

| | Short circuit | Open circuit | Overhang mass |
|---|---|---|---|
| This instrument | 45.703 Hz | 48.224 Hz | 8.59 g |
| The paper's model | within 0.05 % | within 0.05 % | |
| The paper's measurement | ours is 0.23 % higher | ours is 0.36 % lower | within 0.2 % |

- k² = 0.1134, θ = 2.33 mN/V and C = 41.3 nF in series. In parallel, 4.65 mN/V and 165 nF.
- The tip mass is a point at the end, as in their formulation.
- Their peak power (23.9 mW/g², a peak, not a mean, at 35 kΩ) was not made an admission case.
  It is a `dynamics` quantity, and it needs a forcing mass different from the inertial mass
  (ratio 1.085 here).
- **Sensors 21 (2021) 6759, Table 3** reduced the same bimorph with an approximate shape. Their
  figures against ours (not an admission case):

  | | Sensors 21, Table 3 | This instrument |
  |---|---|---|
  | Effective mass | 14.1 g | 14.04 g |
  | Forcing | 0.151 N/g, i.e. 15.4 g | 15.24 g |
  | C | 41.2 nF | 41.26 nF |
  | θ | 2.20 mN/V | 2.33 mN/V |
  | K | 1218 N/m (46.8 Hz) | 1158 N/m (45.70 Hz) |

  Their K and θ are stiffer, and they say their shape is.

## The named case: HV-2's candidate spring

The spring is 1.4310 spring steel: E 185 GPa, density 7900 kg/m³, 0.40 × 10 mm, with a 16.7 g tip
mass. The patch is PZT-5A, 10 × 10 × 0.127 mm, at the root. `dynamics` is driven by a sine at
2.8 mm/s RMS with ζ = 0.01. Run ids are in the agent lab `lab/agents/transducer`, study
"HV-2 transducer (final)". The script is `hv2/runs.sh`.

| Run | What |
|---|---|
| r1062–r1072 | admission (11 cases) at the final hash |
| r1073 | one PZT-5A patch, 42 mm, point mass at the end |
| r1074 | the same with the mass's centre 5 mm beyond the end |
| r1075 | two PZT-5A patches (both faces, parallel), 42 mm |
| r1076 | one patch, static tip-load shape |
| r1077 / r1083 / r1089 | tuned to 24.667 Hz: one PZT-5A / two PZT-5A / one PVDF |
| r1078 / r1084 / r1090 | `dynamics` 24.667 Hz, best load |
| r1079 / r1085 / r1091 | `dynamics` 24.371 Hz at that load |
| r1080 / r1086 / r1092 | `dynamics` 24.963 Hz at that load |
| r1081 / r1087 / r1093 | `dynamics` 24.667 Hz, base vibration x forcing ratio |
| r1082 / r1088 / r1094 | stress and strain at the 24.667 Hz swing (`swing_mm` by reference) |
| r1095 | the tuned one-patch design with its length by reference (the sweep's base) |
| r1096 | tolerance sweep, 200 draws (members r1097–r1296) |
| r1297 / r1398 / r1499 | one at a time, 100 draws each: thickness / length / patch position |

The study "HV-2 transducer" in the same lab holds superseded runs: an earlier code with a
singular-matrix crash, and sweep r0077 with a 58 kHz member. Ignore it.

Results (the numbers are the runs'):

**At 42 mm, one patch, point mass at the end:**

- f_sc 27.06 Hz, f_oc 27.31 Hz;
- θ 0.305 mN/V, C 10.4 nF, K 491.3 N/m, effective mass 17.00 g, k² 0.0182;
- beam stress 59.0 MPa/mm (bonded) and 77.6 MPa/mm (bare bound), patch strain 421 µε/mm.

**With the mass's centre 5 mm beyond the end, f_sc falls to 22.73 Hz (−16 %)** and k² to 0.0165.
Where the mass's centre really is decides the tuning: the drawing must fix it, or the length must
be tuned with it. The run without rotary inertia also warns that a 16.7 g block has some.

**Two patches (both faces, parallel), 42 mm:** f_sc 29.04 Hz, k² 0.0260.

**Static shape instead of mode:** 27.0596 Hz against 27.0594 Hz, so the shape choice does not
matter here.

**Step 1, length tuned to f_sc = 24.667 Hz:**

| Design | Free length | f_oc | θ | C | K | k² |
|---|---|---|---|---|---|---|
| One PZT-5A | 44.513 mm | 24.880 Hz | 0.2714 mN/V | 10.41 nF | 408.7 N/m | 0.0173 |
| Two PZT-5A | 46.344 mm | 24.955 Hz | 0.4471 mN/V | 20.81 nF | 408.8 N/m | 0.0235 |
| One PVDF 52 µm | 41.749 mm | 24.668 Hz | 0.00235 mN/V | 0.201 nF | 408.6 N/m | 6.7e-5 |

**Step 2, through `dynamics` by reference.** The load is the best at 24.667 Hz and is kept at the
other two speeds. The budget is 30 µW. Every reference unit was checked by the kernel.

| Design | Best load | Power at 24.371 Hz | Power at 24.667 Hz | Power at 24.963 Hz | Swing at 24.667 Hz | Beam stress at swing (bonded / bare) | Patch strain at swing |
|---|---|---|---|---|---|---|---|
| One PZT-5A | 469 kΩ | 97.9 µW | **204.5 µW** | 158.1 µW | 0.880 mm | 46.6 / 60.3 MPa | 327 µε |
| Two PZT-5A | 201 kΩ | 113.9 µW | **223.5 µW** | 184.2 µW | 0.811 mm | 45.3 / 57.8 MPa | 242 µε |
| One PVDF | 32.1 MΩ | 0.70 µW | **1.74 µW** | 0.73 µW | 1.275 mm | 81.4 / 81.8 MPa | 552 µε |

- With the base vibration scaled by the forcing ratio (2.83 mm/s), the power at 24.667 Hz is
  209.1, 228.6 and 1.77 µW.
- **PZT-5A clears the 30 µW budget by more than 3× at all three speeds, with one patch.** PVDF
  misses it by 17× at the best point.
- The swing with PZT is 0.88 mm. The patch strain, 327 µε, is under the **assumed** limit of
  500 µε.
- The 500 µε figure is the agent's assumption, with no source. The limit for a PZT-5A sheet in
  tension under cyclic load should come from the supplier before anyone relies on it.
- PVDF swings further (it takes almost no energy out), so the steel sees 81 MPa.

**Step 4, tolerance sweep** on the tuned one-patch design (200 draws, seed 1):

- Inputs: thickness normal 0.40 mm, sd 0.01 mm; free length normal 44.513 mm, sd 0.1 mm; patch
  start uniform 0–0.3 mm from the clamp (it cannot move under the clamp). Each ± was read as one
  standard deviation.
- Result: **f_sc mean 24.67 Hz, sd 0.84 Hz, 5–95 % range 23.40–26.13 Hz. Only 29 % of builds
  (95 % interval 23–36 %) land within the motor's ±1.2 % band (24.371–24.963 Hz).**
- k² stays at 0.0168–0.0176. The bare-section stress is 66–71 MPa/mm.
- **Thickness dominates:**

  | Varied alone (100 draws) | f_sc sd | Share in band |
  |---|---|---|
  | Thickness | 0.757 Hz | 32 % |
  | Free length | 0.078 Hz | 100 % |
  | Patch position | 0.012 Hz | 100 % |

  By hand: f ∝ h^1.5 when the tip mass dominates the mass, so 2.5 % of thickness gives about
  3.75 % of frequency.
- **The spring needs a trim (a sliding clamp or a trim mass) or a much tighter thickness.** As
  drawn, about 7 builds in 10 fall outside the band. By hand, keeping 95 % inside ±1.2 % from
  thickness alone needs an sd of about 0.4 % (±0.003 mm at two sd); nothing was run at that
  tolerance.
- Off-band power was run only at ±1.2 %: 98–158 µW.
- **The power is lopsided:** 98 µW at 1.2 % low against 158 µW at 1.2 % high. With the load
  fixed at 24.667 Hz's best, the loaded resonance sits between f_sc and f_oc (24.880 Hz), above
  the short-circuit frequency the length was tuned to. Tuning the loaded peak, not f_sc, onto the
  motor's speed would centre the band.

## What is not done or not trusted

- **The patch strain limit (500 µε) is assumed**, not sourced. PVDF was not judged.
- **No `fatigue` run.** The block is there (`@run:fatigue.alternating_per_mm_MPa`, the bare-section
  bound), but 1.4310's endurance limit should come from `material`, which was not run here.
- **Not modelled:**
  - the clamp's compliance and its edge concentration;
  - stress concentration at a patch's ends;
  - the bond line's shear lag (bounded by the bare stress, not computed);
  - the tip mass's rotary inertia in the named case (it is an input; the 16.7 g block's real size
    was not known).
- **The single-mode open-circuit estimate** has not been checked against a two-mode solution.
  Erturk and Inman agree to 0.05 % on theirs.
- **Dynamics' ζ = 0.01 is assumed**, as in R0. Power scales roughly as 1/ζ near resonance.
- **Licences, which the master should decide on:**
  - The Erturk and Inman bimorph's inputs (geometry, materials, tip mass) are restated in
    **Sensors 21 (2021) 6759, Tables 1 and 2 (CC BY)**, read through Europe PMC and the NCBI
    E-utilities. They are cited from there.
  - The bimorph's published resonances and overhang mass come only from Erturk and Inman's own
    paper, read from the PDF on the first author's lab site
    (ssdsl.gatech.edu), which is IOP's typeset version (© 2009 IOP Publishing), not an accepted
    manuscript.
  - **Master's ruling (2026-11-22):** "free to read: read only" covers cited numbers. The two
    cases that expected the paper's figures are removed from the manifest and the figures from
    this file; the comparison is reported as agreement only. The PVDF unimorph case (CC BY,
    measured), the closed forms and the bimorph's series/parallel case still admit the method.
  - The PVDF permittivity (ε_r 12, from the J. Mater. Chem. A 2017 review, doi
    10.1039/c6ta09590a) is taken as `dynamics/hv1/patch_constants.py` cites it. Its licence was not
    re-checked.
- **A Sensors 11 (2011) 7285 discrepancy:** Table 5 gives ε33 = 1.50e-8 F/m for PZT-5A, while
  Table 2 (the patch) gives 1.53e-8. `patch_constants.py` cites Table 5 but uses 1.53e-8 (that is
  Table 5's ε11). This instrument uses Table 5's 1.50e-8, which gives 2 % less capacitance.
- **NOTES.md is part of the admission hash,** so run ids cannot be written in after the runs
  without making them stale. Instead, the full case was rehearsed (r0524–r1061, same inputs,
  identical numbers) to learn how many ids it takes. This file was then written with the ids the
  final pass would get, and the instrument was admitted and run once more with nothing journalled
  in between. The final report states whether the ids matched and what `bench stale` says.

## Provenance rows for `PROVENANCE.md`

| What | Source | Licence | URL / version | Use |
|---|---|---|---|---|
| Eigen solver, root search | SciPy `scipy.linalg.eigh`, `scipy.optimize.brentq` | BSD-3-Clause | 1.16.1 (PyPI wheel) | wrapped |
| Arrays | NumPy | BSD-3-Clause | 2.3.2 | wrapped |
| PZT-5A s11E, d31, ε33T (Table 5), density 7750 kg/m³ (Table 2) | Sensors 11 (2011) 7285, doi 10.3390/s110707285 | CC BY | https://pmc.ncbi.nlm.nih.gov/articles/PMC3231675/ (read through the NCBI E-utilities efetch XML) | numbers, with citation |
| PVDF d31 23 pC/N, E 2–4 GPa (3 taken), density 1780 kg/m³ (Table 2) | Micromachines 15 (2024) 274, doi 10.3390/mi15020274 | CC BY | https://pmc.ncbi.nlm.nih.gov/articles/PMC10891705/ (E-utilities) | numbers, with citation |
| PVDF ε_r 12 | J. Mater. Chem. A (2017), doi 10.1039/c6ta09590a, as cited by `dynamics` | not re-checked | | number, with citation |
| Bimorph and PVDF unimorph inputs (Tables 1, 2), unimorph measured 18.7 Hz (section 3.3) | Z. Machu, O. Rubes, O. Sevecek, Z. Hadas, Sensors 21 (2021) 6759, doi 10.3390/s21206759, PMC8539789 | CC BY 4.0 | https://pmc.ncbi.nlm.nih.gov/articles/PMC8539789/ (E-utilities efetch) | numbers, with citation |
| The published bimorph's resonances and overhang mass (compared with, not kept) | A. Erturk, D. J. Inman, Smart Mater. Struct. 18 (2009) 025009, doi 10.1088/0964-1726/18/2/025009 | © IOP; read from the author's lab copy; read only | https://www.ssdsl.gatech.edu/wp-content/uploads/2012/11/SMS_2009.pdf |

## Line for `BENCH.md`'s instrument table

| `transducer` | A cantilever with a tip mass and bonded piezo patches reduced to the one-mass numbers `dynamics` takes (force per volt, clamped capacitance, stiffness, effective and forcing mass, k², short- and open-circuit frequencies), with the beam's stress and the patch's strain per mm of swing; stepped composite beam, first mode or static shape, series or parallel, length tuned to a frequency; the beam bent and coloured by strain in 3D (Python) | written for the Bench (roadmap W7) |

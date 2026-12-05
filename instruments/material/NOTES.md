# material: notes

## What the program does

`bin/bench-material` is a compiled Rust program (`packs/core/src/bin/bench-material.rs`). It reads
`library.json` from this folder at run time. It has four actions.

- **`list`**: the materials in the library, with their sources.
- **`library`** (with `material`): one built-in material. Every value is stored as printed, with its
  unit, and converted to SI at run time by exact definitions: lbf $= 4.4482216152605$ N,
  in $= 0.0254$ m, lb $= 0.45359237$ kg. `basis` (A, B) and `direction` (L, LT) choose among the
  printed values. When the wanted one is not printed, the program takes another and says so in the
  reading `notes`.
- **`record`**: values from outside the library, with a source (URL or document, where, date read,
  trust high / medium / low, note). The program checks the units, a wide plausible range for each
  property, and that yield is not above ultimate. Low trust gives a warning and `ok: false`. A
  `fatigue` entry becomes the reading `fatigue_test`, which carries the trust on.
- **`endurance`**: a design endurance value from a test value. It is the test amplitude times a
  chain of factors. Each factor is a ratio of the part to the test specimen and is returned with
  its formula and source.

### The endurance factors

| Factor | Formula |
|---|---|
| Mean stress | $1/(1 - \sigma_m/S_{ut})$ (Goodman). 1 for a fully reversed test. |
| Life | Basquin: $(N_\text{part}/N_\text{test})^{-1/k}$; or `flat` (1); or a stated factor. A source text is required. |
| Surface, `machined` | $k_a = 2.70\,S_{ut}^{-0.265}$ ($S_{ut}$ in kpsi) or $4.51\,S_{ut}^{-0.265}$ (MPa) |
| Size, `round_rotating` | $k_b = (d/0.30)^{-0.107}$ ($d$ in inches) or $(d/7.62)^{-0.107}$ (mm), for $d$ from 2.79 to 51 mm |
| Loading, temperature, other | 1, or a stated factor with a source |
| Reliability | $(1 - c\,z_R)/(1 - c\,z_\text{test})$, with $c$ the coefficient of variation (default 0.08) and $z$ the standard normal quantile |

A stated surface, size, loading, temperature or other factor must lie in $(0, 2]$ and needs a source
text. A factor or life step marked `assumption: true` puts a warning on the run.

With `estimate_from_ultimate`, the test value is $S'_e = 0.5\,S_{ut}$ at 50 % survival. It is
refused above 1400 MPa.

$z$ is computed with Acklam's rational approximation of the inverse normal distribution. The
source comment gives its accuracy as $1.15 \times 10^{-9}$.

### The 6061-T6 S-N law

For the three 6061-T6 entries the program evaluates the handbook's fitted law at `fatigue_cycles`
and `stress_ratio`: $\log N = 20.68 - 9.84 \log S_{eq}$, $S_{eq} = S_{max}(1 - R)^{0.63}$, stresses
in ksi. It is refused outside $10^3$ to $10^8$ cycles and outside $R$ from $-1.0$ to $0.5$. It is a
best-fit mean curve.

## Sources of the data in `library.json`

Both sources are works of the US Government. `library.json` holds the full statement, the URL and
the date each copy was read (2026-11-21).

| Source | Statement | Used for |
|---|---|---|
| MIL-HDBK-5J, *Metallic Materials and Elements for Aerospace Vehicle Structures*, US Department of Defense, 31 January 2003 | Cover: "DISTRIBUTION STATEMENT A. Approved for public release; distribution is unlimited." | AISI 301 in five tempers: Table 2.7.1.0(b), p. 2-223. 6061-T6 sheet: Table 3.6.2.0(b1), p. 3-264; drawn tube: (c1), p. 3-267; extrusion: (g), p. 3-272; S-N law: Figure 3.6.2.2.8, p. 3-289. 7075-T6 sheet 0.040-0.125 in: Table 3.7.6.0(b1), p. 3-371. Ti-6Al-4V annealed sheet: Table 5.4.1.0(b), p. 5-53. |
| NASA TN D-2899, Illg and Castle, July 1965 (NTRS 19650019034) | NTRS: distribution public, copyright determination "GOV_PUBLIC_USE_PERMITTED" | AISI 301, 50 % cold reduced: Table I. The 35 unnotched fatigue points of Table IV(d), p. 21. |

The MIL-HDBK-5J copy was read from everyspec.com, a mirror. The handbook was cancelled in 2006. Its
successor, MMPDS, is not open and is not used.

The values are stored as printed, with the printed unit. For the NASA table `library.json` holds
each stress in ksi and in $\mathrm{MN/m^2}$. The program checks that the two agree within 1.1
$\mathrm{MN/m^2}$ on every row.

## Sources of the method

- **Budynas and Nisbett, *Shigley's Mechanical Engineering Design*, 8th ed.** Copyrighted; read
  only. `PROVENANCE.md` records that the publisher's free sample of chapter 7 was read. The program
  carries the surface, size and reliability formulas above and the estimate
  $S'_e = 0.5\,S_{ut}$. A case reproduces the numbers of Example 7-1 (pp. 358-359), not its text.
- **Not read on a page.** `PROVENANCE.md` records that the size factor's range (2.79 to 51 mm) and
  the 1400 MPa cap are from recall. The manifest says the expected values for the MPa and mm forms
  (0.792, 0.858) come from a solutions-manual quote (Problem 7-7) in a search result. The program's
  output cites equations 6-8, 6-19, 6-20 and Table 6-6 of the same book; those numbers were not
  checked against a page.
- **NIST/SEMATECH e-Handbook, section 1.3.6.7.1** (standard normal table): cited by the manifest
  for the expected $z$ values, 2.326 at 99 % and 3.090 at 99.9 %.
- The Goodman relation and Basquin's law are used in the forms given above. No book is cited for
  them.

## Known answers

The manifest holds 13 cases.

- Seven check the library and the unit conversions against the printed values and the exact
  definitions, at $10^{-12}$ relative or tighter. One of them counts the NASA table: 35 points,
  5 run-outs.
- One checks the Goodman and Basquin steps in closed form. One checks that an assumed factor puts
  a warning on the run.
- Three check $z$, $k_a$, $k_b$ and $k_e$ against values printed in the normal table and in
  Shigley's Example 7-1, to $\pm 0.0005$, and $S_e$ 29.3 kpsi to $\pm 0.11$. The manifest notes
  that the book multiplies factors already rounded to three digits.
- One checks the MPa and mm forms of $k_a$ and $k_b$ (0.792, 0.858). Its expected values are the
  solutions-manual quote named above. It is the weakest-cited case.

## Third-party code

The program runs no other program. It is built with the Rust crates `serde` and `serde_json`
(crates.io, named in `packs/core/Cargo.toml`; licences not checked here). The inverse normal
routine is Acklam's rational approximation, as the source comment names it. No licence is recorded
for it.

## What it does not cover

- **The library is small.** Eleven entries: AISI 301 (annealed, 1/4, 1/2, 3/4 and full hard, and
  NASA's 50 % cold reduced), 6061-T6 (sheet, drawn tube, extrusion), 7075-T6 sheet, Ti-6Al-4V
  annealed sheet. No polymers. No carbon or alloy steels.
- **AISI 301 stops at full hard.** Spring tempers above it are not in the library.
- **No fatigue limit for AISI 301.** The NASA entry gives test points only, at a mean stress of
  40 ksi. No limit is derived from them.
- **Only one S-N law** (6061-T6).
- **Few built-in factor formulas.** Only a machined surface and a rotating round bar. Other
  surface finishes, and the loading and temperature factors, must be given as a factor with a
  source.
- **`estimate_from_ultimate` is a rule for steels.** The program does not check the material.
- **A record is not checked against its source.** The program checks units and ranges only.
- **No vendor datasheet value is in the library.**

## History

An earlier version of this instrument was a Python script. It is deleted. That version took $z$
from Python's `statistics.NormalDist`; this program uses Acklam's approximation.

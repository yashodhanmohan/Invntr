# fea3d: notes for the master (package P2)

All run ids below are in the agent lab `bench/lab/agents/fea3d` (not the main lab). The
instrument was re-admitted there after this file was written last (this file is part of the
folder hash); the code that produced every run listed below did not change between them.

## What it is

3D linear elastic stress and deflection of a solid part, wrapped around proven open-source code.
`run.py` is a `uv run --script` with pinned wheels.

- **Geometry and mesh:** gmsh 4.14.0 with its OpenCASCADE kernel.
  - Parts: box, cylinder, tube (also as a sector, for quarter models), a 2D outline extruded
    through a thickness with true-circle holes and true-arc corner fillets, or a STEP file.
  - Mesh: quadratic, curved 10-node tetrahedra.
- **Elements and assembly:** scikit-fem 11.0.0 (`MeshTet2`, `ElementTetP2`, `linear_elasticity`).
- **Solve:** SciPy SuperLU up to 60 000 free dofs. Above that, PyAMG smoothed aggregation (six
  rigid-body modes, sparse coarse solve) as the preconditioner for SciPy CG, to a relative
  tolerance of 1e-11. The residual is checked independently and reported.
- **Ported:** the convergence verdict, from fea2d (`crates/fea/src/convergence.rs`: `classify`,
  `verdict`, the 3D constants).
  - Same constants: 2 % tolerance, singular slope 0.1, levels h/2 and h/4 in a ball of
    1.5 h0, read radius 1 h.
  - Same "away from supports" rule: farther than 1.5 h from every held node.

**One deliberate difference from fea2d:** a support on a `plane` selector that holds only the
plane's normal direction counts as a symmetry plane. It is not a "support" for the peak away
from supports, because a frictionless roller makes no singularity. Without this, a half-thickness
model on its mid-plane had no node "away from supports" at all. The rule can be overridden with
`symmetry: true/false`.

**Files:**
- `scene.glb`: von Mises in 12 bands, legend in the stress unit, CAD edges as lines. The legend
  top is the reported peak, pinned by selftest.
- `results.csv`: the readings, plus every convergence level.
- `nodes.csv`: every node's position, displacement and stress.
- `part.step`: the part as built. The header time is pinned, so replays are byte-identical.

## Admission (known answers independent of the bracket)

Lab admission runs r0067 to r0072 (the code that made the named-case runs). The final re-admission
after this file was written gives the same readings.

| Case | Known answer | Got | Tolerance and why |
|---|---|---|---|
| Cantilever 200×10×10, E 200 GPa, ν 0.3, 100 N tip, wall face clamped | Tip deflection PL³/3EI + PL/kGA = 1.6031 mm (Timoshenko, k = 5/6) | 1.5967 (−0.40 %) | 1 %. Beam theory ignores the clamped wall's restraint of Poisson contraction and warping, an effect of order (h/L)² (about 0.3 % here). 1 % fails on a wrong E, I, ν or load spread. |
| same | σ = 6P(L−x)/bh² = 108 MPa at x = 20, 60 MPa at x = 100 (top face) | 107.994, 59.982 | 1 %. Quadratic tets give stress errors of O(h²): 0.03 % observed at 3 elements through the depth. |
| same | The wall-edge peak is singular; the peak away from it governs and converges | singular / converged | Exercises the singularity rule on a known singular edge. |
| Axial bar on 3 symmetry planes, 1000 N | σ = F/A = 10 MPa, δ = FL/EA = 0.005 mm, lateral −νεy = −7.5e-5 mm | Exact to 1e-13 | 1e-6. Linear fields are represented exactly (patch test). |
| Lamé cylinder ri 50, ro 100, open ends, p 10 (quarter model), **solved with the AMG-CG branch** (`solver: amg`), the branch the bracket uses | Hoop 16.667 at the bore, 6.667 outside, 9.259 at r 75; bore u 0.0049167; von Mises at the bore 23.333 | 16.659, 6.664, 9.296, 0.0049169, 23.379 (first mesh); 23.336 on the finest mesh | 1 % (fea2d uses 2 % for its Lamé case). Mesh 6 gives 8 curved quadratic elements through the wall; the worst observed error is 0.4 % (r = 75). Also graded: peak converged. |
| Solid cylinder r 10, 100 long, base clamped, traction 10 MPa along z on the far end, picked by a `box` selector | Load t·πr² = 3141.59 N; end-face area 314.159; σzz = 10 at mid-length (centre and off-centre) | 3141.562, 314.156, 9.99995, 9.99996 | Load and area 0.1 %: curved quadratic faces get the area to 1e-5. Stress 1 % (St Venant: 2.5 diameters from the clamp). Covers `cylinder`, `box` and `traction`. |
| Pin-loaded lug 60×20×5, hole r 4, 1000 N bearing | Applied load sums to 1000 N, reactions balance, shank σ = F/A = 10 MPa at x = 20 | 1000.000, −1000.000, 9.988 | Load 1e-9 and reactions 1e-6 (assembly is exact). Shank 2 %, for St Venant decay 16 mm from the hole. |
| The cantilever read from `samples/bar_200x10x10_mm.step` | 200 mm long; tip 1.6031 mm | bbox 200.0000001; tip 1.5967 | bbox ±1e-3 mm checks the units are read as mm; tip 1 % as above. |

**Also checked:**
- Equilibrium error at most 1e-8 and solver residual at most 1e-8 in the cantilever case;
  about 1e-12 observed on the bracket.
- **Replays are byte-identical on both solver branches**, including the full convergence check:
  - Lamé AMG case: r0056 → r0061.
  - Bracket half-thickness model (60k nodes, AMG-CG): r0074 → r0077.
- **What made that possible:**
  - PyAMG draws its spectral-radius start vector from NumPy's unseeded global generator. Before
    the fix, the bracket replay differed in the 11th digit and the files did not match. NumPy's
    generator is now seeded right before the AMG setup.
  - BLAS threads are pinned to 1.

## Named case: the wall bracket (examples/bracket, w 70, R 25, t 6, S235, 1.5 kN)

2D reference: main-lab r0384 (fea2d). Peak away from supports 78.82 MPa, converged at
(71.69, 123.95); the overall peak at the upper bolt was not converged (118.7 → 122.4).

| Run | Model | Peak away from supports: first mesh → finest | Status | Overall peak (at upper bolt hole) |
|---|---|---|---|---|
| **r0073** | Full 6 mm thickness, true R25 arc, bolt holes held x y z, cosine bearing 1.5 kN | 75.92 → 75.95 → **75.99** at (71.40, 123.26, 0) | converged (0.06 %) | 118.41 → 121.00, converged 0.49 %; SF 1.94 |
| r0074 | Half thickness on the mid-plane (z held there), bolt holes held x y only (the 2D supports), 750 N | 75.82 → 75.97 → 75.96 | converged | 120.83 → 125.96, converged 0.94 % |
| r0075 | As r0074, but the outline is the 2D study's own polyline (fillet as 6° facets) | 77.35 → 79.18 → 81.82 at a facet joint (71.22, 122.73) | **not converged**, still growing | 119.86 → 126.36, not converged |
| r0076 | r0073 read back from its own `part.step` (`step=@r0073/part.step`) | 75.92 → 75.94 → 75.97 | converged | 118.56 → 120.83 |

fea2d controls, in the same lab, with today's fea2d:

| Run | Fillet drawn as | 2D peak away from supports: first → finest |
|---|---|---|
| r0021 | 6° facets: r0384's exact study, reproduces it | 75.40 → 78.04 → 78.82 |
| r0022 | 2° facets | 75.84 → 76.85 → 77.51 |
| r0023 | 1° facets | 75.86 → 76.25 → 76.62 |
| r0024 | 0.5° facets | 75.87 → 76.12 → 76.26 |

**Result.** 3D gives 75.99 MPa (r0073, reading `summary.peak_away_finest`; safety factor on yield
3.09, `summary.safety_factor_away`) against 2D's 78.82 (r0384). The difference, 2.83 MPa or 3.6 %,
is arithmetic on those two readings.

**Why they differ: the 2D model's fillet facets, not the third dimension.**
- **The 2D value depends on the facet size.** Drawing the same fillet with finer facets drops the
  2D peak toward 76: 78.82 at 6°, 77.51 at 2°, 76.62 at 1°, 76.26 at 0.5° (r0021–r0024).
- **The 3D model reproduces the effect.** Given the 2D study's own 6° facets, the 3D peak sits on
  a facet joint and keeps growing with refinement, to 81.82 (r0075). The true arc converges at
  75.96–75.99 (r0073, r0074).
- **fea2d's check could not see it.** It stops refining at half a facet length (facet floor
  1.31 mm), and at that point the last change was under 2 %, so it said "converged".
- **The plane-stress assumption costs little.**
  - Through the thickness at the 2D peak location, the 3D von Mises varies from 75.1 at the
    faces to 75.9 at the mid-plane (r0073, probes at z = −3…3). That is a 1 % spread.
  - Full thickness with xyz-held holes (r0073) and the 2D-matched supports (r0074) agree within
    0.04 %.

**Not the same:** the overall peak at the upper bolt hole.
- 3D calls it converged (121.0 in r0073, 126.0 in r0074); 2D said not converged.
- Both are rigid-hole idealisations: no bolt, no clearance, no contact, no preload. The slope is
  positive (0.017–0.034), and the 2 % rule passes it only narrowly.
- Do not judge the part by it. `summary.safety_factor` (1.94 in r0073) is yield over that
  bolt-hole value, under fea2d's governing rule (overall unless singular).
- `summary.safety_factor_away` (3.09) is yield over the fillet peak. Both are shown in the panel.
  The run carries a warning that the overall peak sits at a held face and is an idealisation.

**Pictures:**
- `lab/agents/fea3d/r0073_iso.png` and `r0073_front.png`, from
  `bench-view render <r0073 scene.glb> --view iso|front`.
- Study `fea3d-bracket` in the agent lab groups r0073–r0076 and r0021–r0024. The two earlier
  bracket studies there hold runs made by earlier code; ignore them.

**Cost:** r0073 is 47 556 tets, 247 749 dofs. One solve takes about 20 s (mesh 1 s, assembly
5 s, AMG-CG about 10 s); with the convergence check, about 3 min.

## Provenance rows (for PROVENANCE.md)

Licences are read from the installed wheels' metadata unless marked "recall".

| Project | Version (pinned wheel) | Licence | URL | Use |
|---|---|---|---|---|
| gmsh (Python wheel, includes the gmsh library) | 4.14.0 | GPL-2.0-or-later (wheel: "GPLv2+") | https://gmsh.info, https://pypi.org/project/gmsh/ | Wrapped, unmodified: geometry (OCC), meshing, STEP read and write |
| OpenCASCADE (inside the gmsh wheel; the STEP header says "Open CASCADE 7.8") | 7.8 | LGPL-2.1 with the OCCT exception (**recall**, not read from the wheel) | https://dev.opencascade.org | Through gmsh only |
| scikit-fem | 11.0.0 | BSD-3-Clause | https://github.com/kinnala/scikit-fem | Wrapped: elements, assembly, facet integrals |
| PyAMG | 5.2.1 | MIT | https://github.com/pyamg/pyamg | Wrapped: AMG preconditioner. Its own `cg` fails on SciPy 1.16 (`make_system` signature), so SciPy's CG is used. |
| SciPy | 1.16.1 | BSD-3-Clause | https://scipy.org | SuperLU, CG, KD-tree |
| NumPy | 2.3.2 | BSD-3-Clause | https://numpy.org | Arrays |

`samples/bar_200x10x10_mm.step` was written by this package with gmsh/OCC (a plain box). It is
our own file.

**GPL note.** gmsh is GPL. `run.py` imports it as a separate wheel at run time, and nothing of
gmsh is copied into the repo. That is fine while private. If the Bench is ever distributed, the
GPL question for the instrument folder is the master's to settle.

## Line for BENCH.md's instrument table

`| fea3d | 3D linear elastic stress and deflection of a solid part (box, cylinder, tube, extruded profile with holes and fillets, or STEP): peak von Mises and where, away from supports, mesh convergence check, safety factor, reactions against load; scene coloured by stress (Python: gmsh + scikit-fem + PyAMG) | written for the Bench (roadmap P2) |`

## Limits (not done or not trusted)

- **Linear elastic, small displacement, one material.** No plasticity, contact, bolt preload,
  thermal or body loads (no gravity), and no modal analysis.
- **Supports are rigid.** A peak at a held face is an idealisation:
  - Singular at a clamped edge with ν > 0 (the cantilever case shows it flagged).
  - At a held hole it may "converge" under the 2 % rule while it is still the rigid-hole
    artefact (the bracket's bolt hole).
  - There are no spring supports and no remote or rigid-body (RBE) loads.
- **Selectors pick whole CAD faces.**
  - A load on part of a face (a patch) needs the face split first. That is not done; gmsh could
    fragment it with a patch surface.
  - `box` needs a face entirely inside the box.
- **Loads:** pressure, total force (spread evenly), traction, and bearing (cosine on the half of
  the hole facing the load, uniform along the hole axis, as in fea2d). No moments and no
  torques.
- **STEP:**
  - Only one-solid mm files are tested: the sample, and `@r0073/part.step` in r0076.
  - Untested: `Geometry.OCCTargetUnit = MM` converting files in other units, and multi-solid
    files (they are fragmented into a conformal mesh).
- **Convergence check:** it re-meshes and re-solves the whole part four times.
  - The bracket check costs about 3 min.
  - It is skipped above 400 000 nodes.
  - A peak at a facet-like feature of an imported STEP (a tessellated surface) has no facet
    floor, unlike fea2d.
- **Stress recovery is node averaging.** Probes interpolate in the element holding the point,
  found on the straight-sided corner mesh. A point on a curved face, outside that mesh by the
  facet sag, takes the nearest node and reports `inside: false`.
- **Memory:** about 250k dofs ran comfortably. 1M+ dofs (mesh_size 1.5 on the bracket) were not
  tried.

## What a STEP-driven workflow still needs

1. **A way to name faces that survives a design change.**
   - Today: plane, box or hole by coordinates.
   - Wanted: STEP face names or colours (AP242), or "the face nearest point P with normal N".
     Both need P1 `solid` to write names into its STEP.
2. **Load patches** (a pad, a bolt head footprint) cut into a face before meshing.
3. **Units other than mm**, tested with a STEP in metres or inches.
4. **Assemblies:** several bodies with bonded or contact interfaces, and bolts as beams with
   preload.
5. **Defeaturing and per-face mesh size**, for real CAD with small fillets and text.
6. **P1 `solid` → fea3d.** The route works today (`step=@<solid run>/<part>.step`, shown here with
   fea3d's own `part.step` in r0076), but it has not been run with a P1 output, because P1 was
   being built at the same time.

## A finding for fea2d (not changed: not this package's to touch)

fea2d's "converged" on r0384 (78.82) depends on the 6° facets of its polyline fillet.

- Its convergence check stops at half a facet length and then reads a last change under 2 % as
  converged.
- Suggested change: when `facetFloor` is hit, fea2d could say the value depends on the facets
  (as it already does when nothing can be refined). Or the bracket example could draw its fillet
  at 1° or finer.
- The bracket sweep (`examples/bracket/sweep.py`, through `draft`'s FEA) draws the same 6°
  outline and probably inherits this. Not checked here. At this design the 2D peak falls 3.3 %
  from 6° to 0.5° facets (r0021 against r0024).

# fea2d: notes for the master (package W2, curves)

All run ids below are in the agent lab `bench/lab/agents/fea2d`, unless they say "main lab".
The binary is `bench/lab/agents/fea2d/target/release/bench-fea2d` (and `bench-draft` beside it);
set `BENCH_BIN_DIR` to that folder to use them (`lab/agents/fea2d/env.sh` sets all three variables).

## The cause, in full

A study's profile is loops of points. A fillet or a hole reaches the solver as straight facets,
and the mesher used those facets as its boundary. Three things followed:

1. **Each facet joint is a small corner.** On the wall bracket the R25 fillet was drawn at 6°.
   The joints there turn 6° (3° at the two tangent points). Stress at a corner grows without
   bound as the mesh is refined.
2. **The check stopped at the facets, then believed itself.**
   - `facetFloor` (convergence.rs) stops refinement at half a facet: 1.31 mm on the bracket.
     It does this on purpose, so that a facet joint is not called singular.
   - In r0384 the peak read 75.40 → 78.04 → 78.82 at element sizes 2.86, 1.74 and 0.99. The last
     change was 1.0 %, under the 2 % rule, so the point was called "converged".
   - The only thing that changed between levels was how close the mesh came to the facets. The
     peak was already 78.04 at size 1.74, above the floor. So even the floor being reached was
     not the real tell: a peak sitting on a faceted curve is.
3. **The answer belonged to the drawing.** The same part drawn at 2°, 1° and 0.5° reads 77.51,
   76.62 and 76.26 (fea3d's lab, r0021–r0024). A finer drawing overturns a "converged" verdict.

**The same flaw elsewhere:**
- The bolt holes were 48-gons, so the overall peak at the upper bolt hole carried the same flaw.
  That peak said "not converged" (118.7 → 122.4).
- `examples/bracket/sweep.py` writes its fillets at 6° and its holes as 48-gons, through
  `draft`, so every row of the sweep inherited both effects.

**How curves reach the solver:**
- **`fea2d`:** the study JSON has loops of points only, no arcs.
- **`draft`:** `fea.study` tessellates real arcs and circles (polyline bulges, circles, regions)
  at a chord tolerance that keeps facets under half an element. `sweep.py` bypasses that by
  writing its fillet as a point list.

## The fix, and why this one

The study format and `draft` (not mine to edit) only ever deliver points. So the fix lives in the
library (`crates/fea/src/curves.rs`, used by `mesh_profile`, so every caller gets it).

1. **Find the circles.** A circle arc is a run of points with these properties:
   - It has at least 3 facets.
   - Its joints each turn between 0.01° and 20°, all the same way.
   - Every point is within 0.1 % of the radius of one circle.
   - It goes round the circle in order.
   - Each joint turns by what an inscribed polygon turns there (half the arc on either side).
   
   That last test keeps a straight side out of an arc. A run of joints splits only at a facet
   more than 3× longer than its neighbours: a straight piece between two arcs, as `draft`
   tessellates a slot. The arc's end points stay exactly as drawn. Whole circles (holes) are
   found too. `summary.arcs` lists what was found: centre, radius, sweep, the drawn facet.
2. **Re-draw them.**
   - The drawn points between the ends are replaced by points on the true circle, half an
     element apart, at most 15° apart.
   - The refinement windows apply, so the convergence check's levels re-draw the arc finer each
     time.
   - A whole circle gets a multiple of four points, so it keeps its symmetry.
   - The mesh therefore no longer depends on the drawn facets at all, not even the first mesh.
3. **Curve the elements.**
   - Boundary nodes on an arc are put on the circle, corners and midsides alike, so the T6
     elements are isoparametric arcs.
   - Points the mesher inserted on chords are projected onto the circle too. This matters: an
     unprojected chord point on a 4.5 mm bolt hole falls outside the circle selector's
     tolerance, which leaves a gap in the support.
   - An element that would turn inside out puts the arcs back to straight-sided elements, with a
     warning. It never happened in any run here.
4. **The honest verdict for everything else.**
   - A new status, `limitedByDrawing` ("limited by the drawing"). A peak gets it whenever it sits
     on a faceted curve that is not a circle, whether or not the refinement reached the facets.
   - Whether it would otherwise have read converged or not, it is never called converged.
   - The status is set per point, so `points[1]` (what `sweep.py` reads) carries it as well as
     the governing peak. A non-governing limited peak also gets a warning.
   - The reason says what to do: draw the curve finer than an element, or as circle arcs.
   - `curves: "asDrawn"` in a study turns arc recognition off and gets this verdict on facets.
   - In 3D (`check3`), a peak whose refinement was floored at a tessellated face gets the same
     status instead of "converged" or "not converged".

**Rejected options:**
- **Arcs in the study format.** This would need `draft` changes and new study JSON, and old
  studies and `sweep.py` would keep the flaw.
- **Fitting piecewise circles to non-circular curves.** I tried it. An ellipse became 8 arc
  pieces with off-centre kinks; it read 5.10 at 45 facets and 5.03 at 180, still climbing. That
  is the same dishonesty again. Non-circles now stay faceted and say so.

**Interface:** compatible.
- New: `Study.curves` (serde default `arcs`, not serialized when default), `Mesh.arcs`,
  `Status::LimitedByDrawing`, `pub mod curves`.
- `draft` builds studies with `Study::new` and reads only `status.label()` and `reason`, so it
  compiles unchanged.

**Readings added to the instrument:**
- `summary.peaks.{overall,away_from_supports}`: `value` (finest mesh), `first_mesh`, `status`,
  `at`, `change`, `facet`. These are flat, so nobody has to index `convergence.points`.
- `summary.arcs`.

## Tests

`cargo test --release -p bench-fea -p bench-instr-fea -p bench-forge-draft`, in
`lab/agents/fea2d/target`:

| | Before (HEAD, baseline run) | After |
|---|---|---|
| bench-fea | 57 passed, 1 ignored | 59 passed, 1 ignored (2 new in `curves.rs`) |
| bench-forge-draft (draft's FEA commands) | 27 passed | 27 passed |
| bench-instr-fea | 0 tests | 0 tests |

**One existing test was edited:** `refinement_stops_at_a_curves_facets`.
- Its 8-facet quarter hole is a circle, so by default it is now meshed as the true circle.
- The test exists to exercise the facet floor, so it now sets `curves = AsDrawn`. Its asserts
  are unchanged.

**New tests:**
- A fillet drawn at 6°, 2° and 0.5° is found as exactly its points. A long side ending in a
  gentle joint is not taken as an arc.
- A hole drawn with 24, 64 or 720 points has every boundary node, midsides included, on the true
  circle.

## Admission (lab, hash 60c8a903…, runs r0021–r0027)

The two old cases are unchanged; five are new. All known answers are independent of the bracket.

| Run | Case | Known answer (source) | Got | Tolerance, why |
|---|---|---|---|---|
| r0021 | Lamé cylinder, axisymmetric (old) | hoop 16.667 / 9.259 / 6.667 | 16.671 / 9.337 / 6.667 | 2 % (as before) |
| r0022 | Kirsch square plate (old) | 2.9–3.25 | 3.090 | range (as before) |
| r0023 | Hole d/W = 0.1, plate 300 long, hole drawn as **6** facets per quarter | 3.032 × gross stress. Heywood, *Designing by Photoelasticity* (1952): Kt_net = 2 + (1 − d/W)³; Howland 1930 agrees within about 1 % | 3.036, converged; arc found, R 10, 7 points | 1.5 %: Heywood's fit against the exact solution, plus mesh |
| r0024 | The same, **90** facets per quarter | 3.032 | 3.036, converged | 1.5 %. Same number as r0023: the drawing does not matter |
| r0025 | Lamé ring in plane stress, ri 50, ro 100, p 10, both circles as **6** facets per quarter | von Mises at the bore √(16.667² + 16.667·10 + 10²) = 23.333; hoop 16.667 bore, 6.667 outside (closed form) | 23.334; 16.637; 6.666; converged | 0.5 % on von Mises, 1 % on node stresses |
| r0026 | Elliptic hole, semi-axes 10 across the load and 5 along it, **45** facets per quarter, plate 400 | Kt = 1 + 2a/b = 5 (Inglis 1913, Trans. INA 55) | 5.077, **limitedByDrawing** | Status must be limitedByDrawing (an ellipse is not a circle); value within 5 % |
| r0027 | The r0023 hole with `curves: "asDrawn"` | must not say converged | limitedByDrawing | status only |

**Also checked by hand (scratch runs, same binary):**
- The r0023 and r0024 holes give identical readings: same first mesh, same levels.
- The Lamé ring drawn at 90 facets gives 23.3335.
- The ellipse drawn at 180 facets reads 5.032, also limitedByDrawing.
- The ellipse drawn with only 8 facets has tip joints turning over 20°. Those are corners, so its
  overall peak is *singular*. The governing rule then moves to the peak away from supports and
  calls the study converged. That rule is old and is not touched here (see Limits).

**A fillet with a published factor:** I did not find a source I could open and verify for the
semicircular edge notch (Kt ≈ 3.065, usually cited to Peterson or Isida), so it is not used.
NACA TN 2566 (Hardrath and Ohman 1951, public domain) has fillet factors, but they are measured
on specimens drawn in its figures, so they are not a closed form to grade against. The ellipse
stands in as the published curved-edge factor.

## The named case: the wall bracket (study `fea2d W2 bracket`)

The same study as main-lab r0384 (its loops checked equal point for point), probe (72, 132):

| Run | Fillet drawn as | Peak away from supports, first mesh → finest | Status | Overall peak (upper bolt hole) |
|---|---|---|---|---|
| main lab r0384 | 6° (old fea2d) | 75.40 → 78.82 | converged (wrongly) | 122.36, not converged |
| **r0028** | 6°: r0384's own study | 75.859 → **75.869** | **converged** (0.004 %) | 118.581, converged; SF 1.982 |
| r0029 | 2° | 75.859 → 75.869 | converged | 118.581 |
| r0030 | 1° | 75.960 → 75.869 | converged | 118.581 |
| r0031 | 0.5° | 75.859 → 75.869 | converged | 118.581 |
| r0032 | 6°, `curves: "asDrawn"` | 75.399 → 78.815 | **limitedByDrawing** | 122.361, limitedByDrawing |

**Against fea3d:** 75.99 MPa (main lab r0836). 2D now gives 75.869, which is −0.16 % (my
arithmetic on the two readings).
- The stated tolerance is 1 %. fea3d's own through-thickness spread at that spot is 75.1 to 75.9
  (its NOTES, r0073 probes). A plane-stress model can't be judged closer than that.
- No drawing changes the 2D answer. The spread across the four drawings is 0.0009 MPa at the
  finest level.
- r0032 shows the old number is reproduced only when the facets are asked for, and is then
  labelled.
- Replay: r0028 → r0054, identical.

The overall peak at the upper bolt hole is now converged at 118.58. fea3d gives 121.0 (r0073)
and 126.0 (r0074). Both are rigid-hole idealisations with no bolt. It still governs the safety
factor: 235/118.58 = 1.98.

### `examples/bracket/sweep.py`

Run as a copy, so that it writes to this lab (scratch, not committed). It used the rebuilt
`draft` in `lab/agents/fea2d/target/release`. Sweep r0033–r0050, plot r0052, report run r0053.
Against the main lab's original rows r0162–r0179:

| Design | Main lab (old) | Agent lab (new) | Change |
|---|---|---|---|
| w30 R10 (t 6/8/10) | 471.97 / 353.98 / 283.18, **not converged** | 443.87 / 332.90 / 266.32, converged | −6.0 % |
| w30 R25 | 373.07 / 279.80 / 223.84, not converged | 361.08 / 270.81 / 216.65, converged | −3.2 % |
| w50 R10 | 194.86 / 146.14 / 116.91, not converged | 183.24 / 137.43 / 109.94, converged | −6.0 % |
| w50 R25 | 140.51 / 105.38 / 84.31, not converged | 138.03 / 103.52 / 82.82, converged | −1.8 % |
| w70 R10 | 118.71 / 89.03 / 71.23, converged | **113.81** / 85.36 / 68.29, converged | −4.1 % |
| w70 R25 | 78.82 / 59.11 / 47.29, converged | 75.87 / 56.90 / 45.52, converged | −3.7 % |

**What changes:** every number, and 12 of the 18 verdicts. The rows that said "not converged"
now converge, because the fillets are arcs now.

**Does the design conclusion hold?**
- **Leg width and thickness: yes.** w70, t6 is still the lightest passing class (1026.8 g by the
  script's mass model).
- **The fillet: it becomes a tie.**
  - w70 R10 t6 moves from SF 1.98 (failed) to **2.06 (passes)**.
  - The script's mass ignores the fillet, so R10 and R25 weigh the same. `min()` now returns
    R10 (r0045) only because it comes first in the list.
  - The old answer, R25 (SF 3.10 now), keeps a far larger margin. R10 passes by 3 %, on a
    rigid-bolt model.
  - The engineering choice is still R25. The script's tie-break should prefer the larger safety
    factor, or count the fillet's mass. That is the master's file (`examples/`), not mine.
- **Note:** `sweep.py` judges the peak away from supports. The bolt-hole peak (118.58 for
  w70 R25 t6) would give SF 1.98 < 2 if it were judged. It is a rigid-hole artefact, as fea3d's
  notes say.

## What changes for `draft`'s FEA commands

- **`fea.study` / `fea.solve`:**
  - Studies made from tessellated arcs and circles, and point-list outlines like `sweep.py`'s,
    are meshed with true arcs and curved elements.
  - Peak values on fillets and holes change by a few percent (lower on faceted drawings, as
    above). First-mesh node counts change too: arcs are re-drawn at half an element.
  - Verdicts that were "not converged" because of facets now converge.
  - A peak on a non-circular faceted curve now reads "limited by the drawing" where it used to
    read converged or not converged.
- **Command line and the report's table:** these print the status, so they show the new phrase.
- **A gap in `draft`'s report, needing an edit I may not make.** The headline verdict in
  `crates/forge-draft/src/fea/report.rs` (`html`, about line 369) downgrades only `singular` and
  `notConverged`. A `limitedByDrawing` study therefore keeps a green "ok" headline in the HTML
  report, though its Checks table and warnings say "limited by the drawing". Wanted: add
  `"limitedByDrawing" if cls == "ok" => ("warn", ...)` next to the `notConverged` arm.
- **Swept 3D solids** mesh their profile with `mesh_profile`, so their arcs are curved too.
  Covered only by draft's existing tests, which pass.
- **Imported STEP parts:** a peak whose refinement stops at tessellated facets now says
  "limited by the drawing" instead of "converged". The draft test of the sample part passes, and
  its singular edge is unchanged.

## Limits (not done, not trusted)

- **Only circles are made exact.** Ellipses, splines and other non-circular curves stay faceted
  and are reported as limited by the drawing. A tangent pair of arcs of different radius with no
  straight piece between them is not one circle and is not split, so it also stays faceted and
  limited.
- **Thresholds are rules, not proofs.**
  - On-circle tolerance: 0.1 % of the radius.
  - Joint turn: 20° or less.
  - Split: a facet 3× longer than its neighbours.
  - Consequences: a polygon of 18 or more sides inscribed in a circle is taken as that circle,
    and a coarser polygon (joints over 20°) is a polygon with corners.
  - A drawing in metres rounded to 0.1 mm may miss the 0.1 % tolerance on small radii and stay
    faceted. It is then reported honestly, not wrongly.
- **The singular-overall rule is old.** When the overall peak is singular, the peak away from
  supports governs, even when the singular point is not at a support. An 8-facet ellipse shows
  it. Not changed here.
- **Re-drawing makes boundary elements about half the element size along arcs.** That means
  more nodes; the bracket goes from about 17k to 18.3k. Each check level re-meshes the whole
  part, as before. `bench-fea`'s tests take about 9–18 s instead of 7.7 s.
- **Contact studies** (nonlinear) also mesh arcs as true circles. The contact pairs use the
  curved midside sub-segments. Only the existing axisymmetric contact tests cover this; no
  curved contact case was run.
- The edge-notch factor was not verified from an open source and is not admitted (see above).
- Not done: arcs as a first-class study entity (`{"arc": ...}` in loops). It would let `draft`
  pass its exact arcs instead of points.

## Files changed

- `crates/fea/src/curves.rs` (new): arc finding, re-drawing, curving, 2 tests
- `crates/fea/src/mesh.rs`: re-drawn loops into the mesher, curving after it, `Mesh.arcs`
- `crates/fea/src/convergence.rs`: `LimitedByDrawing`, per-point verdict, arc exemption from the
  facet floor, 3D floored → limited; one test opts into `AsDrawn`
- `crates/fea/src/lib.rs`: `pub mod curves`, `Study.curves`
- `crates/instr-fea/src/main.rs`: `summary.peaks`, `summary.arcs`
- `instruments/fea2d/instrument.json`: version 0.2.0, 5 new cases, `present` updated, `curves`
  documented
- `instruments/fea2d/NOTES.md`: this file

## For the master

- **BENCH.md row for fea2d:**
  `| fea2d | 2D finite elements from a study JSON; curves drawn as points on a circle are meshed as true arcs; a peak on a faceted non-circular curve is reported "limited by the drawing" | ForgeCraft |`
- **Provenance:** no code was taken from outside. The sources for known answers (formulas only)
  are Heywood 1952, Howland 1930, Inglis 1913, and Lamé.
- **Re-admit fea2d and draft in the main lab** after merging. Both binaries change: draft links
  `bench-fea`.
- **Runs that need a stale flag:** main-lab r0384, the sweep rows and the bracket report.
- **`examples/bracket/sweep.py`:** prefer the larger safety factor on equal mass, or count the
  fillet in the mass.
- **`draft`'s report headline:** treat `limitedByDrawing` like `notConverged` (see "What changes
  for draft").

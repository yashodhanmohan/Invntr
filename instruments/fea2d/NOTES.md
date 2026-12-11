# fea2d: notes

These notes describe the program as it is now: the instrument
`packs/draft/crates/instr-fea/src/main.rs` and the library it calls,
`packs/draft/crates/fea/` (`bench-fea`). Both are Rust.

## What it does

It solves a 2D study given as JSON (the manifest calls it ForgeCraft study JSON): closed loops
of points, a material, an analysis type, supports and loads.

- **Analysis:** plane stress, plane strain, or axisymmetric (about the Y axis; x is the radius;
  forces and reactions are totals over the full 360°).
- **Linear elastic** by default. When the study has `nonlinear`, the elastic-plastic solver
  runs instead: load stages, plasticity and contact. That solver takes plane strain and
  axisymmetric studies only.
- **Readings:** the solver summary (peak von Mises stress, displacement, reactions,
  equilibrium error, residual), the mesh convergence check, the circle arcs found, and the
  nearest node's displacement and stress at each probe point.
- **Files:** `nodes.csv` (every node: position, displacement, stress, von Mises) and `scene.glb`
  (a plane study extruded through its thickness, an axisymmetric one revolved through 270°,
  coloured by von Mises in 12 bands).

## Method

1. **Mesh.** Loops are grouped into bodies: an outer loop and the holes directly inside it.
   Each body gets a constrained Delaunay triangulation (the `spade` crate), refined until no
   triangle is larger than $h^2\sqrt{3}/4$ in area or has an angle under 25°. If the refinement
   hits its vertex limit first, the run carries a warning. Midside nodes are then added, which
   gives quadratic 6-node triangles. The default $h$ is 1/30 of the model's
   larger extent. A mesh may have at most 400 000 nodes.
2. **Curves.** Runs of points that lie on one circle are meshed as that circle (next section).
3. **Element.** One isoparametric 6-node triangle serves all three analyses, with strains
   $[\varepsilon_x, \varepsilon_y, \gamma_{xy}, \varepsilon_\theta]$ and a 6-point Gauss rule.
   The weight is the thickness in the plane cases and $2\pi r$ in axisymmetry. Edge loads use a
   3-point Gauss rule along each quadratic edge.
4. **Loads.** Pressure, traction, a total force spread evenly along the picked edges, a pin
   bearing on a hole (pressure $\propto \cos\theta$ on the half facing the load, scaled to the
   total), and body acceleration with a density. A prescribed displacement is solved only by
   the elastic-plastic solver. A study may also carry temperatures, uniform or solved by steady
   heat conduction on the same mesh; the thermal strain then loads the body.
5. **Solve.** The stiffness matrix on the free directions is factorised by sparse Cholesky
   (the `faer` crate). If the factorisation fails, the study is reported as not restrained.
   The residual $\lVert Ku - f \rVert / \lVert f \rVert$ on the free directions must be
   $10^{-6}$ or less, or the solve is refused.
6. **Stress.** Stress is computed at the six nodes of each element and averaged at each node.
   The fourth component is $\sigma_z = \nu(\sigma_x + \sigma_y)$ in plane strain, the hoop
   stress in axisymmetry and 0 in plane stress. Von Mises stress uses all four.
7. **Elastic-plastic solver.** Newton–Raphson with the consistent tangent. An increment that
   does not converge is halved. Plasticity is J2 (von Mises) with isotropic hardening, linear
   or a table, by radial return. Contact is frictionless, by penalty, with small sliding: the
   penalty is integrated along the edges of one boundary against segments of the other. The
   readings are then per stage, and the fields are those at the end of the last stage.

### Curves drawn as points

A study has only points, so a fillet or a hole arrives as straight facets. Meshed as drawn,
every facet joint is a small corner, and the stress there depends on how finely the curve was
drawn. So the library (`curves.rs`) does three things.

1. **Finds circle arcs.** A run of points is taken as an arc when all of these hold:
   - it has at least 3 facets;
   - each joint turns by more than 0.01° and less than 20°, all the same way;
   - every point is within 0.1 % of the radius of one circle, and the points go round it in
     order;
   - each joint turns by what a polygon inscribed in that circle turns there, within 10 %.
     This keeps a long straight side out of an arc.

   A run is split at a facet more than 3 times longer than the facets on both sides of it: a
   straight piece between two arcs. A whole loop can be one circle (a hole).
2. **Re-draws them.** The drawn points between the ends of an arc are replaced by points on
   the true circle. They are half an element apart and at most 15° apart. Refinement windows
   apply, so each level of the convergence check re-draws the arc finer. A whole circle gets a
   multiple of four points.
3. **Curves the elements.** Boundary nodes on an arc, corners and midsides, are put on the
   circle. If any element would turn inside out, that body goes back to straight-sided elements
   and the run carries a warning.

`summary.arcs` lists each arc found: loop, first point, number of drawn points, centre, radius,
sweep, whether it is a full circle, the drawn facet length, and how far the drawn points were
from the circle.
`curves: "asDrawn"` in the study turns all of this off.

A curve that is not a circle (an ellipse, a spline) stays as drawn. Fitting it with pieces of
circles would put kinks where the pieces meet, so that is not done.

### Peaks and the convergence check

- **Peak away from supports:** the largest von Mises stress at nodes more than 1.5 element
  sizes from any node with a held direction. When more than 4000 nodes are held, a sample of
  them is used. A symmetry edge counts as a support here.
- **The check** runs for linear studies. It follows up to two points: the overall peak, and
  the peak away from supports when it is more than one element size from the overall peak.
  - Each point is solved again with the mesh refined round it, to $h/2$, $h/4$ and $h/8$, in a
    square window 4 base element sizes to each side.
  - The value on each mesh is the largest nodal von Mises stress within one element size of
    the point.
  - **singular:** there are at least two refinements, the least-squares slope of $\ln\sigma$
    against $-\ln h$ over all levels is 0.1 or more, the last value is above the first, the
    last step went up, and it changed by more than 1 %.
  - **converged:** otherwise, if the last refinement changed the value by 2 % or less.
  - **notConverged:** anything else. When the last change is under 0.6 of the one before, a
    Richardson extrapolation is given.
  - **limitedByDrawing:** the point sits on a curve drawn as facets that is not a circle arc.
    Refinement stops at half a facet. The status is set whether or not the refinement reached
    the facets, and whatever the last change was: a finer drawing of the same curve can move
    the value.
- **Governing peak:** the overall peak, unless it is singular. Then the peak away from supports
  governs. If the two were the same point, there is no second point, and the singular overall
  peak still governs. The safety factor is yield over the governing peak on the finest mesh. A
  singular governing peak gives no safety factor. Without the check, the safety factor is
  yield over the first-mesh peak away from supports.
- `summary.peaks` gives both peaks flat: value on the finest mesh, value on the first mesh,
  status, place, last change, facet length.
- The check is not run for elastic-plastic or contact studies, or with `convergence: false`.
  If a refined solve fails, the status is `notChecked` with the reason.

**Rounding is reported as zero.** Two machines solve the same mesh to about thirteen digits and
differ after that. So a change between two meshes at or below $10^{-9}$ of the value is written as
0 and no ratio is made from it; a growth exponent at or below $10^{-9}$ is written as 0; and a
reaction component at or below $10^{-9}$ of the load is written as 0. The equilibrium error and the
solver residual keep what was computed.

## Known answers and their sources

| Case | Known answer | Source | Tolerance |
|---|---|---|---|
| Thick cylinder, $r_i = 50$, $r_o = 100$, $p = 10$, axisymmetric | Hoop stress $\frac{p r_i^2}{r_o^2 - r_i^2}\left(1 + \frac{r_o^2}{r^2}\right)$: 16.667, 9.259, 6.667 at $r = 50, 75, 100$ | Lamé, closed form | 2 %; residual at most $10^{-6}$ |
| Quarter plate with a round hole in tension | Peak 2.9 to 3.25 times the far-field stress | Kirsch: 3 for an infinite plate. This plate is finite, so a range is used | the range |
| Plate with a hole, $d/W = 0.1$, in tension. The hole is drawn as 6 facets per quarter | Peak $3.032 \times$ the gross stress: $K_{t,\mathrm{net}} = 2 + (1 - d/W)^3 = 2.729$, divided by $1 - d/W$. The hole must be found as an arc of radius 10 with 7 drawn points. Status converged | Heywood (1952). The manifest says Howland (1930) agrees within 1 %; that was not checked again for these notes | 1.5 % |
| The same hole drawn as 90 facets per quarter | The same 3.032, status converged, 91 drawn points | as above | 1.5 % |
| Ring in plane stress, $r_i = 50$, $r_o = 100$, $p = 10$, both circles drawn as 6 facets per quarter | Von Mises at the bore $\sqrt{16.667^2 + 16.667 \cdot 10 + 10^2} = 23.333$. Hoop 16.667 at the bore, 6.667 outside. Status converged | Lamé, closed form | 0.5 % on von Mises, 1 % on hoop |
| Elliptic hole, semi-axes 10 across the load and 5 along it, 45 facets per quarter, wide plate | $K_t = 1 + 2a/b = 5$. Status must be `limitedByDrawing`: an ellipse is not a circle | Inglis (1913) | status exact; value 5 % |
| The 6-facet hole again with `curves: "asDrawn"` | Status must be `limitedByDrawing` for the study and for the overall peak | none: a check of the rule | status exact |

The third and fourth cases together check that a circle drawn with 6 facets and with 90 facets
gives the same answer within the tolerance. No fillet or notch with a published factor is
among the known answers. The ellipse
is the only curved edge that is not a circle.

## What was read and what was ported

- **The library** was copied from the ForgeCraft project's `crates/fea`. `PROVENANCE.md` lists
  it under "Absorbed app crates", which it describes as our own code.
- **The known answers** take formulas from the sources in the table. Only those formulas and
  the numbers worked out from them appear in the manifest and the source.
- No file of the library or the instrument carries a `Provenance:` tag, the mark this
  repository puts on ported or copied code.

## Third-party code and licences

Read from the two crates' `Cargo.toml`, `packs/draft/Cargo.lock` and the outside crates' own
`Cargo.toml`. Direct dependencies are listed, and what our own crates under the instrument
bring in. The dependencies of those outside crates are not listed.

| Crate | Version | Licence | Use |
|---|---|---|---|
| spade | 2.15.1 | MIT OR Apache-2.0 | Constrained Delaunay triangulation and its refinement |
| faer | 0.24.4 | MIT | Sparse Cholesky; built with its `rayon` feature on native targets, but run on one thread since 0.2.4 |
| robust | 1.2.0 | MIT OR Apache-2.0 | Exact predicates for the library's 3D mesher (`solid/delaunay.rs`). The instrument does not call the 3D code |
| serde, serde_json | 1.0.229, 1.0.154 | MIT OR Apache-2.0 | JSON |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | Error types |
| gltf (through our `bench-scene`) | 1.4.1 | MIT OR Apache-2.0 | A dependency of `bench-scene`, which uses it to read `.glb` files. This program only writes one |
| libm (through our `bench-protocol` and `bench-portable-math`) | 0.2.15 | MIT | Maths functions |

## What it does not cover

- **No elastic-plastic or contact solve in plane stress.** It is refused with a message.
- **No convergence check for elastic-plastic or contact studies.**
- **Only circles are made exact.** Ellipses, splines and other curves stay faceted and read
  `limitedByDrawing`. Two tangent arcs of different radius that turn the same way, with no
  straight piece between them, are not one circle and are not split. They also stay faceted.
- **The arc thresholds are rules, not proofs.** They are 0.1 % of the radius, a 20° joint, and
  a facet 3 times longer than its neighbours. So a regular polygon is taken as a circle only
  when its joints turn less than 20°, which needs more than 18 sides. A drawing whose points
  are rounded by more than 0.1 % of a small radius stays faceted.
- **The singular rule does not ask where the peak is.** When the overall peak is singular, the
  peak away from supports governs, even if the singular point is not at a support.
- **Supports are rigid** and hold x, y or both. There are no spring supports. A symmetry edge
  counts as a support for the peak away from supports.
- **Probes read the nearest node.** They do not interpolate.
- **The known answers cover linear plane stress and linear axisymmetric studies only.** Plane
  strain, plasticity, contact, thermal strain and bearing loads have unit tests in the library
  (`tests.rs`, `nonlinear.rs`, `thermal.rs`). Those tests are not among the instrument's known
  answers and were not run for these notes. Body loads have neither.
- **2D only.** The library also has 3D code. This instrument does not call it.

## History

- **0.2.4 (11 and 12 December 2026, issue #5): one thread, and the slope declared near zero.**
  - faer splits a factorisation across every core, and the split changes the order of the
    sums. Measured with 0.2.3 on the Kirsch known answer: 1, 2, 4 and 12 threads on one Mac
    gave four different sets of bits (33 numbers; outside the near-zero readings the largest
    change was $10^{-10}$ relative). Linux gave the same picture: 2 of 7 known answers changed
    with the thread count. Every factorisation now runs on one thread, so the readings depend
    on the arithmetic only. All 7 known answers give the same bits at 1, 2, 4 and 12 threads
    (Mac) and on one core, 1, 4 and 16 threads (Linux).
  - One thread was not slower where it was timed (12-core Mac). On the Kirsch known answer an
    independent reader measured 1.41 s on one thread against 1.54 s for 0.2.3 on all cores. On
    the same study with a mesh four times finer (399108 nodes), 16.5 s against 21.5 s, timed
    once while the machine also ran a build. Larger studies were not timed.
  - Two machines still differ: faer picks its vector code when the program starts (NEON on
    arm64, AVX2 with FMA on x86-64 when the processor has it, plain code otherwise), and each
    sums in its own order. Measured Mac (arm64) against Linux (x86-64), all 7 known answers:
    probe stresses differ by up to $6 \times 10^{-12}$ relative, inside the $10^{-9}$ every
    reading is held to. The readings that are differences of close numbers differ more and are
    declared in the manifest: the residual and the equilibrium error (near zero), each peak's
    `change` (up to $6 \times 10^{-8}$ relative) and now also each point's `slope`.
  - Why the slope is declared: a slope at or below $10^{-9}$ is written as 0 (`ROUNDING` in
    `convergence.rs`). A slope near that edge can be written 0 on one machine and just above
    $10^{-9}$ on the other, which no relative tolerance accepts. So the slope has a band near
    zero of $2 \times 10^{-9}$: two labs agree when both slopes lie within it. Away from zero the
    slope is held to the $10^{-9}$ relative floor like any reading (the largest difference
    measured, on the Kirsch case, was $9.3 \times 10^{-10}$ relative, which the floor accepts).
  - The files `nodes.csv` and `scene.glb` differ in their last digits between the two
    machines.

- An earlier build of this program meshed every curve as the facets it was drawn with. The
  value at a fillet then depended on the drawing. `curves.rs` records the case: a wall
  bracket's R25 fillet drawn as 6° facets read 78.8 MPa and was called converged; drawn at
  0.5° it read 76.3.
- Two changes came from that: circle arcs are meshed as true arcs, and a peak on any other
  faceted curve reads `limitedByDrawing`, never converged. The last five known answers were
  added to pin both.

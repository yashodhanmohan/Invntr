# fea3d: notes

These notes describe the program as it is now: `packs/core/src/bin/bench-fea3d.rs`. It runs
`gmsh` as a separate program for the geometry and the mesh. It uses this repository's
`bench-protocol` crate to read the request and write the result, and `bench-scene` to write
`scene.glb`.

## What it does

3D linear elastic stress and deflection of one solid part.

- **Part:** a box, a cylinder or a tube (either also as a sector, for quarter models), a 2D
  outline extruded through a thickness with round holes and corner fillets, or a STEP file.
- **Supports and loads** act on whole CAD faces. A face is picked by a plane, a box or a hole.
- **Loads:** pressure, a total force spread evenly over the area, a traction (force per area),
  or a pin bearing on a hole.
- **Readings:** peak von Mises stress and where, the peak away from supports, the mesh
  convergence check, safety factor on yield, largest displacement, applied load against
  reactions, mesh size and quality, values at probe points.
- **Files:** `scene.glb` (the surface coloured by von Mises in 12 bands, CAD edges as lines),
  `results.csv` (the readings and every convergence level), `nodes.csv` (every node: position,
  displacement, stress), `part.step` (the part as built; its header time stamp is replaced by a
  fixed one).

## Method

1. **Geometry and mesh (gmsh).** The program writes a `.geo` script that uses gmsh's
   OpenCASCADE kernel and runs `bin/gmsh` on it.
   - Elements are second-order tetrahedra with 10 nodes. Their mid-edge nodes follow curved faces.
   - `Mesh.MeshSizeMax` is `mesh_size`. `Mesh.MeshSizeFromCurvature` is `curve_elements`
     (default 24 elements round a full circle).
   - gmsh runs on one thread with `Mesh.RandomSeed = 1`.
   - The mesh comes back as a version 2 `.msh` text file. The program reads it itself.
2. **Elements.** The program assembles the stiffness of each 10-node tetrahedron itself:
   isoparametric quadratic shape functions, a 4-point Gauss rule, isotropic Hooke's law with
   $\lambda = E\nu / ((1+\nu)(1-2\nu))$ and $\mu = E / (2(1+\nu))$.
3. **Loads.** Face loads are integrated on the 6-node triangles of the picked faces with a
   6-point Gauss rule. A bearing load is a pressure $\propto \cos\theta$ on the half of the hole
   that faces the load, the same along the hole's axis, scaled so its resultant is the given
   force.
4. **Supports.** Held directions are set to zero displacement. Before solving, the program
   checks that the supports stop all six rigid-body motions. If not, it stops and names the
   free motion.
5. **Solve.** Conjugate gradients on $3 \times 3$ node blocks.
   - Preconditioner: block incomplete Cholesky with no fill-in, IC(0). If that factorisation
     breaks down it is tried again with the diagonal scaled up (by $10^{-4}$ up to 0.2). If all
     tries fail, block SSOR is used. `summary.solver` says which one ran and how many iterations.
   - The iteration stops when its running relative residual is under $10^{-11}$. The true
     residual $\lVert f - Ku \rVert / \lVert f \rVert$ on the free directions is then computed
     afresh. It is accepted at $10^{-10}$ or less. Otherwise the iteration restarts from it.
   - At most 12 000 iterations. If they run out, the solve fails when the true residual is over
     $10^{-6}$. Under that, the result is returned. `summary.residual` always shows the true
     residual.
6. **Stress.** Stress is computed at the ten nodes of each element and averaged at each node
   over the elements that share it. Von Mises stress is taken from the averaged stress.
7. **Reactions.** The sum of $Ku - f$ over the held directions. `equilibrium_error` is
   $\lvert \text{applied} + \text{reactions} \rvert / \lvert \text{applied} \rvert$.
8. **Probes.** A probe point is located in the straight-sided tetrahedron on the element's four
   corners. Displacement and the averaged stress are then interpolated with the quadratic shape
   functions. A point in no such tetrahedron (for example just outside it on a curved face)
   takes the nearest node and reports `inside: false`.
9. **Mesh quality.** `quality_min` and `quality_mean` use the formula of gmsh's SICN measure
   (1 is a regular tetrahedron, 0 is flat). The program computes it itself at five points of
   each element (the four corners and the centroid) and keeps the lowest. It is not read from
   gmsh.

### Peaks and the convergence check

- **Peak away from supports:** the largest von Mises stress at nodes farther than
  $1.5 \times$ `mesh_size` from every node of a support.
- **Symmetry planes are not supports for this rule.** A support picked by a `plane` selector
  that holds only the direction normal to that plane counts as a symmetry plane. A frictionless
  roller makes no singularity. `symmetry: true/false` on the support overrides this.
- **The check** follows up to two points: the overall peak, and the peak away from supports
  when it is more than one `mesh_size` from the overall peak.
  - Let $h_0$ be the smaller of `mesh_size` and the element size measured at the point. The
    whole part is meshed and solved again twice, with a gmsh `Ball` field of radius
    $1.5\,h_0$ round the point (its `Thickness` set to the same value) asking for elements of
    $h_0/2$, then $h_0/4$. Two points mean four extra solves.
  - The value on each mesh is the largest nodal von Mises stress within one `mesh_size` of the
    point. For the peak away from supports, only nodes away from supports count.
  - **singular:** the least-squares slope of $\ln\sigma$ against $-\ln h$ over all levels is
    0.1 or more, the last value is above the first, the last step went up, and it changed by
    more than 1 %.
  - **converged:** otherwise, if the last refinement changed the value by 2 % or less.
  - **notConverged:** anything else.
- **Governing peak:** the overall peak, unless it is singular. Then the peak away from supports
  governs. If the two were the same point, there is no second point, and the singular overall
  peak still governs. The safety factor is yield over the governing peak on the finest mesh. A
  singular governing peak gives no safety factor.
- The check is skipped above 400 000 nodes, and with `convergence: false`. The governing value
  is then read on the first mesh: the peak away from supports when the overall peak sits at a
  support, otherwise the overall peak.

The status rule and its numbers are the same as in fea2d's library
(`packs/draft/crates/fea/src/convergence.rs`: `classify`, `verdict`, and its 3D levels, ball and
read radius). The differences found include these:

- For the peak away from supports, this program reads only nodes away from supports. The
  library reads every node near the point.
- The library skips its own 3D check above 120 000 nodes.
- The library can stop refining at the facets of a tessellated face and then says "limited by
  the drawing". This program has no such floor and no such status.

**Rounding is reported as zero.** Two machines solve the same mesh to about thirteen digits and
differ after that. So a change between two meshes at or below $10^{-9}$ of the value is written as
0 and no ratio is made from it; a growth exponent at or below $10^{-9}$ is written as 0; and a
reaction component at or below $10^{-9}$ of the load is written as 0. The equilibrium error and the
solver residual keep what was computed.

## Known answers and their sources

All are closed-form results of standard elasticity and beam theory. The manifest names them;
it records no book or page for them.

| Case | Known answer | Tolerance |
|---|---|---|
| Cantilever $200 \times 10 \times 10$ mm, $E = 200$ GPa, $\nu = 0.3$, 100 N at the free end, wall face clamped | Tip deflection $PL^3/(3EI) + PL/(kGA) = 1.6031$ mm (Timoshenko beam, $k = 5/6$). Bending stress on the top face $6P(L-x)/(bh^2)$: 108 MPa at $x = 20$, 60 MPa at $x = 100$ | 1 % each |
| same | The peak at the clamped edge must read singular. The study must read converged, judged by the peak away from the wall. Equilibrium error and residual at most $10^{-8}$ | exact statuses |
| Axial bar $100 \times 10 \times 10$ mm on three symmetry planes, 1000 N | $\sigma = F/A = 10$ MPa, $\delta = FL/(EA) = 0.005$ mm, $u_y = -\nu F y/(EA) = -7.5 \times 10^{-5}$ mm at $y = 5$ | $10^{-6}$: a uniform stress field is inside what quadratic elements represent |
| Lamé thick cylinder, $r_i = 50$, $r_o = 100$, open ends, $p = 10$, quarter model | Hoop stress $\frac{p r_i^2}{r_o^2 - r_i^2}\left(1 + \frac{r_o^2}{r^2}\right)$: 16.667 at the bore, 9.259 at $r = 75$, 6.667 outside. Bore displacement $r_i(\sigma_\theta + \nu p)/E = 0.0049167$ mm. Von Mises at the bore $\sqrt{16.667^2 + 16.667 \cdot 10 + 10^2} = 23.333$. Pressure load on the quarter bore $p\,r_i L = 10\,000$ N | 1 %; load $10^{-6}$; peak must converge |
| Solid cylinder $r = 10$, 100 long, base clamped, traction 10 MPa on the far end picked by a `box` | Load $t\pi r^2 = 3141.59$ N and face area $314.159$. $\sigma_{zz} = 10$ MPa at mid-length, 2.5 diameters from the clamp (Saint-Venant) | load and area 0.1 %; stress 1 % |
| Pin-loaded lug $60 \times 20 \times 5$ mm, hole $r = 4$ at $x = 45$, 1000 N bearing | Applied load sums to 1000 N and the reactions balance it. Shank stress $F/A = 10$ MPa at $x = 20$ (20 mm from the wall, 21 mm from the hole's edge) | load $10^{-9}$, reaction $10^{-6}$, stress 2 % |
| The cantilever read from `samples/bar_200x10x10_mm.step` | The part is 200 mm long and 10 mm high, so the file's units are read as mm. Tip deflection 1.6031 mm | size $10^{-3}$ mm; deflection 1 % |

The 1 % on the cantilever is loose on purpose: beam theory is itself approximate at a clamped
wall. Two cases also check that the top of the scene's legend is the reported peak.

## What was read and what was ported

- **gmsh** is run unchanged as a program. Only its `.geo` script language and its `.msh` file
  format are used.
- **The convergence rule** follows fea2d's library, which is this repository's own code.
- The Rust source carries no `Provenance:` tag, the mark this repository puts on ported or
  copied code.

## Third-party code and licences

Read from `packs/core/Cargo.toml`, `Cargo.lock`, the crates' own `Cargo.toml` and `install.sh`.
Only what the program imports is listed, and what our own crates under it bring in. The
dependencies of those outside crates are not listed.

| Project | Version | Licence | Use |
|---|---|---|---|
| gmsh | 4.14.0 | GPL-2.0-or-later (`install.sh`: "GNU GPL v2+") | A separate program: geometry, meshing, STEP read and write |
| serde_json | 1.0.154 | MIT OR Apache-2.0 | JSON |
| gltf (through our `bench-scene`) | 1.4.1 | MIT OR Apache-2.0 | A dependency of `bench-scene`, which uses it to read `.glb` files. This program only writes one |
| libm (through our `bench-protocol` and `bench-portable-math`) | 0.2.15 | MIT | Maths functions |

**gmsh and the GPL.**
- gmsh is run as a separate process. It is not linked into the program.
- gmsh is not in the repository. `install.sh` downloads the official 4.14.0 build for macOS
  arm64, checks its SHA-256, and puts it in `bin/`, which git ignores.
- gmsh contains the OpenCASCADE kernel, which has its own licence. That licence was not checked
  for these notes.

**Other machines.** `install.sh` only knows macOS arm64. On any other machine the instrument
does not run until a gmsh 4.14.0 program is put at `instruments/fea3d/bin/gmsh` by hand. The
program looks for `gmsh` only beside its own executable.

## What it does not cover

- **Linear elastic, small displacement, one isotropic material.** No plasticity, contact, bolt
  preload, thermal load, body load (no gravity) or modal analysis.
- **Supports are rigid.** There are no spring supports and no remote loads. A peak at a held
  face is an idealisation: no bolt, no clearance, no contact. The run warns when the overall
  peak sits there. Such a peak can pass the 2 % rule and still be an artefact of the rigid hold.
- **Selectors pick whole CAD faces**, by coordinates only. A face is picked only when every
  node on it satisfies the selector. A load on part of a face is not possible.
- **Loads:** no moments, no torques, no prescribed non-zero displacement.
- **STEP:** the only STEP case among the known answers is the sample: one solid, in mm. The
  script sets `Geometry.OCCTargetUnit = "MM"` and tells gmsh to fragment a file with several
  solids into one mesh. Neither has a known-answer case.
- **Convergence check:** it re-meshes and re-solves the whole part each time, so it costs up
  to four more full solves. It refines only round the peaks of the first mesh. It has no rule
  for a peak that sits on the facets of a tessellated surface in an imported STEP.
- **Stress recovery is node averaging.** There is no error estimate beyond the convergence
  check.
- **One solver.** The `solver` input accepts only `"auto"`. Any other name is refused.

## History

- The first version of this instrument was a Python script. It used gmsh's Python module,
  scikit-fem for assembly, and SciPy with PyAMG for the solve. It has been replaced by the
  compiled program described above. None of those Python packages is used any more.
- That version offered `solver: "direct"` and `"amg"`. The current program refuses both, so
  that a result is never labelled with a solver that did not run.
- With that version, a wall-bracket study was compared with fea2d. It showed that fea2d's peak
  at a fillet depended on how finely the fillet was drawn. fea2d was changed after that: it now
  meshes circle arcs as true arcs (see its notes). The numbers of that study came from the
  Python version and are not repeated here.
- The sample STEP file was written by that version through gmsh. Its header names Open CASCADE
  7.8 as the writer.

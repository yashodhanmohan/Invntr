# solid: notes for the master (package P1)

## First step after a checkout

`sh instruments/solid/install.sh` (needs network, about 2 minutes, 262 MB in `instruments/solid/bin/`,
git-ignored). Without it the kernel refuses the instrument with a misleading message ("not built:
... cargo build --release"): the missing file is `bin/solidcraft-cli`, not a Rust build.
`install.sh` knows macOS arm64 only; JARVIS (Linux x86_64) would need the
`solidcraft-0.45.0-linux-x86_64.tar.gz` asset and a second branch in the script.

## Provenance row (for PROVENANCE.md)

| What | Project | Licence | Where | Version |
|---|---|---|---|---|
| `instruments/solid/bin/solidcraft-cli` (fetched by `install.sh`, not committed) | SolidCraft, Tangency Labs | MIT OR Apache-2.0 (brand/UI crates under their own licence, not used here) | https://github.com/tangency-labs/solidcraft | release v0.45.0, asset `solidcraft-cli-0.45.0-macos-universal.zip` sha256 `485db24e83a610d41feb001f40fe40bb05cccf6b7bcc4220bb41f9979be96f02`; arm64 slice (`lipo -thin arm64`) sha256 `b63e8b78100fc6edee787493989cac59c65ed166ad0c9f7ba1c9022e218324cc` |
| Its geometry kernel | solidcore, a Rust port of SMLib and SM_API from NVIDIA's USD BRep | Apache-2.0 | https://github.com/tangency-labs/solidcore (vendored in SolidCraft); upstream https://github.com/NVIDIA-Omniverse/usd-brep | USD BRep v1.0.1, commit 3fd5b95 (from the release's THIRD-PARTY-LICENSES.txt) |

The binary's `NOTICE`, `LICENSE-MIT` and `LICENSE-APACHE` are copied into `bin/` next to it.
`crates/forge-cad` (older SolidCraft kernel crates) was not touched.

## Line for BENCH.md's table

| `solid` | One parametric solid model of a part or an assembly from a JSON model script: STEP (read back and checked), a 3D scene (one mesh per part), volume, mass, centre of mass, bounding box and area per part and for the assembly; SolidCraft's headless CLI, pinned | written for the Bench (roadmap P1), wraps SolidCraft 0.45.0 |

## How it works

`run.py` (uv, numpy pinned) reads the model script, evaluates parameters and expressions itself
(numbers, parameter names, + - * / **, pi, sqrt, sin/cos/tan in degrees, atan, abs, min, max),
and writes a SolidCraft command script with plain numbers: each instance is built from its part's
features in the part's own frame (first feature: a new body named as the instance; every later
solid feature: a new tool body, then `solid.combine` join/cut/intersect, so nothing depends on
SolidCraft's "auto" operation), placed by `solid.move` with a rigid matrix, given a material with
the part's density. Then one `inspect.measure` (exact B-rep mass properties), STEP export, one OBJ
per instance for the scene. A second CLI call reads `model.step` back (`eval --in`) and compares
body count and volumes. One CLI process per run; about 3 s for HV-1.

Readings: `parts.<instance>.{volume_mm3, mass_g, mass_kg, com_mm, com_x_mm.., bbox_min_mm,
bbox_max_mm, size_mm, area_mm2}`, `by_part.<part>.{count, mass_g, mass_kg, volume_mm3}`,
`assembly.{mass_g, mass_kg, com_mm, size_mm, ...}`, and top-level `total_mass_kg`, `com_mm`,
`size_mm`, `step_ok`. Mass is computed here as volume x density (the kernel's own `mass_g` is kept
as `kernel_mass_g`; they agree). Assembly centre of mass is sum(m c)/sum(m) over the bodies.

## Admission (8 cases, all closed forms)

Box (V, A, centroid, mass, size); cylinder (pi r^2 h, 2 pi r h + 2 pi r^2, h/2); box with an
off-centre through hole (V, A, the shifted centroid x); a two-part assembly, both parts built at
the origin and overlapping before placement, unequal densities, one turned 90 deg about Y and
moved (combined centre of mass, part position, overall size, 2 meshes, 2 STEP bodies); an
extruded trapezoid (shoelace centroid, area with the slanted side); a parameter override plus a
fillet (V = whL - (4 - pi) r^2 L / 4); a half cylinder made by a box cut (pi R^2 L / 2, centroid
4R / 3 pi, area); a box with a cylinder cut along Y, an extruded triangle cut from a sketch at an
offset origin and a chamfer (V = 6000 - 80 pi - 515). Tolerance rel 1e-9 (abs 1e-9 on zeros): the kernel
integrates exactly on planes and cylinders and the observed errors are about 1e-15 relative, so
1e-9 leaves six orders of room and still catches any real error. The fillet case also checks that
the override (`parameters: {L: 30}`) reaches the geometry.

## Choices made for HV-1 (the drawing leaves these open)

Model file: `instruments/solid/cases/hv1.json`. Frame corner at the origin, x along 70, y across
30 (the flex direction), z up 20.

1. **Frame:** a solid 6061 block 70 x 30 x 20 with a pocket open at the top: end walls 3 mm, side
   walls 2 mm, floor 4 mm. Four 3.4 mm (M3 clearance) mounting holes through the floor at
   x 15 / 55, y 6 / 24, chosen clear of the mass's swing. The drawing's R1.5 circle near the
   corner (x 67.75, y 3) is not explained; not modelled.
2. **Clamps:** 6 x 12 (top view, as drawn) x 16 mm high, standing on the floor, hardened ground
   steel 7.85 g/cm3 (the drawing names no material; "faces flat to 0.005 mm" suggests ground
   steel). Each is one body with a slot as wide as the strip (0.080 mm) running 5.0 mm in from
   its inner face at 6.0 deg (so a 1 mm web joins the two jaws) and two 2.2 mm holes perpendicular
   to the seat, 2.5 mm along the seat from the clamp edge, on the strip's hole lines. The seat
   line passes through the clamp's inner edge on the frame's centre line (so both clamp edges
   sit on one line, 49.500 apart, as the strip analysis assumes); the drawing's schematic line
   passes through the block's centre instead, which would put the edges 0.315 mm to either side. The right
   clamp is the left one turned 180 deg about z, which keeps the seats parallel: tilted in the
   same sense, as the drawing says. Inner faces 49.500 mm apart.
3. **Strip:** the flat pattern exactly as drawn (60 x 10 x 0.080, holes 2.2 at 2.5 / 2.5 and
   2.5 / 7.5 from each end, 7.9 g/cm3), placed **flat and straight** on the frame's centre line,
   width vertical, centred 12 mm up. It is not buckled and not bent into the 6 deg seats: it
   overlaps the clamp slots' walls by up to 0.5 mm near its ends in the picture.
4. **Tip mass:** two half cylinders R 5.6 x 10 (cylinder minus a box), W90 17.0 g/cm3, flat faces
   on either face of the (flat) strip at its centre, axis vertical.
5. **Not modelled:** the 1:10 trim wedge and M3 set screw (the wedge as drawn, x 65.75..68.75,
   would not fit inside the 3 mm end wall chosen here: the pocket or the wall needs changing when
   the wedge is designed), the clamp screws, polyurethane end stops, piezo patches, the R0.2
   clamp-edge radii, adhesive.

Not trusted: the **assembly's centre of mass along y** (the real strip is buckled about 2.7 mm to
one side, carrying the 16.7 g mass with it; the model puts it on the centre line) and anything
else that depends on where the strip and mass sit. Part masses do not depend on it.

## Gaps and things not trusted

- **Drawings from the model: done in 0.2.0 (roadmap W5)** with the opt-in input `drawing_data`
  (writes `drawing.json`: each part rebuilt in its own frame with exact faces, edges and mass, and
  its projected views; case 9 admits the edge counts) and the new `drawing` instrument; see
  `instruments/drawing/NOTES.md`. The paragraph below is the P1 plan, kept for the record.
  Before 0.2.0: not done. What exists: `model.step` (AP242,
  named bodies) and SolidCraft itself has drawing commands (`drawing.*`, `file.export_view_dxf`:
  projected views to DXF with hidden lines, `drawing.export` to SVG/PNG). The next step is to add
  `views: [...]` to the model script and call `file.export_view_dxf` per view in the same CLI run,
  then hand the DXF to `draft` for dimensions and the title block. Not tried here.
- **Simulation mesh:** SolidCraft exports `3mf-tagged` (triangles carrying their B-rep face) and
  STEP; no volume mesh. `fea3d` (P2) will need its own mesher (gmsh) on `model.step`.
- **Offered but not checked by admission:** mode `intersect`, box `center`, extrude `direction`
  (negative / symmetric), hole `direction` and `depth` (blind holes), `quality` other than
  standard. Each runs through SolidCraft as documented, but no known answer pins it here.
- **STEP read back only by the program that wrote it** (SolidCraft `eval --in`). No second
  reader (FreeCAD, OpenCascade) has opened `model.step` yet.
- **Fillet radius too large is not refused:** SolidCraft 0.45.0 built a body when asked for a
  20 mm fillet on a 10 mm cube's edge (closed, a strange volume). The instrument does not catch
  this; check a fillet's volume against its formula when it matters.
- Mirror (a left- and right-handed copy) is not offered: placements are rotations only.
- Features are limited to box, cylinder, extruded polygon, hole, fillet, chamfer. No arcs in
  profiles, revolve, shell, pattern, sheet metal; SolidCraft has them all, the script just does not
  expose them yet.
- The scene's meshes come from SolidCraft's OBJ export at "standard" quality; the window draws
  them with flat colours per part, metal finish 0.85 / 0.35. HV-1's scene has about 83k triangles
  (2.5 MB), most of them on the strip's tiny hole walls.
- The admission hash reads the 262 MB binary twice per gate check (the folder walk and
  `hash_files`) on every run: HV-1 takes 1.8 s inside the instrument and about 3 s wall time
  (not split further). A kernel option to skip a `bin/` already in `hash_files` would cut that.
- SolidCraft may write crash reports under the user's application-support folder if it crashes
  (`solidcraft-cli crashes dir`); none were seen.

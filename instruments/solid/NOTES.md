# solid: notes

## First step after a checkout

Run `sh instruments/solid/install.sh` once. It needs the network. It fetches the SolidCraft
command-line program into `instruments/solid/bin/` (about 262 MB, git-ignored). Without it the
program stops with "the SolidCraft CLI is not installed".

`install.sh` handles macOS on arm64 only. On any other host it stops with an error. The script has
no branch for another host.

## What the program does

`bin/bench-solid` is a compiled Rust program (`packs/core/src/bin/bench-solid.rs`). It does no solid
modelling itself. It writes a command script, runs the separate program `bin/solidcraft-cli` on it,
and reads the results back.

1. **Parameters.** The model's `parameters` are worked out first; `parameters` given as an input
   override them by name. An override of a name the model does not declare is refused. Expressions
   take numbers, parameter names, `+ - * / **`, brackets, `pi`, `sqrt`, `abs`, `min`, `max`,
   `sin cos tan` (argument in degrees) and `atan` (result in degrees).
2. **Build.** Each instance is built from its part's features, in the part's own frame. The first
   feature makes a new body named as the instance. Every later box, cylinder or extrusion makes a
   tool body, which `solid.combine` then joins, cuts or intersects. Holes, fillets and chamfers go
   to SolidCraft's own commands.
3. **Place.** The instance is moved by one rigid matrix: the listed rotations, in order, about
   world axes, then the translation.
4. **Measure.** One `inspect.measure` gives each body's volume, centre of mass, bounding box and
   area. Then the model is exported to STEP, and each instance to an OBJ mesh.
5. **Readings.** Mass is computed here: $m = V \rho / 1000$ in grams, with $V$ in
   $\mathrm{mm^3}$ and $\rho$ in $\mathrm{g/cm^3}$. SolidCraft's own mass is kept as
   `kernel_mass_g` and is not compared. The assembly's centre of mass is
   $\sum m_i c_i / \sum m_i$. Its bounding box is the union of the bodies' boxes. Its area is the
   sum of the bodies' areas.
6. **STEP check.** A second call (`solidcraft-cli eval --in model.step`) reads the STEP file back.
   `step_ok` is true when the body count matches and every volume agrees within $10^{-6}$
   relative. Otherwise the run carries a warning.
7. **Scene.** `scene.glb` is built from the OBJ meshes, one mesh per instance, turned from Z up to
   Y up. Colour comes from the part's `color`, or from a word in its material name (steel,
   aluminium, tungsten, brass, copper), else grey. The default finish is metallic 0.85, roughness
   0.35.
8. **Table.** `parts.csv` holds one row per instance and one for the assembly.

The run fails when a body is left that no instance owns, when an instance has no body, or when a
body is not a closed solid.

Names are 1 to 40 characters of a-z, 0-9 and `_`, starting with a letter. An instance name may not
start with `tool_`, and no instance name may begin with another instance's name.

### With `drawing_data`

The program also writes `drawing.json` for the `drawing` instrument. This takes one or two more
SolidCraft runs.

- Each part is built once more in its own frame, unplaced, and measured. The other parts are
  hidden while its views are made. Its volume must equal each of its instances' volumes within
  $10^{-9}$ relative; if not, the run carries a warning and `drawing.ok` is false.
- `model.faces` and `model.edges` give each part's faces (plane normals, cylinder axes and radii)
  and edges.
- `file.export_view_dxf` gives the projected views: front, top, right and isometric, for each part
  and for the assembly. The camera is set with a field of view of 0; the `drawing` instrument
  treats the views as parallel projections. Hidden edges are asked for as dashed, curves as arcs,
  tolerance 0.001.
- A part gets one more view along the axis of each cylindrical face whose axis is not along X, Y
  or Z.
- Hidden pieces that lie within 0.001 mm of a visible edge are dropped. The test samples the ends
  and middle of each straight piece, and nine points on a circle or arc.
- `n_visible` and `n_hidden` count edges. Collinear pieces that touch count as one. Two pieces
  that meet end to end at less than 20 degrees, with no third piece at that point, count as one.
  A full circle counts as one.

## Known answers

The manifest holds nine cases. Eight are closed forms of geometry: volumes, areas, centroids,
masses and sizes for a box, a cylinder, a box with a hole, a two-part assembly, an extruded
trapezoid, a filleted bar, a half cylinder, and a block with three cuts. The ninth counts the edges a person
would count in each view of two simple parts. No book is cited. Tolerance is $10^{-9}$ relative
($10^{-9}$ absolute where the answer is zero). Counts must be equal.

No case uses: mode `intersect`, box `center`, extrude `direction`, `x_dir` or `y_dir`, hole
`direction` or `depth`, a `quality` other than standard, `model_file`, or a rotation about an axis
other than X, Y, Z. These are passed to SolidCraft but no known answer pins them.

## The model file `cases/hv1.json`

A six-instance assembly of four parts. It is not one of the manifest's cases. The file names a
design drawing as its source; that drawing is not in this repository. The file also says the
choices the drawing leaves open are listed here. The drawing was not read for these notes, so this
list gives the values in the file, not which of them were choices:

- **Frame**: aluminium block 70 x 30 x 20 mm, 2.70 $\mathrm{g/cm^3}$, with a pocket open at the
  top. End walls 3 mm, side walls 2 mm, floor 4 mm. Four 3.4 mm holes through the floor at x 15
  and 55, y 6 and 24.
- **Clamp** (two, the second turned $180^\circ$ about Z): steel block 6 x 12 x 16 mm, 7.85
  $\mathrm{g/cm^3}$, standing on the floor. A slot 0.080 mm wide runs 5.0 mm in from the inner
  face at $6^\circ$. Two 2.2 mm holes cross the slot at right angles, 2.5 mm along the slot from
  the inner face. The inner faces are 49.5 mm apart.
- **Strip**: 60 x 10 x 0.080 mm, 7.9 $\mathrm{g/cm^3}$, four 2.2 mm holes, 2.5 mm from each end
  and 2.5 and 7.5 mm across. It stands on edge on the frame's centre line, centred 12 mm above
  the frame's base.
- **Tip mass** (two): a half cylinder of radius 5.6 mm, 10 mm long, 17.0 $\mathrm{g/cm^3}$, one on
  each face of the strip at mid length.

The strip is modelled flat and straight. It is not bent into the slanted slots, so it overlaps the
slot walls near its ends. Nothing else is modelled: no screws, no other parts. Readings that depend
on where the strip and the tip masses really sit, such as the assembly's centre of mass across the
frame, should not be trusted.

## Third-party programs and code

| What | Licence | Where | How it is used |
|---|---|---|---|
| SolidCraft command-line program, release v0.45.0 | MIT OR Apache-2.0. Its `NOTICE` puts the brand and interface parts under a separate licence. | https://github.com/tangency-labs/solidcraft, asset `solidcraft-cli-0.45.0-macos-universal.zip`, sha256 `485db24e83a610d41feb001f40fe40bb05cccf6b7bcc4220bb41f9979be96f02`; the arm64 slice has sha256 `b63e8b78100fc6edee787493989cac59c65ed166ad0c9f7ba1c9022e218324cc` | Fetched by `install.sh`, not committed. Run as a separate program. `PROVENANCE.md` records it as wrapped, not copied. |
| Its geometry kernel, solidcore | Apache-2.0. The `NOTICE` describes it as a Rust port of the SMLib and SM_API components of USD BRep (https://github.com/NVIDIA-Omniverse/usd-brep). | Inside the SolidCraft binary | Not called directly. |
| Rust crates `serde`, `serde_json`, `image` | Not checked here | crates.io, named in `packs/core/Cargo.toml` | Compiled in. |

`install.sh` copies SolidCraft's `NOTICE`, `LICENSE-MIT` and `LICENSE-APACHE` into `bin/`. It cuts
the universal binary to its arm64 slice and checks both sha256 values.

The program does not ask the binary for its version. The reading `kernel` is the fixed text
`SolidCraft 0.45.0 (solidcore B-rep)`.

## What it does not cover

- **How exact SolidCraft is.** The program trusts the volumes, areas and centres SolidCraft
  returns. The cases above hold them to $10^{-9}$ on planes and cylinders only.
- **Features**: box, cylinder, extruded straight-sided polygon, hole, fillet, chamfer. No arcs in
  profiles, no revolve, shell, pattern or sheet metal.
- **Placement**: rotations and a translation. No mirror.
- **Fillet and chamfer sizes** are passed on without a check against the part.
- **The STEP file** is read back only by the program that wrote it. No second reader is used.
- **The scene's meshes** are for looking. No reading comes from them.
- **No volume mesh** is written.
- **The views in `drawing.json`** are SolidCraft's projections. This program does not check them
  against the model. Only the edge counts of the ninth case test them.

## History

An earlier version of this instrument was a Python script (`run.py`, with `drawing_data.py`) using
NumPy. Both files are deleted.

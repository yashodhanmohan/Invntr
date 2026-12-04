# drawing: notes for the master (package W5, drawings from the solid model)

## What was built, and why this shape

Two pieces, split along "who measures what":

1. **`solid` 0.2.0** (extension, opt-in input `drawing_data: true`, default off so the old eight
   cases run unchanged). It writes `out/drawing.json`: every part built again in its own frame,
   checked to have its placed instances' volume (rel 1e-9, else a warning and `drawing_ok: false`),
   with the exact B-rep facts SolidCraft gives (`model.faces`: plane normals, cylinder axes and
   radii; `model.edges`; `inspect.measure`: bounding box, mass) and the projected views
   (`file.export_view_dxf`, hidden edges kept dashed, orthographic): front, top, right, iso, and one
   auxiliary view per slanted hole axis; plus the assembly's views. Hidden pieces lying under a
   visible edge (within 0.001 mm) are dropped. Edges are counted as a person counts them
   (`n_visible`, `n_hidden`). Code: `instruments/solid/drawing_data.py`, `drawing_file()` in
   `run.py`. Cost: about 1 s more for HV-1 (two extra CLI calls).
2. **`drawing` 0.1.0** (new instrument). It takes `@<solid run>/drawing.json` plus `source_run`,
   or a `model` script (then it runs solid's own `run.py` in a subfolder). It lays out the sheets
   and sends everything to the Bench's drafting engine (`{bench_bin}/bench-draft-cli`), which draws,
   measures and prints the dimensions and writes DXF, PDF and a PNG (white paper, 300 dpi, through
   the engine's `plot` device).

Why not all inside `solid`: `solid` measures the model and must not depend on the drafting
engine. `drawing` is layout, and depends on both. Why not SolidCraft's own `drawing.*`: it
exports SVG/PNG only (no DXF: "dxf is not supported yet"), and the brief asks for the Bench's
drafting engine.

## Where every number comes from

- Lines of the views: SolidCraft's projection of the tessellated bodies (mesh-based: about 1e-7 mm
  error; curved edges come as short chords within 0.001 mm). **Picture only.**
- Dimension end points: the exact B-rep facts. Overall sizes from the bounding box; hole
  diameters from a cylindrical face's radius x 2; hole centres from its axis; pocket walls, floors
  and steps from planar faces' positions; angles from a slanted face's normal (drawn on its
  longest edge); round outline edges (a half cylinder) as R from the cylinder radius.
- The engine measures each dimension itself. The reading is the measurement it stored in the DXF it
  wrote (group 42) x DIMLFAC (= 1 / scale), so the printed text is never fed in. Readings:
  `dims.<sheet>.<view>.<what>` (printed), `drawn.<sheet>...` (paper length), `dimensions` (each
  with model value, printed value, error, and `anchor_offset_mm`: how far its end points lie from
  the drawn lines), `max_dim_error`, `anchor_offset_max_mm`, `scale_check_max_rel`. `all_ok` needs
  error <= 1e-9 relative and anchors within 0.002 mm (the chord tolerance plus room). That anchor
  check catches the original HV-1 failure: a number printed where no geometry is.
- Title block: part, material and density, mass (B-rep volume x density), scale, units,
  projection (third angle, ISO symbol), paper, parameters asked for (`show_parameters`), the solid
  run it was made from, date, sheet n of N. **The source run is checked**: the instrument finds the
  lab's journal from its scratch folder (`lab/scratch/<id>`), and refuses if that run is not a
  `solid` run whose `drawing.json` has the staged file's hash. Date: the source run's date, so a
  replay is byte-identical (checked: replay of r0044 identical).

## Admission

`solid` 0.2.0, nine cases (eight old ones unchanged, all pass), plus:
- 9: box 40 x 20 x 10 with a 6 mm through hole, and an L profile: edges a person counts (box top
  4 lines + 1 circle, 0 hidden; front and side 4 + the hole's 2 hidden; L top 6, front 4 + 1
  hidden, side 5), part rebuilt in its own frame with its instance's volume, mass (8000 - 90 pi) x
  2.7 / 1000 g at rel 1e-9.

`drawing` 0.1.0, four cases, all pass (my lab; re-admitted after these notes were written, cases pass):
1. Box 40 x 20 x 10, one hole D 6 at X 10, Y 10, forced 2:1 on A4: every printed dimension equals
   the script's parameter (sizes on each view, D, X, Y) at rel 1e-9; drawn lengths 80 and 12 (twice
   the model's); DIMLFAC 0.5; mass; scale check <= 1e-12; anchors <= 0.002 mm.
2. The same with X 12, Y 7, D 5: the drawing follows the parameters.
3. Wedge profile (0,0) (40,0) (40,10) (0,30): the slanted face's angle atan(20/40) =
   26.565051177 deg (rel 1e-9); L profile's edge counts; three sheets.
4. Block 400 x 200 x 100: 1:1 cannot fit A3, 1:2 does, A4 would need 1:5, so A3 at 1:2; printed
   400, 200, 100 from drawn 200, 100, 50.

Tolerance 1e-9 relative: errors seen are 1e-16 to 5e-13 (the angle, from paper coordinates);
anything real (a wrong anchor, a scale slip) is orders larger.

## Named case: HV-1 (my lab, `lab/agents/drawing`, study "W5 drawings from the solid")

The runs below were made with the final code; afterwards only NOTES.md files changed, which
changes both folders' hashes, so `bench stale` will flag them in my lab. Re-run them in the main
lab after admission.


| Run | What |
|---|---|
| r0019 | `solid` 0.2.0 on `cases/hv1.json`, drawing_data: total 74.7963 g (as main lab r0569), strip 0.3696 g, clamp 8.2776 g, frame 41.123 g, tip mass half 8.3742 g |
| r0044 | `drawing` from r0019 (source checked): strip 5:1, clamp 5:1, frame 2:1, assembly 2:1 with parts list, all A3; 38 dimensions; max error 7.8e-14; anchors 4.4e-14 mm |
| r0030 | `solid` with strip_L = 70: strip 0.4328 g, total 74.8595 g |
| r0045 | `drawing` from r0030: the strip reads 70, holes at 2.5 / 67.5, mass 0.4328 g; the assembly's parts list follows |

Pictures (pdftoppm -r 110 of each PDF): `lab/agents/drawing/pictures/r0044_0{1_strip,2_clamp,3_frame,4_assembly}.png`
and the same for `r0045_`. Looked at each; fixed on the way: notes over the title block, the
isometric forcing small scales, extension lines running along part edges, long extension lines
through holes, an unreadable 6 deg angle, crossing balloon leaders, and the frame's pocket having
no dimensions at all.

## Limits, not trusted, not done

- **No tolerances, fits, surface finish, thread or "THRU" callouts**: the model has none; the
  sheet says so. A machinist still needs the designer's tolerances.
- **Thin features are notes, not views**: the strip's 0.08 thickness, the clamp's 0.08 seat slot.
  No enlarged detail view; the slot's depth along the seat is not dimensioned.
- **Clamp holes (view A)** are placed from the nearest edge of the face they pass through square:
  2.4958 from the slot face's mouth edge, 5.5 and 10.5 from the bottom. True to the model, but the
  design intent ("2.5 along the seat from the clamp edge", measured on the slot's centre plane) is
  not what is printed. No section view.
- Overall sizes are on every principal view (the brief asked for that), so some repeat.
- Edge counting joins a straight edge that runs tangentially into an arc (counts one).
- Hole versus boss is decided by where the axis sits (round edge on the outline gets R, anything
  inside the outline gets Ø and positions); a pin standing on a plate is dimensioned like a hole.
- Faces slanted about two axes (no principal view sees them edge on) get no angle.
- Balloon leaders end inside the part's outline box, not checked to land on its lines.
- The HV-1 model itself keeps P1's simplifications: the strip flat and straight (not buckled, not
  seated in the slots), no wedge, stops, screws or patches.
- The tip-mass sheet works (R5.6, 10:1) but was not asked for and was not reviewed closely.
- Source-run check depends on the kernel's scratch layout (`lab/scratch/<id>`). **Kernel gap**:
  request.json could carry each file input's source run; then no journal reading is needed.
- `drawing`'s `hash_files` include solid's `run.py`, `drawing_data.py` and the SolidCraft binary,
  and bench-draft-cli: changing `solid` revokes `drawing`'s admission (intended).
- SciCraft/designs/HV-1 is untouched; the hand drawing there is still the old one.

## Provenance

No new outside code or data. Uses SolidCraft 0.45.0 (already in PROVENANCE.md, P1 row) and the
Bench's own draft engine. `pdftoppm` (poppler, Homebrew) was used by me only to look at the PDFs;
the instrument does not need it.

## Line for BENCH.md's table

| `drawing` | A dimensioned workshop drawing from a `solid` model (solid's `drawing_data`): front, top, side, isometric and auxiliary views, hidden edges dashed, overall sizes, holes, pocket faces and angles read from the exact B-rep, title block with the model's mass and the checked source run, assembly sheet with balloons and parts list; DXF, PDF and PNG on A4/A3 at an ISO scale, through the draft engine; every printed dimension read back and returned against the model's value | written for the Bench (roadmap W5) |

And in `solid`'s row: "...; with `drawing_data`, drawing.json for the `drawing` instrument (0.2.0)".

## Files

- New: `instruments/drawing/{instrument.json, run.py, NOTES.md}`, `instruments/solid/drawing_data.py`.
- Changed: `instruments/solid/run.py` (import of drawing_data, the opt-in input, `drawing_file()`),
  `instruments/solid/instrument.json` (0.2.0, input `drawing_data`, outputs, case 9). Solid's
  NOTES.md section "Drawings from the model" is now answered here.

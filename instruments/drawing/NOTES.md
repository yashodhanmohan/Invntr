# drawing: notes

## What the program does

`bin/bench-drawing` is a compiled Rust program (`packs/core/src/bin/bench-drawing.rs`). It lays out
dimensioned sheets from a `solid` model. It renders nothing itself: it sends commands to the
separate program `bin/bench-draft-cli`, which draws, dimensions and writes the files.

1. **Input.** Either `drawing_file` (a `drawing.json` written by `solid` with `drawing_data`) plus
   `source_run`, or a `model` script. With `model`, the program runs `../solid/bin/bench-solid` in
   the subfolder `solid_run` and uses the `drawing.json` it writes.
2. **Sheets.** By default one sheet per part, then an assembly sheet when there is more than one
   instance.
3. **Paper and scale.** The scales tried are 50:1, 20:1, 10:1, 5:1, 2:1, 1:1, 1:2, 1:5, 1:10,
   1:20, 1:50, 1:100 and 1:200, largest first. The first one whose views and dimension room fit
   the sheet is taken. With `paper: auto` the program tries A4 and A3, both landscape, and takes A4
   when it gives the same scale as A3. The manifest calls this list ISO 5455; the program cites no
   standard.
4. **Layout.** Front view at the lower left, top view above it, right view beside it, auxiliary
   views further right. The isometric view goes in a free place at the sheet scale, at half or at
   a quarter of it, or is left out. A front, top or right view thinner than 1 mm on paper is not
   drawn; a note on the sheet says so.
5. **Dimensions on a part sheet.** None on the isometric view.
   - Overall sizes on each principal view, from the part's bounding box.
   - A cylindrical face seen end on, inside the view's outline, is a hole: diameter (radius x 2),
     centre lines, and centre positions from the left and bottom edges. Holes of one diameter
     share one callout. In an auxiliary view the positions are taken from the nearest model edge
     of a face the holes pass through square.
   - A cylindrical face that touches the outline gets a radius.
   - A flat face square to a view axis and inside the outline (a wall, floor or step) gets its
     distance from the left or bottom edge.
   - A flat slanted face seen edge on gets its angle to the view's horizontal or vertical,
     whichever is smaller. It is drawn at the face's longest edge.
6. **Assembly sheet.** Front, top and isometric views. Overall sizes on front and top. Balloons on
   the top view and a parts list: item, part, material, quantity, mass each, mass, total.
7. **Drawing.** Each view's lines are written to a small DXF and imported at the view's place and
   scale. The dimension style sets `DIMLFAC` $= 1/\text{scale}$. The engine writes one DXF, one
   PDF and one PNG per sheet. The PNG comes from the engine's PNG plot device, which the engine
   source sets to 300 dpi.
8. **Reading the dimensions back.** The program opens the DXF the engine wrote and finds each
   dimension by its definition points. The reading `printed` is the measurement the engine stored
   (group 42) times the `DIMLFAC` stored in the dimension style (group 144). An angle is turned
   from radians to degrees. A dimension missing from the DXF fails the run. The reading `text` is
   formatted by this program from that number. The characters the engine drew on the sheet are
   not read.

## Where each number comes from

- **View lines** come from `drawing.json`: they are SolidCraft's projections, made by `solid`.
  They are the picture.
- **Dimension values** come from the model facts in `drawing.json`, as SolidCraft reported them:
  the bounding box, cylinder axes and radii, plane normals and positions, and edge end points.
  None is typed in.
- **Checks.** For every dimension the program returns the model value, the printed value, their
  relative difference, and how far the dimension's end points lie from the drawn lines
  (`anchor_offset_mm`; a hole's centre is tested against circle centres). `all_ok` needs every
  difference at or below $10^{-9}$ and every offset at or below 0.002 mm. If not, the run carries
  a warning; it still finishes.
- **Title block.** Part, material and density, mass (from `drawing.json`), scale, units,
  projection, paper, the parameters named in `show_parameters`, the source run, date, sheet n of
  N. The sheets say "third angle" and carry a projection symbol.

### The source-run check

With `drawing_file`, the program hashes the file (SHA-256) and looks for a record of `source_run`:
first in the `provenance` block of its request, then in `../../journal.jsonl`.

- A record that is not a `solid` run, or whose `drawing.json` hash differs, fails the run. So does
  a `provenance` block that names another run.
- **When no record is found the sheet is still drawn.** The title block then says
  "(not checked)" and the reading `source.verified` is false.
- With `model` there is no source run. The title block says the solid code ran inside this run.

The date is the `date` input, else the time of the source record. With `model`, or with no record,
the date field shows "-".

## Known answers

The manifest holds four cases. All use the `model` input. The expected values are the model
script's own parameters and plain arithmetic: every printed dimension must equal its parameter
within $10^{-9}$ relative; drawn lengths must be the scale times the model's; a slanted face must
read $\arctan(20/40)$; a 400 mm block must land on A3 at 1:2. End-point offsets are held to
0.002 mm. No book is cited.

No case uses `drawing_file` and `source_run`, so the source-run check has no known answer. No case
uses `sheets`, `date` or `show_parameters`. No case checks an auxiliary view, a radius, a wall or
step dimension, the balloons or the parts list.

## Third-party programs and code

| What | Licence | Where | How it is used |
|---|---|---|---|
| `bench-draft-cli`, the drafting engine | The pack's own crates: MIT OR Apache-2.0 (`packs/draft/Cargo.toml`). It is built with the outside crates named in that file; their licences, and which of them the program links, were not checked. | Built from `packs/draft` in this repository; `PROVENANCE.md` records where the pack's crates came from | Run as a separate program, once per sheet |
| `bench-solid` and, through it, the SolidCraft command-line program 0.45.0 | See `instruments/solid/NOTES.md` | `instruments/solid/bin/` | `bench-solid` is run when the input is a `model`. With either input the view lines were made by SolidCraft. |
| Rust crates `serde`, `serde_json`, `image` | Not checked here | crates.io, named in `packs/core/Cargo.toml` | Compiled in. |

The SHA-256 routine is written out in the program source.

The manifest's `hash_files` lists four binaries: `bench-drawing`, `bench-draft-cli`, `bench-solid`
and `solidcraft-cli`.

## What it does not cover

- **No tolerances, fits, surface finish or thread callouts.** The model has none. Every sheet
  carries a note saying so.
- **No section views and no enlarged detail views.** A slot or thickness under 1 mm on paper is
  named in a note, not drawn larger.
- **Hole or boss.** A cylinder inside the outline is dimensioned as a hole, even if it is a pin
  standing on a plate.
- **Faces slanted about two axes** get no angle, because no view sees them edge on.
- **Overall sizes repeat**, since they are on every principal view.
- **Balloon leaders** end at a point inside the instance's bounding box in the view. They are not
  checked to land on its lines.
- **Assembly sheets** carry overall sizes only.
- **Edge counts** come from `solid`. A straight edge that runs smoothly into an arc counts as one
  edge.
- **The sheet's "DRAWN BY" line** prints the fixed text `Invntr drawing instrument (draft engine)`.
  It does not carry the instrument's version; the run's record does.
- **Paper** is A4 or A3, landscape, only.

## History

An earlier version of this instrument was a Python script (`run.py`). It is deleted.

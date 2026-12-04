# W4 window: notes for the master

## What changed (all in `crates/view/`, left uncommitted)

- **`src/sweep.rs` (new).** Sweeps as people read them.
  - Grouping: a run carrying `"sweep": X` is folded under X when X is in the journal (otherwise it
    stays an ordinary row). A study holding a sweep's members shows the sweep row; loose sweeps fold
    the same way. Main lab study "HV-1-repairs-tolerance" (201 ids) is now one row.
  - Row: "Tolerance study of Clamped strip" / "200 random draws · 42 % meet the criterion" /
    "Frequency 23.49 to 26.57 Hz (5–95 %)", a "Show its 200 runs" fold; members listed by draw
    number (from `values.table[id].n`, not completion order) with their reading and a green or red
    dot (meets / misses), failed members in red.
  - Inspector: the question in words (each varied input with its distribution and units, the
    count and seed, the criterion), the share meeting it with its 95 % interval, members that did
    not finish (clickable), each collected reading's lowest / 5 % / median / mean / 95 % / highest /
    sd with units, the varied inputs as drawn. The spec, raw readings and files fold under Details.
    No "Run again" for a sweep (it would call `bench run sweep`); the panel says to ask the AI.
  - Middle: a histogram of the reading (a sorted strip when under 30 members), the criterion band
    green, 5 % / median / 95 % marked; below, the reading against each varied input. Hover tells
    the draw, click opens that member. A member's panel links back: "Draw 71 of 200: Tolerance
    study of Clamped strip... (open the sweep)".
  - Labels and units come from the swept instrument's `present` block and input schema, else the
    key's unit suffix; numbers are scaled for a person (80 µm, not 8.00e-5 m; 185 GPa).
- **`src/stale.rs` (new).** Calls `bench stale` off the UI thread at start, when the journal grows,
  and every 30 s (instruments change without the journal growing). Verdicts are the kernel's:
  a run in its `stale` list gets an amber "stale" chip, in `unknown` a grey "not checked" chip,
  anything else **no mark** (not "current": most older runs have no recorded lineage). A failed
  call clears the marks and says so at the top of the journal. The inspector card reads "Stale:
  replay it before relying on these numbers · Made by strip 0.2.0; strip has changed since (it is
  0.3.0 now)"; the kernel's own sentence, hashes included, folds under "as the kernel put it".
  Study cards say "N runs here are stale". When every member of a sweep is stale the member rows
  carry no chip; one line says "All 200 are stale, as the sweep is".
- **`src/present.rs`.** Wide tables: long text is cut in the cells (hover shows it whole), the
  table scrolls sideways with a solid, always-visible bar, a hint says so when columns are hidden,
  and a picked row is shown whole under its table (short fields side by side, long text wrapped).
  A declared table whose reading the run does not have is skipped with its heading (r0612 showed
  empty "Values and their sources" and "Library" headings). Colours moved into a `Palette`, light
  or dark.
- **`src/app.rs`.** The above wired in; the right panel no longer grows with its content (300 to
  720 px, default 400; left 340); selected rows are filled; the journal scrolls to the selected run.
  **Hologram style now darkens both panels** (task 4).
- **Scripted flags** (`main.rs` doc): `--open SWEEP` (repeatable) shows a sweep's members opened;
  `--bench PATH` names the `bench` program (default `$BENCH_BIN`, else beside the window).
  A `--screenshot` waits until the stale check has returned, so the PNG shows the marks.

## Tests

`cargo test --release -p bench-view`: 14 passed, 8 of them new (grouping, member order, words and
units, unit scaling, ticks and bins with the split histogram, wide-table cells and picked rows,
stale parsing, stale wording).

States the main lab cannot show were drawn from a **hand-written journal** in
`lab/agents/window/synth/` (study "Synthetic: failures and two readings"; not a real run, the
numbers are made up): a sweep with two failed members and two collected readings, and a run of an
instrument that is not installed (the kernel's `unknown`, the grey "not checked" chip).

**Run again through `--bench`** was run once in my own lab (`lab/agents/window/lab`, `arm`
admitted): `--select r0005 --set payload_kg=4 --rerun` made r0006 (payload 4 kg, status ok) and the
window followed it (`rerun-own-lab-arm.png`). `--rerun` on a sweep now ends with a message instead
of waiting for ever.

## Screenshots (`lab/agents/window/shots/`)

| File | What |
|---|---|
| `before-r0629.png`, `before-r0612.png`, `before-r0569.png` | the window before this work |
| `sweep-r0629-folded.png` | r0629 as one row, its panel, the histogram and scatters |
| `sweep-r0629-opened.png` | the same with its 200 members opened |
| `sweep-r0629-opened-member.png` | member r0700 (draw 71) selected, link back to the sweep |
| `sweep-grid-engine-r0005.png` | a 3 × 3 grid sweep (engine agent's lab, read only): sorted strip |
| `stale-hv1-top.png`, `stale-hv1-r0538.png` | study "HV-1 motor vibration harvester", stale chips, r0521 / r0538 selected |
| `table-r0612-material-picked.png` | r0612's endurance factors, row "life" picked and shown whole |
| `table-r0606-material-values.png` | "Values and their sources" (r0606; r0612 has no such reading) |
| `table-r0569-solid-picked.png` | r0569's parts, "strip" picked (3D lit + whole row) |
| `hologram-r0629.png`, `hologram-r0538.png` | the panels in the hologram style |
| `table-r0627-arm-standard.png` | the `arm` standard after the table rewrite: red failing joints and margins kept |
| `synth-sweep-failures.png` | synthetic sweep: failed members card, two readings (buttons over the plot) |
| `synth-not-checked.png` | synthetic: grey "not checked" chip and card; members opened, failed ones in red |
| `rerun-own-lab-arm.png` | Run again via `--bench` in my own lab, window following the new run (taken one build before the final one: that build still drew the table scroll bar when nothing was hidden) |

## The named cases, as seen

- **r0629:** one row; 42 % meet the criterion (84 of 200, 95 % interval 35–49 %), frequency
  22.71 to 27.84 Hz, sd 0.9206 Hz: all read from r0629's own record.
- **HV-1 stale runs:** the kernel now flags **15**, not 13, in that study: the 13 named
  (r0519–r0524, r0532, r0535, r0538–r0542) plus **r0550** (strip changed again: W1's uncommitted
  0.3.0) and **r0569** (solid changed: W5's uncommitted edits). The window shows what the kernel
  says; after W1 and W5 are merged, those two stay stale until replayed. For the same reason r0629
  and all its 200 members are stale today.
- **Tables:** r0612 (it is an `endurance` run: its table is "Endurance factors"; "Values and
  their sources" lives in r0606–r0609, r0624–r0626) and r0569 are readable through the sideways
  bar and the picked-row card.

## Lines for BENCH.md (section "The window")

- **Sweeps.** A sweep is one row ("Tolerance study of Clamped strip: 200 random draws", the share
  meeting the criterion, the reading's 5–95 % range) whose members open on request. Its panel
  says what was varied and how, the share meeting the criterion with its 95 % interval, failures
  and each reading's statistics; the middle draws the spread and each reading against each varied
  input. Clicking a dot opens that member.
- **Stale runs.** The window asks the kernel (`bench stale`) and marks stale runs amber and runs it
  cannot check grey, with the reason in words in the inspector; it never calls a run "current".
- **Wide tables** scroll sideways with a visible bar; long text is cut in the cell and shown whole
  for the picked row. The panels go dark with the hologram style.
- Flags: `--open SWEEP`, `--bench PATH`.

## Not done, or not to be trusted

- "Sweep again" is not built (needs the kernel's `--spec=FILE`, engine-NOTES item 1).
- "Fed by" in the journal still reads only top-level `@` strings (engine-NOTES item 3); the stale
  verdicts do use `refs`, because they are the kernel's.
- Only the first four varied inputs get a scatter; a sweep collecting several readings shows one
  at a time (buttons over the plot), seen only on the synthetic record.
- **Never exercised by hand** (screenshots cannot click): clicking a dot or a member row, the
  "Show its N runs" toggle, hover tips, switching readings. `--open` and `--select` of a member
  reach the same states, and those were seen.
- The stale check after the journal grows ran in the rerun case (no error shown), but no shot
  shows a mark appearing on a run made after the window opened.
- The histogram splits each bar by its members' own verdict, so the green adds up to the card's
  count (84); bars are not coloured by where the bin sits.
- The window reruns `bench stale` every 30 s; on the main lab that is about 3 s of CPU each time.
- `cargo clippy` reports collapsible `if` warnings in `app.rs` (one predates this work); left as is.
- The strip's own table row names ("dl 0p974902pct") and its first key figure ("Configuration")
  are the strip instrument's `present` block, not the window's.

## Build

`CARGO_TARGET_DIR=<bench>/lab/agents/window/target cargo build --release -p bench-view`. The
binary is kept at `lab/agents/window/target/release/bench-view` (17 MB); the rest of that folder
(865 MB) was deleted. Every other screenshot was taken with that binary. No new dependency; `Cargo.toml` untouched.

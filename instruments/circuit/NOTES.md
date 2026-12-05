# circuit: notes

## What the program does

`bin/bench-circuit` is a compiled Rust program (`packs/core/src/bin/bench-circuit.rs`). It does not
simulate anything itself. It writes a SPICE deck from the JSON netlist, runs the separate program
`bin/ngspice` on it, reads ngspice's result file and works out the measures.

1. **Params.** `params` are worked out first, in dependency order. A value is a number or an
   expression over other params. Expressions take `+ - * / % **`, brackets, `pi`, `e` and
   `sqrt exp log log10 sin cos tan asin acos atan` (`log` is the natural logarithm; angles are in
   radians). A circle of params is refused.
2. **Deck.** Each part becomes SPICE lines. Every part except raw `spice` lines gets a 0 V source in
   series on its first terminal; that source's current is `i(part)`. A switch is a SPICE `SW` model
   (threshold 0.5, no hysteresis) driven by its own control source. A `csv` wave is read from
   `wave_file` and written as a `PWL` source. Numbers go into the deck with 17 significant digits.
3. **Run.** The deck is saved as `out/deck.cir` and run as `ngspice -n -b`. The program reads the
   binary raw file ngspice writes, then deletes it. ngspice's text output goes to `ngspice.log` in
   the run's working folder.
4. **Measures.** All measures are computed by this program on ngspice's own time or frequency
   points.
   - Transient: integrals use the trapezoid rule; a window's ends are found by linear
     interpolation. `mean` is the integral over the window length. `time_to` is the first crossing,
     by linear interpolation between two points.
   - AC, on the magnitude: the peak is the top of a parabola through the largest point and its two
     neighbours, in $\ln f$ and $\ln |x|$. The $-3$ dB points are where the magnitude crosses
     $\text{peak}/\sqrt{2}$, interpolated between sweep points against $\ln f$.
     $Q = f_\text{peak} / \text{bandwidth}$.
   - `p(part)` is $(v_1 - v_2)\, i$, with $v_1$ at the part's first terminal.
5. **Energy balance** (transient only). Source energy is $-\int p\,dt$ summed over the sources.
   Dissipated energy is $\int p\,dt$ over resistors, diodes and switches. Stored change is
   $\tfrac12 C (v_\text{end}^2 - v_\text{start}^2)$ and $\tfrac12 L (i_\text{end}^2 - i_\text{start}^2)$.
   The error is (source $-$ dissipated $-$ stored) over the larger of $|\text{source}|$ and
   $|\text{dissipated}| + |\text{stored}|$. Above $10^{-3}$ the run carries a warning.
6. **Criterion.** One measure is tested with `at_least`, `at_most` or `within`. A measure that is
   null fails.

Files: `deck.cir`; `waveforms.csv` (every node voltage and part current; an AC sweep gives
magnitudes and phases); `plot.png` (880 x 550 pixels: a frame, grid lines and one line per
quantity; no text, no axis numbers).

## Diode library

Two entries, both held in the program source.

| Part | Model | Source |
|---|---|---|
| `ideal` | `IS` $= 10^{-12}$ A, `N` $= 0.05$ | Not a real part: an exponential diode with emission coefficient 0.05. |
| `BAS70` | `IS` 3.22e-9, `N` 1.018, `BV` 77, `IBV` 1e-5, `RS` 20.89, `CJO` 1.655e-12, `VJ` 0.349, `M` 0.3583, `FC` 0.5, `TT` 0, `EG` 0.69, `XTI` 2; a 1.409 Gohm resistor across it | Copied from the ngspice 47 source tree, `examples/tclspice/tcl-testbench3/FB14.cir`. `PROVENANCE.md` records that the file does not say who first wrote the card. The program's own text says it is "believed to come from the part maker's model". |

Any other diode is given as model parameters. A `source` text may go with them; without one the
reading says "not stated". Allowed parameters: `IS N RS CJO CJ0 VJ M FC TT BV IBV EG XTI ISR NR IKF
KF AF TNOM NBV IBVL NBVL`.

## Known answers

The manifest holds eight cases. Seven are closed forms from circuit theory (divider, RC step,
series RLC, rectifier means $V_p/\pi$ and $2V_p/\pi$, the ripple approximation $V_p/(fRC)$,
$i = C\,dV/dt$). Tolerances run from $10^{-9}$ (operating point) to 6 % (the ripple approximation);
each case name states its own.

One case rests on a paper: a sine current source beside a capacitor, into a full bridge and a fixed
voltage, gives power $f I_p^2/(\omega^2 C_p)$. The manifest cites Shu and Lien, *Smart Mater.
Struct.* 15 (2006) 1499. The paper was not read again when these notes were rewritten.

The only diode the cases use is `ideal`. No case uses `BAS70`, `temperature_C`, a `csv` wave, a
`pulse` wave or raw `spice` lines.

## Third-party programs and code

| What | Licence | Where | How it is used |
|---|---|---|---|
| ngspice 47 | Modified BSD, except the files its `COPYING` lists (copied to `bin/COPYING`). The exceptions include `tclspice.c` and KLU (LGPLv2), `numparam` (LGPLv2 or newer), OSDI (MPLv2.0), XSPICE (public domain; its `icm/table` GPLv2 or newer) and `maths/sparse` (an unnamed MIT licence). Which of these files are in this build was not checked. | https://ngspice.sourceforge.io, tarball `ng-spice-rework/47/ngspice-47.tar.gz`, sha256 `894e649651f1838a14095e5a5439e7d3aa63e87ede14d283173fda4fcdef675f` | Built by `install.sh` into `bin/`, run as a separate program. Apart from the BAS70 card, nothing from the ngspice tree is in `bench-circuit`. |
| BAS70 model card | In the ngspice tree under its licence | Same tarball | Copied into the program as the library part `BAS70`. |
| Rust crates `serde`, `serde_json`, `image` | Not checked here | crates.io, named in `packs/core/Cargo.toml` | Compiled in: JSON and the PNG file. |

`install.sh` builds ngspice with the system C compiler: no X11, no readline, no OpenMP, no OSDI.
XSPICE stays compiled in; its code models are not installed and the program does not use them.
The source tarball is pinned by its sha256. The built binary is not: `install.sh` records that two
builds on one machine gave different hashes.

The program does not ask the binary for its version. The reading `simulator` is the fixed text
`ngspice-47`.

## What it does not cover

- **Time limit.** ngspice gets `timeout_s` of wall time (default 3000 s) and is stopped when it
  runs out; the run then fails and says so. The manifest's own run timeout is 3600 s.
- **AC power.** In an AC sweep `p(part)` is the product of the voltage and current phasors. It is
  not average power.
- **Energy balance** needs every vector saved. It is skipped when `keep: measured` saves only some
  vectors, and whenever the netlist has raw `spice` lines. A diode's junction charge is counted as
  dissipated, not stored.
- **Raw `spice` lines** are passed to ngspice as written. Lines starting `.control`, `.end`,
  `.tran`, `.ac` or `.op` are refused. That also refuses `.ends` and `.options`, so a subcircuit
  cannot be defined this way. Currents of raw parts cannot be measured by name.
- **Parts are ideal.** A capacitor has no leakage, series resistance or dielectric absorption
  unless the netlist adds parts for them.
- **Temperature.** `temperature_C` sets SPICE `temp`, with `tnom` 27. The deck gives resistors,
  capacitors and inductors no temperature coefficients, so only diode models can change with it.
  The `ideal` diode is refused at any temperature other than 27 degC; the program's message is
  that it has no temperature behaviour.
- **One CSV wave file per run** (`wave_file`).
- **Long CSV files.** Above `csv_max_rows` time points, `waveforms.csv` is cut into buckets of two
  rows: every column's minimum, then every column's maximum. A row is then not one instant.
- **Operating-point plot.** It is one line through all values in column order. It ignores `plot`.
- **Plain numbers only.** SPICE suffixes such as `1u` are refused.

## History

An earlier version of this instrument was a Python script using NumPy and matplotlib. It is
deleted. Its `timeout_s` input was ignored by the first Rust version (0.1.1); since 0.1.2 the
program enforces it.

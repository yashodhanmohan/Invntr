# circuit: notes for the master (roadmap W6)

Run ids are in the final report and in the study "HV-1 circuit" of `lab/agents/circuit`, not
here: this file is part of the admission hash.

## Provenance rows

| Project | What | Licence | Where | Version |
|---|---|---|---|---|
| ngspice | the simulator (built by `install.sh` into `bin/`, called as a program) | Modified BSD for the code used; `bin/COPYING` lists the exceptions (KLU and tclspice LGPLv2, OSDI MPLv2, XSPICE public domain) | https://ngspice.sourceforge.io, tarball `ng-spice-rework/47/ngspice-47.tar.gz` | 47, source sha256 `894e6496…f675f` |
| ngspice example `examples/tclspice/tcl-testbench3/FB14.cir` | the BAS70 diode model card and its 1.409 Gohm reverse-mode resistor (library part `BAS70` in `run.py`) | in the ngspice tree under its Modified BSD licence; the card itself most likely comes from the part maker's model (not stated in the file). **Master to decide** whether that is keepable or should move out of the committed code | same tarball | 47 |
| Python wheels | numpy 2.3.2, matplotlib 3.10.0 (uv, pinned inline) | BSD-3 / PSF-based | PyPI | as pinned |

**Master, 2026-11-23:** the HV-1 case (`hv1/case.py`, `hv1/runs.sh`) held figures read from two
diode makers' datasheets (read only). It was moved out of the repository to the ignored lab
(`lab/w6-hv1/hv1`) until the owner rules whether single cited figures may be kept. The instrument
itself holds none of them.

## Why ngspice, and how it is installed

ngspice is the open-source SPICE (Berkeley SPICE3f5 lineage, maintained, the simulator KiCad uses),
so the physics is a proven simulator's, not ours. No wheel carries a standalone ngspice binary, so
`install.sh` builds it from the pinned source tarball (about one minute on an M-series Mac, three
with a busy machine): `configure --without-x --with-readline=no --disable-osdi --disable-openmp`.
`--disable-xspice` does not build in release 47 (`OPT_ENH_RSHUNT` undeclared in `cktsopt.c`), so
XSPICE is compiled in but its code models are not installed; the instrument does not use them.
The binary links only `libSystem` and `libc++`.

**The build is not byte-reproducible**: two builds on this Mac, same fixed folder and prefix, gave
`72160c2f…` and `a4a01139…`. `install.sh` pins the source; `BIN_SHA256` is the build the
admission was made with (it only skips a rebuild). A fresh checkout's build is a new binary to the
gate (`hash_files`) and needs `bench admit circuit` again. Disk: 4.9 MB in `bin/`.

## What the instrument does (for the BENCH.md table)

| `circuit` | An electrical circuit from a JSON netlist simulated by ngspice 47 (operating point, transient, AC sweep): named measures of node voltages and part currents and powers (mean, RMS, peak, time to a level, energy...), an energy balance, a criterion as the verdict; waveforms.csv, plot.png, the deck as run (run `sh instruments/circuit/install.sh` once) | written for the Bench (roadmap W6), wraps ngspice 47 |

## The source model for a piezo patch, and its limits

The patch is the standard source: a sinusoidal current `Ip` in parallel with its capacitance `Cp`
(the electrical port of the lumped piezo pair with the mechanics held to a fixed swing). `Ip` is
sized from r0851 so that it puts r0851's RMS voltage (8.1584 V) across r0851's best load (20.305
Mohm): `Ip = V_rms sqrt(2) |1/R + j w Cp|` = 0.809 uA at 24.667 Hz, `Cp` = 0.32203 nF.

- **Fixed swing.** A current source assumes the load does not change the motion. r0851's swing
  grows 1.5 % from short to open circuit (k² = 0.0029): small, and the check runs at three other
  loads say how small (final report).
- **Sine only.** r0851's voltage has harmonics (its peak is 11.86 V for 8.16 V RMS, crest 1.45;
  a sine's is 1.41). The source matches RMS and power, not the peak.
- **No back-action of the rectifier on the mechanics.** A rectifier at the best DC voltage takes a
  different electrical damping than the 20 Mohm resistor; with k² this small it barely matters, but
  it is not computed.

## A coupled mechanical-electrical run would need

1. `dynamics` to take a nonlinear electrical load: either a rectifier-into-store model inside its
   ODE (Shu and Lien's switching model: the piezo voltage clamps at +-(V_store + 2 V_d)), or a
   co-simulation: `dynamics` exports the patch velocity history, `circuit` drives a dependent
   current source `theta * u'(t)` from it (`wave: {csv: ...}` already reads a history), and the
   two iterate until the swing stops changing.
2. The patch's own capacitance and force factor as readings of `dynamics` (they are inputs today),
   so the chain is `@run:` references rather than copied numbers.
3. A sensor load as constant power behind a regulator (a behavioural source: raw SPICE `B` lines
   work through the escape hatch, but there is no first-class part for it).

## Known limits of the instrument

- An almost ideal diode bridge fed by a floating current source at large currents (0.1 A) makes
  ngspice stall without aborting (seen in development). `timeout_s` (3000 s default) stops it; the
  piezo selftest runs at 0.1 mA, where it converges. With `gmin` lowered to 1e-15 the ideal
  bridge's floating inputs also fail to converge: the HV-1 case keeps the default gmin for the
  ideal diode only (the HV-1 case's `opts`).
- Energy balance needs every vector saved; long runs with `keep: measured` skip it.
- The parts library is two entries (ideal, BAS70). Anything else comes as stated model parameters
  with a `source`.
- Capacitor leakage, ESR and dielectric absorption are not in any part unless given (a resistor in
  parallel models leakage).
- Temperature: only the diode model's own `EG`/`XTI` scaling; a `leak_ohm` resistor does not
  change with temperature. The ideal diode is refused with `temperature_C` (its N = 0.05 made
  SPICE's scaling give 4e27 A at 60 degC in development).
- One CSV wave file per run (`wave_file`).

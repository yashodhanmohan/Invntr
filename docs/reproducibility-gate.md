# The reproducibility gate

Invntr says two machines that run the same instrument get the same bits. Three things were found
to break that, and each was fixed: maths functions taken from the operating system, the compiler
working out maths calls on constants by itself at build time, and `pow(10, x)` being turned into
`exp10`. The fixes are build flags (`packs/.cargo/config.toml`) and one pinned maths library
(`crates/portable-math`).

Fixes can quietly come undone: a new compiler, a new flag, a new dependency. So this gate does not
only watch two machines agree. It builds the same instruments **wrong on purpose** and checks that
something catches each wrong build. This answers
[issue #4](https://github.com/yashodhanmohan/Invntr/issues/4).

Run it on your machine, from the repository root, after `cargo build --release --bin invntr`:

```sh
python3 tests/repro/planted.py
```

It takes about one minute on a 16-thread Linux machine and two on an M3 Mac. It needs `cargo`, `nm`
and a kernel that writes build records (any build of `main`; kernel 0.2.3 as released does not).

## The instruments it uses

Four compiled instruments from the `science2` pack. All four call sine, cosine, arcsine, logarithms
or powers, and all build in seconds without large libraries.

| Instrument | Why it is here |
|---|---|
| `plate_bending` | Sums sines and cosines of fixed multiples of π. Of the 97 instruments searched (below), it is the only one whose bits change when the compiler folds maths calls on both the Mac and Linux |
| `diffraction` | Arcsines and sines of angles; takes `sin`, `cos`, `asin` from the operating system when the portable maths is missing |
| `filter_design` | Logarithms, `exp_m1` and `tanh` of the filter's ripple; its synthesis error reading sits at rounding level |
| `transmission_line` | `ln` and `atan2` with fixed coefficients (the microstrip formulas); its residual reading sits at rounding level |

Why so few: the test compiles the set five times. Four instruments with 30 known answers (28 when
the results below were recorded; `transmission_line` gained two on 12 December 2026) keep the
whole job to minutes. The search that picked `plate_bending` covered every compiled instrument of the
`core`, `science` and `science2` packs (97 that admit; the `chem`, `bio` and `draft` packs were not
searched): with folding on, only `plate_bending` changed bits on Linux (4 of its 5 known answers),
and `plate_bending` and `optics` (1 of 5) on the Mac.

## What is planted, and what catches it

Five builds of the four instruments, each in its own target folder, build-record folder and lab:

| Build | What is different |
|---|---|
| `normal` | Built the way `packs/install.sh` builds |
| `normal-again` | The same, from scratch, in a second folder. **The control**: no gate may flag it |
| `fold-on` | `RUSTFLAGS=""`, which replaces the config file's flags: the compiler folds maths calls on constants again, using the building machine's own maths library |
| `features` | The normal flag plus `-C target-cpu=native`: different target features (`fma`, `avx2` and more on x86-64; `bf16`, `i8mm` on an M3). On an M1, where `native` adds nothing, `-C target-feature=-aes` is used instead |
| `os-libm` | A copy of the source with `crates/portable-math` replaced by an empty stub: the program takes `sin`, `exp`, `pow`, ... from the operating system |

Three gates compare each build with `normal`:

| Gate | Catches a build when |
|---|---|
| symbol | `tools/check_maths.sh` exits 1 and names the program |
| record | `invntr agree` lists a build-record field that differs: compiler, target, target features, flags, maths library or OS maths symbols. The program's own hash does not count: it differs whenever the bits do |
| bitwise | a known answer's output hash differs (its exact readings and files), or `invntr agree` reports a disagreement by the instrument's own rule |

The test fails when a wrong build is caught by no gate, when the control is flagged by any gate,
when a known answer fails in a normal build, when a plant did not take effect (its own build record must show the change), or when a gate
cannot judge (no `nm`, a missing build record, runs without a twin).

### Results, 11 December 2026

Linux, x86-64, rustc 1.99.1, Intel Core Ultra 7 255H:

```
ok   control normal-again  flagged by: none  [symbol: check_maths: 4 pack programs, none takes maths from the operating system; record: every recorded field the same; bitwise: identical bits on all 28 runs]
ok   plant   fold-on       caught by: record, bitwise  [...; record: fields differ: rustflags; bitwise: output hash differs on 4 of 28 runs (plate_bending 4); agree: 1 instrument would be disputed between these two labs. ...]
ok   plant   features      caught by: record  [...; record: fields differ: rustflags, target_features; bitwise: identical bits on all 28 runs]
ok   plant   os-libm       caught by: symbol, record, bitwise  [symbol: .../bench-diffraction still takes from the system maths library: asin cos sin sincos ; record: fields differ: os_maths_symbols; bitwise: output hash differs on 18 of 28 runs (diffraction 5, filter_design 7, plate_bending 1, transmission_line 5); agree: 2 instruments would be disputed between these two labs. ...]
```

Mac, arm64, rustc 1.98.1, Apple M3 Pro:

```
ok   control normal-again  flagged by: none  [...; record: every recorded field the same; bitwise: identical bits on all 28 runs]
ok   plant   fold-on       caught by: record, bitwise  [...; record: fields differ: rustflags; bitwise: output hash differs on 4 of 28 runs (plate_bending 4); agree: 1 instrument would be disputed ...]
ok   plant   features      caught by: record  [...; record: fields differ: rustflags, target_features; bitwise: identical bits on all 28 runs]
ok   plant   os-libm       caught by: symbol, record, bitwise  [symbol: .../bench-diffraction still takes from the system maths library: __sincos_stret asin cos fmod sin ; record: fields differ: os_maths_symbols; bitwise: output hash differs on 17 of 28 runs (diffraction 5, filter_design 7, plate_bending 1, transmission_line 4); ...]
planted-divergence test passed: every wrong build caught, the control flagged by nothing (28 known-answer runs per build)
```

What this says, plainly:

- **Folding on** changes real readings: `plate_bending` gives different bits on 4 of its 5 known
  answers, beyond its agreement tolerance. Both the bits and the build record catch it.
- **Different target features** change no bits in these four instruments. No instrument on the
  shelf calls `mul_add`, and Rust never fuses a multiply and an add on its own, so extra `fma`
  hardware changes nothing today. Only the build record catches this plant. That is the honest
  state: the record is the gate that will notice if a future instrument or library starts to use
  those features.
- **The OS maths library** changes bits in all four instruments. The symbol gate, the record and the
  bits all catch it; the record's `os_maths_symbols` comes from the same `nm` reading as the symbol
  gate, so that is two independent kinds of evidence, not three.

### Proof the test can fail

```sh
python3 tests/repro/planted.py --self-check --evidence=<the evidence.json the run printed>
```

It judges the same evidence again in ways that must fail, and checks that they do: each gate
switched off in turn, all gates off, only one gate on, a second normal build posing as a plant
(must be "caught by nothing"), and the control made to look flagged by each gate (a false alarm).
On both machines:

```
ok   record gate off: features caught only by it: plant features is caught by no gate (symbol, bitwise)
ok   all gates off: plant fold-on is caught by no gate (all gates off)
ok   only the bitwise gate on: plant features is caught by no gate (bitwise)
ok   null plant (a second normal build posing as a wrong one): plant null-plant is caught by no gate (symbol, record, bitwise)
ok   false alarm: the control flagged by the symbol gate: false alarm: the control build is flagged by symbol
ok   false alarm: the control flagged by the record gate: false alarm: the control build is flagged by record
ok   false alarm: the control flagged by the bitwise gate: false alarm: the control build is flagged by bitwise
self-check: passed
```

Switching off the symbol gate alone, or the bitwise gate alone, does not fail the test: every plant
they catch is also caught by the record. The self-check prints that instead of pretending.

## The two-architecture check

`tests/repro/twin.py` builds the same four instruments the normal way, records the builds and runs
every known answer. In CI this happens on `ubuntu-24.04` (x86-64) and on `macos-15` (Apple silicon,
arm64). Each job uploads its lab's journal, its build records and the kernel it used. A third job
runs `invntr agree` between the two journals and fails unless:

- every one of the known-answer runs (30 today) has its twin on the other machine,
- `agree` finds no disagreement by any instrument's rule, and
- every pair's output hash is the same: the same readings, bit for bit.

Different compilers, targets and target features are printed, as `agree` prints them, for
information. They do not fail this check: two machines are expected to differ there.

Four build settings do not depend on the machine, and the check fails when they differ between the
two sides: the flags (`rustflags`), the profile, the pinned maths crate (`libm`) and the count of
maths functions taken from the operating system (`os_maths_symbols`). This matters because a wrong
build can give the same bits today: a lab built with other flags would pass on its bits alone, and
is caught here by its flags. What still passes: a wrong build whose only difference is its target
features, since two architectures always differ there. On one machine, `planted.py` catches that
one through the build record.

On GitHub Actions: the workflow (`.github/workflows/reproducibility.yml`) first ran on 11 December
2026, on the pull request that added it, and all four jobs passed (the planted test on Linux, the
two normal builds on Linux x86-64 and macOS arm64, and the comparison between them). It has run on
every pull request and push to `main` since. GitHub's macOS runners are sometimes scarce; a macOS
job that is cancelled before it starts says nothing about the code and is run again.

Measured between the owner's Mac (arm64, rustc 1.98.1) and Linux machine (x86-64, rustc 1.99.1), in
both directions:

```
ok   diffraction            identical bits on 5 of 5 runs
ok   filter_design          identical bits on 9 of 9 runs
ok   plate_bending          identical bits on 5 of 5 runs
ok   transmission_line      identical bits on 9 of 9 runs
agree (exit 0): the two labs agree on every run they both made. Their builds differ in cargo, compiler, compiler_commit, llvm, sha256, target, target_features (on 28 of 28 runs): information only, the readings decide
two-machine agreement passed: 28 runs of 4 instruments, identical bit for bit
```

And against the Mac's planted `fold-on` lab, it fails as it should:

```
FAIL plate_bending          identical bits on 1 of 5 runs
agree (exit 2): 1 instrument would be disputed between these two labs. ...
two-machine agreement FAILED:
  plate_bending: output hash differs on 4 of 5 runs
```

The wider search on the same two machines: 739 known answers of 97 instruments, which are 724
different (instrument, version, inputs) questions (15 known answers repeat another's inputs). All
724 have a twin on the other machine, and all 724 gave identical bits.

To run it by hand on two machines:

```sh
python3 tests/repro/twin.py lab --out=/tmp/twin-here          # on each machine
python3 tests/repro/twin.py compare /tmp/twin-here /tmp/twin-there
```

## What is not covered

- **Instruments:** four of the shelf's compiled instruments in CI. The 97-instrument search was run
  by hand once, on 11 December 2026. Instruments built from their own package (`steam_if97`,
  `heat_exchanger`) and the `core`, `chem`, `bio` and `draft` packs are not in the CI set.
- **Compilers:** the CI jobs use Rust stable on the day they run; the hand runs used rustc 1.98.1
  (Mac) and 1.99.1 (Linux). No older or nightly compiler is tested.
- **Architectures:** x86-64 Linux and arm64 macOS. Not tested: Windows, arm64 Linux, x86-64 macOS,
  musl.
- **Plants not tried:** a changed optimisation level or LTO setting, `-C target-feature=+fma` together
  with code that calls `mul_add`, a different version of the pinned maths library, rounding-mode
  or flush-to-zero changes inside a program.
- **Readings near zero:** with the OS maths library, `agree` disputes `filter_design`'s
  `synthesis_error_dB` (about $10^{-14}$) and `transmission_line`'s `stub_residual_gamma` (about
  $10^{-16}$), and with folding on, `plate_bending`'s `truncation_rel_*`. These readings are
  rounding noise and declare no near-zero band. Today both machines give the same bits, so nothing
  is disputed; if the maths ever differed, they would be.
- **The live registry:** `.github/workflows/cross-arch-verify.yml` is a separate job that checks
  open registry jobs with a CI identity. It is switched off until the owner sets it up; this gate
  does not depend on it.

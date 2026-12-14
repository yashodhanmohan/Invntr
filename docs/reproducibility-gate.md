# The reproducibility gate

Invntr expects identical output bits across machines for the same instrument. Three sources broke bitwise agreement before our fixes: OS math functions, compile-time math folding, and `pow(10, x)` optimization into `exp10`. Pinned `packs/.cargo/config.toml` flags and `crates/portable-math` block all three.

Future compilers or flags can break these safeguards quietly. Therefore CI also compiles **intentionally broken builds** and checks that our gates catch every one. This implements [issue #4](https://github.com/yashodhanmohan/Invntr/issues/4).

Run the planted-build test from the repository root after `cargo build --release --bin invntr`:

```sh
python3 tests/repro/planted.py
```

Running it takes one minute on a 16-thread Linux box and two minutes on an M3 Mac. It requires `cargo`, `nm`, and a `0.2.4+` kernel writing build records (`0.2.3` does not write them).

## The instruments it uses

The test compiles four `science2` instruments that invoke trigonometric, logarithmic, and power functions without heavy dependencies:

| Instrument | Role in test |
|---|---|
| `plate_bending` | Sums $\sin$ and $\cos$ over fixed $\pi$ multiples; unique among 97 searched instruments for folding divergence on both Mac and Linux. |
| `diffraction` | Calls $\sin$, $\cos$, and $\arcsin$; falls back to OS math libraries if portable math is stubbed out. |
| `filter_design` | Calls $\ln$, `expm1`, and $\tanh$ near rounding thresholds (`synthesis_error_dB`). |
| `transmission_line` | Calls `ln` and `atan2` with fixed microstrip coefficients near rounding thresholds (`stub_residual_gamma`). |

Testing four instruments keeps five full rebuilds within minutes (30 selftest runs total; 28 when the December 11 logs below ran). Searching all 97 `core`, `science`, and `science2` compiled instruments showed folding changed `plate_bending` on Linux (4/5 cases) and `plate_bending` + `optics` (1/5) on macOS. Packs `chem`, `bio`, and `draft` were not searched.

## What is planted, and what catches it

The suite builds five variants in isolated target folders, build-record caches, and labs:

| Build | Variation |
|---|---|
| `normal` | Standard `packs/install.sh` build. |
| `normal-again` | Clean rebuild of `normal` (**control**: no gate may flag it). |
| `fold-on` | Sets `RUSTFLAGS=""`, re-enabling compile-time constant math folding on the host OS. |
| `features` | Adds `-C target-cpu=native` (or `-C target-feature=-aes` on M1) to alter host CPU instructions. |
| `os-libm` | Replaces `crates/portable-math` with a stub linking system `libm` functions (`sin`, `exp`, `pow`). |

Three gates compare each build against `normal`:

| Gate | Trigger condition |
|---|---|
| `symbol` | `tools/check_maths.sh` exits non-zero and names offending OS math imports. |
| `record` | `invntr agree` flags differing non-host build fields (`rustflags`, `libm`, `os_maths_symbols`) or target features (`target_features`). |
| `bitwise` | Output hashes differ or `invntr agree` reports a tolerance disagreement. |

The test fails if any broken build escapes all gates, if any gate flags the control, or if any gate cannot judge.

### Results, 11 December 2026

Linux x86-64 (`rustc 1.99.1`, Intel Core Ultra 7 255H):

```text
ok   control normal-again  flagged by: none  [symbol: check_maths: 4 pack programs, none takes maths from the operating system; record: every recorded field the same; bitwise: identical bits on all 28 runs]
ok   plant   fold-on       caught by: record, bitwise  [...; record: fields differ: rustflags; bitwise: output hash differs on 4 of 28 runs (plate_bending 4); agree: 1 instrument would be disputed between these two labs. ...]
ok   plant   features      caught by: record  [...; record: fields differ: rustflags, target_features; bitwise: identical bits on all 28 runs]
ok   plant   os-libm       caught by: symbol, record, bitwise  [symbol: .../bench-diffraction still takes from the system maths library: asin cos sin sincos ; record: fields differ: os_maths_symbols; bitwise: output hash differs on 18 of 28 runs (diffraction 5, filter_design 7, plate_bending 1, transmission_line 5); agree: 2 instruments would be disputed between these two labs. ...]
```

macOS arm64 (`rustc 1.98.1`, Apple M3 Pro):

```text
ok   control normal-again  flagged by: none  [...; record: every recorded field the same; bitwise: identical bits on all 28 runs]
ok   plant   fold-on       caught by: record, bitwise  [...; record: fields differ: rustflags; bitwise: output hash differs on 4 of 28 runs (plate_bending 4); agree: 1 instrument would be disputed ...]
ok   plant   features      caught by: record  [...; record: fields differ: rustflags, target_features; bitwise: identical bits on all 28 runs]
ok   plant   os-libm       caught by: symbol, record, bitwise  [symbol: .../bench-diffraction still takes from the system maths library: __sincos_stret asin cos fmod sin ; record: fields differ: os_maths_symbols; bitwise: output hash differs on 17 of 28 runs (diffraction 5, filter_design 7, plate_bending 1, transmission_line 4); ...]
planted-divergence test passed: every wrong build caught, the control flagged by nothing (28 known-answer runs per build)
```

Plain interpretation:

- **Constant folding (`fold-on`)** alters real output bits on `plate_bending` beyond tolerance. Both `record` and `bitwise` catch it.
- **CPU target features (`features`)** change zero bits today because these four tools never call `mul_add`. Only `record` catches this plant. Keeping `record` guards future tools that might use fused instructions.
- **OS math (`os-libm`)** changes output bits across all four instruments. `symbol`, `record`, and `bitwise` catch it (`symbol` and `record` share `nm`, yielding two independent signals).

### Proof the test can fail

```sh
python3 tests/repro/planted.py --self-check
```

Pass `--evidence=<path>` to replay recorded evidence against mutated gates (gates turned off, fake plants, injected control failures):

```text
ok   record gate off: features caught only by it: plant features is caught by no gate (symbol, bitwise)
ok   all gates off: plant fold-on is caught by no gate (all gates off)
ok   only the bitwise gate on: plant features is caught by no gate (bitwise)
ok   null plant (a second normal build posing as a wrong one): plant null-plant is caught by no gate (symbol, record, bitwise)
ok   false alarm: the control flagged by the symbol gate: false alarm: the control build is flagged by symbol
ok   false alarm: the control flagged by the record gate: false alarm: the control build is flagged by record
ok   false alarm: the control flagged by the bitwise gate: false alarm: the control build is flagged by bitwise
self-check: passed
```

Turning off `symbol` or `bitwise` alone passes because `record` catches all four plants; the self-check states that clearly.

## The two-architecture check

`tests/repro/twin.py` builds the four instruments on `ubuntu-24.04` (x86-64) and `macos-15` (arm64) in CI. Each runner uploads its journal, build records, and kernel binary. A third job runs `invntr agree` and fails unless:

- all 30 known-answer runs have matching pairs across machines;
- zero reading disagreements occur under instrument tolerances;
- every paired run produces identical output hashes bit for bit.

Expected differences in compiler, target triple, and host CPU features print as information without failing the job.

The job enforces exact agreement on four portable settings: `rustflags`, Cargo profile, pinned `libm` versions, and zero `os_maths_symbols`. Thus wrong compiler flags fail even if their readings match today. Cross-architecture jobs cannot catch host-only target feature flags; single-host `planted.py` covers that.

`.github/workflows/reproducibility.yml` first ran on 11 December 2026 and runs on every PR and `main` push. (If GitHub cancels a queued macOS runner before start, rerun the job.)

Manual two-machine test (`rustc 1.98.1` arm64 vs `rustc 1.99.1` x86-64):

```text
ok   diffraction            identical bits on 5 of 5 runs
ok   filter_design          identical bits on 9 of 9 runs
ok   plate_bending          identical bits on 5 of 5 runs
ok   transmission_line      identical bits on 9 of 9 runs
agree (exit 0): the two labs agree on every run they both made. Their builds differ in cargo, compiler, compiler_commit, llvm, sha256, target, target_features (on 28 of 28 runs): information only, the readings decide
two-machine agreement passed: 28 runs of 4 instruments, identical bit for bit
```

Running against the Mac `fold-on` lab fails as expected:

```text
FAIL plate_bending          identical bits on 1 of 5 runs
agree (exit 2): 1 instrument would be disputed between these two labs. ...
two-machine agreement FAILED:
  plate_bending: output hash differs on 4 of 5 runs
```

A wider manual sweep tested 739 selftest cases across 97 compiled instruments (724 unique `(instrument, version, inputs)` triples). All 724 triples matched bit for bit between Mac arm64 and Linux x86-64.

Run `twin.py` between two local machines:

```sh
python3 tests/repro/twin.py lab --out=/tmp/twin-here
python3 tests/repro/twin.py compare /tmp/twin-here /tmp/twin-there
```

## What is not covered

- **CI scope:** covers 4 `science2` instruments in CI. The 97-instrument check ran once manually; standalone crates (`steam_if97`, `heat_exchanger`) and `core`, `chem`, `bio`, and `draft` stay outside CI twin checks.
- **Compilers:** CI runs current stable Rust; manual checks used `rustc 1.98.1` and `1.99.1`. Older or nightly compilers are untested.
- **Architectures:** tests cover Linux x86-64 and macOS arm64. Windows, Linux arm64, Intel macOS, and musl remain **not tested**.
- **Untested plants:** changed optimization or LTO settings, `-C target-feature=+fma` with `mul_add`, alternate `libm` versions, or runtime rounding-mode changes.
- **Unannotated near-zero readings:** `filter_design` (`synthesis_error_dB` around $10^{-14}$), `transmission_line` (`stub_residual_gamma` around $10^{-16}$), and `plate_bending` (`truncation_rel_*`) stay bitwise identical now, though they carry no `near_zero` band.
- **Registry workflow:** `.github/workflows/cross-arch-verify.yml` runs separately and does not block this gate.

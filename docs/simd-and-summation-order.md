# Code paths chosen at run time, summation order and signed zeros

Invntr says two machines that run the same instrument get the same bits. Pinning the maths library
(`crates/portable-math`) made `sin`, `exp`, `pow` and the rest the same everywhere. Issue #5 named
three more ways two machines, or two runs, can still differ:

1. **The order of a sum.** A library can choose its vector code when the program starts (AVX2 on
   one processor, NEON on another, plain code on a third), or split a sum across however many
   threads the machine has. Each choice adds the same numbers in a different order, and floating
   point addition is not associative.
2. **Signed zeros.** $+0$ and $-0$ compare equal, but `atan2(+0, -1)` is $+\pi$ and
   `atan2(-0, -1)` is $-\pi$: half a turn apart.
3. **Degenerate geometry** in `ramachandran` and `kabsch_align` (collinear or coincident atoms).
   Done in `ramachandran` 0.2.0 and 0.2.1 and `kabsch_align` 0.2.1; see their `NOTES.md`.

This page covers 1 and 2: what was found, what was pinned, what is declared, and the evidence.
Everything here was measured on 11 December 2026 on a Mac (arm64, 12 cores) and a Linux machine
(x86-64 with AVX2 and FMA, no AVX-512, 16 threads), both building with Rust 1.98.1.

## 1. Dependencies that choose a code path at run time

Found by reading every pack's `Cargo.lock` and the source of each candidate crate (looking for
`is_x86_feature_detected`, `multiversion`, `pulp`, thread pools and BLAS-like kernels). The ten
instruments built from their own source package (`steam_if97`, `xrd_powder`, ...) depend on
`serde`, `serde_json`, `libm` and `memchr` only: none of them chooses a code path.

| Dependency | Where it chooses | Instruments | Pinned or declared | Evidence |
|---|---|---|---|---|
| `faer` 0.24.4, through `pulp` 0.22.3, `gemm` 0.19, `nano-gemm` 0.2, `private-gemm-x86` 0.1 | **Vector code**: `pulp::Arch::new()` picks AVX2 with FMA (`x86-v3`) or plain code on x86-64, NEON on arm64. AVX-512 is not compiled in (the `x86-v4` feature is off). **Threads**: faer's default splits each factorisation across every core (`Par::rayon(0)`) | `fea2d`, `draft` (its `fea.*` commands) | **Threads: pinned** to one (`one_thread` in `packs/draft/crates/fea/src/lib.rs`), `fea2d` 0.2.4, `draft` 0.1.3. **Vector code: declared**: pinning it would mean plain code everywhere, a decision left to the maintainers | Threads, before: 2 of 7 `fea2d` known answers changed bits between 1, 2, 4 and 12 threads (Mac) and between one core and 16 threads (Linux); after: 7 of 7 identical on both machines, and `draft` 4 of 4. Vector code: Mac against Linux, 0 of 7 `fea2d` runs bit-identical, every one agreeing by the manifest's rule. Probe stresses differ by up to $6 \times 10^{-12}$ relative and main summary readings by about $10^{-13}$ (floor $10^{-9}$). The declared readings: residual and equilibrium error (near zero, band $10^{-9}$), each peak's `change` (measured up to $6 \times 10^{-8}$ relative, abs $2 \times 10^{-9}$), and each point's `slope`, newly declared near zero (band $2 \times 10^{-9}$): a slope at or below $10^{-9}$ is written as 0 (`ROUNDING` in `convergence.rs`), so near that edge one machine can write 0 and the other just above $10^{-9}$. Away from zero the slope is held to the floor; the largest gap measured was $9.3 \times 10^{-10}$ relative, which the floor accepts. The files `nodes.csv` and `scene.glb` differ in their last digits |
| `rustfft` 6.4.1 | `FftPlanner::new()` picks AVX with FMA, else SSE (x86-64), or NEON (arm64), and each plans and sums its own way | `potion` (NMR processing) | **Pinned**: `FftPlannerScalar`, the same plain code on every machine, `potion` 0.2.1 | Before and after, the five known answers give the same readings and files on both machines; the scalar planner changed no reading the known answers make |
| `rayon` 1.12 in `draft-render` | Draws a drawing's entities in fixed chunks of a set size on a thread pool, then joins them in drawing order | `draft` | Nothing to pin: no floating-point sum runs across chunks, so the result does not depend on the thread count | `draft`'s known answers: 4 of 4 identical at 1 and 12 threads (Mac). One edge not tested: a shared primitive budget, counted by all threads at once, could cut a very large drawing at a different entity on a different run |
| `multiversion` 0.8 (through `exr`, the OpenEXR codec in `image`) | Vector code for EXR images | packs `bio`, `chem`, `draft` | Not reached: no instrument reads or writes EXR | Reading only |
| `moxcms` 0.8 with `pxfm` (colour profiles in `image`) | Floating-point colour conversion with AVX or NEON | every pack | Not reached: instruments write PNG files and never convert colour profiles | Reading only; every PNG the comparisons below produced was byte-identical on both machines |
| `crc32fast`, `simd-adler32`, `memchr`, `zune-jpeg`, `sha2`/`cpufeatures`, `half` | Vector code for checksums, byte search, JPEG decoding, hashing, half-precision conversion | every pack (through `image`, `png`, `gltf`) | Nothing to pin: integer results, or conversions that IEEE 754 rounds exactly, are the same on every path | The final two-machine comparison, 92 runs of nine instruments (end of section 2): every PNG and CSV file byte-identical, except `fea2d`'s and `draft`'s, whose numbers differ (row 1) |
| `zlib-rs` | Vector code for compression | none | In the lock files but compiled into no program (`cargo tree --target all -i zlib-rs` prints nothing) | — |
| `tiny-skia` (`chem`, `draft`) | Vector code chosen **when the program is compiled**, not when it runs | `molecule`, `potion`, `draft` (pictures) | Not a run-time choice; arm64 and x86-64 builds can draw anti-aliased edges with different rounding | Not measured. It touches only image files, never a reading |

### Thread count, instrument by instrument

- `fea2d`, `draft`: depended on the thread count until 11 December 2026; now one thread (above).
- `core`, `science` and `science2` instruments: their lock files have no `rayon`, `crossbeam` or
  `tokio`, so each runs on one thread.
- `life` and `potion` link `tokio` through their automation crates. Measured on Linux, pinned to
  one processor (`taskset -c 0`) against all 16 threads: `potion` 5 of 5 and `life` 2 of 2 known
  answers give identical bits. `molecule` was not measured.
- The instruments built from their own source package link no thread library.

### Summation order inside the packs' own code

Rust adds floating-point numbers in the order the code says. It never reorders a sum or vectorises
a floating-point reduction, and it fuses a multiply and an add only where the code calls
`mul_add`, with no fast-maths mode. So a hand-written Jacobi eigensolver, a Cholesky or a sum over
a vector gives the same bits on every machine once the maths library is pinned. That is what the
814-run comparison in the README measured. One more source of order was checked: a sum over a
`HashMap`, whose order changes from run to run. The ten `core`, `science` and `science2` files that
use `HashMap` were searched for loops over a map. None sums floating-point numbers in hash order:
they look values up, remove them in an ordered list, or sort before use. This was a search, not a
proof for every line, and the `bio`, `chem` and `draft` crates were not searched.

## 2. Signed zeros

### The maths bit test

`crates/portable-math/tests/signed_zero.rs` checks the exact bits of every function with a branch
cut or a sign-sensitive zero. The expected bits come from the C standard's Annex F (C11, committee
draft N1570, clauses F.9.4 and F.10, opened for this test), each case naming its clause. Covered:
`atan2` with all four signs of two zero arguments, and beside its cut; `sin`, `tan`, `asin`, `atan`,
`sinh`, `tanh`, `asinh`, `atanh`, `expm1`, `log1p`, `cbrt`, `erf` and `fmod` of $\pm 0$;
`floor`, `ceil`, `round`, `trunc` and `sqrt` of $\pm 0$ and of numbers between $-1$ and 0; `cos`,
`cosh`, `exp`, the logarithms, `hypot` and `tgamma` at zero; the zero and minus-one cases of `pow`;
`copysign`; the sign of an exact zero from a sum, a product and a quotient; the `f32` forms; and
that each `std` method gives the same bits as the crate's own definition. IEEE 754 itself was not
re-opened: where a case rests on it, the test says so.

```text
cargo test --release (crates/portable-math)
macOS arm64:   test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
Linux x86-64:  test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
(the same in a debug build on both)
```

**One real difference between the machines**, found by this test. `max` and `min` of $+0$ and $-0$
return a zero whose sign depends on the machine and on the argument order:

```text
macos aarch64: max(0.0, -0.0) = 0.0,  min(0.0, -0.0) = -0.0; max(-0.0, 0.0) = 0.0, min(-0.0, 0.0) = -0.0
linux x86_64:  max(0.0, -0.0) = -0.0, min(0.0, -0.0) = -0.0; max(-0.0, 0.0) = 0.0, min(-0.0, 0.0) = 0.0
```

The standards allow this. Annex F (F.10.9.2, note 374) says `fmax` "ideally" returns $+0$, and
Rust's `f64::max` and `f64::min` say "either input may be returned non-deterministically". So the
test requires only "a zero", and the lab sets a convention.

### The convention

1. **A zero from `max`, `min` or `clamp` never decides a reading by its sign.** Where such a zero
   could reach `atan2`, `copysign`, `signum`, a division or a reading, the instrument adds `+0.0`
   first, which turns $-0$ into $+0$ and changes nothing else.
2. **An angle lies in $(-180°, 180°]$ (or $(-\pi, \pi]$), and a zero angle is $+0$.** On the cut of
   `atan2` the answer is $+\pi$ or $-\pi$ by the sign of a zero, or by rounding below the last digit
   of $\pi$. Both are one direction, reported as $+180°$. Within about $10^{-13}$ degrees of the
   cut either side can still come out ($-179.99999999999997°$); that is decided by rounding, which
   is the same on every machine.

A zero's sign can still reach a file or a reading where no function looks at it. `invntr agree`
treats $+0$ and $-0$ as equal; a byte hash does not. Not audited: every `max` and `min` in every
instrument.

### Audit: `atan2` and other branch cuts, instrument by instrument

The question for each call: can its argument be an exact $\pm 0$, or rounding that collapses onto
the cut, for an input a user would plausibly give? An earlier agent's signed-zero table for
`packs/science` was looked for in the instruments' `NOTES.md` and in `PROVENANCE.md` and not
found, so this table was made fresh.

| Instrument | Where | Reached with plausible input? | Done |
|---|---|---|---|
| `fit` (M87* ring fits) | complex log inside `sqrt`, `log` and powers: `atan2(im, re)` | **Yes.** `sqrt`, `log` or a non-whole power of a negative value answered (`sqrt(-1)` gave $6 \times 10^{-17}$). A whole power above 16 of a negative value read $\sin(n\pi)$ rounding as a slope of $10^{20}$. Also found: `abs` dropped the derivative, so a parameter inside `abs` was never fitted | **Fixed**, 0.4.0; known answers 5 to 7, one a refusal. With the fix, the M87* replay's steps 12 to 14 converge to 47.84, 43.45 and 42.67 μas (0.3.1 stopped at the starting value 42.0). An independent review then audited every function of the same evaluator and found three more: `arctan` lost its derivative (the step vanished in $1 + iz$), `tanh` overflowed past 354.9, and division overflowed through $|b|^2$. All fixed, known answers 8 to 10. A second independent reader found that a fit stopped on the edge of the model's domain was called converged (now not converged, with a warning; case 11), that a derivative with no real value was reported as "does not depend" (case 12), and that the derivatives hold only at ordinary scales: the step is $10^{-30} \max(|p|, 1)$, so parameters below about $10^{-14}$ must be rescaled. Every function, its awkward points and these limits are in `fit`'s `NOTES.md` |
| `spectrum_fft` (M87* azimuthal harmonics) | phase `atan2(a, b)` | **Yes**: a pure negative sine read $-180°$ | **Fixed**, 0.1.3, known answer 13. The M87* phases ($-172°$ to $29°$) are not on the cut |
| `uncertainty` (M87* mass and size) | `atan2` in a formula | **Yes**: `atan2(-v, w)` with $v = 0$ gave $-\pi$; draws straddling the cut gave a meaningless mean and spread | **Fixed**, 0.2.0: zero read as $+0$. When a call's draws cross its cut, the formula is evaluated with that angle at $+\pi$ and at $-\pi$; it is refused when the two results differ by more than $10^{-6}$ of the spread after 16 units in the last place for rounding (`atan2(v, w)`, `atan2(v, w)/2`, and jumps far below the result's size, as `t0 + atan2(v, w)/(2*pi*1000)`), and answered when they agree (`cos(atan2(v, w))`, `sin(2*atan2(v, w))`, `abs(atan2(v, w))`). The rule moves one call at a time, so some continuous formulas are refused: two calls that cross together (`atan2(v, w) - atan2(v, w2)`), or a factor that is 0 at the cut (`atan2(v, w)*v`); `uncertainty`'s `NOTES.md` lists them. Known answers 11 to 19, four refusals. The M87* formulas have no `atan2` |
| `thin_film` | reflection phase | **Yes**: a half-wave layer read $-180°$, the bare substrate $+180°$ | **Fixed**, 0.1.3, known answer 12 |
| `transmission_line` | phase of $\Gamma$ and $\Gamma_{in}$ | **Yes**: a short through a half-wave line read $-180°$ | **Fixed**, 0.1.3, known answers 10 and 11 |
| `ramachandran` | dihedral angles | Yes (planar backbones) | Done in 0.2.0 (convention, known answer 2); the all-degenerate refusal is now known answers 8 and 9 (0.2.1) |
| `bode_margins` | phase of $L(j\omega)$ | Reached, but `wrap180` already maps $-180°$ to $+180°$ | Immune |
| `orbit_kepler` | node, argument of periapsis, anomalies | `wrap_tau` takes them modulo $2\pi$, so $\pm\pi$ give the same; inclination has $y \ge 0$ (a norm) | Immune |
| `dynamics` | phase lags | one taken modulo 360; the others have $y \ge 0$ for non-negative damping | Immune |
| `hertz_contact`, `backbone_build`, `drawing` | `atan2(1, ζ)`; $y \ge 0$ by construction; both arguments `abs` | No | Immune |
| `circuit` | `phase_at` reading: unwrapped phase anchored on the first frequency's `atan2` | Possibly: an inverting stage is real and negative at the first frequency, and the anchor is then $\pm 180°$ by a zero's sign | **Not changed, not tested.** Next to check |
| `filter_design` | phase column of its CSV file | Reachable at Nyquist or for a real negative response, but only in the file, never a reading | Not changed |
| `measure` | `rel_phase_deg`, a reading (`values.steps.*`, and the CSV) | Near the cut below resonance: the phase of $-R/B$ is $180°$ minus a damping term. Measured with stepped sine at 2 Hz on $f_n = 13.3$ Hz: $179.753°$ at $\zeta = 0.014$ (by hand, $180° - 0.25°$), $179.982°$ at $\zeta = 0.001$, $179.99998°$ at $\zeta = 0$. Even undamped, the lock-in's leakage keeps it $2 \times 10^{-5}$ degrees from the cut, far above rounding | Not changed; a damping near 0 is where to look next |
| `acoustics` | transducer phases `-h.arg()` | Internal: a phase of $\pm\pi$ drives the same field | Not changed |
| `trajectory` | aim azimuth `atan2(dy, dx)` | Only if a user types $-0.0$ as a coordinate: $0 - 0$ is $+0$, which gives $+180°$ | Not changed |
| `solid` | yaw of a face axis | Only for a vertical axis whose y-part is $-0$, where the yaw means nothing | Not changed |
| `chem` (depiction, 3D geometry) and `draft` (the CAD crates, about 40 calls) | angles of 2D vectors and arcs | A reversed horizontal vector, $-(1, 0) = (-1, -0)$, has angle $-\pi$, not $\pi$. The arc and fillet code read takes sweeps modulo $2\pi$ | **Triage only**, not audited line by line |
| `fit`, `uncertainty`, `measure`: `sqrt`, `ln`, `asin`/`acos` of values that may cross their domain | — | `fit`: fixed (above). `uncertainty` drops non-finite Monte Carlo draws with a warning and refuses when half or more are lost | Read; not changed |

`signum` and `copysign` (14 calls) were read too. Each feeds a root formula (`lqr`,
`modal_chain`, `calibration_curve`: `signum(0)` is $+1$ or $-1$, and either root is valid there), a
bisection (`gas_eos`), a mirror of a symmetric quantity (`diffraction`, `fea3d`, `compare`), or a
ray-box intersection (`optics`). None reports the sign of a zero.

### Evidence for the five instruments changed for signed zeros (and `ramachandran`)

- **Each new known answer fails on the old program.** Run with the new manifest and the old
  program:
  - `fit` 0.3.1: $a$ stayed 1.0 (cases 5 and 6), and `sqrt(-1)` was answered (case 7).
  - `spectrum_fft` 0.1.2, `thin_film` 0.1.2 and `transmission_line` 0.1.2: $-180°$.
  - `uncertainty` 0.1.2: $y = -\pi$, and the runs whose result jumps at the cut (cases 12 and
    17) were answered. Cases 13 to 16 guard the other way: 0.2.0 as first written refused
    every crossing, and a version before it kept one record for the whole formula; between them
    they refused cases 13 to 16, whose results never jump.
  - `fit` 0.4.0 as first written: `arctan` left $a$ at 1, and `tanh` and the large divisor
    refused the start (cases 8 to 10). As of the first review: the edge fit was called converged
    and `x^a` on negative $x$ said "does not depend" (cases 11 and 12).
  - `uncertainty` 0.2.0 as of the first review: answered the two large results whose jump hid
    under a rounding allowance of $10^{-12}$ of their size (cases 18 and 19).
- **Two machines.** With the new programs, every known answer passes on both machines:
  `fit` 12, `spectrum_fft` 13, `thin_film` 12, `transmission_line` 11, `uncertainty` 19 and
  `ramachandran` 9 cases; with `fea2d` 7, `draft` 4 and `potion` 5, `invntr agree` between the two
  labs compares 92 runs of nine instruments and finds no disagreement. A byte comparison of the
  two journals finds no difference in any reading or output file, except `fea2d`'s and `draft`'s
  (section 1).
- **The released kernel.** `invntr` 0.2.3 admits `spectrum_fft`, `thin_film`,
  `transmission_line`, `fea2d`, `draft` and `potion` as changed. It refuses `fit` 0.4.0,
  `uncertainty` 0.2.0 and `ramachandran` 0.2.1 at their refusal cases ("has no expect"), so those
  three wait for the next kernel release.
- **The paper replays.** Every step of the four paper replays, the `hh70` claim check and the
  `rf-lna` arena audit that uses `fit`, `uncertainty`, `spectrum_fft` or `transmission_line` was
  run through the old and the new program (163 steps). The Nature 659 M87* steps 12 to 14 (the
  `abs` models in `fit`) change as described. The Nature 659 H2 steps 16 and 17 fit a `tanh`
  model and change in their last digits (at most $1.3 \times 10^{-14}$ relative, same iteration
  count), from the new `tanh`. Every other step gives the same bytes.
- **Maths taken from the operating system.** `floor`, `ceil`, `round`, `trunc`, `rint`, `fma`,
  `fmin`, `fmax`, `copysign` and `sqrt` are not in `tools/check_maths.sh`'s list. None of the 107
  pack programs imports any of them, on the Mac or on Linux (`nm`): the compiler emits each as an
  instruction. They are exact, so they would give the same bits from any library anyway.

## What is not done

- **Vector code in faer is declared, not pinned.** Making `fea2d` and `draft` bit-identical
  across processors would mean plain (non-vector) code everywhere, and a slower solver. The
  declared readings are measured, not guessed. Whether a third processor (AVX-512, or a machine
  without AVX2) stays inside them is not tested.
- `circuit`'s `phase_at` on the cut, the `draft` and `chem` CAD angles, and every `max`/`min` in
  every instrument are not audited.
- One thread in `fea2d` was not slower where it was timed (12-core Mac): on the Kirsch known
  answer, 1.41 s against 1.54 s for 0.2.3 on all cores (an independent reader's timing); on the
  same study with a mesh four times finer (399108 nodes), 16.5 s against 21.5 s, timed once while
  the machine also ran a build. Larger studies were not timed.

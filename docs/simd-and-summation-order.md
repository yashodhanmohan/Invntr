# Code paths chosen at run time, summation order and signed zeros

Invntr checks whether two machines produce identical bits for the same instrument. Pinning `crates/portable-math` standardized `sin`, `exp`, and `pow` everywhere. Issue #5 raised three remaining sources of cross-machine differences:

1. **Summation order.** Libraries pick SIMD code at runtime (AVX2, NEON, or scalar) or split sums across CPU threads. Different addition orders change floating-point results.
2. **Signed zeros.** $+0$ and $-0$ compare equal, yet `atan2(+0, -1)` is $+\pi$ while `atan2(-0, -1)` is $-\pi$.
3. **Degenerate geometry** in `ramachandran` and `kabsch_align` (collinear or coincident atoms). Fixed in `ramachandran` 0.2.0 and 0.2.1 and `kabsch_align` 0.2.1 (`NOTES.md`).

This document covers items 1 and 2 with measured evidence. Measurements ran on 11 December 2026 on macOS arm64 (12 cores) and Linux x86-64 (AVX2+FMA, no AVX-512, 16 threads) using Rust 1.98.1.

## 1. Dependencies that choose a code path at run time

We scanned every pack's `Cargo.lock` and candidate crate source for runtime CPU dispatch, `multiversion`, `pulp`, thread pools, and BLAS kernels. Standalone source packages (`steam_if97`, `xrd_powder`, …) depend only on `serde`, `serde_json`, `libm`, and `memchr`, with zero runtime dispatch.

| Dependency | Dispatch behavior | Instruments | Action taken | Evidence |
|---|---|---|---|---|
| `faer` 0.24.4 (`pulp` 0.22.3, `gemm` 0.19) | Runtime AVX2+FMA / NEON / scalar dispatch (`x86-v4` off); default thread pool splits factorizations across cores. | `fea2d`, `draft` (`fea.*`) | **Threads pinned** to 1 (`one_thread` in `packs/draft/crates/fea/src/lib.rs`, `fea2d` 0.2.4, `draft` 0.1.3). **SIMD declared** via tolerances. | Single-threading made 7/7 `fea2d` and 4/4 `draft` cases bitwise stable per host. Across Mac vs Linux, 0/7 `fea2d` runs match bits, but all agree: probes differ up to $6 \times 10^{-12}$, summaries ~$10^{-13}$, `change` up to $6 \times 10^{-8}$, `slope` declared `near_zero` $2 \times 10^{-9}$ (`ROUNDING` floors $\le 10^{-9}$ to 0; max gap $9.3 \times 10^{-10}$). `nodes.csv` and `scene.glb` differ in last digits. |
| `rustfft` 6.4.1 | Dispatches AVX+FMA, SSE, or NEON planners per host. | `potion` | **Pinned** to `FftPlannerScalar` (`potion` 0.2.1). | All 5 selftest cases pass with unchanged readings and outputs on both platforms. |
| `rayon` 1.12 in `draft-render` | Renders entities in fixed chunks across worker threads, then joins in drawing order. | `draft` | Left unpinned (no cross-chunk float sum). | All 4 `draft` selftests produce identical bits at 1 and 12 threads (Mac). Shared primitive budgets on huge drawings remain untested. |
| `multiversion` 0.8 (`exr` codec in `image`) | Runtime SIMD for EXR images. | `bio`, `chem`, `draft` | Unreached (no EXR I/O). | Source inspection only. |
| `moxcms` 0.8 + `pxfm` | SIMD color-profile transforms in `image`. | all packs | Unreached (instruments write PNGs directly). | Every compared PNG across both hosts is byte-identical. |
| `crc32fast`, `simd-adler32`, `memchr`, `zune-jpeg`, `sha2`, `half` | Integer SIMD or exact IEEE-754 conversions. | all packs | None needed (bitwise invariant outputs). | 92 compared runs across 9 instruments produced byte-identical PNGs and CSVs (`fea2d`/`draft` excluded). |
| `zlib-rs` | SIMD compression crate. | none | Present in lockfiles, compiled into zero binaries. | `cargo tree` check. |
| `tiny-skia` (`chem`, `draft`) | Compile-time SIMD selection only. | `molecule`, `potion`, `draft` | Affects raster pixels only, never readings. | Not measured separately. |

### Thread count, instrument by instrument

- `fea2d` and `draft` run single-threaded since 11 December 2026.
- `core`, `science`, and `science2` lockfiles contain no `rayon`, `crossbeam`, or `tokio`, so they run single-threaded.
- `life` and `potion` link `tokio`; comparing `taskset -c 0` against 16 threads on Linux gave identical bits (`potion` 5/5, `life` 2/2; `molecule` untested).
- Standalone source packages link no threading library.

### Summation order inside the packs' own code

Rust evaluates floating-point additions in source order without reassociation or automatic vector reduction. It emits fused multiply-add instructions only for explicit `mul_add` calls. Consequently, Jacobi solvers, Cholesky factorizations, and loops over slices match bit for bit once math functions are pinned.

We searched all ten `core`, `science`, and `science2` files using `HashMap` for hash-order float reductions. None accumulate floats directly over arbitrary hash iteration; they index by key or sort first. `bio`, `chem`, and `draft` remain unsearched.

## 2. Signed zeros

### The maths bit test

`crates/portable-math/tests/signed_zero.rs` checks exact output bits at branch cuts and signed zeros against C11 Annex F (N1570 F.9.4 and F.10). It tests `atan2`, trigonometric/hyperbolic functions, roots, rounding functions, logs, `hypot`, `tgamma`, `pow`, `copysign`, arithmetic zero signs, `f32` variants, and `std` parity.

```text
cargo test --release (crates/portable-math)
macOS arm64:   test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
Linux x86-64:  test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
(the same in a debug build on both)
```

This test surfaced **one cross-machine hardware difference**: `max` and `min` of $+0$ and $-0$ depend on architecture and argument order.

```text
macos aarch64: max(0.0, -0.0) = 0.0,  min(0.0, -0.0) = -0.0; max(-0.0, 0.0) = 0.0, min(-0.0, 0.0) = -0.0
linux x86_64:  max(0.0, -0.0) = -0.0, min(0.0, -0.0) = -0.0; max(-0.0, 0.0) = 0.0, min(-0.0, 0.0) = 0.0
```

Both behaviors satisfy C11 Annex F and Rust `f64::max`/`min` rules. Therefore our unit test requires any zero, and Invntr instruments apply the convention below.

### The convention

1. **Zero outputs from `max`, `min`, or `clamp` never govern signs.** Instruments add `+0.0` before passing results to `atan2`, `copysign`, `signum`, division, or output readings. Adding `+0.0` turns `-0.0` into `+0.0`.
2. **Angles wrap to $(-180°, 180°]$ (or $(-\pi, \pi]$), with zero at $+0$.** Along `atan2`'s branch cut, values become $+180°$. Within $10^{-13}$ degrees of the cut, identical machine rounding still picks either side consistently across hosts.

Zero signs can still persist in files where no code normalizes them. `invntr agree` equates $+0$ and $-0$, whereas SHA-256 file hashes distinguish them. Individual `max`/`min` calls outside audited files remain unaudited.

### Audit: `atan2` and other branch cuts, instrument by instrument

We audited whether realistic inputs hit exact $\pm 0$ or branch-cut boundaries. Missing earlier `packs/science` audit tables were rebuilt fresh here.

| Instrument | Code path | Plausible trigger | Resolution |
|---|---|---|---|
| `fit` (M87* ring fits) | Complex log (`atan2(im, re)`) in `sqrt`, `log`, powers | **Yes.** Real evaluators missed negative domains (`sqrt(-1)`), high integer powers ($\sin(n\pi)$ slopes), and `abs` derivatives. | **Fixed in 0.4.0** (cases 5–12): M87* steps 12–14 converge (`47.84`, `43.45`, `42.67` μas vs `42.0` on `0.3.1`). Review fixes added `arctan`, `tanh` overflow, complex division overflow, edge-convergence warnings, and scale limits ($10^{-14}$, see `NOTES.md`). |
| `spectrum_fft` | Phase `atan2(a, b)` | **Yes:** pure negative sine returned $-180°$. | **Fixed in 0.1.3** (case 13). M87* phases ($-172°$ to $29°$) sit clear of the cut. |
| `uncertainty` | User formula `atan2` | **Yes:** `-0` sign sensitivity and Monte Carlo draws straddling the $\pm\pi$ cut. | **Fixed in 0.2.0** (cases 11–19, 4 refusals): normalizes zero; checks cut jumps ($+\pi$ vs $-\pi$ exceeding $10^{-6}\sigma$ past $16\,\mathrm{ulp}$). Compound/factor crossings documented in `NOTES.md`. |
| `thin_film` | Reflection phase | **Yes:** half-wave layer read $-180°$, bare substrate $+180°$. | **Fixed in 0.1.3** (case 12). |
| `transmission_line` | Phase of $\Gamma$, $\Gamma_{in}$ | **Yes:** half-wave short read $-180°$. | **Fixed in 0.1.3** (cases 10–11). |
| `ramachandran` | Dihedral angles | Yes (planar backbones). | Fixed in 0.2.0 (case 2); collinear/coincident refusals in 0.2.1 (cases 8–9). |
| `bode_margins` | Phase of $L(j\omega)$ | Yes. | Safe (`wrap180` maps $-180°$ to $+180°$). |
| `orbit_kepler` | Orbital angles | Yes. | Safe (`wrap_tau` wraps modulo $2\pi$; inclination $y \ge 0$). |
| `dynamics` | Phase lags | Yes. | Safe (modulo $360°$ or $y \ge 0$). |
| `hertz_contact`, `backbone_build`, `drawing` | `atan2` | No (`y >= 0` or `abs`). | Safe. |
| `circuit` | `phase_at` anchor | Inverting stages at first frequency ($\pm 180°$). | **Unchanged, untested.** Next candidate. |
| `filter_design` | CSV phase column | At Nyquist for negative response (CSV only). | Unchanged. |
| `measure` | `rel_phase_deg` | Near $180°$ below resonance ($\zeta \to 0$: $179.99998°$ undamped at 2 Hz). | Unchanged (leakage keeps distance from cut unless $\zeta = 0$). |
| `acoustics` | `-h.arg()` | Equivalent drive at $\pm\pi$. | Unchanged. |
| `trajectory` | Aim azimuth `atan2(dy, dx)` | Only on explicit `-0.0` input. | Unchanged. |
| `solid` | Vertical face yaw | Vertical axes (`-0` y-component; yaw degenerate). | Unchanged. |
| `chem`, `draft` (CAD) | ~40 vector/arc angles | Horizontal reverse vector $-(1,0)$. Arc sweeps wrap modulo $2\pi$. | **Triage only**, not line-audited. |
| `fit`, `uncertainty`, `measure` | Domain crossings (`sqrt`, `ln`, `asin`/`acos`) | Invalid domains. | `fit` refuses; `uncertainty` drops non-finite draws and refuses at $\ge 50\%$ loss. |

Fourteen `signum` and `copysign` calls were inspected: all feed root selection, bisection, symmetric mirrors, or ray intersections without exposing signed zeros.

### Evidence for the five instruments changed for signed zeros (and `ramachandran`)

- **Old binaries fail new known answers:**
  - `fit 0.3.1` stalled at `a = 1.0` (cases 5–6) and returned values for `sqrt(-1)` (case 7).
  - `spectrum_fft 0.1.2`, `thin_film 0.1.2`, and `transmission_line 0.1.2` returned $-180°$.
  - `uncertainty 0.1.2` returned $-\pi$ and answered discontinuous cuts (cases 12, 17). Draft filters also falsely rejected continuous cases 13–16.
  - Early `fit 0.4.0` failed `arctan`, overflowed `tanh`/division (cases 8–10), misreported boundary fits (case 11), and misclassified negative-base `x^a` derivatives (case 12).
  - Early `uncertainty 0.2.0` missed large-offset jumps masked by relative rounding tolerance (cases 18–19).
- **Two-machine check.** `invntr agree` across Mac and Linux compared 92 runs of 9 updated tools (`fit`, `spectrum_fft`, `thin_film`, `transmission_line`, `uncertainty`, `ramachandran`, `fea2d`, `draft`, `potion`). Zero disagreed; all readings and files matched bytes except `fea2d` and `draft`.
- **Release `0.2.3` compatibility.** Kernel `0.2.3` admits the 6 non-refusal updates, while `fit 0.4.0`, `uncertainty 0.2.0`, and `ramachandran 0.2.1` wait for `0.2.4` `expect_refusal` support.
- **Paper and arena replays.** Replaying all 163 affected steps changed M87* `fit` steps 12–14 as intended and shifted H2 `tanh` steps 16–17 by $\le 1.3 \times 10^{-14}$ relative. All other steps remained byte-identical.
- **OS math instructions.** Ten operations (`floor`, `ceil`, `round`, `trunc`, `rint`, `fma`, `fmin`, `fmax`, `copysign`, `sqrt`) emit exact CPU instructions on Mac and Linux. Running `nm` across all 107 pack binaries confirmed this.

## What is not done

- **Faer SIMD stays host-native.** Forcing scalar faer cuts solver speed; declared probe and slope tolerances absorb AVX2 vs NEON differences. AVX-512 and non-AVX2 hosts remain untested.
- `circuit`'s `phase_at`, `draft`/`chem` geometry angles, and arbitrary `max`/`min` calls remain unaudited.
- **Single-thread `fea2d` timings (12-core Mac):** Kirsch case ran in 1.41 s vs 1.54 s in `0.2.3`. A 399,108-node fine mesh ran in 16.5 s vs 21.5 s (one run during concurrent build). Larger meshes remain untimed.

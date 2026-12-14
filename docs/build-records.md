# Build records

A run record names the instrument fingerprint (`instrument_hash`). A build record stores what compiled that binary: compiler version, target triple, target CPU features, Rust flags, and `libm` version. This answers [issue #3](https://github.com/yashodhanmohan/Invntr/issues/3).

Build records ship in 0.2.4. Earlier kernels (`0.2.3` and before) do not write them.

## When a record is written

Every binary that Invntr builds gets a build record when compiled:

| Who builds | How the record is written |
|---|---|
| `invntr build <name>` or `invntr admit <name>` (unbuilt package) | `src/build.rs` writes it right after compilation, inside the same sandbox and cleared environment. |
| `sh packs/install.sh` (compiled repository packs) | The script runs `target/release/invntr build-record packs/<pack>` after each pack. Build the kernel first (`cargo build --release`). |

Running `packs/<pack>/install.sh` directly skips the build record. Binaries built by hand or by `0.2.3` also lack build records, so their runs report `"not recorded"`. Rebuild with `invntr build <name>` or `sh packs/install.sh` to create one.

## Where it is kept

`$INVNTR_HOME/builds/<sha256 of the program>.json` (default `~/.invntr/builds/`).

- **Stored outside the instrument folder.** An instrument's fingerprint hashes `bin/` too, so storing build metadata inside would revoke admissions. Storing build records under `$INVNTR_HOME/builds/` keeps `instrument_hash`, run IDs, and readings identical. Verified for `beam` and `fusion_reactivity` against `0.2.3`.
- **Keyed by binary SHA-256.** Each record describes exact executable bytes. Any rebuild producing different bytes gets no inherited record. Identical bit-for-bit rebuilds refresh the same entry.

## What it holds

```json
{
  "format": "invntr-build-record/1",
  "time": 1765450000.0,
  "cargo_unit": "4bd8f27d58f349fb",
  "fingerprint": {
    "program": "bench-beam",
    "sha256": "1d5f49ad…",
    "compiler": "rustc 1.98.1 (48a229cea 2026-09-01)",
    "compiler_commit": "48a229ceaefd4985c50990b14116b6d856af0985",
    "llvm": "22.1.8",
    "cargo": "cargo 1.98.1 (797e8a9bc 2026-08-05)",
    "target": "aarch64-apple-darwin",
    "target_features": ["aes", "crc", "dit", "…", "neon", "…"],
    "rustflags": "-C llvm-args=-disable-fp-call-folding",
    "profile": {"name": "release", "declared": {"lto": "thin"}},
    "libm": ["0.2.15"],
    "os_maths_symbols": [],
    "built_by": "packs/install.sh core"
  },
  "not_recorded": {
    "rounding_mode": "…",
    "subnormals": "…",
    "fused_multiply_add": "…",
    "nan_payloads": "…"
  }
}
```

Each field records only directly probed values:

| Field | Source |
|---|---|
| `compiler`, `compiler_commit`, `llvm` | `rustc -vV` output verified against Cargo's `.rustc_info.json`. Note: `.rustc_info.json` reflects the newest Cargo build in that folder, not per-unit compilers; `packs/install.sh` records right after each pack build. |
| `cargo` | Output of `cargo -V`. |
| `target` | `host:` line from `rustc -vV` (builds compile for the host unless cross-compiled). |
| `target_features` | `rustc --print cfg` run with Cargo's exact flags (captures `-C target-cpu` and `-C target-feature`). |
| `rustflags` | Extracted from Cargo's unit metadata (`release/.fingerprint/` before Cargo 1.100, `release/build/` from Cargo 1.100) matching the binary SHA-256. Machine paths sanitize to placeholders. |
| `profile` | `release` plus `[profile.release]` entries from `Cargo.toml`. |
| `libm` | All `libm` crate versions pinned in the build's `Cargo.lock` (`[]` if unused). |
| `os_maths_symbols` | Imported OS math symbols (`sin`, `exp`, `pow`, …) checked via `nm`; `null` if `nm` is missing. |
| `built_by` | `"invntr build"` or `--by` flag value (`"packs/install.sh core"`). |
| `missing` | Added only if a probe failed, naming the field and error. |

`cargo_unit` inspects Cargo's internal layout. If a future Cargo changes that layout, `rustflags` and `target_features` become `null` instead of guessing.

## What it cannot hold, and what is known instead

| Not recorded | Why | What is known instead |
|---|---|---|
| Runtime rounding mode | Programs set rounding inside their own process. | `floating_point_check` runs $1 + 0.75\,\mathrm{ulp}$ and $-1 - 0.75\,\mathrm{ulp}$ in the kernel process to test initial hardware state. |
| Subnormal flush behavior | Also set inside the running child process. | `floating_point_check` halves the smallest normal float and doubles the smallest subnormal float in the kernel. |
| Compiler FMA fusion | Not measured inside the child binary. | Rust fuses multiply-add only on explicit `mul_add`; `target_features` shows whether `fma` is enabled. |
| NaN payloads | Cannot serialize into JSON outputs. | Instruments outputting NaN fail JSON validation immediately. |

## In every run record

`invntr run`, `invntr admit`, replays, sweeps, and calibrations write `"build"` into every run record that launches a program:

```json
"build": {
  "programs": [ { …the fingerprint above… } ],
  "not_recorded": { …the four reasons above… },
  "floating_point_check": {"rounding": "to nearest", "subnormal_results": "kept", "subnormal_inputs": "kept",
                           "measured": "by known-answer sums in the kernel's own process before the run; the instrument's process is not probed"}
}
```

Programs without build records log `{"program", "sha256", "recorded": false, "why"}`. Older records without `"build"` replay normally. `invntr show <run>` prints `"build"`, while `invntr_run` MCP replies omit it to save context space.

## In registry checks

`invntr registry verify`, votes, and ratings attach the `"build"` field from the first selftest run. The registry Worker stores evidence verbatim without rejecting older schemas (not tested against live Worker).

## In `invntr agree`

`invntr agree <other journal.jsonl>` compares readings by each instrument's agreement rule and prints a `builds` summary:

- `runs_compared`, `same`, `differ`, and `not_recorded`;
- per instrument with differing or missing builds: whether outputs matched bit for bit, plus differing fields (`compiler`, `target_features`);
- one summary sentence at the end of the verdict.

Comparison covers runs that started an executable on both sides. Identical outputs share the same output hash.

A build difference never counts as a disagreement or changes the exit code. macOS and Linux labs often use different compilers and still agree. Differing binary `sha256` hashes between platforms are normal because packs compile natively without path remapping.

## Not done here

Systematic testing of pinned math accuracy on ill-conditioned inputs belongs in individual instrument suites, not build records. Today, instruments like `fusion_reactivity` test formulas directly against 50-digit references.

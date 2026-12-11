# Build records

A run record says which source an instrument ran (`instrument_hash`). A build record says what
turned that source into the program's bits: the compiler, the target, the target features, the
flags, the maths library. This answers [issue #3](https://github.com/yashodhanmohan/Invntr/issues/3).

It is on `main`. The released kernel 0.2.3 does not write build records.

## When a record is written

Every program Invntr builds gets one, at the moment it is built:

| Who builds | How the record is made |
|---|---|
| The kernel: `invntr build <name>`, or `invntr admit <name>` when the program is not built yet (a package installed from the registry) | `src/build.rs`, right after the build, with the same sandbox and the same cleared environment as the build |
| `sh packs/install.sh` (the shelf's compiled instruments) | After each pack builds, the script runs `target/release/invntr build-record packs/<pack>` in the same environment. Build the kernel first (`cargo build --release`), or the script says the records were not written |

A pack built by its own `packs/<pack>/install.sh` alone gets no record. Neither does a program
built by hand or by kernel 0.2.3. Their runs say "not recorded" and why. To get a record, build
again with this kernel: `invntr build <name>` for a package built from source (`invntr admit` does
not rebuild a program that is already there), `sh packs/install.sh` for the shelf's programs.

## Where it is kept

`$INVNTR_HOME/builds/<sha256 of the program>.json` (default `~/.invntr/builds/`).

- Not inside the instrument's folder. An instrument's fingerprint covers every file in its folder,
  `bin/` included for the shelf's compiled instruments, so a record there would change the
  instrument hash and revoke its admission. Kept outside, it changes no hash: not the instrument
  hash, not a run id, not a reading. Checked: the same `instrument_hash` from kernel 0.2.3 and from
  this kernel, with records present, for `beam` (a pack program) and `fusion_reactivity` (a
  package the kernel builds).
- Named by the program's own SHA-256. A record can only describe those exact bits. A program
  rebuilt any other way has a different hash and no record, never a borrowed one. If two builds
  ever made exactly the same bits, the later record replaces the earlier one.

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

Each field, and where it comes from. Only what was probed is written:

| Field | Source |
|---|---|
| `compiler`, `compiler_commit`, `llvm` | `rustc -vV`, run the way the build ran it (the kernel: in the same sandbox and cleared environment; `invntr build-record`: from the cargo folder, in the environment it is started in). The text must match the `rustc -vV` cargo itself kept in the target folder's `.rustc_info.json`; if the compiler changed since the build, nothing is written. What this does not prove: that file holds the compiler of cargo's latest command in that folder, not of each program. `sh packs/install.sh` records right after each pack's full build, where the two are the same |
| `cargo` | `cargo -V` |
| `target` | the `host:` line of `rustc -vV`. Neither the kernel nor the packs pass `--target`, so cargo builds for the host |
| `target_features` | `rustc --print cfg` with the exact flags cargo used, so `-C target-cpu` or `-C target-feature` would show here |
| `rustflags` | cargo's own record of the build: the artifact in the target folder with exactly the program's SHA-256 names a build unit, and cargo's record of that unit (`bin-<program>.json`) holds the flags it passed. Both of cargo's layouts are read: up to cargo 1.99 the artifact is `release/deps/<crate>-<unit>` and the record is in `release/.fingerprint/`; from cargo 1.100 each unit has its own folder, `release/build/<package>/<unit>/`. Whatever set them (the kernel, `packs/.cargo/config.toml`, an exported `RUSTFLAGS`, a personal cargo config) shows here. This machine's folders are replaced by labels: `<build folder>`, `<invntr cargo cache>`, `<cargo folder>`, `~` |
| `profile` | `release`, and the `[profile.release]` table exactly as the `Cargo.toml` declares it. Settings it does not declare take the defaults of the cargo version recorded beside it |
| `libm` | every `libm` version the `Cargo.lock` the build used pins (empty: none). A pack's lock covers all its programs, so a program may use none of them |
| `os_maths_symbols` | the OS maths functions (`sin`, `exp`, `pow`, …) the program imports, read with `nm`; `[]` means none. `null` when `nm` is missing, with the reason under `missing` |
| `built_by` | `invntr build`, or what `--by` said (`packs/install.sh core`) |
| `missing` | only when a probe could not run: which field, and why |

`cargo_unit` reads cargo's internal layout. If a future cargo changes it, `rustflags` and
`target_features` are `null` and `missing` says so: the record does not guess.

## What it cannot hold, and what is known instead

| Not recorded | Why | What is known instead |
|---|---|---|
| The rounding mode inside the program | A program sets it at run time, in the processor; nothing outside the running program can read it | `floating_point_check` in each run record: known-answer sums ($1 + 0.75\,\mathrm{ulp}$ and its negative give a different pair for each of the four rounding directions) run once in the kernel's own process. It says how a fresh process on that machine starts. It is not measured inside the instrument's process |
| Subnormal (very small) numbers: kept or flushed to zero | The same: set inside the running program | `floating_point_check` also halves the smallest normal number and doubles the smallest subnormal one |
| Whether the compiler fused a multiply and an add | Not measured in the program | Rust does not fuse a multiply and an add into one rounding unless the source calls `mul_add`. `target_features` shows whether the fused instruction was there for code that asks (`fma` on x86-64; every aarch64 processor has it) |
| NaN payloads | They cannot reach a reading | Readings are JSON, which has no NaN. A program that writes NaN fails: its `result.json` is not valid JSON |

## In every run record

`invntr run`, `invntr admit` (each known answer), replays, sweeps and calibrations all write
a `build` field in the run record of every run that starts a program:

```json
"build": {
  "programs": [ { …the fingerprint above… } ],
  "not_recorded": { …the four reasons above… },
  "floating_point_check": {"rounding": "to nearest", "subnormal_results": "kept", "subnormal_inputs": "kept",
                           "measured": "by known-answer sums in the kernel's own process before the run; the instrument's process is not probed"}
}
```

A program with no record appears as `{"program", "sha256", "recorded": false, "why"}`. A run
record from kernel 0.2.3 or earlier has no `build` field at all; it loads, replays and agrees as
before. `invntr show <run>` prints it; `invntr publish` keeps it in each receipt. The MCP reply to
`invntr_run` stays short and does not carry it.

## In registry checks

A volunteer's check (`invntr registry verify`) and the evidence sent with a vote or a trust
rating carry the `build` of the first known answer's run. The registry keeps a check's body and
evidence whole and does not judge this field: no Worker change was needed. This was not tested
against the live registry.

## In `invntr agree`

`invntr agree <other journal.jsonl>` compares readings by each instrument's agreement rule, as
before, and adds a `builds` part beside it:

- `runs_compared`, `same`, `differ`, `not_recorded`;
- per instrument whose builds differ or were not recorded: whether the readings were identical bit
  for bit, and each field that differs with one example (`compiler`: here and there;
  `target_features`: only here, only there);
- a sentence at the end of the verdict.

Only runs that started a program on both sides are compared (not refused or invalid ones).
"Identical" means the two runs' output hashes are equal: the readings' exact text and every file.

A build difference is information, never a disagreement: it does not add to `disagree` and does not
change the exit code. A Mac and a Linux machine with different compilers whose readings agree still
agree; the report names where their builds differ. A run without a build record on either side is
listed as not recorded, never as different. The `sha256` field differs whenever the bits differ,
which is normal between two machines: a different compiler or target makes different bits, and the
packs do not remap source paths, so a pack program can also carry paths of the machine that built it.

## Not done here

The issue's comment also asks for a systematic comparison of the pinned maths against a
higher-precision reference on deliberately hard inputs. That is separate work and is not part of
build records. Today it is done per instrument (for example `fusion_reactivity` checks its formula
against a 50-digit evaluation).

# Science Pack (`packs/science`) — Master Notes

20 pure-Rust, offline, sandboxed Bench instruments (zero Python at runtime or build time, `#![forbid(unsafe_code)]`), compiled in one standalone workspace (`bench/packs/science/`) and installed into `bench/instruments/<name>/bin/` via `sh bench/packs/science/install.sh`.

## Integration hooks for the master thread (not edited per `AGENTS.md`)

1. **`bench/Cargo.toml`**: add `"packs/science"` to `[workspace].exclude`.
2. **`bench/packs/install.sh`**: add `science` to the default pack list (`set -- draft chem bio science`).
3. **`bench/BENCH.md`**: add rows for the 20 new instruments to the instrument table.
4. **Main lab admission**: run `sh packs/science/install.sh` and `bench admit <name>` for each of the 20 instruments in `bench/lab/` once reviewed.

## Dependencies & Provenance

Only existing Bench workspace crates (`bench-protocol`, `bench-scene`) and standard Rust `serde` / `serde_json` (`float_roundtrip`) are used. All algorithms (IUPAC monoisotopic/isotope convolution, Horn 1987 quaternion Kabsch alignment, Bjellqvist/ExPASy pI & Pace 1995 ε280, Needleman-Wunsch/Smith-Waterman BLOSUM62, Grantham 1974 distance, Ertl 2000 TPSA, Levenberg-Marquardt Michaelis-Menten / 4PL Hill / Cheng-Prusoff, polyprotic Henderson-Hasselbalch speciation, Hat-matrix LOO Ridge QSAR) are clean-room pure-Rust implementations under MIT OR Apache-2.0.

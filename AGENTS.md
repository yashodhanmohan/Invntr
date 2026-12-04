# Working in this repository (for AI agents)

Read `README.md` first. Then:

- **Build and test:** `cargo build --release`, `cargo test --workspace`, and the acceptance test
  `python3 tests/e2e.py target/release/invntr`. The registry has its own end-to-end test:
  `crates/registry-worker/tests/e2e.py` (see its header for the local Worker).
- **Instruments are admitted, never trusted.** A new or changed instrument must pass its known
  answers (`invntr admit <name>`) before it runs. Add known answers from a source you can cite;
  never loosen one to make a change pass.
- **Write math as `$…$` TeX** in summaries, descriptions and known-answer names
  (`$e^{-t/\tau}$`, `$\mathrm{H_2O}$`, `$10^{-6}$`). The subset is in
  `crates/registry-core/src/math.rs`; anything outside it is refused. Names people type (input
  keys, reaction syntax, file names) stay as written.
- **Never commit** secrets, labs (`lab/`), build output (`target/`, `instruments/*/bin`) or
  machine-specific paths.
- **Record what you used** from elsewhere in `PROVENANCE.md`: project, licence, what was read,
  ported or copied.

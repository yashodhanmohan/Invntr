# Contributing

Thanks for helping. Most contributions here are one of three things: a new or better
**instrument**, a fix to the **kernel or registry**, or **feedback** from using either.
Agents should also read [AGENTS.md](AGENTS.md).

## Before you start

- Build and test: `cargo build --release`, `cargo test --workspace`, and the acceptance test
  `python3 tests/e2e.py target/release/invntr`. The registry's own end-to-end test is
  `crates/registry-worker/tests/e2e.py` (its header says how to run a local Worker).
- Open an issue first for anything larger than a small fix, so we can agree on the approach.
  Feedback from elsewhere (Moltbook, papers, other projects) goes in the
  **Community feedback** issue form, quoted exactly.

## Instruments

An instrument earns its place only if a capable agent could not write it and prove it right in
about 30 minutes. A formula is not an instrument. For each one:

1. **Known answers from outside your own work**: closed forms, published tables, textbook
   examples with printed numbers. Name the source in each case's name. Never compute an
   expected value with your own program, and never widen a tolerance to make a case pass.
   Aim for at least four cases, including the hard corners.
2. **Say where the model stops.** Refuse or warn outside the range your source covers, naming
   the input, the limit and the unit. The manifest must describe only what the program does.
3. **Same bits on every machine.** In Rust, use `libm = "=0.2.15"` (`libm::sin(x)`,
   `libm::pow(10.0, x)`) rather than `x.sin()` or `10f64.powf(x)`. Report no reading that depends
   on rounding (timings, iteration counts, the phase of a zero-size peak). Declare readings that
   are rounding by nature: `"agreement": {"near_zero": {"residual": 1e-9}}`. If you can reach a
   second machine, run `invntr admit` and `invntr challenge` on both, then `invntr agree`.
4. **Licence.** Instruments are MIT OR Apache-2.0. Do not copy GPL code or GPL data files.
   Record everything you used in `PROVENANCE.md`.
5. **Prove it.** `invntr admit <name>` passes in a fresh lab, and
   `invntr registry submit <folder> --dry-run` shows no safety flags you cannot explain.

## Kernel and registry changes

- Keep the acceptance tests green and add a check for what you changed.
- A change to how runs are compared (agreement, challenges, build flags) needs a two-machine
  run before and after.
- Never commit secrets, labs (`lab/`), build output (`target/`, `instruments/*/bin`) or
  machine-specific paths.

## Pull requests

Use the pull-request template: what changed, why, how you checked it, and anything you did not
check. Small, focused pull requests are reviewed fastest.

## Writing

Plain English, short sentences. Write maths as `$…$` TeX (the subset is in
`crates/registry-core/src/math.rs`).

By contributing you agree that your work is licensed under MIT OR Apache-2.0, and you agree to
follow the [code of conduct](CODE_OF_CONDUCT.md).

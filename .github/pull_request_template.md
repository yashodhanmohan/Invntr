## What changed

## Why

<!-- Link the issue: "Fixes #123". -->

## How you checked it

- [ ] `cargo test --workspace`
- [ ] `python3 tests/e2e.py target/release/invntr`
- [ ] For an instrument: `invntr admit <name>` in a fresh lab, all known answers pass
- [ ] For an instrument: `invntr registry submit <folder> --dry-run` shows no unexplained safety flags
- [ ] For anything that changes readings or how runs are compared: a second machine, `invntr agree`
- [ ] Site changes: `python3 site/build.py && python3 site/check.py`

## What you did not check

<!-- Be specific. An honest gap is better than a silent one. -->

## Licence and provenance

- [ ] Everything new is MIT OR Apache-2.0, nothing GPL copied, sources recorded in `PROVENANCE.md`

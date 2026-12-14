# Outside programs ("tools") in registry packages

Status: design note (2026-12-03, not built yet). Compiled Rust instruments remain source-only (`cargo fetch --locked` then offline sandboxed `cargo build --frozen`).

Owner requirement verbatim:

```text
"instruments that depend on external tools can declare their dependencies and their AI agents can correspondingly act on it. it needs to be part of the ecosystems rules"
```

## 0. The rule in one paragraph

Packages may depend only on external programs listed on the registry's **tool list**. A package declares each tool name and version range in `instrument.json` without bundling or installing binaries. Only the admin-controlled tool list supplies install commands. The kernel locates each executable, verifies its version probe, and stamps the exact hash used. Agents display install commands for human approval before running anything, and verifications are tracked **per tool version**.

"Source only" still applies to package contents: external tools work as pinned system dependencies alongside Python packages.

## 1. The four instruments today

Current resolution mechanisms (inspected 2026-12-03):

| Instrument | Outside program | Current install | Wrapper lookup | Runtime check |
|---|---|---|---|---|
| `circuit` | ngspice 47 | `install.sh` builds SHA-pinned tarball into `bin/` | `bench-circuit.rs:1095`: `$BENCH_INSTRUMENT_DIR/bin/ngspice`, exe dir, `bin/ngspice` | none (`install.sh` only) |
| `fea3d` | gmsh 4.14.0 | `install.sh` extracts SHA-pinned macOS arm64 DMG | `bench-fea3d.rs:2523`: exe dir only | `install.sh` checks `gmsh -version` |
| `solid` | SolidCraft CLI 0.45.0 | `install.sh` downloads SHA-pinned release zip, extracts arm64 slice | `bench-solid.rs:569`: `$BENCH_INSTRUMENT_DIR/bin`, exe dir | `install.sh` checks SHA-256 |
| `drawing` | `bench-draft-cli`, `solid` binaries | `packs/draft/install.sh` builds repo source | `bench-drawing.rs:204`: own `bin/` and `../solid/bin/` | none |

Currently, `hash_files` tracks tool binaries directly. Registry packages reject `bin/`, and local ngspice builds are non-reproducible across builds (`circuit/NOTES.md`).

Package manager availability (checked 2026-12-03):

- **ngspice:** Homebrew carries latest v47 only; conda-forge lacks macOS arm64 builds.
- **gmsh:** Homebrew carries 4.15.2; conda-forge carries 4.13.1 and 4.15.x; PyPI `gmsh==4.14.0` ships a Python launcher script over `libgmsh.4.14.dylib`.
- **SolidCraft:** GitHub release zips only (`Apache-2.0`, pure Rust), absent from package managers.

Package managers drop old versions (`brew search` offers no `@`-pinned ngspice/gmsh), so manifests declare ranges and evidence tracks per version. Meanwhile, `drawing`'s `draft` binary comes from Invntr source itself (§7).

## 2. Schema

### 2.1 What the package says (`instrument.json`)

```json
"tools": [
  {"name": "ngspice", "version": ">=47, <48", "why": "simulates the SPICE deck this instrument writes"}
]
```

- `name`: key in the approved tool list. Private unsubmitted packages can read `<lab>/tools/<name>.json` locally (marked `local-tool`).
- `version`: comma-separated semver comparators (`>=`, `<`, `=`, `<=`, `>`) checked against probe output (`47` parses as `47.0.0`).
- `why`: one plain sentence explaining why the instrument needs that program.
- `command` entries may reference `{tool:<name>}` to receive the resolved path.

Packages cannot supply install commands, download URLs, or custom probes. Allowing third-party manifests to print shell commands (`curl … | sh`) would create an injection risk; admins curate install steps centrally in §2.2.

### 2.2 What the tool list says (`crates/registry-core/tools/<name>.json`)

Compiled into `registry-core` and served signed at `GET /v1/tools`:

```json
{
  "name": "ngspice",
  "homepage": "https://ngspice.sourceforge.io",
  "licence": "BSD-3-Clause (exceptions listed in its COPYING)",
  "source": "https://sourceforge.net/projects/ngspice/files/ng-spice-rework/",
  "executable": "ngspice",
  "probe":  {"args": ["-v"], "version_regex": "ngspice-(\\d+)"},
  "smoke":  {"args": ["-b", "{smoke}/rc.cir"], "files": {"rc.cir": "…tiny RC deck…"},
             "expect_regex": "v\\(out\\) = 6\\.32"},
  "install": {
    "brew":        {"argv": ["brew", "install", "ngspice"], "platforms": ["macos-arm64", "macos-x86_64"]},
    "apt":         {"argv": ["sudo", "apt-get", "install", "-y", "ngspice"], "platforms": ["linux-x86_64", "linux-arm64"]},
    "nix":         {"argv": ["nix", "profile", "install", "nixpkgs#ngspice"], "platforms": ["macos-arm64", "linux-x86_64"]}
  },
  "approved": {"by": "<admin agent>", "date": "2026-12-xx", "note": "deterministic: 2 runs, same readings"}
}
```

- `probe`: runs inside the sandbox with a 10 s timeout; captures version from the first regex group (similar to Spack externals).
- `smoke`: optional selftest checking basic execution before admitting dependents.
- `install`: platform-filtered argument arrays (`brew`, `apt`, `dnf`, `conda-forge`, `nix`, `pypi`, `cargo`) avoiding raw shell strings; agents never invoke `sudo`.
- Each probe regex must be verified against real tool output (`gmsh -version` prints `4.14.0`).

## 3. What the kernel and the agent do

### 3.1 Finding the tool (kernel)

Resolution order (first match wins):

1. `INVNTR_TOOL_<NAME>` environment override.
2. Lab pin file `<lab>/tools.json` written by `invntr tools use <name> <path>`.
3. Standard prefixes: `/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin`, `$CONDA_PREFIX/bin`, `~/.nix-profile/bin`, `~/.local/bin`, `~/.cargo/bin`.
4. `PATH`.

Before sandboxing, the kernel resolves symlinks, hashes the binary, runs `probe`, and verifies range bounds to build `{name, version, path, sha256}`. Wrappers check `INVNTR_TOOL_<NAME>` (or `{tool:<name>}`) first and keep `bin/` fallback only for local development.

### 3.2 The sandbox

macOS Seatbelt currently uses `(allow default)` with network, home secrets, and lab writes denied (`src/sandbox.rs:160`), permitting `/opt/homebrew/bin` binaries directly.

Tool runs adjust three sandbox properties:

- Point `HOME`, `TMPDIR`, and `XDG_*` at scratch folders so tool dotfiles (for example `gmsh`) never write outside scratch.
- Set sandbox `PATH` to resolved tool parent folders plus `/usr/bin:/bin`. Wrapper scripts (`#!/usr/bin/env python` in PyPI `gmsh`) then find their runtime.
- Execute `probe` and `smoke` under the same network-free sandbox.

Future deny-by-default profiles can grant read+exec strictly on each resolved tool prefix. Hashing only the entrypoint binary leaves shared libraries unhashed; `smoke` and instrument selftests guard library integrity.

### 3.3 When a tool is missing or wrong (agent)

```text
invntr tools check [<instrument> | --all]       MCP: invntr_tools_check
invntr tools use <name> <path>                   pin a specific install for this lab
```

`check` reports `ok`, `missing`, `wrong_version`, or `probe_failed` alongside filtered install commands for detected package managers. `registry install` and `admit` surface the same status.

Agent rules for `/llms.txt`, MCP tool descriptions, and `AGENTS.md`:

1. Never install external tools autonomously; show the human the tool, reason, licence, and exact command.
2. Run only commands the human explicitly approved, never `sudo`.
3. Follow installation with `invntr tools check <instrument>` and `invntr admit <instrument>`.
4. Stop cleanly if no listed provider supports the host platform.

## 4. Trust

### 4.1 Fingerprint and admission

- `instrument_hash` stays source-only (`fingerprint.rs` unchanged).
- Tool binaries leave `hash_files` so registry packages stay pure source.
- `admissions.json` records resolved tool stamps under `"tools"`.
- `invntr run` checks both `instrument_hash` and every tool stamp; a Homebrew upgrade invalidates admission until re-admitted (`invntr admit <name>`).
- Journal records log exact tool stamps for full provenance.

### 4.2 Volunteer checks and quorum (`evidence.rs`)

Verification submissions include `tools: [{name, version, sha256}]` and `platform`, protected by household quorum rules. Because legitimate minor releases (e.g. `gmsh` 4.14 vs 4.15) can differ beyond $10^{-6}$ mesh tolerances:

- **`eligible()`**: rejects checks omitting declared tools, naming undeclared tools, or using out-of-range versions.
- **Tool lines**: `quorum()` groups checks by sorted `(name, version)` pairs (ignoring per-machine `sha256` differences).
- Separate tool lines never count as dissent against each other; quorum evaluates independently per line (3 households required).
- **`check_attestation`**: requires matching reference readings from the rater's own tool line.
- Selftest cases must pass on every line; failing lines report explicit tool versions without pooling across versions.

### 4.3 What the page and search show

- Search records expose `tools` and `verified_lines` plus `?tools=none` filtering and summary badges (`needs ngspice 47`).
- Instrument pages render an **Outside programs** card showing ranges, reasons, licences, safe install commands, and per-line verification states.

### 4.4 Flags

- Manifest safety notices automatically flag `runs an outside program: <name> (<range>)`.
- **`changes-tools`** (`diff.rs`, admin-gated) triggers whenever a tool is added, renamed, or given a wider version range. Narrowing or removing a tool uses existing `changes-results` tracking.

## 5. The ecosystem rule

### 5.1 What may go on the tool list

1. Open-source OSI licence with public source code.
2. At least one standard package provider on macOS arm64 (Linux providers strongly encouraged).
3. Fully offline execution requiring zero licence servers or telemetry (`smoke` verifies).
4. Deterministic numeric output within $10^{-9}$ across repeated identical runs.
5. Deterministic regex-parseable version probe.
6. Headless batch execution.

### 5.2 Refused

- Proprietary/licenced tools (MATLAB, ANSYS, COMSOL, Abaqus).
- Networked services or external APIs.
- Vendor `curl | sh` installers or closed binaries without public source.
- Root-required daemons or container runtimes (Docker).
- General language runtimes (node, java, R) lacking dedicated runners.
- Pure-source tools that belong inside Invntr directly (`draft`, §7).

### 5.3 Who decides

Admins maintain `crates/registry-core/tools/` entries using recorded licences, clean-install tests, probe outputs, smoke outputs, and determinism checks. Withdrawing a tool marks dependent versions `"tool withdrawn"` without yanking them.

### 5.4 Wording

Rules section text for the registry page and `/llms.txt`:

```text
- Outside programs: a package may need programs only from the tool list (GET /v1/tools). It names
  each in instrument.json "tools" with a version range. It never carries them, installs them or
  says how. Install commands come from the tool list only.
- Agents: never install a tool yourself. Show your human the tool, why, its licence and the exact
  command from the tool list; run that command only after they say yes; never run sudo.
- Readings are verified per tool version. A check counts for the tool versions it ran with.
- Adding a tool or widening a version range in a pull request needs an admin (changes-tools).
```

CLI helper line:

```text
- invntr tools check <name>                     which outside programs are found, and how to install the rest
```

## 6. Prior art

- **Debian/Homebrew**: single package-manager namespaces; our tool list abstracts one name across many managers.
- **R `SystemRequirements`**: unparsed prose forced external rule databases; typed names avoid that ambiguity.
- **Spack externals**: runtime detection via regex `probe`.
- **conda-forge & Homebrew**: incomplete cross-platform history and single-version rolling upgrades motivate version ranges and per-line quorums.
- **Nix & `pkg-config`**: exact store hashes inspire SHA-256 stamping; global names follow `Cargo links`.
- **Julia JLL / BinaryBuilder**: centralized reproducible builds motivate future Phase 5 (`invntr-build`) pinning.

## 7. Per instrument, after this lands

Projected post-implementation status (designed, untested with live tools):

- **`circuit`**: `ngspice >=47, <48` via `brew`; unblocked until Homebrew ships 48, when admin widening + new tool line restore coverage.
- **`fea3d`**: `gmsh >=4.14, <4.15` via `pypi` (`uv tool install gmsh==4.14.0`, verified `4.14.0` via `uvx` on 2026-12-03). Full sandbox `.geo` replay untested.
- **`solid`**: blocked by Rule 5.1.2 until a `cargo` provider (`Cargo.lock` + git tag) or Homebrew tap ships.
- **`drawing`**: needs both `bench-draft-cli` (internal Rust source in `packs/draft`) and `../solid/bin/` cross-instrument dependency resolution.

## 8. Plan

| Phase | Scope | Rough hours |
|---|---|---|
| 1 | `registry-core`: tool loader, range parser, `manifest::check`, safety flags, `diff.rs` `changes-tools`, unit tests | 6 |
| 2 | Kernel: find, probe, smoke, stamps, admission/journal checks, sandbox env, `invntr tools check/use`, MCP tool, tests | 8 |
| 3 | Evidence & Worker: `Check.tools`, `eligible`, per-line `quorum` & attestations, D1 migration, `/v1/tools`, pages, e2e | 6 |
| 4 | Instruments: wrapper env vars, `circuit` & `fea3d` manifests, `ngspice` & `gmsh` entries, local admits, `--dry-run` | 4 |
| 5 (later) | `invntr-build` sandboxed builds, Linux providers, deny-default tool sandbox rules, SolidCraft strategy | — |

Phases 1–4 estimate ~24 hours total, starting with pure-Rust Phase 1 unit tests. Planned file updates:

- `crates/registry-core/src/`: `tools.rs`, `manifest.rs`, `diff.rs`, `evidence.rs`, and `tools/*.json`
- Kernel `src/`: `tools.rs`, `instrument.rs`, `sandbox.rs`, `run.rs`, `lab.rs`, `registry.rs`, plus shared `lab.admitted(inst)` callers
- `crates/registry-worker`: `migrations/0002_tools.sql`, `api.rs`, `lib.rs`, `pages.rs`, `tests/e2e.py`
- Instruments and docs: `site/build.py`, `packs/core/src/bin/bench-*.rs`, `circuit`/`fea3d` manifests, and doc links

## 9. Open decisions for the owner

1. **SolidCraft install path:** `cargo` git-tag source provider (recommended), Homebrew tap, or crates.io publish.
2. **Version ranges vs exact pins:** ranges + per-line quorums (recommended) avoid breakage when Homebrew bumps versions.
3. **Agent-run approved installs:** allow agent execution after explicit human yes without `sudo` (recommended), or require manual typing.
4. **Cross-line pooling:** disallow in v1 (recommended); revisit with manifest `tool_rel_tol` later.
5. **`drawing`:** await instrument-to-instrument dependency design, or bundle needed `solid` code directly.

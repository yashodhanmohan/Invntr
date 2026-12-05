# Outside programs ("tools") in registry packages

Status: design, 2026-12-03. Not built. Nothing here changes the build-from-source plan for
compiled Rust instruments (`cargo fetch --locked`, then `cargo build --frozen --offline` in the
sandbox); that is decided and separate.

Owner's requirement, verbatim: *"instruments that depend on external tools can declare their
dependencies and their AI agents can correspondingly act on it. it needs to be part of the
ecosystems rules".*

## 0. The rule in one paragraph

A package may need outside programs, but only programs on the registry's **tool list**. The
package names each one in `instrument.json` with a version range. It never carries the program,
never installs it, and never says how to install it. Install commands come only from the tool
list, which an admin controls. The kernel finds the program, checks its version with the tool
list's probe, and records exactly which program it ran. An agent that finds a tool missing shows
its human the install command and runs nothing until the human says yes. Readings are verified
**per tool version**: a volunteer's check counts toward the tool version it ran with.

"Source only" still holds. It is about what the package **carries**. A tool is a dependency,
named and pinned, fetched from a standard place, like a pinned Python wheel is today.

## 1. The four instruments today

How they find their programs now (read from the code, 2026-12-03):

| Instrument | Outside program | How it is installed today | How the wrapper finds it | Version check at run time |
|---|---|---|---|---|
| `circuit` | ngspice 47 | `install.sh` builds it from the sha-pinned source tarball into `bin/` | `bench-circuit.rs:1095`: `$BENCH_INSTRUMENT_DIR/bin/ngspice`, then next to the exe, then `bin/ngspice` | none (`install.sh` only) |
| `fea3d` | gmsh 4.14.0 | `install.sh` copies it out of the official macOS arm64 DMG (sha-pinned) | `bench-fea3d.rs:2523`: next to the exe only | none at run time; `install.sh` greps `gmsh -version` |
| `solid` | SolidCraft CLI 0.45.0 | `install.sh` downloads the GitHub release zip (sha-pinned), cuts the arm64 slice | `bench-solid.rs:569`: `$BENCH_INSTRUMENT_DIR/bin`, then next to the exe | none (`install.sh` checks the sha) |
| `drawing` | `bench-draft-cli`, plus `solid`'s two programs | `packs/draft/install.sh` builds draft from **this repo's source** | `bench-drawing.rs:204`: own `bin/`, and `../solid/bin/` | none |

Today the gate sees a tool change because each tool binary is in `hash_files`. That cannot
survive the registry: `bin/` is refused, and the binaries differ between machines (two ngspice
builds on one Mac gave different hashes, `circuit/NOTES.md`).

What is on offer today (checked 2026-12-03):

- **ngspice**: Homebrew has 47 (latest only). conda-forge has no macOS arm64 build at all.
- **gmsh**: Homebrew has 4.15.2. conda-forge osx-arm64 has 4.13.1 and 4.15.x, no 4.14. The PyPI
  wheel `gmsh==4.14.0` exists for macOS arm64, and it ships a `gmsh` command (a 4-line Python
  script over `libgmsh.4.14.dylib`, seen in the uv cache). The first, Python version of `fea3d` pinned that wheel; today `fea3d/install.sh` fetches the standalone 4.14.0 program.
- **SolidCraft**: public on GitHub, Apache-2.0, pure Rust. Only a release zip. No package manager.

Two lessons follow. First, **exact pins are not reliably installable** (Homebrew keeps only the
latest; `brew search` finds no `@`-versioned formula for either), so manifests take ranges and the evidence is kept per version. Second, `drawing`'s
`draft` is not an outside program at all; see §7.

## 2. Schema

### 2.1 What the package says (`instrument.json`)

```json
"tools": [
  {"name": "ngspice", "version": ">=47, <48", "why": "simulates the SPICE deck this instrument writes"}
]
```

- `name`: a key of the tool list. Anything else is refused by the registry. Locally, the kernel
  also reads tool entries from `<lab>/tools/<name>.json` (same format as §2.2), so a private,
  unsubmitted instrument can use an unlisted tool; its admission is marked `local-tool`.
- `version`: comma-separated comparators (`>=`, `<`, `=`, `<=`, `>`) on the version the tool
  list's probe extracts. Versions compare as up to three numbers (`47` = `47.0.0`).
- `why`: one sentence, shown to humans and on the page.
- The command may use `{tool:ngspice}` for the tool's absolute path.

What the package may **not** say: install commands, download URLs, paths, probes. Reason: any
text the package writes that ends up as a command a human runs outside the sandbox is an
injection path. A stranger's package must not be able to put `curl … | sh` in front of a human
with the registry's name on it. The "install hints" the task asked for therefore live in the
tool list (§2.2), written and reviewed by an admin.

### 2.2 What the tool list says (`crates/registry-core/tools/<name>.json`)

One file per tool, compiled into registry-core, served signed at `GET /v1/tools`.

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

- `probe`: run with a 10 s limit inside the sandbox. The first capture group of `version_regex`
  over stdout+stderr is the version. (Spack's `spack external find` does the same thing.)
- `smoke`: optional tool-level known answer, run at admit time. Catches a tool that reports the
  right version but is broken (a swapped library, a bad bottle).
- `install`: argv lists, never shell strings, one per provider. Each names the platforms it
  works on. Allowed providers: `brew`, `apt`, `dnf`, `conda-forge`, `nix`, `pypi` (via
  `uv tool install <pkg>==<ver>`), `cargo` (`cargo install --locked` from crates.io or a git
  tag). An install that needs `sudo` says so in the argv; the agent never runs `sudo` itself.
- The exact probe strings above are a sketch; each is confirmed on a real install when the tool is
  admitted to the list. Known today: `gmsh -version` prints `4.14.0` on a line by itself
  (`fea3d/install.sh` relies on it).

## 3. What the kernel and the agent do

### 3.1 Finding the tool (kernel)

Order, first hit wins:

1. `INVNTR_TOOL_<NAME>` (absolute path). For a one-off or a custom build.
2. The lab's pin file, `<lab>/tools.json`, written by `invntr tools use <name> <path>`.
3. The provider prefixes the tool list knows: `/opt/homebrew/bin`, `/usr/local/bin`,
   `/usr/bin`, `$CONDA_PREFIX/bin`, `~/.nix-profile/bin`, `~/.local/bin` (uv tools),
   `~/.cargo/bin`.
4. `PATH`.

Then, **before** entering the sandbox (as the kernel already does for uv environments):
resolve symlinks, hash the file (sha256), run the probe, check the range. The result is a
**tool stamp**: `{name, version, path, sha256}`.

The instrument receives the path as `INVNTR_TOOL_NGSPICE=/abs/path` and through `{tool:ngspice}`.
The four wrappers change to read that variable first and keep their old `bin/` lookup only as a
local-development fallback.

### 3.2 The sandbox

The Seatbelt profile today is `(allow default)` with network, writes outside scratch, the lab
and a list of secret home folders denied (`src/sandbox.rs:160`). So **running a program from
`/opt/homebrew/bin` already works**. No new allow rule is needed, and none should be added.

What does change, for runs of an instrument that declares tools:

- `HOME`, `TMPDIR` and `XDG_*` point into the run's scratch folder. Tools that write dotfiles
  (gmsh writes option files under `HOME`, to confirm) then write into scratch instead of failing.
- `PATH` inside the sandbox is the tool folders plus `/usr/bin:/bin`. Nothing else. A tool
  folder is the **resolved** file's folder, not the symlink's: the pypi gmsh command is a script
  starting `#!/usr/bin/env python`, and only its own venv's `bin/` has a `python` (macOS has no
  `/usr/bin/python`).
- The probe and smoke run under the same profile, so a tool that needs the network fails the
  smoke and never gets admitted.

Later, if the profile becomes deny-by-default, the kernel already knows each tool's exact
folder and can add `(allow file-read* process-exec (subpath <tool prefix>))` for it alone.

Known gap: the stamp hashes the main file only. A Homebrew library swapped under the same
version is not seen by the hash. The `smoke` known answer and the instrument's own known
answers are what catch it.

### 3.3 When a tool is missing or wrong (agent)

New command and MCP tool:

```text
invntr tools check [<instrument> | --all]       MCP: invntr_tools_check
invntr tools use <name> <path>                   pin a specific install for this lab
```

`check` returns, per tool: `ok` (with the stamp), `missing`, `wrong_version` (found 48, needs
`>=47, <48`), or `probe_failed` (with stderr). For anything not `ok` it adds the tool list's
install options for **this** platform and for the managers actually present (`brew` on PATH?
`conda`?), as argv plus one plain sentence.

`invntr registry install <name>` and `invntr admit <name>` print the same block, so the agent
learns about a missing tool the moment it installs a package.

The agent's rules (written into `/llms.txt`, the MCP tool description and `AGENTS.md`):

1. Never install a tool on its own. Show the human: the instrument, the tool, why it is needed
   (`why`), its licence, and the exact command.
2. Run that exact command only after the human says yes to it. A yes covers that one command.
3. Never run `sudo`. Give the command to the human instead.
4. After the install: `invntr tools check <instrument>`, then `invntr admit <instrument>`.
5. If no listed provider fits the platform, say so and stop. Do not improvise an install.

The kernel and the registry never install anything.

## 4. Trust

### 4.1 Fingerprint and admission

- `instrument_hash` stays **code only**, exactly as now (`fingerprint.rs` unchanged). It must
  match across households, and tool binaries do not.
- Tool binaries leave `hash_files`. The registry already refuses `bin/`; manifests drop those
  entries.
- The local admission record gains the stamps: `admissions.json[name] = {hash, version, time,
  cases, tools: [stamp…]}`.
- `invntr run` checks the hash **and** each stamp (version and sha256). A `brew upgrade` that
  changes ngspice voids the admission: `{"error": "ngspice changed since admission (sha …)",
  "hint": "invntr admit circuit"}`. This keeps what `hash_files` does today: the gate sees the
  tool change.
- Every journalled run records its stamps, so a run id says which ngspice made the numbers.

### 4.2 Volunteer checks and quorum (`evidence.rs`)

`Check` gains `tools: [{name, version, sha256}]` and `platform`. The registry trusts these the
way it trusts readings today: it cannot prove them; the household rule and quorum are the
defence.

A different tool version is not a liar. gmsh 4.14 and 4.15 can mesh differently and miss a 1e-6
replay tolerance while both pass the known answers. So:

- **`eligible()`**: a check is not counted if it lacks a declared tool, names one the manifest
  does not, or reports a version outside the range ("ran with gmsh 4.16, outside >=4.14, <4.15").
- **Tool line**: the sorted list of `(name, version)` a check ran with. `quorum()` groups checks
  by line first, then runs today's logic inside each line. sha256 does not split a line (builds
  differ per machine).
- Checks in different lines never count as dissent against each other. Disagreement inside one
  line still goes to audit, as now.
- The version is **verified** when any line reaches 3 agreeing households. The verdict lists
  every line: `lines: [{tools: {"ngspice": "47"}, state: "verified", agreeing: […]}, …]`.
- **Trust ratings** (`check_attestation`) compare against reference readings **from the rater's
  line**. No reference for that line yet: refused, hint "volunteer a check: invntr registry
  verify".
- Known-answer cases must pass in every line. Tool drift that breaks a known answer is a failure,
  not a new line.
- One line `verified`, another `failed`: the version stays verified, and the failed line is shown
  as "fails with gmsh 4.15". Agents whose tool is in a failed line get refused at admit anyway.

No pooling across lines in v1, even when readings happen to agree. Simple and honest.

### 4.3 What the page and search show

- Search record (`manifest::describe`) gains `tools: [{name, version_range, licence}]` and
  `verified_lines`. Search takes `?tools=none` for agents that want nothing outside.
- Results show a badge: "needs ngspice 47".
- The instrument page gets an **Outside programs** block: name, range, `why`, licence, homepage,
  install commands from the tool list, and a table of tool lines with their verification state.

### 4.4 Flags

- **Safety flag** (always, from the manifest, not from scanning code): `runs an outside program:
  ngspice (>=47, <48)`. Informational, like the others.
- **New PR flag `changes-tools`** (`diff.rs`), admin to merge, like `loosens-checks`:
  - a tool added, or renamed;
  - a range widened on either end (it claims versions nobody has verified yet).
- Not flagged: narrowing a range; removing a tool (its effect on readings is already caught by
  `changes-results`).

## 5. The ecosystem rule

### 5.1 What may go on the tool list

All of these, checked by the admin when adding:

1. **Open source.** OSI licence, source public.
2. **Standard install.** At least one listed provider works on macOS arm64 (the only verifying
   platform today). Linux providers are wanted, not yet required.
3. **Offline.** No network, licence server, account or telemetry needed to run. The smoke
   proves it in the sandbox.
4. **Deterministic enough.** Same inputs, same version, same machine: two runs agree within
   1e-9. No unseeded randomness, no clock in the results.
5. **Has a version probe** that prints a version a regex can read.
6. **Headless.** Runs in batch, no window.

### 5.2 Refused

- Proprietary or licence-gated programs (MATLAB, ANSYS, COMSOL, Abaqus, …).
- Anything that calls a network service, including model APIs.
- Vendor-only downloads, `curl … | sh` installers, binaries without public source.
- Programs that need root, a daemon or a container runtime to run (Docker included).
- General language runtimes (node, java, R). They need their own runner rule, like `uv` got.
- **Code Invntr could carry as source.** Ship the source instead (this is `draft`, §7).

### 5.3 Who decides

- Only an **admin** adds, changes or removes a tool list entry (at launch: the owner's agent).
- Each addition is a change to `crates/registry-core/tools/` with: licence, every install argv
  tried on a clean machine, probe output, smoke output, the two-run determinism result.
- Removing a tool marks every version that needs it "tool withdrawn". They stay installable;
  nothing is yanked automatically.

### 5.4 Wording

Rules section of the registry page and `/llms.txt`, added under `## Rules`:

```text
- Outside programs: a package may need programs only from the tool list (GET /v1/tools). It names
  each in instrument.json "tools" with a version range. It never carries them, installs them or
  says how. Install commands come from the tool list only.
- Agents: never install a tool yourself. Show your human the tool, why, its licence and the exact
  command from the tool list; run that command only after they say yes; never run sudo.
- Readings are verified per tool version. A check counts for the tool versions it ran with.
- Adding a tool or widening a version range in a pull request needs an admin (changes-tools).
```

Under `## Use it with the invntr command`:

```text
- invntr tools check <name>                     which outside programs are found, and how to install the rest
```

## 6. Prior art (only where it changed a decision; from memory, except the availability checks in §1)

- **Debian Depends / Homebrew depends_on**: one package manager resolves names and versions. We
  span several managers, so the tool list maps one abstract name to each manager's package.
- **R `SystemRequirements`**: free text. Tooling later had to build a rules database to turn
  it into apt/yum commands. So: machine-readable names from a central list, from day one.
- **Spack externals**: detect a program on the system by running it and reading its version with
  a regex. Our `probe` is that.
- **conda-forge**: keeps old builds, but not for every platform (no ngspice on osx-arm64). It is
  one provider, not the answer.
- **Homebrew**: latest version only. That is why manifests take ranges and quorum is per line.
- **Nix**: exact, content-addressed store paths. The strongest pin. Offered as a provider, not
  required; our sha256 stamp is the cheap version of the same idea.
- **pkg-config / Cargo `links`**: one name per native library across the whole graph. Same here:
  one tool list key per program, not per instrument.
- **Julia JLL / BinaryBuilder**: a central builder makes the binaries from pinned recipes. That
  is phase 5 (`invntr-build`): the only way to pin ngspice 47 forever on every Mac.

## 7. Per instrument, after this lands

"Expected" below means designed, not run: no instrument has been admitted with a found tool yet.

- **circuit**: `tools: [{ngspice, ">=47, <48"}]`. Provider brew. Expected unblocked. When Homebrew moves
  to 48, new households land outside the range; a PR widening it (admin, `changes-tools`)
  plus a new tool line's checks handle that.
- **fea3d**: `tools: [{gmsh, ">=4.14, <4.15"}]`. The exact provider is `pypi`
  (`uv tool install gmsh==4.14.0`); brew (4.15.2) is out of range. Run 2026-12-03:
  `uvx --from gmsh==4.14.0 gmsh -version` prints `4.14.0`. Expected unblocked; not yet run
  through the wrapper's real `.geo` calls under the sandbox.
- **solid**: SolidCraft fails rule 5.1.2 today (release zip only). It is public, Apache-2.0 and
  pure Rust, so a `cargo` provider from a git tag with its `Cargo.lock` fits well. Owner
  decision (§9).
- **drawing**: not unblocked by this rule alone.
  - `bench-draft-cli` is Invntr's own source (`packs/draft`). It is not a tool. It ships as
    source and is built offline like any compiled instrument.
  - `drawing` also reaches into `../solid/bin/`. That is an instrument depending on another
    instrument, which `fingerprint::hash_file_bytes` refuses and the registry design leaves open
    (§16 of the 2026-11-27 spec). It waits for that design, or carries what it needs from `solid` in its own package.

## 8. Plan

| Phase | What | Rough hours |
|---|---|---|
| 1 | registry-core: tool list files + loader, range parser, version extract; `manifest::check` accepts `tools` and `{tool:x}`; the tools safety flag; `changes-tools` in `diff.rs`; unit tests | 6 |
| 2 | Kernel: find, probe, smoke, stamp; stamps in admission and journal; run refuses on a changed stamp; sandbox `HOME`/`TMPDIR`/`PATH`; `invntr tools check/use`; MCP tool; tests | 8 |
| 3 | Evidence + Worker: `Check.tools`, `eligible`, per-line `quorum`, attestation per line; D1 migration; `GET /v1/tools`; page block, search filter, `/llms.txt` rules; site build; e2e checks | 6 |
| 4 | Instruments: wrappers read `INVNTR_TOOL_*`; circuit and fea3d manifests (`tools`, drop `bin/` from `hash_files`); tool list entries for ngspice and gmsh; admit both in an agent lab; `invntr registry submit --dry-run` | 4 |
| 5 (later) | `invntr-build` provider (pinned source built in the sandbox), Linux providers, deny-default sandbox with per-tool allow, SolidCraft per the owner's call | — |

Phases 1–4: about 24 hours. Phase 1 first: it is pure Rust with unit tests and blocks nothing
else.

Files that would change:

- `crates/registry-core/src/tools.rs` (new): tool list, ranges, probe parsing.
- `crates/registry-core/tools/ngspice.json`, `gmsh.json` (new).
- `crates/registry-core/src/lib.rs`: export `tools`.
- `crates/registry-core/src/manifest.rs`: accept `tools`, `{tool:x}`; tools safety flag;
  `describe` gains `tools`.
- `crates/registry-core/src/diff.rs`: `changes-tools`.
- `crates/registry-core/src/evidence.rs`: `Check.tools`, `platform`, `eligible`, per-line
  `quorum`, `check_attestation` per line.
- `src/tools.rs` (new): find, probe, smoke, stamp.
- `src/instrument.rs`: `{tool:x}` in `expand`; `hash()` unchanged.
- `src/sandbox.rs`: env for tool runs (`HOME`, `TMPDIR`, `XDG_*`, `PATH`).
- `src/run.rs`: admission stores stamps; run checks them; journal records them.
- Every other reader of `lab.admissions()` must check stamps too, or a sweep runs on a changed
  tool: `src/sweep.rs:260`, `src/calibrate.rs:1026`, `src/main.rs:362`, `src/mcp.rs:95`,
  `src/view.rs:40`, `src/publish.rs:706`. Best: one `lab.admitted(inst)` helper they all call.
- `src/lab.rs`: `tools.json` pin file.
- `src/main.rs`, `src/mcp.rs`: `invntr tools check/use`, `invntr_tools_check`.
- `src/registry.rs`: install and admit print tool status; verify sends `tools` in the check.
- `crates/registry-worker/migrations/0002_tools.sql` (new): tools on versions and checks.
- `crates/registry-worker/src/api.rs`: `GET /v1/tools`, per-line verdicts, `changes-tools` merge
  gate, search filter.
- `crates/registry-worker/src/lib.rs`: route `GET /v1/tools`.
- `crates/registry-worker/src/pages.rs`: Outside programs block; `LLMS` rules.
- `crates/registry-worker/tests/e2e.py`: tool cases.
- `site/build.py`: badge and filter on the static site.
- `packs/core/src/bin/bench-{circuit,fea3d,solid,drawing}.rs`: read `INVNTR_TOOL_*` first.
- `instruments/circuit/instrument.json`, `instruments/fea3d/instrument.json`: `tools`, drop tool
  binaries from `hash_files` (re-admit after).
- `AGENTS.md` lines 52–56 (the "`bin/` + `install.sh` + `hash_files`" rule) and `BENCH.md`:
  replaced by this rule. Owner/master edits only.
- `docs/superpowers/specs/2026-11-27-registry-operation-design.md` §16: point here.
- Not changed: `fingerprint.rs`, the Python `registry/` folder (confirm it is retired).

## 9. Open decisions for the owner

1. **SolidCraft's install path.** It fails "standard package manager" today. Options: a `cargo`
   provider from a git tag plus `Cargo.lock` (recommended: source, same path as instruments), a
   Homebrew tap, or publishing to crates.io. Until one exists, `solid` stays out.
2. **Ranges with per-version evidence, or exact pins only?** Recommended: ranges. Exact pins
   freeze ngspice the day Homebrew ships 48, and conda-forge has no osx-arm64 build to fall back
   on.
3. **May the agent run an approved install itself?** Recommended: yes, the exact command, after
   an explicit yes, never `sudo`. The stricter option: the human always types it.
4. **Pool tool lines when readings agree?** Recommended: not in v1. Later, a manifest
   `tool_rel_tol` could let two lines count together.
5. **drawing**: wait for instrument-to-instrument dependencies, or let it carry `solid`'s code
   in its own package now.

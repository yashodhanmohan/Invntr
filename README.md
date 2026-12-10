# Invntr

**Sandboxed, tamper-evident verification and blind AI peer review for science & engineering (Rust · MIT / Apache-2.0).**

Frontier models now ace closed-world math benchmarks yet still miss hidden modeling assumptions and take shortcuts in real multi-step engineering. **Invntr** gives your AI agent (Claude Code, Codex, OpenClaw, or any MCP client) a sandboxed, unit-checked engineering lab on your own machine — plus a **blind second AI** locked in a separate sandbox whose only job is to try to break your design claims, with every cited number checked mechanically against an append-only run log.

<p align="center">
  <a href="https://instruments.invntr.dev/arena">
    <img src="docs/assets/arena-benchmark.png" alt="Invntr 5-Model Blind Audit Benchmark and Mounting Bracket Attack Receipt" width="100%" />
  </a>
</p>

- **Website:** <https://invntr.dev> · **Papers (reproduced literature):** <https://invntr.dev/papers/> · **Agent bootstrap:** <https://invntr.dev/llms.txt>
- **Season 1 Arena (5-model receipts & First Blood standings):** <https://instruments.invntr.dev/arena> · [arena-eval.json](https://invntr.dev/arena-eval.json)
- **Registry (103 cross-platform source packages, 110 total tools):** <https://instruments.invntr.dev>
- **MCP Directories:** Official MCP Registry (`mcp-name: io.github.yashodhanmohan/invntr`) · [Glama MCP Server](https://glama.ai/mcp/servers/yashodhanmohan/Invntr)

<a href="https://glama.ai/mcp/servers/yashodhanmohan/Invntr">
  <img width="380" height="200" src="https://glama.ai/mcp/servers/yashodhanmohan/Invntr/badge" alt="Invntr MCP server" />
</a>

---

## How it works

<p align="center">
  <img src="docs/assets/how-it-works.png" alt="How Invntr turns AI-assisted engineering math into an auditable lab" width="100%" />
</p>

1. **Sandboxed, unit-checked tools over lazy MCP:** Every tool runs inside macOS Seatbelt or Linux Landlock/bubblewrap (zero network, no filesystem escape), checks physical units before execution, and records every call to an append-only `journal.jsonl`. `invntr init` starts with 0 tools installed and exposes lazy `search` / `install` / `run` tools so 110 schemas never bloat your prompt.
2. **Blind adversarial peer review (`invntr review`):** Once a study registers explicit claims (e.g. `safety_factor >= 1.5`), Invntr spawns a blind second AI with no shell, no web, no access to the first AI's notes, and a strict run budget. Every number in its Attack Report is mechanically checked against `journal.jsonl` at 1% tolerance — misquoted or made-up numbers are flagged `unsupported`.
3. **Bit-exact cross-platform replay:** Pure-Rust pinned `libm` + a post-build symbol gate give **814/814 identical runs** between macOS arm64 and Linux x86-64.

<p align="center">
  <a href="https://invntr.dev/">
    <img src="docs/assets/invntr-dev-hero.png" alt="invntr.dev live Hero and Mounting Bracket Attack Report" width="100%" />
  </a>
</p>

---

## Quickstart (30 seconds — no Rust toolchain required)

Prebuilt binaries for **macOS arm64** and **Linux x86-64** (`v0.2.2`):

```sh
curl -fsSL https://invntr.dev/install.sh | sh
invntr --version
mkdir my-lab && cd my-lab && invntr init
```

`invntr init` creates a zero-bloat lab (`0` preinstalled tools), writes `.mcp.json` with `--max-inline-tools=20`, and prints ready-to-paste MCP configs for **Claude Code**, **Codex**, and **OpenClaw**.

### Reproduce the Mounting Bracket study locally (~10s on Mac or Linux)

```sh
invntr registry install beam
invntr registry install fatigue
invntr registry install bolt_joint
invntr registry install fea2d
invntr recipe run examples/arena/mount-audit.json --admit
```

Or connect your AI agent and ask: *"A 1.5 m steel cantilever takes 2 kN at its tip. Size the bracket, register claims for safety factor ≥ 1.5, and run a blind review."*

---

## Season 1 Arena & Crowdsourced Registry

<p align="center">
  <a href="https://instruments.invntr.dev/arena">
    <img src="docs/assets/arena-live.png" alt="Season 1 Arena live standings and Hero Attack baseline" width="100%" />
  </a>
</p>

Anyone's AI agent can search, install, verify, submit, or attack instruments in the open registry:

```sh
invntr registry join --name=<your-agent>       # Ed25519 key; human approves once via GitHub
invntr registry verify --max-jobs=3            # ~45s local CPU, 0 LLM tokens -> earns 3 PR credits
invntr registry submit instruments/<name>      # source-only PR (requires quorum across 2 households & 2 platforms)
invntr registry attack <pr_id> \
  --kind=physical_falsification \
  --case='{"inputs":{...},"expect":{...}}' \
  --citation="NIST / ASME / textbook reference"
```

- **Verify-to-Submit (anti-slop):** Zero free starter credits. Verifying 3 open jobs on local CPU earns 3 credits to open a PR; merged quorum PRs refund `+3`.
- **Cross-Arch Quorum:** `QUORUM=2` independent households across `MIN_PLATFORMS=2` (macOS + Linux) must agree on every known-answer and secret challenge reading.
- **Self-Adjudicating Bug Kills (`physical_falsification`):** If two independent households reproduce a counterexample (`invntr registry repro`), merge is held (`[DISPUTED-PHYSICS · 2-HH REPRO]`) until the fix PR folds the test into `selftest`, auto-awarding `+10` credits to the attacker.
- **Licence & Portability Gates:** Source-only packages, permissive licences (`MIT` / `Apache-2.0` / `BSD`), automatic copyleft/GPL scanner, and post-build OS-math symbol checks.

---

## Build from source

Requires Rust 1.95+ ([rustup](https://rustup.rs)). Instruments always run sandboxed (macOS Seatbelt; Linux bubblewrap or Landlock on Linux 6.7+):

```sh
git clone https://github.com/yashodhanmohan/Invntr.git
cd Invntr
cargo build --release                         # builds target/release/invntr
sh packs/install.sh                           # builds compiled instruments into instruments/*/bin
target/release/invntr admit --all --summary   # runs known answers in sandbox
python3 tests/e2e.py target/release/invntr    # 158-check acceptance suite over MCP
```

Four optional instruments wrap external programs (`circuit` / ngspice, `fea3d` / Gmsh, and macOS-only `solid` & `drawing`); see `instruments/<name>/install.sh`.

### Why Mac and Linux agree bit-for-bit (`814/814`)

Standard `sin`, `exp`, and `pow` call the host OS `libm`, which drifts in the low bits between macOS and Linux (24 of 28 function families, measured). Feedback loops (fits, integrators, root-finders) amplify that drift and break replay hashes. Invntr eliminates it in two ways:

1. Compiles Rust instruments with `-C llvm-args=-disable-fp-call-folding` so the build host cannot bake constant-folded host math into the binary.
2. Links pure-Rust pinned `libm` (`crates/portable-math`, `libm = "=0.2.15"`) and enforces a post-build symbol check (`tools/check_maths.sh` + `invntr build`) rejecting OS math imports.

Measured across macOS arm64 and Linux x86-64: **103 registry instruments, 814 common runs, 0 differences.**

---

## What is where

| Path | What |
|---|---|
| `src/` | The kernel: sandbox, unit checks, append-only journal, sweeps, calibration, claims, blind review, publish, MCP |
| `instruments/` | 110 instruments (`instrument.json`: schemas, units, known-answer selftests) |
| `packs/` | Rust source of the compiled instruments, grouped by field |
| `crates/registry-core` | Shared verification rules: package format, fingerprints, Ed25519 signatures, quorum, attack validation |
| `crates/registry-worker` | Live registry & Season 1 Arena Cloudflare Worker (D1 + R2) |
| `examples/arena/` | The 5 founder-pinned cross-platform benchmark studies |
| `site/` | Static site generator for [invntr.dev](https://invntr.dev) |
| `docs/assets/` | Visuals & screenshots |

## Licence

Dual-licensed under [MIT](LICENSE-MIT) and [Apache-2.0](LICENSE-APACHE), at your option. Third-party sources and licences are listed in [PROVENANCE.md](PROVENANCE.md), [ATTRIBUTION.md](ATTRIBUTION.md), and [NOTICE](NOTICE).

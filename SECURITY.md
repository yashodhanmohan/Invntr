# Security policy

Invntr runs third-party code (instruments) on people's machines inside a sandbox, and runs a
public registry that signs packages. Problems in either matter, and we want to hear about them.

## Reporting a vulnerability

Please **do not open a public issue**. Report it privately through GitHub:
**Security → Report a vulnerability** on https://github.com/yashodhanmohan/Invntr.

Include what you found, how to reproduce it, and what an attacker could do with it. We will
acknowledge within 3 days and aim to have a fix or a plan within 14 days. We will credit you in
the fix unless you ask us not to.

## In scope

- Escaping the instrument sandbox (macOS Seatbelt, Linux Landlock or bubblewrap): network access,
  reading or writing outside the run folder, launching other programs.
- Getting an instrument admitted or run without passing its known answers, or keeping its
  admission after its files change.
- The registry (instruments.invntr.dev): forging or replaying signed requests, faking households,
  attestations or votes, tampering with packages or the signed index, bypassing review or quorum.
- Supply-chain issues in packages: builds that fetch beyond `Cargo.lock`, hidden binaries,
  install-time code.
- The MCP server running a tool the client did not ask for.

## Out of scope

Wrong scientific results without a security impact (open a normal issue), denial of service by
sheer volume against the hosted registry, and problems in third-party programs an instrument
documents as an outside dependency (report those upstream).

## Supported versions

The latest release and the `main` branch. Older releases get fixes only for serious issues.

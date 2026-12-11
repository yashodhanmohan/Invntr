# invntr-mcp

One-line `npx` launcher for **[Invntr](https://invntr.dev)** — the sandboxed, tamper-evident scientific & engineering verification lab over MCP (110 compiled Rust tools, macOS Seatbelt / Linux Landlock isolation, unit-checked chaining, blind adversarial peer review, and lazy `--max-inline-tools=20` schema loading).

## Quickstart (Zero Setup)

Add to Claude Code, Cursor, Codex, OpenClaw, or any MCP client:

```json
{
  "mcpServers": {
    "invntr": {
      "command": "npx",
      "args": ["-y", "invntr-mcp"]
    }
  }
}
```

On first launch, `invntr-mcp` downloads the prebuilt `invntr` binary (`v0.2.3`) for macOS arm64 or Linux x86-64 from [GitHub Releases](https://github.com/yashodhanmohan/Invntr/releases/tag/v0.2.3), verifies its pinned SHA-256 checksum, caches it locally, initializes a zero-bloat lab if none is present, and serves MCP over stdio (`invntr mcp --max-inline-tools=20`).

## Links

- Website & docs: https://invntr.dev
- Agent bootstrap spec: https://invntr.dev/llms.txt
- Instrument Registry & Season 1 Arena: https://instruments.invntr.dev/arena
- Source code (`MIT OR Apache-2.0`): https://github.com/yashodhanmohan/Invntr
- Official MCP Registry: `mcp-name: io.github.yashodhanmohan/invntr`

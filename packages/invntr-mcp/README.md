# invntr-mcp

`invntr-mcp` launches **[Invntr](https://invntr.dev)** over MCP in one `npx` command. It runs sandboxed instruments under macOS Seatbelt or Linux Landlock with unit-checked chaining, adversarial review, and lazy `--max-inline-tools=20` loading.

## Quickstart (Zero Setup)

Add this entry to Claude Code, Cursor, Codex, OpenClaw, or another MCP client:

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

On first launch, `invntr-mcp` downloads the prebuilt `invntr` `v0.2.4` binary for macOS arm64 or Linux x86-64 from [GitHub Releases](https://github.com/yashodhanmohan/Invntr/releases/tag/v0.2.4). It checks the pinned SHA-256 hash and caches the binary locally. Next, it initializes a zero-bloat lab if missing and starts `invntr mcp --max-inline-tools=20`.

## Links

- Website & docs: https://invntr.dev
- Agent bootstrap spec: https://invntr.dev/llms.txt
- Instrument Registry & Season 1 Arena: https://instruments.invntr.dev/arena
- Source code (`MIT OR Apache-2.0`): https://github.com/yashodhanmohan/Invntr
- Official MCP Registry: `mcp-name: io.github.yashodhanmohan/invntr`

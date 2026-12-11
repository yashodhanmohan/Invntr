// What the official MCP TypeScript SDK does when notifications/tools/list_changed arrives.
//
//   node observe.mjs                                   # against interop/mock_server.py
//   node observe.mjs --hooks "python3 ../../invntr_hooks.py /path/to/invntr" -- \
//       python3 ../../invntr_hooks.py /path/to/invntr serve
//
// It uses the SDK's Client over stdio, as an application would, in three ways:
//   default   new Client() with no list-changed option and no handler: what the SDK does alone
//   handler   the application registers a handler for notifications/tools/list_changed
//   option    new Client(..., { listChanged: { tools: { onChanged } } }): the SDK's own opt-in
//             refresh (autoRefresh and debounceMs left at their defaults)
// The out-of-band events (reset, admit, lists) are the hooks of interop/SPEC.md. "lists" is
// counted by the server, so it shows every tools/list request the SDK sent on its own.
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { ToolListChangedNotificationSchema } from "@modelcontextprotocol/sdk/types.js";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const sdkVersion = JSON.parse(readFileSync(join(here, "node_modules/@modelcontextprotocol/sdk/package.json"))).version;
const argv = process.argv.slice(2);
let wait = 1000, hooks = null, server = null;
for (let i = 0; i < argv.length; i++) {
  if (argv[i] === "--hooks") hooks = argv[++i].split(" ").filter(Boolean);
  else if (argv[i] === "--wait") wait = Number(argv[++i]) * 1000;
  else if (argv[i] === "--") { server = argv.slice(i + 1); break; }
}
server = server && server.length ? server : ["python3", join(here, "..", "..", "mock_server.py")];
hooks = hooks || server;

const hook = (name, env) => execFileSync(hooks[0], [...hooks.slice(1), name], { env, encoding: "utf8" }).trim();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const reading = (r) => {
  const t = r.content.filter((c) => c.type === "text").map((c) => c.text).join(" ");
  if (r.isError) return `refused: ${t.slice(0, 120)}`;
  try { return `y = ${JSON.parse(t).values.y}`; } catch { return t.slice(0, 120); }
};

async function observe(mode) {
  const state = mkdtempSync(join(tmpdir(), "invntr-interop-tssdk-"));
  const env = { ...process.env, INTEROP_STATE: state };
  hook("reset", env);
  const lists = () => Number(hook("lists", env));
  const seen = [];
  const o = { sdk: "@modelcontextprotocol/sdk (TypeScript)", version: sdkVersion, node: process.version, mode };
  const options = mode === "option"
    ? { listChanged: { tools: { onChanged: (err, tools) => seen.push({ err: err && String(err), tools: tools && tools.map((t) => t.name) }) } } }
    : {};
  const client = new Client({ name: "invntr-interop-ts", version: "1" }, options);
  const transport = new StdioClientTransport({ command: server[0], args: server.slice(1), env });
  transport.setProtocolVersion = (v) => { o.protocol_version = v; }; // the Client calls this with the agreed version
  if (mode === "handler") client.setNotificationHandler(ToolListChangedNotificationSchema, (n) => { seen.push(n.method); });
  await client.connect(transport);

  o.first_list = (await client.listTools()).tools.map((t) => t.name);
  o.server_lists_after_first_listTools = lists();
  hook("admit", env);
  o.remembered_run_k02_after_admission = reading(await client.callTool({ name: "run_k02", arguments: { x: 3 } }));
  await sleep(wait);
  o.reached_application = mode === "default" ? "nothing registered" : seen;
  o.server_lists_after_notification = lists();
  o.unlisted_run_k04_without_refresh = reading(await client.callTool({ name: "run_k04", arguments: { x: 3 } }));
  o.server_lists_after_run_k04_call = lists();
  o.remembered_run_k01 = reading(await client.callTool({ name: "run_k01", arguments: { x: 3 } }));
  o.server_lists_at_end = lists();
  await client.close();
  rmSync(state, { recursive: true, force: true });
  return o;
}

for (const mode of ["default", "handler", "option"]) console.log(JSON.stringify(await observe(mode), null, 1));

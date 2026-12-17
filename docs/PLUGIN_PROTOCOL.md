# sigmAI Plugin Protocol (v1)

This document is written for **both humans and AI agents**. If you are an AI asked to extend
sigmAI, follow it exactly, then call the `sigmai_plugins_reload` tool to load your plugin and check
its status.

## TL;DR — creating a plugin

1. Call `sigmai_plugins_list` to get `pluginsDir`.
2. Create `<pluginsDir>/<plugin-id>/plugin.toml` and your code (any language).
3. Your program reads **newline-delimited JSON-RPC 2.0** from **stdin**, writes responses to
   **stdout** (one JSON object per line), and logs to **stderr**.
4. Respond to `initialize` with your tools; respond to `tools/call` with `{ "text": "..." }`.
5. Call `sigmai_plugins_reload` (optionally with `{ "id": "<plugin-id>" }`). Fix any `error` it reports.

File changes are also hot-reloaded automatically (debounced ~0.6s).

A complete, dependency-free reference lives at `plugins/hello-tool/` in the repository (and is
installed to `<pluginsDir>/hello-tool` on first run).

## Folder layout

```
<pluginsDir>/
  my-plugin/
    plugin.toml      # required
    main.py          # whatever your command runs
```

Ignored for hot-reload purposes: `.git`, `node_modules`, `target`, `__pycache__`, `.venv`, `data`.
**Do not write runtime files into the plugin folder** (it triggers reloads) — use the `dataDir`
given in `initialize` (also in env `SIGMAI_PLUGIN_DATA_DIR`).

## `plugin.toml`

```toml
id = "my-plugin"            # required, [A-Za-z0-9_-], unique
name = "My Plugin"          # required, display name
version = "0.1.0"
description = "What it does"
kind = "process"            # "process" (this protocol, default) or "mcp" (standard MCP server)
command = "python3"         # executable on PATH, or a relative path like "./run.sh"
args = ["main.py"]          # run with the plugin folder as the working directory

[env]                       # optional extra environment variables
MY_SETTING = "value"
```

### `kind = "mcp"`

The command must be a standard [MCP](https://modelcontextprotocol.io) stdio server. sigmAI hands it
to the AI provider (GitHub Copilot), which launches and manages it. Status shows `configured`;
changes apply from the next message.

The rest of this document covers `kind = "process"`.

## Transport

* UTF-8, one JSON object per line, `\n` terminated, on stdin/stdout. Flush after every line.
* Standard JSON-RPC 2.0: requests have `id`, notifications don't.
* Anything on stdout that isn't JSON is treated as a log line. Prefer stderr or the `log` notification.
* Environment: `SIGMAI_PLUGIN_ID`, `SIGMAI_PLUGIN_DATA_DIR`. Working directory: the plugin folder.

## Host → plugin

### `initialize` (request, 15s timeout)

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
  "protocolVersion":1,
  "host":{"name":"sigmAI","version":"0.1.0"},
  "pluginId":"my-plugin",
  "pluginDir":"/path/to/plugins/my-plugin",
  "dataDir":"/path/to/plugin-data/my-plugin"}}
```

Result:

```json
{
  "tools": [
    {
      "name": "word_count",
      "description": "Count words in text. Describe clearly — the AI reads this to decide when to call it.",
      "inputSchema": {
        "type": "object",
        "properties": { "text": { "type": "string", "description": "Text to count" } },
        "required": ["text"]
      }
    }
  ],
  "hooks": ["onUserMessage", "onAssistantResponse"],
  "promptFragment": "Optional text appended to the AI's system prompt."
}
```

All fields are optional. Tool names are exposed to the AI as `<plugin_id>__<tool_name>`
(non-alphanumerics → `_`), e.g. `my_plugin__word_count`. `inputSchema` is JSON Schema.

### `tools/call` (request, 120s timeout)

```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
  "name":"word_count",
  "arguments":{"text":"hello world"},
  "context":{"conversationId":"…","toolCallId":"…"}}}
```

Result — any of:

```json
{"text":"2"}
{"text":"something went wrong","isError":true}
{"content":[{"type":"text","text":"MCP-style is accepted too"}]}
"a bare string"
```

Returning a JSON-RPC `error` also works; the AI sees it as a failed tool call.

### `hooks/onUserMessage` (request, 5s timeout) — only if listed in `hooks`

Params: `{"conversationId":"…","text":"the user's message"}`.
Result: `{"context":"extra text attached to the prompt"}` or `{}`.

### `hooks/onAssistantResponse` (notification) — only if listed in `hooks`

Params: `{"conversationId":"…","chat":"brief reply","panel":"full markdown or null"}`. No response.

### `shutdown` (request, 2s timeout)

Respond `{}` and exit. The process is killed if it doesn't exit promptly.

## Plugin → host (notifications)

| method | params | effect |
|---|---|---|
| `log` | `{"level":"info","message":"…"}` | shown in Settings → Plugins |
| `tools/changed` | `{"tools":[…same shape as initialize…]}` | replaces this plugin's tools live |
| `prompt/changed` | `{"promptFragment":"…" \| null}` | updates the system-prompt fragment (next message) |

Requests from plugin to host are reserved for future host APIs and currently answered with
error `-32601`.

## Lifecycle & errors

* Plugins start when the app starts, when files change, on `sigmai_plugins_reload`, or when enabled
  in Settings. Disabled plugins aren't launched.
* If the process exits, status becomes `error` with the exit code and the last stderr lines; its
  tools are removed. Fix and reload.
* Tool calls are subject to the user's permission prompt.

## Minimal Python skeleton

```python
import json, sys

def send(m): sys.stdout.write(json.dumps(m) + "\n"); sys.stdout.flush()

for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg: continue
    m, p = msg["method"], msg.get("params") or {}
    if m == "initialize":
        result = {"tools": [{"name": "echo", "description": "Echo text back",
                  "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}]}
    elif m == "tools/call":
        result = {"text": p["arguments"].get("text", "")}
    elif m == "shutdown":
        send({"jsonrpc": "2.0", "id": msg["id"], "result": {}}); break
    else:
        send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": m}}); continue
    send({"jsonrpc": "2.0", "id": msg["id"], "result": result})
```

## Minimal Node.js skeleton

```js
const rl = require("readline").createInterface({ input: process.stdin });
const send = (m) => process.stdout.write(JSON.stringify(m) + "\n");
rl.on("line", (line) => {
  const msg = JSON.parse(line);
  if (msg.id === undefined) return;
  const reply = (result) => send({ jsonrpc: "2.0", id: msg.id, result });
  switch (msg.method) {
    case "initialize":
      return reply({ tools: [{ name: "echo", description: "Echo text back",
        inputSchema: { type: "object", properties: { text: { type: "string" } } } }] });
    case "tools/call":
      return reply({ text: msg.params.arguments.text ?? "" });
    case "shutdown":
      reply({}); return process.exit(0);
    default:
      send({ jsonrpc: "2.0", id: msg.id, error: { code: -32601, message: msg.method } });
  }
});
```

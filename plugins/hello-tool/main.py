#!/usr/bin/env python3
"""Reference sigmAI plugin (no dependencies).

Protocol: newline-delimited JSON-RPC 2.0 over stdin/stdout. Log to stderr — never print
anything else to stdout. Spec: docs/PLUGIN_PROTOCOL.md
"""
import datetime
import json
import os
import sys

TOOLS = [
    {
        "name": "greet",
        "description": "Greet someone by name. Useful for checking that plugins work.",
        "inputSchema": {
            "type": "object",
            "properties": {"name": {"type": "string", "description": "Who to greet"}},
            "required": ["name"],
        },
    },
    {
        "name": "now",
        "description": "Return the user's current local date and time.",
        "inputSchema": {"type": "object", "properties": {}},
    },
]


def call_tool(name, args):
    if name == "greet":
        return {"text": f"Hello, {args.get('name', 'stranger')}! (from the hello-tool plugin)"}
    if name == "now":
        return {"text": datetime.datetime.now().astimezone().isoformat(timespec="seconds")}
    return {"text": f"unknown tool: {name}", "isError": True}


def handle(method, params):
    if method == "initialize":
        log(f"initialized; data dir = {params.get('dataDir')}")
        return {
            "name": "Hello Tool",
            "tools": TOOLS,
            "hooks": [],  # e.g. ["onUserMessage", "onAssistantResponse"]
            # "promptFragment": "Extra system-prompt text contributed by this plugin.",
        }
    if method == "tools/call":
        return call_tool(params["name"], params.get("arguments") or {})
    if method == "shutdown":
        return {}
    raise LookupError(f"method not found: {method}")


def log(message, level="info"):
    send({"jsonrpc": "2.0", "method": "log", "params": {"level": level, "message": message}})


def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        msg = json.loads(line)
        if "id" not in msg:  # notification from host (e.g. hooks/onAssistantResponse)
            continue
        try:
            send({"jsonrpc": "2.0", "id": msg["id"], "result": handle(msg["method"], msg.get("params") or {})})
        except LookupError as e:
            send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": str(e)}})
        except Exception as e:  # noqa: BLE001
            send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32000, "message": repr(e)}})
        if msg.get("method") == "shutdown":
            break


if __name__ == "__main__":
    main()

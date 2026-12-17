# Architecture

sigmAI is built as a small core with everything else plugged in around it. Dependencies point inward:

```
            ┌───────────────────── app/src-tauri (composition + IPC) ─────────────────────┐
            │                                                                             │
  sigmai-provider-copilot     sigmai-plugins            sigmai-store          React UI (app/src)
            │                       │                        │                      ▲
            └──────────────► sigmai-core ◄───────────────────┘                      │
                    (traits, ExtensionRegistry, Engine, ResponseSplitter)            │
                                     │  AppEvent stream  ─────────────────────────────┘
```

`sigmai-core` has no dependency on Tauri, Copilot or SQLite. Everything is unit-testable with fakes.

## Core concepts (`crates/sigmai-core`)

| Concept | File | Purpose |
|---|---|---|
| `AiProvider` / `ProviderSession` | `provider.rs` | An AI backend. Maps native streaming events to `ProviderEvent`s. |
| `Tool` / `ToolSpec` | `tools.rs` | A provider-agnostic callable tool (JSON Schema params). |
| `McpServerSpec` | `tools.rs` | A stdio MCP server that MCP-capable providers attach to sessions. |
| `Hook` | `hooks.rs` | Lifecycle hooks (`on_user_message` can add context; `on_assistant_response` observes). |
| `PermissionBroker` | `permissions.rs` | Decides whether the agent may act. The app asks the user. |
| `ExtensionRegistry` | `registry.rs` | Runtime registry of providers, tools, hooks, prompt fragments and MCP servers, keyed by **source** so an extension can be unloaded cleanly. Broadcasts `RegistryChange`. |
| `Engine` | `engine.rs` | Runs a turn: hooks → provider session (create/resume) → splitter → `AppEvent`s. Pushes tool changes into live sessions, and recycles idle sessions when prompt fragments or MCP config change. |
| `ResponseSplitter` | `splitter.rs` | Streaming state machine that splits chat text from panel content at `<<<PANEL title="…">>>`, including markers split across chunks. |
| `AppEvent` | `events.rs` | The single event stream the UI renders (and persistence observes). |

### A turn, end to end

1. UI → `send_message` command → `Engine::send_message` (returns the assistant message id immediately).
2. Hooks may append `<context>` to the prompt.
3. The engine reuses or resumes the conversation's provider session (keyed by provider, workspaces and
   model). The system prompt comes from `prompt.rs`: the split protocol, the workspaces, extension
   prompt fragments and the user's instructions.
4. Provider events stream in. Each assistant message (an agent turn can contain several) gets its own
   splitter. Chat parts go into one chat bubble, and panel parts go into one panel doc.
5. `ChatDelta` / `PanelOpen` / `PanelDelta` / `ToolActivity` / `TurnCompleted` events go to the
   webview. `AppSink` persists completed turns and session ids to SQLite.

## Extension points

| Want to add… | Do this |
|---|---|
| A tool, hook or prompt fragment | Write a plugin. See [PLUGIN_PROTOCOL.md](./PLUGIN_PROTOCOL.md). No rebuild needed. |
| An existing MCP server | Write a plugin with `kind = "mcp"`. |
| A new AI provider (OpenAI-compatible, Ollama, …) | New crate implementing `AiProvider`, registered in `app/src-tauri/src/lib.rs`. Store its API key with `sigmai_store::SecretStore` (OS keychain). The UI lists all registered providers. |
| A different response format | Change `PromptConfig` / `splitter.rs`. The marker is configurable. |
| A new plugin runtime (e.g. WASM) | Add a runtime next to `RpcProcess` in `sigmai-plugins`, selected by the manifest `kind`. It registers into the same `ExtensionRegistry`. |

## Self-extension

The plugin host registers two built-in tools:

- `sigmai_plugins_list` returns the plugins directory, the protocol doc path and every plugin's status
  (including errors and recent logs).
- `sigmai_plugins_reload` reloads one or all plugins and returns the status.

Together with the agent's own file tools, this lets the AI write a plugin into the plugins folder,
reload it, read any errors, fix them, and then call its new tools in the same conversation. The
file watcher also hot-reloads on any change.

## Security model (prototype)

- No credentials in the repo or config files. Copilot credentials are handled by the Copilot runtime
  (OS keychain), and other secrets go in `SecretStore` (OS keychain).
- Agent actions (shell, writes, URLs, MCP and plugin tools) go through `PermissionBroker`, which shows
  an in-app approve/deny dialog. "Always allow" lasts until restart, and auto-approve is an opt-in
  setting.
- Plugins are trusted local processes with your user's permissions. Only install plugins you trust.
  WASM sandboxing is a planned runtime.

## Roadmap ideas

In-app device-flow login · more providers · plugin-contributed UI panels (`ui/*` host methods are
reserved) · WASM plugins · per-workspace plugin sets · search over history.

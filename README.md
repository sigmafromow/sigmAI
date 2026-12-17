# sigmAI

A local, standalone desktop app for working with AI — built in Rust (Tauri 2) with a React UI.

**The idea:** the chat pane is for conversation. The AI answers there *briefly*, and the full response —
code, analysis, tables — streams into a side panel that slides open next to it. Everything else is a
plug-in: AI providers, tools, hooks, even the AI writing its own extensions.

```
┌────────────┬──────────────────────────┬──────────────────────────────┐
│ chats      │ you: what's causing this │ 📄 Race in worker queue  ×   │
│            │      bug?                │                              │
│            │ σ: It's a race — the     │ ## What happens              │
│            │    worker reads len()    │ 1. Thread A checks len() …   │
│            │    before locking.       │ ## Fix                       │
│            │    ▸ 3 tool calls        │ ```rust                      │
│            │    📄 Race in worker → │ let item = q.lock()…         │
└────────────┴──────────────────────────┴──────────────────────────────┘
```

## Features (prototype)

- **Chat + side panel**: the AI starts with a short chat reply, then a `<<<PANEL>>>` marker, then the full
  markdown, which is split live while it streams. You get one tab per response, and clicking a chat
  bubble reopens its tab. The panel is resizable and has syntax highlighting, tables and copy buttons.
- **GitHub Copilot** through the official [`copilot-sdk`](https://crates.io/crates/copilot-sdk). It uses
  your existing Copilot CLI login, or you can paste a token in Settings. There are no keys in the repo.
- **Workspaces**: point each conversation at one or more folders or repos. The first one is the agent's
  working directory.
- **Permissions**: you approve or deny each shell command, file write or tool call in the app, with
  per-kind "always allow" and an optional auto-approve setting.
- **Plugins**: out-of-process, any language, JSON-RPC over stdio, hot-reloaded. Standard MCP servers
  also work as plugins. The AI can write plugins itself using the built-in `sigmai_plugins_list` and
  `sigmai_plugins_reload` tools.
- **Local history**: conversations, messages and panel docs are stored in SQLite, and provider
  sessions resume after a restart.

## Getting started

Requirements: macOS (Windows/Linux should work but are untested), [Rust](https://rustup.rs) ≥ 1.94,
Node ≥ 20, Xcode Command Line Tools, and Python 3 for the example plugin.

```sh
cd app
npm install
npm run tauri dev        # run the app (hot reloads UI, rebuilds Rust on change)
npm run tauri build      # build a release .app / .dmg
```

Sign in to Copilot in either of two ways: run `copilot login` once in a terminal, or open
**Settings → Connections** and paste a GitHub token that has Copilot access. Either way, credentials
live in your OS keychain.

> **macOS keychain prompts:** the Copilot runtime keeps its credentials in the login keychain. Every
> newly built, unsigned dev binary asks for keychain access, and that includes test binaries. Click
> **Always Allow** for the app. Automated tests never start Copilot unless you explicitly run the
> ignored live tests.

UI-only development: `cd app && npm run dev` and open http://localhost:5173 in a browser. Outside
Tauri the app uses a mock backend (`app/src/dev/mockBackend.ts`) with fake streamed responses.

## Layout

```
crates/
  sigmai-core/              traits, events, registry, engine, streaming splitter (no app deps)
  sigmai-provider-copilot/  AiProvider for GitHub Copilot (copilot-sdk)
  sigmai-plugins/           plugin host: discovery, JSON-RPC stdio, hot reload, MCP
  sigmai-store/             SQLite persistence + OS keychain secrets
app/
  src-tauri/                thin Tauri shell: wiring, commands, events
  src/                      React UI (chat, side panel, settings, permission dialog)
plugins/hello-tool/         reference plugin (loaded automatically in dev builds)
docs/
  ARCHITECTURE.md           how the pieces fit, how to extend
  PLUGIN_PROTOCOL.md        plugin spec (written for humans *and* AIs)
```

## Tests

```sh
cargo test --workspace                     # offline: splitter, engine, store, plugin host, command wiring
cd app && npm run build && npm run lint    # typecheck + bundle + lint

# Live tests talk to Copilot (and trigger keychain prompts for new binaries), so they are opt-in:
cargo test -p sigmai-app --test e2e -- --ignored --nocapture
cargo run -p sigmai-provider-copilot --example smoke -- "your prompt"
```

## Data locations (macOS)

`~/Library/Application Support/dev.sigmai.app/`, containing `sigmai.db`, `plugins/`, `plugin-data/` and
`PLUGIN_PROTOCOL.md`. Set `SIGMAI_DATA_DIR` to run an isolated profile.

## License

MIT

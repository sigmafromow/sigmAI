//! Out-of-process plugin host.
//!
//! A plugin is a folder containing `plugin.toml` plus any code. `kind = "process"` plugins speak
//! the sigmAI JSON-RPC protocol over stdio (docs/PLUGIN_PROTOCOL.md) and can contribute tools,
//! hooks and system-prompt fragments. `kind = "mcp"` plugins are standard MCP servers handed to
//! the AI provider. Plugins are hot-reloaded when their files change.

mod adapters;
mod builtin;
mod host;
pub mod manifest;
mod rpc;

pub use host::{PROTOCOL_VERSION, PluginHost, PluginHostConfig, PluginInfo, PluginStatus};
pub use manifest::{Manifest, PluginKind};

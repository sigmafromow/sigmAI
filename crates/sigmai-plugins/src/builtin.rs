//! Built-in tools that let the AI inspect and hot-reload plugins — the hook for self-extension:
//! the AI writes a plugin into the plugins folder with its file tools, then reloads.

use std::sync::{Arc, Weak};

use async_trait::async_trait;
use serde_json::{Value, json};
use sigmai_core::{Tool, ToolContext, ToolOutput, ToolSpec};

use crate::host::PluginHost;

pub const SOURCE: &str = "sigmai";

pub fn tools(host: Weak<PluginHost>) -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(ListPlugins { host: host.clone() }),
        Arc::new(ReloadPlugins { host }),
    ]
}

async fn snapshot(host: &PluginHost) -> Value {
    let plugins: Vec<Value> = host
        .list()
        .await
        .into_iter()
        .map(|p| {
            json!({
                "id": p.id, "name": p.name, "kind": p.kind, "status": p.status,
                "enabled": p.enabled, "dir": p.dir, "tools": p.tools, "error": p.error,
                "recentLogs": p.logs.iter().rev().take(10).rev().collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "pluginsDir": host.user_plugin_dir(),
        "protocolDoc": host.protocol_doc(),
        "plugins": plugins,
    })
}

struct ListPlugins {
    host: Weak<PluginHost>,
}

#[async_trait]
impl Tool for ListPlugins {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "sigmai_plugins_list".into(),
            description: "List sigmAI plugins (extensions) with status, tools and errors. Also returns \
                `pluginsDir` (where new plugins go: one folder per plugin containing plugin.toml) and \
                `protocolDoc` (the plugin protocol spec — read it before writing a plugin)."
                .into(),
            parameters: json!({ "type": "object", "properties": {} }),
            source: SOURCE.into(),
        }
    }

    async fn call(&self, _args: Value, _ctx: ToolContext) -> anyhow::Result<ToolOutput> {
        let host = self.host.upgrade().ok_or_else(|| anyhow::anyhow!("plugin host stopped"))?;
        Ok(ToolOutput::ok(serde_json::to_string_pretty(&snapshot(&host).await)?))
    }
}

struct ReloadPlugins {
    host: Weak<PluginHost>,
}

#[async_trait]
impl Tool for ReloadPlugins {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "sigmai_plugins_reload".into(),
            description: "Reload sigmAI plugins from disk (all, or one by `id`) and return their status. \
                Use after creating or editing a plugin to load it and check for errors. New plugin tools \
                become callable immediately."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": { "id": { "type": "string", "description": "Plugin id; omit to reload all." } }
            }),
            source: SOURCE.into(),
        }
    }

    async fn call(&self, args: Value, _ctx: ToolContext) -> anyhow::Result<ToolOutput> {
        let host = self.host.upgrade().ok_or_else(|| anyhow::anyhow!("plugin host stopped"))?;
        host.reload(args.get("id").and_then(Value::as_str)).await;
        Ok(ToolOutput::ok(serde_json::to_string_pretty(&snapshot(&host).await)?))
    }
}

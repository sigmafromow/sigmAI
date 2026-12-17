use std::collections::HashSet;
use std::sync::Weak;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use sigmai_core::{Hook, HookContext, Tool, ToolContext, ToolOutput, ToolSpec};

use crate::manifest::qualified_tool_name;
use crate::rpc::RpcProcess;

const TOOL_TIMEOUT: Duration = Duration::from_secs(120);
const HOOK_TIMEOUT: Duration = Duration::from_secs(5);

/// Parse `[{name, description, inputSchema}]` from a plugin into (raw name, qualified spec).
pub fn parse_tools(plugin_id: &str, tools: Option<&Value>) -> Vec<(String, ToolSpec)> {
    let Some(arr) = tools.and_then(Value::as_array) else { return vec![] };
    arr.iter()
        .filter_map(|t| {
            let raw = t.get("name")?.as_str()?.to_string();
            let description = t.get("description").and_then(Value::as_str).unwrap_or_default().to_string();
            let parameters = t
                .get("inputSchema")
                .or_else(|| t.get("parameters"))
                .cloned()
                .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
            Some((
                raw.clone(),
                ToolSpec {
                    name: qualified_tool_name(plugin_id, &raw),
                    description,
                    parameters,
                    source: plugin_id.to_string(),
                },
            ))
        })
        .collect()
}

pub struct PluginTool {
    pub raw_name: String,
    pub spec: ToolSpec,
    pub proc: Weak<RpcProcess>,
}

#[async_trait]
impl Tool for PluginTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    async fn call(&self, args: Value, ctx: ToolContext) -> anyhow::Result<ToolOutput> {
        let proc = self
            .proc
            .upgrade()
            .ok_or_else(|| anyhow::anyhow!("plugin '{}' is not running", self.spec.source))?;
        let res = proc
            .request(
                "tools/call",
                json!({
                    "name": self.raw_name,
                    "arguments": args,
                    "context": { "conversationId": ctx.conversation_id, "toolCallId": ctx.tool_call_id },
                }),
                TOOL_TIMEOUT,
            )
            .await?;
        Ok(parse_tool_result(res))
    }
}

/// Accepts `{text, isError}`, a bare string, or MCP-style `{content: [{type: "text", text}], isError}`.
pub fn parse_tool_result(v: Value) -> ToolOutput {
    if let Some(s) = v.as_str() {
        return ToolOutput::ok(s);
    }
    let is_error = v.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let text = if let Some(t) = v.get("text").and_then(Value::as_str) {
        t.to_string()
    } else if let Some(items) = v.get("content").and_then(Value::as_array) {
        items
            .iter()
            .filter_map(|i| i.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        v.to_string()
    };
    ToolOutput { text, is_error }
}

pub struct PluginHook {
    pub plugin_id: String,
    pub hooks: HashSet<String>,
    pub proc: Weak<RpcProcess>,
}

#[async_trait]
impl Hook for PluginHook {
    fn id(&self) -> String {
        format!("plugin:{}", self.plugin_id)
    }

    async fn on_user_message(&self, ctx: &HookContext, text: &str) -> anyhow::Result<Option<String>> {
        if !self.hooks.contains("onUserMessage") {
            return Ok(None);
        }
        let Some(proc) = self.proc.upgrade() else { return Ok(None) };
        let res = proc
            .request(
                "hooks/onUserMessage",
                json!({ "conversationId": ctx.conversation_id, "text": text }),
                HOOK_TIMEOUT,
            )
            .await?;
        Ok(res.get("context").and_then(Value::as_str).map(str::to_string))
    }

    async fn on_assistant_response(&self, ctx: &HookContext, chat: &str, panel: Option<&str>) -> anyhow::Result<()> {
        if !self.hooks.contains("onAssistantResponse") {
            return Ok(());
        }
        let Some(proc) = self.proc.upgrade() else { return Ok(()) };
        proc.notify(
            "hooks/onAssistantResponse",
            json!({ "conversationId": ctx.conversation_id, "chat": chat, "panel": panel }),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_result_shapes() {
        assert_eq!(parse_tool_result(json!("hi")).text, "hi");
        let r = parse_tool_result(json!({"text": "bad", "isError": true}));
        assert!(r.is_error);
        let r = parse_tool_result(json!({"content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]}));
        assert_eq!(r.text, "a\nb");
    }

    #[test]
    fn tools_are_namespaced() {
        let t = parse_tools("my-plugin", Some(&json!([{ "name": "do-it", "description": "x" }])));
        assert_eq!(t[0].0, "do-it");
        assert_eq!(t[0].1.name, "my_plugin__do_it");
        assert_eq!(t[0].1.parameters["type"], "object");
    }
}

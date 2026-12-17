use std::sync::Arc;

use async_trait::async_trait;
use copilot_sdk::Error;
use copilot_sdk::tool::ToolHandler;
use copilot_sdk::types::{Tool as SdkTool, ToolInvocation, ToolResult};
use sigmai_core::{Tool, ToolContext};

/// Adapts a sigmAI [`Tool`] to a Copilot SDK tool definition.
struct Bridge {
    tool: Arc<dyn Tool>,
    conversation_id: String,
}

#[async_trait]
impl ToolHandler for Bridge {
    async fn call(&self, inv: ToolInvocation) -> Result<ToolResult, Error> {
        let ctx = ToolContext {
            conversation_id: Some(self.conversation_id.clone()),
            tool_call_id: Some(inv.tool_call_id.clone()),
        };
        let text = match self.tool.call(inv.arguments, ctx).await {
            Ok(out) if out.is_error => format!("ERROR: {}", out.text),
            Ok(out) => out.text,
            Err(e) => format!("ERROR: tool failed: {e:#}"),
        };
        Ok(ToolResult::Text(text))
    }
}

pub fn to_sdk_tools(tools: &[Arc<dyn Tool>], conversation_id: &str) -> Vec<SdkTool> {
    tools
        .iter()
        .map(|t| {
            let spec = t.spec();
            SdkTool::new(spec.name)
                .with_description(spec.description)
                .with_parameters(spec.parameters)
                .with_handler(Arc::new(Bridge {
                    tool: t.clone(),
                    conversation_id: conversation_id.to_string(),
                }))
        })
        .collect()
}

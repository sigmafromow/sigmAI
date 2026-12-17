use std::sync::Arc;

use async_trait::async_trait;
use copilot_sdk::handler::{PermissionHandler, PermissionResult};
use copilot_sdk::types::{PermissionRequestData, RequestId, SessionId};
use serde_json::Value;
use sigmai_core::{PermissionBroker, PermissionDecision, PermissionRequest};

/// Bridges Copilot permission prompts to the app's [`PermissionBroker`].
pub struct BrokerPermissionHandler {
    pub broker: Arc<dyn PermissionBroker>,
    pub conversation_id: String,
}

#[async_trait]
impl PermissionHandler for BrokerPermissionHandler {
    async fn handle(
        &self,
        _session_id: SessionId,
        _request_id: RequestId,
        data: PermissionRequestData,
    ) -> PermissionResult {
        let command_summary = data.command_summary().map(str::to_string);
        let raw: Value = Value::from(&data);
        let kind = raw
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let summary = command_summary.unwrap_or_else(|| summarize(&kind, &raw));

        let decision = self
            .broker
            .request(PermissionRequest {
                conversation_id: Some(self.conversation_id.clone()),
                kind,
                summary,
                details: raw,
            })
            .await;
        match decision {
            PermissionDecision::Approve | PermissionDecision::ApproveAlways => PermissionResult::approve_once(),
            PermissionDecision::Deny => PermissionResult::reject(Some("The user denied this action.".to_string())),
        }
    }
}

fn summarize(kind: &str, v: &Value) -> String {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let detail = match kind {
        "shell" => s("fullCommandText").or_else(|| s("command")),
        "write" | "read" => s("fileName").or_else(|| s("path")),
        "url" => s("url"),
        "mcp" | "custom-tool" => s("toolName").or_else(|| s("toolTitle")),
        _ => None,
    }
    .or_else(|| s("intention"));
    match detail {
        Some(d) => format!("{kind}: {d}"),
        None => format!("{kind} request"),
    }
}

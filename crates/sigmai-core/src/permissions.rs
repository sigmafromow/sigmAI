use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    pub conversation_id: Option<String>,
    /// `shell`, `write`, `read`, `url`, `mcp`, `custom-tool`, …
    pub kind: String,
    /// One-line human readable summary ("Run `cargo test`").
    pub summary: String,
    pub details: Value,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PermissionDecision {
    Approve,
    /// Approve this kind of request for the rest of the app session.
    ApproveAlways,
    Deny,
}

/// Decides whether the agent may perform a sensitive action. The app implements
/// this by asking the user; tests/headless hosts may auto-approve.
#[async_trait]
pub trait PermissionBroker: Send + Sync + 'static {
    async fn request(&self, req: PermissionRequest) -> PermissionDecision;
}

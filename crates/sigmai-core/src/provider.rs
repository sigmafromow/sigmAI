use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use serde::Serialize;
use tokio::sync::mpsc;

use crate::permissions::PermissionBroker;
use crate::tools::{McpServerSpec, Tool};

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    pub connected: bool,
    pub account: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
}

/// Everything a provider needs to open (or resume) a chat session.
pub struct SessionRequest {
    pub conversation_id: String,
    pub model: Option<String>,
    pub working_directory: Option<PathBuf>,
    pub extra_directories: Vec<PathBuf>,
    pub system_prompt: String,
    pub tools: Vec<Arc<dyn Tool>>,
    pub mcp_servers: Vec<McpServerSpec>,
    pub resume_session_id: Option<String>,
    pub permissions: Arc<dyn PermissionBroker>,
}

/// Normalised streaming events every provider maps its native events onto.
#[derive(Debug, Clone)]
pub enum ProviderEvent {
    MessageDelta { message_id: String, delta: String },
    /// Final content of a message; lets the engine reconcile if deltas were missed.
    MessageComplete { message_id: String, content: String },
    ReasoningDelta { delta: String },
    ToolStarted { tool_call_id: String, name: String, detail: Option<String> },
    ToolCompleted { tool_call_id: String, name: String, success: bool, detail: Option<String> },
    TurnComplete,
    Error(String),
}

#[async_trait]
pub trait ProviderSession: Send + Sync {
    /// Provider-side id (persisted so the conversation can be resumed).
    fn id(&self) -> String;
    /// Send a user prompt. Events stream on the returned channel, which closes
    /// after `TurnComplete` or `Error`.
    async fn send(&self, prompt: String) -> anyhow::Result<mpsc::Receiver<ProviderEvent>>;
    async fn abort(&self) -> anyhow::Result<()>;
    async fn set_tools(&self, tools: Vec<Arc<dyn Tool>>) -> anyhow::Result<()>;
    async fn set_model(&self, model: &str) -> anyhow::Result<()>;
    async fn close(&self) -> anyhow::Result<()>;
}

/// An AI backend (GitHub Copilot, OpenAI-compatible, local model, …).
#[async_trait]
pub trait AiProvider: Send + Sync + 'static {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    async fn status(&self) -> ProviderStatus;
    async fn list_models(&self) -> anyhow::Result<Vec<ModelInfo>>;
    async fn open_session(&self, req: SessionRequest) -> anyhow::Result<Arc<dyn ProviderSession>>;

    /// Optional: sign in with a user-supplied token (entered in the app, never stored in the repo).
    async fn sign_in_with_token(&self, _token: String) -> anyhow::Result<ProviderStatus> {
        anyhow::bail!("{} does not support token sign-in", self.display_name())
    }
}

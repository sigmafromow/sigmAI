use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What the engine needs to know about a conversation to run a turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationInfo {
    pub id: String,
    pub provider_id: String,
    pub model: Option<String>,
    /// Folders/repos the agent targets. The first one is the working directory.
    pub workspaces: Vec<PathBuf>,
    /// Provider-side session id, used to resume after restarts.
    pub provider_session_id: Option<String>,
}

impl ConversationInfo {
    pub fn primary_workspace(&self) -> Option<&PathBuf> {
        self.workspaces.first()
    }
}

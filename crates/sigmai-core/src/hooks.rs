use async_trait::async_trait;

#[derive(Debug, Clone)]
pub struct HookContext {
    pub conversation_id: String,
}

/// Lifecycle hooks extensions can implement. All methods are optional.
#[async_trait]
pub trait Hook: Send + Sync + 'static {
    fn id(&self) -> String;

    /// Called before a user message is sent. May return extra context that is
    /// appended to the prompt (e.g. "current git branch is X").
    async fn on_user_message(&self, _ctx: &HookContext, _text: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }

    /// Called after a turn completes with the chat text and optional panel content.
    async fn on_assistant_response(
        &self,
        _ctx: &HookContext,
        _chat: &str,
        _panel: Option<&str>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

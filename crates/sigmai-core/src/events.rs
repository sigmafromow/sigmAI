use serde::Serialize;
use serde_json::Value;

/// Events emitted by the engine for the UI (and any other observer, e.g. persistence).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum AppEvent {
    TurnStarted {
        conversation_id: String,
        message_id: String,
    },
    /// Conversational text for the chat bubble.
    ChatDelta {
        conversation_id: String,
        message_id: String,
        delta: String,
    },
    /// The response contains detailed content; open a side-panel tab.
    PanelOpen {
        conversation_id: String,
        message_id: String,
        panel_id: String,
        title: Option<String>,
    },
    PanelDelta {
        conversation_id: String,
        panel_id: String,
        delta: String,
    },
    /// Model reasoning/"thinking" stream (shown subtly in the chat).
    ReasoningDelta {
        conversation_id: String,
        message_id: String,
        delta: String,
    },
    ToolActivity {
        conversation_id: String,
        message_id: String,
        tool_call_id: String,
        tool_name: String,
        status: ToolStatus,
        detail: Option<String>,
    },
    TurnCompleted {
        conversation_id: String,
        message_id: String,
        chat_text: String,
        panel: Option<PanelDoc>,
    },
    TurnError {
        conversation_id: String,
        message_id: String,
        error: String,
    },
    /// The provider session id changed (new or resumed) — persist it.
    SessionBound {
        conversation_id: String,
        provider_session_id: String,
    },
    PermissionRequested {
        request_id: String,
        conversation_id: Option<String>,
        kind: String,
        summary: String,
        details: Value,
    },
    PluginsChanged,
    ProviderStatusChanged {
        provider_id: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ToolStatus {
    Started,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelDoc {
    pub id: String,
    pub title: Option<String>,
    pub content: String,
}

/// Anything that can receive [`AppEvent`]s (the Tauri window, a logger, tests…).
pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: AppEvent);
}

impl<F> EventSink for F
where
    F: Fn(AppEvent) + Send + Sync + 'static,
{
    fn emit(&self, event: AppEvent) {
        self(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The webview relies on this exact JSON shape (see app/src/api.ts `AppEvent`).
    #[test]
    fn events_serialize_for_the_ui() {
        let v = serde_json::to_value(AppEvent::ChatDelta {
            conversation_id: "c".into(),
            message_id: "m".into(),
            delta: "hi".into(),
        })
        .unwrap();
        assert_eq!(v, serde_json::json!({"type": "chatDelta", "conversationId": "c", "messageId": "m", "delta": "hi"}));

        let v = serde_json::to_value(AppEvent::ToolActivity {
            conversation_id: "c".into(),
            message_id: "m".into(),
            tool_call_id: "t".into(),
            tool_name: "grep".into(),
            status: ToolStatus::Succeeded,
            detail: None,
        })
        .unwrap();
        assert_eq!(v["type"], "toolActivity");
        assert_eq!(v["toolCallId"], "t");
        assert_eq!(v["status"], "succeeded");

        let v = serde_json::to_value(AppEvent::PluginsChanged).unwrap();
        assert_eq!(v, serde_json::json!({"type": "pluginsChanged"}));
    }
}

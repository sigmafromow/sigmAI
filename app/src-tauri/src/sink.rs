//! Event sink: forwards engine events to the webview and persists completed turns.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use sigmai_core::{AppEvent, EventSink, events::ToolStatus};
use sigmai_store::{Message, Panel, Store, now_ms};
use tauri::{AppHandle, Emitter, Runtime};
use tracing::warn;

pub const EVENT_CHANNEL: &str = "sigmai://event";

pub struct AppSink<R: Runtime> {
    app: AppHandle<R>,
    store: Arc<Store>,
    tools: Mutex<HashMap<String, Vec<Value>>>,
}

impl<R: Runtime> AppSink<R> {
    pub fn new(app: AppHandle<R>, store: Arc<Store>) -> Self {
        Self { app, store, tools: Mutex::default() }
    }

    fn persist(&self, ev: &AppEvent) -> anyhow::Result<()> {
        match ev {
            AppEvent::ToolActivity { message_id, tool_call_id, tool_name, status, detail, .. } => {
                let mut tools = self.tools.lock().unwrap();
                let list = tools.entry(message_id.clone()).or_default();
                match list.iter_mut().find(|t| t["id"] == *tool_call_id) {
                    Some(t) => {
                        t["status"] = json!(status);
                        if detail.is_some() && *status == ToolStatus::Failed {
                            t["error"] = json!(detail);
                        }
                    }
                    None => list.push(json!({
                        "id": tool_call_id, "name": tool_name, "status": status, "detail": detail
                    })),
                }
            }
            AppEvent::TurnCompleted { conversation_id, message_id, chat_text, panel } => {
                let tools = self.tools.lock().unwrap().remove(message_id);
                if let Some(p) = panel {
                    self.store.add_panel(&Panel {
                        id: p.id.clone(),
                        conversation_id: conversation_id.clone(),
                        message_id: message_id.clone(),
                        title: p.title.clone(),
                        content: p.content.clone(),
                        created_at: now_ms(),
                    })?;
                }
                self.store.add_message(&Message {
                    id: message_id.clone(),
                    conversation_id: conversation_id.clone(),
                    role: "assistant".into(),
                    content: chat_text.clone(),
                    panel_id: panel.as_ref().map(|p| p.id.clone()),
                    tools: tools.map(Value::Array),
                    created_at: now_ms(),
                })?;
            }
            AppEvent::TurnError { conversation_id, message_id, error } => {
                let tools = self.tools.lock().unwrap().remove(message_id);
                self.store.add_message(&Message {
                    id: message_id.clone(),
                    conversation_id: conversation_id.clone(),
                    role: "error".into(),
                    content: error.clone(),
                    panel_id: None,
                    tools: tools.map(Value::Array),
                    created_at: now_ms(),
                })?;
            }
            AppEvent::SessionBound { conversation_id, provider_session_id } => {
                self.store.set_provider_session_id(conversation_id, provider_session_id)?;
            }
            _ => {}
        }
        Ok(())
    }
}

impl<R: Runtime> EventSink for AppSink<R> {
    fn emit(&self, event: AppEvent) {
        if let Err(e) = self.persist(&event) {
            warn!("failed to persist event: {e:#}");
        }
        if let Err(e) = self.app.emit(EVENT_CHANNEL, &event) {
            warn!("failed to emit event: {e}");
        }
    }
}

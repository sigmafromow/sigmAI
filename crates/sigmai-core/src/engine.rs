//! Turn orchestration: hooks → provider session → splitter → [`AppEvent`]s.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use tokio::sync::Mutex;
use tracing::{debug, warn};

use crate::events::{AppEvent, EventSink, PanelDoc, ToolStatus};
use crate::hooks::HookContext;
use crate::permissions::PermissionBroker;
use crate::prompt::{PromptConfig, build_system_prompt};
use crate::provider::{ProviderEvent, ProviderSession, SessionRequest};
use crate::registry::{ExtensionRegistry, RegistryChange};
use crate::splitter::{ResponseSplitter, SplitEvent};
use crate::types::ConversationInfo;

struct LiveSession {
    session: Arc<dyn ProviderSession>,
    provider_id: String,
    model: Option<String>,
    workspaces: Vec<PathBuf>,
}

pub struct Engine {
    registry: Arc<ExtensionRegistry>,
    sink: Arc<dyn EventSink>,
    permissions: Arc<dyn PermissionBroker>,
    prompt: RwLock<PromptConfig>,
    sessions: Mutex<HashMap<String, LiveSession>>,
    running: std::sync::Mutex<HashSet<String>>,
}

impl Engine {
    pub fn new(
        registry: Arc<ExtensionRegistry>,
        sink: Arc<dyn EventSink>,
        permissions: Arc<dyn PermissionBroker>,
    ) -> Arc<Self> {
        let engine = Arc::new(Self {
            registry,
            sink,
            permissions,
            prompt: RwLock::new(PromptConfig::default()),
            sessions: Mutex::new(HashMap::new()),
            running: Default::default(),
        });
        engine.clone().spawn_registry_watcher();
        engine
    }

    pub fn registry(&self) -> &Arc<ExtensionRegistry> {
        &self.registry
    }

    pub fn prompt_config(&self) -> PromptConfig {
        self.prompt.read().unwrap().clone()
    }

    pub fn set_prompt_config(&self, cfg: PromptConfig) {
        *self.prompt.write().unwrap() = cfg;
    }

    pub fn is_running(&self, conversation_id: &str) -> bool {
        self.running.lock().unwrap().contains(conversation_id)
    }

    /// Start a turn in the background. Returns the assistant message id.
    pub fn send_message(self: &Arc<Self>, conv: ConversationInfo, text: String) -> anyhow::Result<String> {
        if !self.running.lock().unwrap().insert(conv.id.clone()) {
            anyhow::bail!("a response is already in progress for this conversation");
        }
        let message_id = uuid::Uuid::new_v4().to_string();
        let engine = self.clone();
        let mid = message_id.clone();
        tokio::spawn(async move {
            let conv_id = conv.id.clone();
            if let Err(e) = engine.run_turn(conv, text, mid.clone()).await {
                engine.sink.emit(AppEvent::TurnError {
                    conversation_id: conv_id.clone(),
                    message_id: mid,
                    error: format!("{e:#}"),
                });
            }
            engine.running.lock().unwrap().remove(&conv_id);
        });
        Ok(message_id)
    }

    pub async fn cancel(&self, conversation_id: &str) -> anyhow::Result<()> {
        let session = self.sessions.lock().await.get(conversation_id).map(|s| s.session.clone());
        if let Some(s) = session {
            s.abort().await?;
        }
        Ok(())
    }

    /// Drop the live session (e.g. after workspaces changed); the next turn resumes/reopens it.
    pub async fn close_session(&self, conversation_id: &str) {
        if let Some(live) = self.sessions.lock().await.remove(conversation_id)
            && let Err(e) = live.session.close().await {
                warn!("closing session failed: {e:#}");
            }
    }

    pub async fn shutdown(&self) {
        let sessions: Vec<_> = self.sessions.lock().await.drain().map(|(_, s)| s).collect();
        for s in sessions {
            let _ = s.session.close().await;
        }
    }

    fn spawn_registry_watcher(self: Arc<Self>) {
        let mut rx = self.registry.subscribe();
        let weak = Arc::downgrade(&self);
        drop(self);
        tokio::spawn(async move {
            loop {
                let change = match rx.recv().await {
                    Ok(c) => c,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => RegistryChange::Tools,
                    Err(_) => break,
                };
                let Some(engine) = weak.upgrade() else { break };
                match change {
                    RegistryChange::Tools => engine.push_tools_to_sessions().await,
                    // Session-level config changed: recycle idle sessions so the next
                    // turn resumes with the new system prompt / MCP servers.
                    RegistryChange::McpServers | RegistryChange::PromptFragments => {
                        engine.recycle_idle_sessions().await
                    }
                    _ => {}
                }
            }
        });
    }

    pub async fn recycle_idle_sessions(&self) {
        let idle: Vec<String> = {
            let running = self.running.lock().unwrap().clone();
            self.sessions
                .lock()
                .await
                .keys()
                .filter(|k| !running.contains(*k))
                .cloned()
                .collect()
        };
        for id in idle {
            self.close_session(&id).await;
        }
    }

    async fn push_tools_to_sessions(&self) {
        let tools = self.registry.tools();
        let sessions: Vec<_> = self.sessions.lock().await.values().map(|s| s.session.clone()).collect();
        for s in sessions {
            if let Err(e) = s.set_tools(tools.clone()).await {
                warn!("failed to update tools on session {}: {e:#}", s.id());
            }
        }
    }

    async fn ensure_session(&self, conv: &ConversationInfo) -> anyhow::Result<Arc<dyn ProviderSession>> {
        let mut sessions = self.sessions.lock().await;
        if let Some(live) = sessions.get(&conv.id) {
            if live.provider_id == conv.provider_id && live.workspaces == conv.workspaces {
                if live.model != conv.model
                    && let Some(m) = &conv.model {
                        live.session.set_model(m).await?;
                    }
                let session = live.session.clone();
                sessions.get_mut(&conv.id).unwrap().model = conv.model.clone();
                return Ok(session);
            }
            if let Some(old) = sessions.remove(&conv.id) {
                let _ = old.session.close().await;
            }
        }

        let provider = self
            .registry
            .provider(&conv.provider_id)
            .ok_or_else(|| anyhow::anyhow!("provider '{}' is not available", conv.provider_id))?;

        let system_prompt = build_system_prompt(
            &self.prompt_config(),
            &conv.workspaces,
            &self.registry.prompt_fragments(),
        );
        let make_req = |resume: Option<String>| SessionRequest {
            conversation_id: conv.id.clone(),
            model: conv.model.clone(),
            working_directory: conv.primary_workspace().cloned(),
            extra_directories: conv.workspaces.iter().skip(1).cloned().collect(),
            system_prompt: system_prompt.clone(),
            tools: self.registry.tools(),
            mcp_servers: self.registry.mcp_servers(),
            resume_session_id: resume,
            permissions: self.permissions.clone(),
        };

        let session = match conv.provider_session_id.clone() {
            Some(id) => match provider.open_session(make_req(Some(id))).await {
                Ok(s) => s,
                Err(e) => {
                    warn!("resume failed, starting a fresh session: {e:#}");
                    provider.open_session(make_req(None)).await?
                }
            },
            None => provider.open_session(make_req(None)).await?,
        };

        if conv.provider_session_id.as_deref() != Some(session.id().as_str()) {
            self.sink.emit(AppEvent::SessionBound {
                conversation_id: conv.id.clone(),
                provider_session_id: session.id(),
            });
        }
        sessions.insert(
            conv.id.clone(),
            LiveSession {
                session: session.clone(),
                provider_id: conv.provider_id.clone(),
                model: conv.model.clone(),
                workspaces: conv.workspaces.clone(),
            },
        );
        Ok(session)
    }

    async fn run_turn(&self, conv: ConversationInfo, text: String, message_id: String) -> anyhow::Result<()> {
        let conv_id = conv.id.clone();
        self.sink.emit(AppEvent::TurnStarted {
            conversation_id: conv_id.clone(),
            message_id: message_id.clone(),
        });

        let hook_ctx = HookContext { conversation_id: conv_id.clone() };
        let mut extra_context = Vec::new();
        for hook in self.registry.hooks() {
            match hook.on_user_message(&hook_ctx, &text).await {
                Ok(Some(ctx)) => extra_context.push(ctx),
                Ok(None) => {}
                Err(e) => warn!("hook {} failed: {e:#}", hook.id()),
            }
        }
        let prompt = if extra_context.is_empty() {
            text
        } else {
            format!("{text}\n\n<context>\n{}\n</context>", extra_context.join("\n"))
        };

        let session = self.ensure_session(&conv).await?;
        let mut rx = session.send(prompt).await?;

        let mut turn = TurnState::new(conv_id.clone(), message_id.clone(), self.prompt_config().panel_marker);
        while let Some(ev) = rx.recv().await {
            debug!(?ev, "provider event");
            match ev {
                ProviderEvent::MessageDelta { message_id: pid, delta } => {
                    turn.on_delta(&pid, &delta, &*self.sink);
                }
                ProviderEvent::MessageComplete { message_id: pid, content } => {
                    turn.on_complete(&pid, &content, &*self.sink);
                }
                ProviderEvent::ReasoningDelta { delta } => self.sink.emit(AppEvent::ReasoningDelta {
                    conversation_id: conv_id.clone(),
                    message_id: message_id.clone(),
                    delta,
                }),
                ProviderEvent::ToolStarted { tool_call_id, name, detail } => {
                    self.sink.emit(AppEvent::ToolActivity {
                        conversation_id: conv_id.clone(),
                        message_id: message_id.clone(),
                        tool_call_id,
                        tool_name: name,
                        status: ToolStatus::Started,
                        detail,
                    })
                }
                ProviderEvent::ToolCompleted { tool_call_id, name, success, detail } => {
                    self.sink.emit(AppEvent::ToolActivity {
                        conversation_id: conv_id.clone(),
                        message_id: message_id.clone(),
                        tool_call_id,
                        tool_name: name,
                        status: if success { ToolStatus::Succeeded } else { ToolStatus::Failed },
                        detail,
                    })
                }
                ProviderEvent::TurnComplete => break,
                ProviderEvent::Error(e) => anyhow::bail!(e),
            }
        }

        let (chat, panel) = turn.finish(&*self.sink);
        for hook in self.registry.hooks() {
            if let Err(e) = hook
                .on_assistant_response(&hook_ctx, &chat, panel.as_ref().map(|p| p.content.as_str()))
                .await
            {
                warn!("hook {} failed: {e:#}", hook.id());
            }
        }
        self.sink.emit(AppEvent::TurnCompleted {
            conversation_id: conv_id,
            message_id,
            chat_text: chat,
            panel,
        });
        Ok(())
    }
}

/// Per-turn accumulation. A turn may contain several provider messages
/// (e.g. "Let me look…" → tool calls → final answer); each gets its own splitter,
/// chat parts join the chat bubble and panel parts join one panel document.
struct TurnState {
    conversation_id: String,
    message_id: String,
    marker: String,
    splitters: HashMap<String, ResponseSplitter>,
    raw: HashMap<String, String>,
    finished: HashSet<String>,
    order: Vec<String>,
    chat: String,
    chat_needs_sep: bool,
    panel_id: Option<String>,
    panel_title: Option<String>,
    panel: String,
}

impl TurnState {
    fn new(conversation_id: String, message_id: String, marker: String) -> Self {
        Self {
            conversation_id,
            message_id,
            marker,
            splitters: HashMap::new(),
            raw: HashMap::new(),
            finished: HashSet::new(),
            order: Vec::new(),
            chat: String::new(),
            chat_needs_sep: false,
            panel_id: None,
            panel_title: None,
            panel: String::new(),
        }
    }

    fn splitter(&mut self, pid: &str) -> &mut ResponseSplitter {
        if !self.splitters.contains_key(pid) {
            self.order.push(pid.to_string());
            // Separate consecutive assistant messages in the chat bubble.
            self.chat_needs_sep = !self.chat.trim().is_empty();
            self.splitters.insert(pid.to_string(), ResponseSplitter::new(self.marker.clone()));
        }
        self.splitters.get_mut(pid).unwrap()
    }

    fn on_delta(&mut self, pid: &str, delta: &str, sink: &dyn EventSink) {
        if self.finished.contains(pid) {
            return;
        }
        self.raw.entry(pid.to_string()).or_default().push_str(delta);
        let events = self.splitter(pid).push(delta);
        self.apply(events, sink);
    }

    fn on_complete(&mut self, pid: &str, content: &str, sink: &dyn EventSink) {
        if self.finished.contains(pid) {
            return;
        }
        // Reconcile with the final content in case some deltas were not streamed.
        let streamed = self.raw.get(pid).cloned().unwrap_or_default();
        if let Some(rest) = content.strip_prefix(streamed.as_str()) {
            if !rest.is_empty() {
                self.on_delta(pid, rest, sink);
            }
        } else if streamed.is_empty() {
            self.on_delta(pid, content, sink);
        }
        let events = self.splitter(pid).finish();
        self.apply(events, sink);
        self.finished.insert(pid.to_string());
    }

    fn apply(&mut self, events: Vec<SplitEvent>, sink: &dyn EventSink) {
        for ev in events {
            match ev {
                SplitEvent::Chat(text) => {
                    let text = if self.chat_needs_sep && !text.trim().is_empty() {
                        self.chat_needs_sep = false;
                        format!("\n\n{}", text.trim_start())
                    } else {
                        text
                    };
                    self.chat.push_str(&text);
                    sink.emit(AppEvent::ChatDelta {
                        conversation_id: self.conversation_id.clone(),
                        message_id: self.message_id.clone(),
                        delta: text,
                    });
                }
                SplitEvent::PanelOpen { title } => match &self.panel_id {
                    None => {
                        let id = uuid::Uuid::new_v4().to_string();
                        self.panel_id = Some(id.clone());
                        self.panel_title = title.clone();
                        sink.emit(AppEvent::PanelOpen {
                            conversation_id: self.conversation_id.clone(),
                            message_id: self.message_id.clone(),
                            panel_id: id,
                            title,
                        });
                    }
                    Some(_) => {
                        let sep = match title {
                            Some(t) => format!("\n\n---\n\n## {t}\n\n"),
                            None => "\n\n---\n\n".to_string(),
                        };
                        self.emit_panel(sep, sink);
                    }
                },
                SplitEvent::Panel(text) => self.emit_panel(text, sink),
            }
        }
    }

    fn emit_panel(&mut self, text: String, sink: &dyn EventSink) {
        let Some(id) = self.panel_id.clone() else { return };
        self.panel.push_str(&text);
        sink.emit(AppEvent::PanelDelta {
            conversation_id: self.conversation_id.clone(),
            panel_id: id,
            delta: text,
        });
    }

    fn finish(mut self, sink: &dyn EventSink) -> (String, Option<PanelDoc>) {
        for pid in self.order.clone() {
            if !self.finished.contains(&pid) {
                let events = self.splitter(&pid).finish();
                self.apply(events, sink);
            }
        }
        let panel = self.panel_id.map(|id| PanelDoc {
            id,
            title: self.panel_title,
            content: self.panel,
        });
        (self.chat.trim().to_string(), panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    #[test]
    fn multi_message_turn_joins_chat_and_panel() {
        let events = Arc::new(StdMutex::new(Vec::new()));
        let ev2 = events.clone();
        let sink = move |e: AppEvent| ev2.lock().unwrap().push(e);
        let mut t = TurnState::new("c".into(), "m".into(), "<<<PANEL".into());
        t.on_delta("a", "Let me look.", &sink);
        t.on_complete("a", "Let me look.", &sink);
        t.on_delta("b", "Found it: a race.\n<<<PANEL title=\"Race\">>>\n# Fix", &sink);
        t.on_complete("b", "Found it: a race.\n<<<PANEL title=\"Race\">>>\n# Fix\ncode", &sink);
        let (chat, panel) = t.finish(&sink);
        assert_eq!(chat, "Let me look.\n\nFound it: a race.");
        let panel = panel.unwrap();
        assert_eq!(panel.title.as_deref(), Some("Race"));
        assert_eq!(panel.content, "# Fix\ncode");
        let opens = events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, AppEvent::PanelOpen { .. }))
            .count();
        assert_eq!(opens, 1);
    }
}

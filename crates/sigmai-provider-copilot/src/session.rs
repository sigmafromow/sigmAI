use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use copilot_sdk::IndexMap;
use copilot_sdk::types::{
    CreateSessionOptions, McpServerConfig, McpStdioServerConfig, ResumeSessionOptions, SessionEvent, SystemMessageConfig, WorkingDirectoryTrust,
};
use copilot_sdk::session::Session;
use copilot_sdk::{Client, ResumeWorkingDirectoryTrust};
use serde_json::Value;
use sigmai_core::{McpServerSpec, ProviderEvent, ProviderSession, SessionRequest, Tool};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::permissions::BrokerPermissionHandler;
use crate::tools::to_sdk_tools;

type TurnSender = mpsc::Sender<ProviderEvent>;

pub struct CopilotSession {
    session: Session,
    conversation_id: String,
    current: Arc<Mutex<Option<TurnSender>>>,
    forwarder: tokio::task::JoinHandle<()>,
}

impl CopilotSession {
    pub async fn open(client: &Client, req: SessionRequest) -> anyhow::Result<Self> {
        let permission = Arc::new(BrokerPermissionHandler {
            broker: req.permissions.clone(),
            conversation_id: req.conversation_id.clone(),
        });
        let tools = to_sdk_tools(&req.tools, &req.conversation_id);
        let system = SystemMessageConfig::new().with_mode("append").with_content(req.system_prompt.clone());
        let extra = req.extra_directories.clone();
        let mcp = mcp_servers(&req.mcp_servers);

        let session = match &req.resume_session_id {
            Some(id) => {
                let mut opts = ResumeSessionOptions::new(id.clone().into())
                    .with_client_name("sigmAI")
                    .with_system_message(system)
                    .with_events(|e| e.with_streaming(true))
                    .with_tools(|t| t.with_definitions(tools))
                    .with_permissions(|p| p.with_on_request(permission))
                    .with_mcp(|m| m.with_servers(mcp))
                    .with_filesystem(|f| {
                        f.with_trust_working_directory(ResumeWorkingDirectoryTrust::Session)
                            .with_additional_directories(extra)
                    });
                if let Some(m) = &req.model {
                    opts = opts.with_model(m.clone());
                }
                if let Some(wd) = &req.working_directory {
                    opts = opts.with_working_directory(wd.clone());
                }
                client.resume_session(opts).await?
            }
            None => {
                let mut opts = CreateSessionOptions::default()
                    .with_client_name("sigmAI")
                    .with_system_message(system)
                    .with_events(|e| e.with_streaming(true))
                    .with_tools(|t| t.with_definitions(tools))
                    .with_permissions(|p| p.with_on_request(permission))
                    .with_mcp(|m| m.with_servers(mcp))
                    .with_filesystem(|f| {
                        f.with_trust_working_directory(WorkingDirectoryTrust::Session)
                            .with_additional_directories(extra)
                    });
                if let Some(m) = &req.model {
                    opts = opts.with_model(m.clone());
                }
                if let Some(wd) = &req.working_directory {
                    opts = opts.with_working_directory(wd.clone());
                }
                client.create_session(opts).await?
            }
        };

        let current: Arc<Mutex<Option<TurnSender>>> = Arc::new(Mutex::new(None));
        let mut events = session.subscribe();
        let cur = current.clone();
        let forwarder = tokio::spawn(async move {
            let mut tool_names: HashMap<String, String> = HashMap::new();
            while let Ok(ev) = events.recv().await {
                let sender = cur.lock().unwrap().clone();
                let Some(tx) = sender else { continue };
                let (mapped, done) = map_event(&ev, &mut tool_names);
                for m in mapped {
                    let _ = tx.send(m).await;
                }
                if done {
                    cur.lock().unwrap().take();
                }
            }
        });

        Ok(Self {
            session,
            conversation_id: req.conversation_id,
            current,
            forwarder,
        })
    }

    fn finish_turn(&self, ev: ProviderEvent) {
        if let Some(tx) = self.current.lock().unwrap().take() {
            let _ = tx.try_send(ev);
        }
    }
}

impl Drop for CopilotSession {
    fn drop(&mut self) {
        self.forwarder.abort();
    }
}

fn mcp_servers(specs: &[McpServerSpec]) -> IndexMap<String, McpServerConfig> {
    specs
        .iter()
        .map(|s| {
            let cfg = McpStdioServerConfig {
                command: s.command.clone(),
                args: s.args.clone(),
                env: s.env.clone().into_iter().collect(),
                working_directory: s.cwd.as_ref().map(|p| p.display().to_string()),
                ..Default::default()
            };
            (s.name.clone(), McpServerConfig::Stdio(cfg))
        })
        .collect()
}

fn str_field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// Brief, human-friendly description of a tool call's arguments.
fn describe_args(args: Option<&Value>) -> Option<String> {
    let a = args?;
    for k in ["description", "command", "path", "pattern", "query", "url", "intent"] {
        if let Some(s) = str_field(a, k) {
            return Some(truncate(s, 160));
        }
    }
    let s = a.to_string();
    (s != "{}" && s != "null").then(|| truncate(&s, 160))
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// Map a raw SDK event to normalised events. Returns `(events, turn_finished)`.
fn map_event(ev: &SessionEvent, tool_names: &mut HashMap<String, String>) -> (Vec<ProviderEvent>, bool) {
    // Only the root agent's output goes to the user; sub-agent chatter is internal.
    let root = ev.agent_id.is_none();
    let d = &ev.data;
    match ev.event_type.as_str() {
        "assistant.message_delta" if root => {
            let delta = str_field(d, "deltaContent").unwrap_or_default().to_string();
            let message_id = str_field(d, "messageId").unwrap_or("root").to_string();
            (vec![ProviderEvent::MessageDelta { message_id, delta }], false)
        }
        "assistant.message" if root => {
            let content = str_field(d, "content").unwrap_or_default().to_string();
            let message_id = str_field(d, "messageId").unwrap_or("root").to_string();
            (vec![ProviderEvent::MessageComplete { message_id, content }], false)
        }
        "assistant.reasoning_delta" if root => {
            let delta = str_field(d, "deltaContent").unwrap_or_default().to_string();
            (vec![ProviderEvent::ReasoningDelta { delta }], false)
        }
        "tool.execution_start" => {
            let id = str_field(d, "toolCallId").unwrap_or_default().to_string();
            let name = str_field(d, "toolName").unwrap_or("tool").to_string();
            tool_names.insert(id.clone(), name.clone());
            let detail = describe_args(d.get("arguments"));
            (vec![ProviderEvent::ToolStarted { tool_call_id: id, name, detail }], false)
        }
        "tool.execution_complete" => {
            let id = str_field(d, "toolCallId").unwrap_or_default().to_string();
            let name = tool_names.remove(&id).unwrap_or_else(|| "tool".into());
            let success = d.get("success").and_then(Value::as_bool).unwrap_or(true);
            let detail = d
                .get("error")
                .and_then(|e| str_field(e, "message"))
                .map(|s| truncate(s, 200));
            (vec![ProviderEvent::ToolCompleted { tool_call_id: id, name, success, detail }], false)
        }
        "session.error" => {
            let msg = str_field(d, "message").unwrap_or("unknown Copilot error").to_string();
            (vec![ProviderEvent::Error(msg)], true)
        }
        "session.idle" => (vec![ProviderEvent::TurnComplete], true),
        other => {
            debug!(event = other, "unhandled copilot event");
            (vec![], false)
        }
    }
}

#[async_trait]
impl ProviderSession for CopilotSession {
    fn id(&self) -> String {
        self.session.id().to_string()
    }

    async fn send(&self, prompt: String) -> anyhow::Result<mpsc::Receiver<ProviderEvent>> {
        let (tx, rx) = mpsc::channel(256);
        {
            let mut cur = self.current.lock().unwrap();
            if cur.is_some() {
                anyhow::bail!("a turn is already in progress");
            }
            *cur = Some(tx);
        }
        if let Err(e) = self.session.send(prompt).await {
            self.current.lock().unwrap().take();
            return Err(e.into());
        }
        Ok(rx)
    }

    async fn abort(&self) -> anyhow::Result<()> {
        let res = self.session.abort().await;
        self.finish_turn(ProviderEvent::TurnComplete);
        res.map_err(Into::into)
    }

    async fn set_tools(&self, tools: Vec<Arc<dyn Tool>>) -> anyhow::Result<()> {
        self.session.set_tools(to_sdk_tools(&tools, &self.conversation_id)).await?;
        Ok(())
    }

    async fn set_model(&self, model: &str) -> anyhow::Result<()> {
        self.session.set_model(model, None).await?;
        Ok(())
    }

    async fn close(&self) -> anyhow::Result<()> {
        self.finish_turn(ProviderEvent::TurnComplete);
        if let Err(e) = self.session.disconnect().await {
            warn!("disconnect failed: {e:#}");
        }
        Ok(())
    }
}

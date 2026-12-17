//! Headless smoke test: `cargo run -p sigmai-provider-copilot --example smoke -- "your prompt"`
use std::sync::Arc;

use async_trait::async_trait;
use sigmai_core::{
    AiProvider, AppEvent, ConversationInfo, Engine, ExtensionRegistry, PermissionBroker, PermissionDecision,
    PermissionRequest,
};
use sigmai_provider_copilot::CopilotProvider;

struct AutoApprove;
#[async_trait]
impl PermissionBroker for AutoApprove {
    async fn request(&self, req: PermissionRequest) -> PermissionDecision {
        eprintln!("[permission auto-approved] {}", req.summary);
        PermissionDecision::Approve
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let prompt = std::env::args().nth(1).unwrap_or_else(|| {
        "Briefly say hi, then show a Rust hello world program with a short explanation.".into()
    });
    let provider = Arc::new(CopilotProvider::new());
    let status = provider.status().await;
    eprintln!("status: {status:?}");
    if !status.connected {
        anyhow::bail!("not signed in");
    }

    let registry = Arc::new(ExtensionRegistry::new());
    registry.register_provider(provider.clone());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let engine = Engine::new(registry, Arc::new(move |e: AppEvent| { let _ = tx.send(e); }), Arc::new(AutoApprove));

    let conv = ConversationInfo {
        id: "smoke".into(),
        provider_id: "copilot".into(),
        model: None,
        workspaces: vec![std::env::current_dir()?],
        provider_session_id: None,
    };
    engine.send_message(conv, prompt)?;
    while let Some(ev) = rx.recv().await {
        match &ev {
            AppEvent::ChatDelta { delta, .. } => eprint!("\x1b[32m{delta}\x1b[0m"),
            AppEvent::PanelDelta { delta, .. } => eprint!("\x1b[36m{delta}\x1b[0m"),
            AppEvent::ReasoningDelta { .. } => {}
            AppEvent::TurnCompleted { chat_text, panel, .. } => {
                println!("\n\n=== CHAT ===\n{chat_text}\n=== PANEL ({}) ===\n{}", 
                    panel.as_ref().and_then(|p| p.title.clone()).unwrap_or_default(),
                    panel.as_ref().map(|p| p.content.as_str()).unwrap_or("<none>"));
                break;
            }
            AppEvent::TurnError { error, .. } => { println!("\nERROR: {error}"); break; }
            other => eprintln!("\n[event] {other:?}"),
        }
    }
    engine.shutdown().await;
    provider.stop().await;
    Ok(())
}

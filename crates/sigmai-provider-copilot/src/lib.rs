//! GitHub Copilot provider built on the official `copilot-sdk` crate.
//!
//! Authentication uses whatever the Copilot runtime already knows about (the
//! logged-in Copilot CLI / `gh` user) or a token the user pastes into the app,
//! which the runtime stores in the OS keychain. Nothing is hard-coded.

mod permissions;
mod session;
mod tools;

use std::sync::Arc;

use async_trait::async_trait;
use copilot_sdk::{Client, ClientMode, ClientOptions};
use sigmai_core::{AiProvider, ModelInfo, ProviderSession, ProviderStatus, SessionRequest};
use tokio::sync::OnceCell;

pub const PROVIDER_ID: &str = "copilot";

pub struct CopilotProvider {
    client: OnceCell<Client>,
}

impl Default for CopilotProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl CopilotProvider {
    pub fn new() -> Self {
        Self { client: OnceCell::new() }
    }

    /// Lazily start the in-process Copilot runtime.
    pub async fn client(&self) -> anyhow::Result<&Client> {
        self.client
            .get_or_try_init(|| async {
                let client = Client::start(ClientOptions::new(ClientMode::CodingAgent)).await?;
                Ok::<_, anyhow::Error>(client)
            })
            .await
    }

    pub async fn stop(&self) {
        if let Some(c) = self.client.get() {
            let _ = c.stop().await;
        }
    }
}

#[async_trait]
impl AiProvider for CopilotProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn display_name(&self) -> &str {
        "GitHub Copilot"
    }

    async fn status(&self) -> ProviderStatus {
        let client = match self.client().await {
            Ok(c) => c,
            Err(e) => {
                return ProviderStatus {
                    connected: false,
                    account: None,
                    message: Some(format!("Copilot runtime failed to start: {e:#}")),
                };
            }
        };
        match client.get_auth_status().await {
            Ok(s) => ProviderStatus {
                connected: s.is_authenticated,
                account: s.login,
                message: s.status_message.or_else(|| {
                    (!s.is_authenticated).then(|| {
                        "Not signed in. Run `copilot login` in a terminal or paste a GitHub token.".to_string()
                    })
                }),
            },
            Err(e) => ProviderStatus {
                connected: false,
                account: None,
                message: Some(format!("{e:#}")),
            },
        }
    }

    async fn list_models(&self) -> anyhow::Result<Vec<ModelInfo>> {
        let models = self.client().await?.list_models().await?;
        Ok(models
            .into_iter()
            .map(|m| ModelInfo { id: m.id, name: m.name })
            .collect())
    }

    async fn open_session(&self, req: SessionRequest) -> anyhow::Result<Arc<dyn ProviderSession>> {
        let client = self.client().await?;
        let s = session::CopilotSession::open(client, req).await?;
        Ok(Arc::new(s))
    }

    async fn sign_in_with_token(&self, token: String) -> anyhow::Result<ProviderStatus> {
        use copilot_sdk::rpc::AccountLoginRequest;
        let client = self.client().await?;
        client
            .rpc()
            .account()
            .login(AccountLoginRequest {
                host: "https://github.com".into(),
                login: None,
                token,
            })
            .await?;
        Ok(self.status().await)
    }
}

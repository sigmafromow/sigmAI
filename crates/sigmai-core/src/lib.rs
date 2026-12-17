//! sigmAI core: the provider/plugin-agnostic heart of the app.
//!
//! Everything extensible is expressed as a trait here and registered in the
//! [`ExtensionRegistry`]. Concrete providers (Copilot, …), plugin runtimes and
//! storage live in their own crates and depend on this one — never the reverse.

pub mod engine;
pub mod events;
pub mod hooks;
pub mod permissions;
pub mod prompt;
pub mod provider;
pub mod registry;
pub mod splitter;
pub mod tools;
pub mod types;

pub use engine::Engine;
pub use events::{AppEvent, EventSink};
pub use hooks::{Hook, HookContext};
pub use permissions::{PermissionBroker, PermissionDecision, PermissionRequest};
pub use prompt::PromptConfig;
pub use provider::{
    AiProvider, ModelInfo, ProviderEvent, ProviderSession, ProviderStatus, SessionRequest,
};
pub use registry::{ExtensionRegistry, RegistryChange};
pub use splitter::{ResponseSplitter, SplitEvent};
pub use tools::{McpServerSpec, Tool, ToolContext, ToolOutput, ToolSpec};
pub use types::ConversationInfo;

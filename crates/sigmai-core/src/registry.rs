use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use tokio::sync::broadcast;

use crate::hooks::Hook;
use crate::provider::AiProvider;
use crate::tools::{McpServerSpec, Tool, ToolSpec};

#[derive(Debug, Clone)]
pub enum RegistryChange {
    Providers,
    Tools,
    Hooks,
    PromptFragments,
    McpServers,
}

/// Hook id -> (owning source, hook).
type HookMap = BTreeMap<String, (String, Arc<dyn Hook>)>;

/// Central plug-and-play registry. Providers, tools, hooks and prompt fragments
/// are registered/unregistered at runtime by built-ins and plugins (keyed by `source`).
pub struct ExtensionRegistry {
    providers: RwLock<BTreeMap<String, Arc<dyn AiProvider>>>,
    tools: RwLock<BTreeMap<String, Arc<dyn Tool>>>,
    hooks: RwLock<HookMap>,
    /// Extra system-prompt text contributed by extensions: (source -> text).
    prompt_fragments: RwLock<BTreeMap<String, String>>,
    /// MCP servers: (source -> specs).
    mcp_servers: RwLock<BTreeMap<String, Vec<McpServerSpec>>>,
    changes: broadcast::Sender<RegistryChange>,
}

impl Default for ExtensionRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ExtensionRegistry {
    pub fn new() -> Self {
        let (changes, _) = broadcast::channel(64);
        Self {
            providers: RwLock::default(),
            tools: RwLock::default(),
            hooks: RwLock::default(),
            prompt_fragments: RwLock::default(),
            mcp_servers: RwLock::default(),
            changes,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RegistryChange> {
        self.changes.subscribe()
    }

    fn notify(&self, change: RegistryChange) {
        let _ = self.changes.send(change);
    }

    // --- providers -------------------------------------------------------

    pub fn register_provider(&self, provider: Arc<dyn AiProvider>) {
        self.providers.write().unwrap().insert(provider.id().to_string(), provider);
        self.notify(RegistryChange::Providers);
    }

    pub fn provider(&self, id: &str) -> Option<Arc<dyn AiProvider>> {
        self.providers.read().unwrap().get(id).cloned()
    }

    pub fn providers(&self) -> Vec<Arc<dyn AiProvider>> {
        self.providers.read().unwrap().values().cloned().collect()
    }

    // --- tools -----------------------------------------------------------

    /// Register a tool. A tool with the same name is replaced.
    pub fn register_tool(&self, tool: Arc<dyn Tool>) {
        let name = tool.spec().name;
        self.tools.write().unwrap().insert(name, tool);
        self.notify(RegistryChange::Tools);
    }

    /// Replace every tool owned by `source` with `tools` in one change.
    pub fn replace_tools_from(&self, source: &str, tools: Vec<Arc<dyn Tool>>) {
        {
            let mut map = self.tools.write().unwrap();
            map.retain(|_, t| t.spec().source != source);
            for t in tools {
                map.insert(t.spec().name, t);
            }
        }
        self.notify(RegistryChange::Tools);
    }

    pub fn tools(&self) -> Vec<Arc<dyn Tool>> {
        self.tools.read().unwrap().values().cloned().collect()
    }

    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        self.tools.read().unwrap().values().map(|t| t.spec()).collect()
    }

    // --- hooks -----------------------------------------------------------

    pub fn register_hook(&self, source: &str, hook: Arc<dyn Hook>) {
        self.hooks.write().unwrap().insert(hook.id(), (source.to_string(), hook));
        self.notify(RegistryChange::Hooks);
    }

    pub fn hooks(&self) -> Vec<Arc<dyn Hook>> {
        self.hooks.read().unwrap().values().map(|(_, h)| h.clone()).collect()
    }

    // --- prompt fragments ------------------------------------------------

    pub fn set_prompt_fragment(&self, source: &str, text: Option<String>) {
        {
            let mut map = self.prompt_fragments.write().unwrap();
            match text {
                Some(t) if !t.trim().is_empty() => {
                    map.insert(source.to_string(), t);
                }
                _ => {
                    map.remove(source);
                }
            }
        }
        self.notify(RegistryChange::PromptFragments);
    }

    pub fn prompt_fragments(&self) -> Vec<(String, String)> {
        self.prompt_fragments
            .read()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    // --- MCP servers -----------------------------------------------------

    pub fn set_mcp_servers(&self, source: &str, servers: Vec<McpServerSpec>) {
        {
            let mut map = self.mcp_servers.write().unwrap();
            if map.get(source) == Some(&servers) {
                return;
            }
            if servers.is_empty() {
                map.remove(source);
            } else {
                map.insert(source.to_string(), servers);
            }
        }
        self.notify(RegistryChange::McpServers);
    }

    pub fn mcp_servers(&self) -> Vec<McpServerSpec> {
        self.mcp_servers.read().unwrap().values().flatten().cloned().collect()
    }

    /// Remove everything an extension contributed (used when a plugin unloads).
    pub fn unregister_source(&self, source: &str) {
        self.tools.write().unwrap().retain(|_, t| t.spec().source != source);
        self.hooks.write().unwrap().retain(|_, (s, _)| s != source);
        let had_fragment = self.prompt_fragments.write().unwrap().remove(source).is_some();
        let had_mcp = self.mcp_servers.write().unwrap().remove(source).is_some();
        self.notify(RegistryChange::Tools);
        self.notify(RegistryChange::Hooks);
        if had_fragment {
            self.notify(RegistryChange::PromptFragments);
        }
        if had_mcp {
            self.notify(RegistryChange::McpServers);
        }
    }
}

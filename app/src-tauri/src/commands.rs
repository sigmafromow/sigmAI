use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sigmai_core::{ConversationInfo, Engine, ExtensionRegistry, ModelInfo, PermissionDecision, PromptConfig, ProviderStatus};
use sigmai_plugins::{PluginHost, PluginInfo};
use sigmai_store::{Conversation, Message, Panel, Store, now_ms};
use tauri::State;

use crate::permissions::UiPermissionBroker;

pub struct AppState {
    pub store: Arc<Store>,
    pub engine: Arc<Engine>,
    pub registry: Arc<ExtensionRegistry>,
    pub plugins: Arc<PluginHost>,
    pub permissions: Arc<UiPermissionBroker>,
    pub data_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub auto_approve: bool,
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    pub custom_instructions: String,
    pub disabled_plugins: Vec<String>,
}

pub const SETTINGS_KEY: &str = "app";

pub fn load_settings(store: &Store) -> Settings {
    store.get_setting(SETTINGS_KEY).ok().flatten().unwrap_or_default()
}

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn conv_info(c: &Conversation) -> ConversationInfo {
    ConversationInfo {
        id: c.id.clone(),
        provider_id: c.provider_id.clone(),
        model: c.model.clone(),
        workspaces: c.workspaces.clone(),
        provider_session_id: c.provider_session_id.clone(),
    }
}

fn get_conv(state: &AppState, id: &str) -> CmdResult<Conversation> {
    state
        .store
        .get_conversation(id)
        .map_err(err)?
        .ok_or_else(|| format!("conversation {id} not found"))
}

// --- app -------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: String,
    data_dir: PathBuf,
    plugins_dir: PathBuf,
    protocol_doc: Option<PathBuf>,
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        data_dir: state.data_dir.clone(),
        plugins_dir: state.plugins.user_plugin_dir(),
        protocol_doc: state.plugins.protocol_doc(),
    }
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    load_settings(&state.store)
}

#[tauri::command]
pub async fn save_settings(state: State<'_, AppState>, settings: Settings) -> CmdResult<Settings> {
    let old = load_settings(&state.store);
    state.store.set_setting(SETTINGS_KEY, &settings).map_err(err)?;
    state.permissions.set_auto_approve(settings.auto_approve);
    if old.custom_instructions != settings.custom_instructions {
        state.engine.set_prompt_config(PromptConfig {
            custom_instructions: settings.custom_instructions.clone(),
            ..state.engine.prompt_config()
        });
        state.engine.recycle_idle_sessions().await;
    }
    Ok(settings)
}

// --- providers ---------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    id: String,
    display_name: String,
    status: ProviderStatus,
}

#[tauri::command]
pub async fn list_providers(state: State<'_, AppState>) -> CmdResult<Vec<ProviderView>> {
    let mut out = Vec::new();
    for p in state.registry.providers() {
        out.push(ProviderView {
            id: p.id().to_string(),
            display_name: p.display_name().to_string(),
            status: p.status().await,
        });
    }
    Ok(out)
}

#[tauri::command]
pub async fn list_models(state: State<'_, AppState>, provider_id: String) -> CmdResult<Vec<ModelInfo>> {
    let p = state.registry.provider(&provider_id).ok_or("unknown provider")?;
    p.list_models().await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn sign_in_with_token(
    state: State<'_, AppState>,
    provider_id: String,
    token: String,
) -> CmdResult<ProviderStatus> {
    let p = state.registry.provider(&provider_id).ok_or("unknown provider")?;
    p.sign_in_with_token(token.trim().to_string()).await.map_err(|e| format!("{e:#}"))
}

// --- conversations -----------------------------------------------------------

#[tauri::command]
pub fn list_conversations(state: State<'_, AppState>) -> CmdResult<Vec<Conversation>> {
    state.store.list_conversations().map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationDetail {
    conversation: Conversation,
    messages: Vec<Message>,
    panels: Vec<Panel>,
    running: bool,
}

#[tauri::command]
pub fn get_conversation(state: State<'_, AppState>, id: String) -> CmdResult<ConversationDetail> {
    let conversation = get_conv(&state, &id)?;
    Ok(ConversationDetail {
        messages: state.store.list_messages(&id).map_err(err)?,
        panels: state.store.list_panels(&id).map_err(err)?,
        running: state.engine.is_running(&id),
        conversation,
    })
}

#[tauri::command]
pub fn create_conversation(state: State<'_, AppState>, workspaces: Option<Vec<PathBuf>>) -> CmdResult<Conversation> {
    let settings = load_settings(&state.store);
    let provider = settings
        .default_provider
        .filter(|p| state.registry.provider(p).is_some())
        .unwrap_or_else(|| sigmai_provider_copilot::PROVIDER_ID.to_string());
    state
        .store
        .create_conversation(&provider, settings.default_model, workspaces.unwrap_or_default())
        .map_err(err)
}

#[tauri::command]
pub async fn delete_conversation(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.engine.close_session(&id).await;
    state.store.delete_conversation(&id).map_err(err)
}

#[tauri::command]
pub fn rename_conversation(state: State<'_, AppState>, id: String, title: String) -> CmdResult<Conversation> {
    let mut c = get_conv(&state, &id)?;
    c.title = title.trim().to_string();
    state.store.update_conversation(&c).map_err(err)?;
    Ok(c)
}

#[tauri::command]
pub async fn set_conversation_workspaces(
    state: State<'_, AppState>,
    id: String,
    workspaces: Vec<PathBuf>,
) -> CmdResult<Conversation> {
    let mut c = get_conv(&state, &id)?;
    c.workspaces = workspaces;
    state.store.update_conversation(&c).map_err(err)?;
    // The working directory is fixed per provider session: reopen (resume) on next turn.
    state.engine.close_session(&id).await;
    Ok(c)
}

#[tauri::command]
pub fn set_conversation_model(state: State<'_, AppState>, id: String, model: Option<String>) -> CmdResult<Conversation> {
    let mut c = get_conv(&state, &id)?;
    c.model = model.filter(|m| !m.is_empty());
    state.store.update_conversation(&c).map_err(err)?;
    Ok(c)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    user_message: Message,
    assistant_message_id: String,
    conversation: Conversation,
}

#[tauri::command]
pub fn send_message(state: State<'_, AppState>, conversation_id: String, text: String) -> CmdResult<SendResult> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("message is empty".into());
    }
    let mut conv = get_conv(&state, &conversation_id)?;
    if conv.title == "New chat" {
        let first_line = text.lines().next().unwrap_or_default();
        conv.title = first_line.chars().take(60).collect();
        state.store.update_conversation(&conv).map_err(err)?;
    }
    let assistant_message_id = state
        .engine
        .send_message(conv_info(&conv), text.clone())
        .map_err(|e| format!("{e:#}"))?;
    let user_message = Message {
        id: uuid::Uuid::new_v4().to_string(),
        conversation_id: conversation_id.clone(),
        role: "user".into(),
        content: text,
        panel_id: None,
        tools: None,
        created_at: now_ms(),
    };
    state.store.add_message(&user_message).map_err(err)?;
    Ok(SendResult { user_message, assistant_message_id, conversation: conv })
}

#[tauri::command]
pub async fn cancel_turn(state: State<'_, AppState>, conversation_id: String) -> CmdResult<()> {
    state.engine.cancel(&conversation_id).await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn permission_reply(state: State<'_, AppState>, request_id: String, decision: PermissionDecision) -> bool {
    state.permissions.reply(&request_id, decision)
}

// --- plugins -----------------------------------------------------------------

#[tauri::command]
pub async fn list_plugins(state: State<'_, AppState>) -> CmdResult<Vec<PluginInfo>> {
    Ok(state.plugins.list().await)
}

#[tauri::command]
pub async fn reload_plugins(state: State<'_, AppState>, id: Option<String>) -> CmdResult<Vec<PluginInfo>> {
    state.plugins.reload(id.as_deref()).await;
    Ok(state.plugins.list().await)
}

#[tauri::command]
pub async fn set_plugin_enabled(state: State<'_, AppState>, id: String, enabled: bool) -> CmdResult<Vec<PluginInfo>> {
    state.plugins.set_enabled(&id, enabled).await;
    let mut settings = load_settings(&state.store);
    settings.disabled_plugins = state.plugins.disabled().into_iter().collect();
    settings.disabled_plugins.sort();
    state.store.set_setting(SETTINGS_KEY, &settings).map_err(err)?;
    Ok(state.plugins.list().await)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolView {
    name: String,
    description: String,
    source: String,
}

#[tauri::command]
pub fn list_tools(state: State<'_, AppState>) -> Vec<ToolView> {
    state
        .registry
        .tool_specs()
        .into_iter()
        .map(|t| ToolView { name: t.name, description: t.description, source: t.source })
        .collect()
}

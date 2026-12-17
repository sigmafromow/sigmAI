import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

// ---- backend types (mirror the Rust structs, camelCase) ----

export interface Conversation {
  id: string
  title: string
  providerId: string
  model: string | null
  workspaces: string[]
  providerSessionId: string | null
  createdAt: number
  updatedAt: number
}

export type ToolStatus = 'started' | 'succeeded' | 'failed'

export interface ToolActivity {
  id: string
  name: string
  status: ToolStatus
  detail?: string | null
  error?: string | null
}

export interface Message {
  id: string
  conversationId: string
  role: 'user' | 'assistant' | 'error'
  content: string
  panelId: string | null
  tools: ToolActivity[] | null
  createdAt: number
}

export interface Panel {
  id: string
  conversationId: string
  messageId: string
  title: string | null
  content: string
  createdAt: number
}

export interface ConversationDetail {
  conversation: Conversation
  messages: Message[]
  panels: Panel[]
  running: boolean
}

export interface ProviderStatus {
  connected: boolean
  account: string | null
  message: string | null
}

export interface ProviderView {
  id: string
  displayName: string
  status: ProviderStatus
}

export interface ModelInfo {
  id: string
  name: string
}

export interface Settings {
  autoApprove: boolean
  defaultProvider: string | null
  defaultModel: string | null
  customInstructions: string
  disabledPlugins: string[]
}

export type PluginStatus = 'running' | 'configured' | 'disabled' | 'error' | 'stopped'

export interface PluginInfo {
  id: string
  name: string
  version: string
  description: string
  kind: 'process' | 'mcp'
  dir: string
  enabled: boolean
  status: PluginStatus
  error: string | null
  tools: string[]
  logs: string[]
}

export interface ToolView {
  name: string
  description: string
  source: string
}

export interface AppInfo {
  version: string
  dataDir: string
  pluginsDir: string
  protocolDoc: string | null
}

export type PermissionDecision = 'approve' | 'approveAlways' | 'deny'

export type AppEvent =
  | { type: 'turnStarted'; conversationId: string; messageId: string }
  | { type: 'chatDelta'; conversationId: string; messageId: string; delta: string }
  | { type: 'panelOpen'; conversationId: string; messageId: string; panelId: string; title: string | null }
  | { type: 'panelDelta'; conversationId: string; panelId: string; delta: string }
  | { type: 'reasoningDelta'; conversationId: string; messageId: string; delta: string }
  | {
      type: 'toolActivity'
      conversationId: string
      messageId: string
      toolCallId: string
      toolName: string
      status: ToolStatus
      detail: string | null
    }
  | {
      type: 'turnCompleted'
      conversationId: string
      messageId: string
      chatText: string
      panel: { id: string; title: string | null; content: string } | null
    }
  | { type: 'turnError'; conversationId: string; messageId: string; error: string }
  | { type: 'sessionBound'; conversationId: string; providerSessionId: string }
  | {
      type: 'permissionRequested'
      requestId: string
      conversationId: string | null
      kind: string
      summary: string
      details: unknown
    }
  | { type: 'pluginsChanged' }
  | { type: 'providerStatusChanged'; providerId: string }

// ---- commands ----

export const api = {
  appInfo: () => invoke<AppInfo>('app_info'),
  getSettings: () => invoke<Settings>('get_settings'),
  saveSettings: (settings: Settings) => invoke<Settings>('save_settings', { settings }),

  listProviders: () => invoke<ProviderView[]>('list_providers'),
  listModels: (providerId: string) => invoke<ModelInfo[]>('list_models', { providerId }),
  signInWithToken: (providerId: string, token: string) =>
    invoke<ProviderStatus>('sign_in_with_token', { providerId, token }),

  listConversations: () => invoke<Conversation[]>('list_conversations'),
  getConversation: (id: string) => invoke<ConversationDetail>('get_conversation', { id }),
  createConversation: (workspaces?: string[]) => invoke<Conversation>('create_conversation', { workspaces }),
  deleteConversation: (id: string) => invoke<void>('delete_conversation', { id }),
  renameConversation: (id: string, title: string) => invoke<Conversation>('rename_conversation', { id, title }),
  setWorkspaces: (id: string, workspaces: string[]) =>
    invoke<Conversation>('set_conversation_workspaces', { id, workspaces }),
  setModel: (id: string, model: string | null) => invoke<Conversation>('set_conversation_model', { id, model }),
  sendMessage: (conversationId: string, text: string) =>
    invoke<{ userMessage: Message; assistantMessageId: string; conversation: Conversation }>('send_message', {
      conversationId,
      text,
    }),
  cancelTurn: (conversationId: string) => invoke<void>('cancel_turn', { conversationId }),
  permissionReply: (requestId: string, decision: PermissionDecision) =>
    invoke<boolean>('permission_reply', { requestId, decision }),

  listPlugins: () => invoke<PluginInfo[]>('list_plugins'),
  reloadPlugins: (id?: string) => invoke<PluginInfo[]>('reload_plugins', { id }),
  setPluginEnabled: (id: string, enabled: boolean) => invoke<PluginInfo[]>('set_plugin_enabled', { id, enabled }),
  listTools: () => invoke<ToolView[]>('list_tools'),
}

export function onAppEvent(handler: (e: AppEvent) => void): Promise<UnlistenFn> {
  return listen<AppEvent>('sigmai://event', (e) => handler(e.payload))
}

export function errorText(e: unknown): string {
  return typeof e === 'string' ? e : e instanceof Error ? e.message : JSON.stringify(e)
}

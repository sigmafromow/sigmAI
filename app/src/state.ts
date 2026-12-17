import type { AppEvent, Conversation, ConversationDetail, Message, Panel, ToolActivity } from './api'

export interface UiMessage extends Message {
  streaming?: boolean
  reasoning?: string
}

export interface UiPanel extends Panel {
  streaming?: boolean
}

export interface ConvView {
  messages: UiMessage[]
  panels: Record<string, UiPanel>
  openTabs: string[]
  activeTab: string | null
  running: boolean
}

export interface PermissionPrompt {
  requestId: string
  conversationId: string | null
  kind: string
  summary: string
  details: unknown
}

export interface State {
  conversations: Conversation[]
  activeId: string | null
  views: Record<string, ConvView>
  panelVisible: boolean
  permissions: PermissionPrompt[]
}

export const initialState: State = {
  conversations: [],
  activeId: null,
  views: {},
  panelVisible: false,
  permissions: [],
}

export type Action =
  | { type: 'conversations'; list: Conversation[] }
  | { type: 'upsertConversation'; conversation: Conversation }
  | { type: 'removeConversation'; id: string }
  | { type: 'setActive'; id: string | null }
  | { type: 'loaded'; detail: ConversationDetail }
  | { type: 'userMessage'; message: Message; assistantMessageId: string }
  | { type: 'event'; event: AppEvent }
  | { type: 'openPanel'; conversationId: string; panelId: string }
  | { type: 'closeTab'; conversationId: string; panelId: string }
  | { type: 'setPanelVisible'; visible: boolean }
  | { type: 'resolvePermission'; requestId: string }
  | { type: 'localError'; conversationId: string; error: string }

const emptyView = (): ConvView => ({ messages: [], panels: {}, openTabs: [], activeTab: null, running: false })

function updateView(state: State, id: string, fn: (v: ConvView) => ConvView): State {
  const current = state.views[id]
  if (!current) return state // not loaded: it will be fetched (persisted) on open
  return { ...state, views: { ...state.views, [id]: fn(current) } }
}

function updateMessage(v: ConvView, id: string, fn: (m: UiMessage) => UiMessage): ConvView {
  let found = false
  const messages = v.messages.map((m) => {
    if (m.id !== id) return m
    found = true
    return fn(m)
  })
  if (!found) {
    messages.push(
      fn({
        id,
        conversationId: '',
        role: 'assistant',
        content: '',
        panelId: null,
        tools: [],
        createdAt: Date.now(),
        streaming: true,
      }),
    )
  }
  return { ...v, messages }
}

function openTab(v: ConvView, panelId: string): ConvView {
  const openTabs = v.openTabs.includes(panelId) ? v.openTabs : [...v.openTabs, panelId]
  return { ...v, openTabs, activeTab: panelId }
}

function upsertTool(tools: ToolActivity[] | null, t: ToolActivity): ToolActivity[] {
  const list = tools ?? []
  const i = list.findIndex((x) => x.id === t.id)
  if (i < 0) return [...list, t]
  const copy = [...list]
  copy[i] = { ...copy[i], status: t.status, error: t.status === 'failed' ? t.detail : copy[i].error }
  return copy
}

function applyEvent(state: State, e: AppEvent): State {
  switch (e.type) {
    case 'turnStarted':
      return updateView(state, e.conversationId, (v) => ({
        ...updateMessage(v, e.messageId, (m) => ({ ...m, conversationId: e.conversationId, streaming: true })),
        running: true,
      }))
    case 'chatDelta':
      return updateView(state, e.conversationId, (v) =>
        updateMessage(v, e.messageId, (m) => ({ ...m, content: m.content + e.delta })),
      )
    case 'reasoningDelta':
      return updateView(state, e.conversationId, (v) =>
        updateMessage(v, e.messageId, (m) => ({ ...m, reasoning: (m.reasoning ?? '') + e.delta })),
      )
    case 'toolActivity':
      return updateView(state, e.conversationId, (v) =>
        updateMessage(v, e.messageId, (m) => ({
          ...m,
          tools: upsertTool(m.tools, { id: e.toolCallId, name: e.toolName, status: e.status, detail: e.detail }),
        })),
      )
    case 'panelOpen': {
      const next = updateView(state, e.conversationId, (v) => {
        const panel: UiPanel = {
          id: e.panelId,
          conversationId: e.conversationId,
          messageId: e.messageId,
          title: e.title,
          content: '',
          createdAt: Date.now(),
          streaming: true,
        }
        const withMsg = updateMessage(v, e.messageId, (m) => ({ ...m, panelId: e.panelId }))
        return openTab({ ...withMsg, panels: { ...withMsg.panels, [e.panelId]: panel } }, e.panelId)
      })
      return e.conversationId === state.activeId ? { ...next, panelVisible: true } : next
    }
    case 'panelDelta':
      return updateView(state, e.conversationId, (v) => {
        const p = v.panels[e.panelId]
        if (!p) return v
        return { ...v, panels: { ...v.panels, [e.panelId]: { ...p, content: p.content + e.delta } } }
      })
    case 'turnCompleted':
      return updateView(state, e.conversationId, (v) => {
        let next = updateMessage(v, e.messageId, (m) => ({
          ...m,
          content: e.chatText,
          panelId: e.panel?.id ?? m.panelId,
          streaming: false,
        }))
        if (e.panel) {
          const p = next.panels[e.panel.id]
          next = {
            ...next,
            panels: {
              ...next.panels,
              [e.panel.id]: {
                ...(p ?? {
                  id: e.panel.id,
                  conversationId: e.conversationId,
                  messageId: e.messageId,
                  createdAt: Date.now(),
                }),
                title: e.panel.title,
                content: e.panel.content,
                streaming: false,
              },
            },
          }
        }
        return { ...next, running: false }
      })
    case 'turnError':
      return updateView(state, e.conversationId, (v) => ({
        ...updateMessage(v, e.messageId, (m) => ({
          ...m,
          role: m.content ? m.role : 'error',
          content: m.content ? `${m.content}\n\n⚠️ ${e.error}` : e.error,
          streaming: false,
        })),
        running: false,
      }))
    case 'permissionRequested':
      return {
        ...state,
        permissions: [
          ...state.permissions,
          {
            requestId: e.requestId,
            conversationId: e.conversationId,
            kind: e.kind,
            summary: e.summary,
            details: e.details,
          },
        ],
      }
    case 'sessionBound':
      return {
        ...state,
        conversations: state.conversations.map((c) =>
          c.id === e.conversationId ? { ...c, providerSessionId: e.providerSessionId } : c,
        ),
      }
    default:
      return state
  }
}

export function reducer(state: State, a: Action): State {
  switch (a.type) {
    case 'conversations':
      return { ...state, conversations: a.list }
    case 'upsertConversation': {
      const exists = state.conversations.some((c) => c.id === a.conversation.id)
      const conversations = exists
        ? state.conversations.map((c) => (c.id === a.conversation.id ? a.conversation : c))
        : [a.conversation, ...state.conversations]
      return { ...state, conversations }
    }
    case 'removeConversation': {
      const views = { ...state.views }
      delete views[a.id]
      return {
        ...state,
        views,
        conversations: state.conversations.filter((c) => c.id !== a.id),
        activeId: state.activeId === a.id ? null : state.activeId,
      }
    }
    case 'setActive': {
      const view = a.id ? state.views[a.id] : undefined
      return { ...state, activeId: a.id, panelVisible: !!view && view.openTabs.length > 0 && state.panelVisible }
    }
    case 'loaded': {
      const { conversation, messages, panels, running } = a.detail
      const existing = state.views[conversation.id]
      // Keep the live view if a stream is in flight (it has data the DB doesn't yet).
      if (existing && existing.running) return state
      const view: ConvView = {
        ...emptyView(),
        ...(existing ? { openTabs: existing.openTabs, activeTab: existing.activeTab } : {}),
        messages,
        panels: Object.fromEntries(panels.map((p) => [p.id, p])),
        running,
      }
      return { ...state, views: { ...state.views, [conversation.id]: view } }
    }
    case 'userMessage':
      return updateView(state, a.message.conversationId, (v) => {
        const withUser = { ...v, messages: [...v.messages.filter((m) => m.id !== a.assistantMessageId), a.message] }
        // Keep the assistant placeholder after the user message (events may have arrived first).
        const placeholder = v.messages.find((m) => m.id === a.assistantMessageId)
        return {
          ...updateMessage(
            placeholder ? { ...withUser, messages: [...withUser.messages, placeholder] } : withUser,
            a.assistantMessageId,
            (m) => ({ ...m, conversationId: a.message.conversationId, streaming: m.streaming ?? true }),
          ),
          running: true,
        }
      })
    case 'event':
      return applyEvent(state, a.event)
    case 'openPanel':
      return { ...updateView(state, a.conversationId, (v) => openTab(v, a.panelId)), panelVisible: true }
    case 'closeTab': {
      const next = updateView(state, a.conversationId, (v) => {
        const openTabs = v.openTabs.filter((t) => t !== a.panelId)
        const activeTab = v.activeTab === a.panelId ? (openTabs[openTabs.length - 1] ?? null) : v.activeTab
        return { ...v, openTabs, activeTab }
      })
      const v = next.views[a.conversationId]
      return { ...next, panelVisible: next.panelVisible && !!v && v.openTabs.length > 0 }
    }
    case 'setPanelVisible':
      return { ...state, panelVisible: a.visible }
    case 'resolvePermission':
      return { ...state, permissions: state.permissions.filter((p) => p.requestId !== a.requestId) }
    case 'localError':
      return updateView(state, a.conversationId, (v) => ({
        ...v,
        running: false,
        messages: [
          ...v.messages,
          {
            id: crypto.randomUUID(),
            conversationId: a.conversationId,
            role: 'error',
            content: a.error,
            panelId: null,
            tools: null,
            createdAt: Date.now(),
          },
        ],
      }))
  }
}

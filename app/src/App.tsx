import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from 'react'
import { api, errorText, onAppEvent, type ModelInfo, type PermissionDecision, type ProviderView } from './api'
import { ChatPane } from './components/ChatPane'
import { PermissionDialog } from './components/PermissionDialog'
import { SettingsModal } from './components/SettingsModal'
import { SidePanel } from './components/SidePanel'
import { Sidebar } from './components/Sidebar'
import { initialState, reducer } from './state'

export default function App() {
  const [state, dispatch] = useReducer(reducer, initialState)
  const [providers, setProviders] = useState<ProviderView[]>([])
  const [models, setModels] = useState<ModelInfo[]>([])
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [pluginsVersion, setPluginsVersion] = useState(0)
  const stateRef = useRef(state)
  useEffect(() => {
    stateRef.current = state
  }, [state])

  const active = state.conversations.find((c) => c.id === state.activeId)
  const activeView = state.activeId ? state.views[state.activeId] : undefined
  const copilot = providers.find((p) => p.id === 'copilot')

  const refreshProviders = useCallback(async () => {
    try {
      const list = await api.listProviders()
      setProviders(list)
      const connected = list.find((p) => p.status.connected)
      if (connected) setModels(await api.listModels(connected.id))
    } catch (e) {
      console.error(e)
    }
  }, [])

  const loadConversation = useCallback(async (id: string) => {
    try {
      dispatch({ type: 'loaded', detail: await api.getConversation(id) })
    } catch (e) {
      console.error(e)
    }
  }, [])

  const select = useCallback(
    (id: string) => {
      dispatch({ type: 'setActive', id })
      if (!stateRef.current.views[id]) void loadConversation(id)
    },
    [loadConversation],
  )

  const newChat = useCallback(async () => {
    // Carry the current workspace into the new chat — the usual flow when working on one project.
    const current = stateRef.current.conversations.find((c) => c.id === stateRef.current.activeId)
    const c = await api.createConversation(current?.workspaces ?? [])
    dispatch({ type: 'upsertConversation', conversation: c })
    dispatch({ type: 'loaded', detail: { conversation: c, messages: [], panels: [], running: false } })
    dispatch({ type: 'setActive', id: c.id })
  }, [])

  // Initial load + event subscription.
  useEffect(() => {
    let unlisten: (() => void) | undefined
    let cancelled = false
    void onAppEvent((event) => {
      dispatch({ type: 'event', event })
      if (event.type === 'pluginsChanged') setPluginsVersion((v) => v + 1)
      if (event.type === 'providerStatusChanged') void refreshProviders()
      if (event.type === 'turnCompleted' || event.type === 'turnError') {
        void api.listConversations().then((list) => dispatch({ type: 'conversations', list }))
      }
    }).then((u) => (cancelled ? u() : (unlisten = u)))

    void (async () => {
      const list = await api.listConversations()
      if (cancelled) return
      dispatch({ type: 'conversations', list })
      if (list.length > 0) {
        dispatch({ type: 'setActive', id: list[0].id })
        void loadConversation(list[0].id)
      } else {
        await newChat()
      }
    })()
    void refreshProviders()
    return () => {
      cancelled = true
      unlisten?.()
    }
  }, [loadConversation, newChat, refreshProviders])

  // Keyboard shortcuts.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.metaKey && !e.ctrlKey) return
      if (e.key === 'n') {
        e.preventDefault()
        void newChat()
      } else if (e.key === ',') {
        e.preventDefault()
        setSettingsOpen(true)
      } else if (e.key === '\\') {
        e.preventDefault()
        dispatch({ type: 'setPanelVisible', visible: !stateRef.current.panelVisible })
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [newChat])

  const send = async (text: string) => {
    if (!active) return
    try {
      const res = await api.sendMessage(active.id, text)
      dispatch({ type: 'upsertConversation', conversation: res.conversation })
      dispatch({ type: 'userMessage', message: res.userMessage, assistantMessageId: res.assistantMessageId })
    } catch (e) {
      dispatch({ type: 'localError', conversationId: active.id, error: errorText(e) })
    }
  }

  const decide = async (requestId: string, decision: PermissionDecision) => {
    dispatch({ type: 'resolvePermission', requestId })
    await api.permissionReply(requestId, decision)
  }

  const runningIds = useMemo(
    () => new Set(Object.entries(state.views).filter(([, v]) => v.running).map(([id]) => id)),
    [state.views],
  )

  const permission = state.permissions[0]
  const showPanel = state.panelVisible && !!activeView && activeView.openTabs.length > 0

  return (
    <div className="app">
      <Sidebar
        conversations={state.conversations}
        activeId={state.activeId}
        runningIds={runningIds}
        onSelect={select}
        onNew={newChat}
        onDelete={async (id) => {
          await api.deleteConversation(id)
          dispatch({ type: 'removeConversation', id })
        }}
        onSettings={() => setSettingsOpen(true)}
        connection={{
          ok: !!copilot?.status.connected,
          label: copilot
            ? copilot.status.connected
              ? `Copilot · ${copilot.status.account ?? 'connected'}`
              : 'Copilot · not connected'
            : 'Connecting…',
        }}
      />
      <main className="main">
        {active ? (
          <ChatPane
            conversation={active}
            view={activeView}
            models={models}
            connected={!!copilot?.status.connected}
            onSend={send}
            onCancel={() => api.cancelTurn(active.id)}
            onOpenPanel={(panelId) => dispatch({ type: 'openPanel', conversationId: active.id, panelId })}
            onSetWorkspaces={async (ws) =>
              dispatch({ type: 'upsertConversation', conversation: await api.setWorkspaces(active.id, ws) })
            }
            onSetModel={async (m) => dispatch({ type: 'upsertConversation', conversation: await api.setModel(active.id, m) })}
            onRename={async (t) =>
              dispatch({ type: 'upsertConversation', conversation: await api.renameConversation(active.id, t) })
            }
            onTogglePanel={() => dispatch({ type: 'setPanelVisible', visible: !state.panelVisible })}
            panelVisible={showPanel}
            hasPanels={!!activeView && activeView.openTabs.length > 0}
          />
        ) : (
          <div className="empty">
            <div className="empty-logo">σ</div>
            <button className="btn btn-primary" onClick={newChat}>
              Start a conversation
            </button>
          </div>
        )}
        {showPanel && active && activeView && (
          <SidePanel
            view={activeView}
            onSelectTab={(panelId) => dispatch({ type: 'openPanel', conversationId: active.id, panelId })}
            onCloseTab={(panelId) => dispatch({ type: 'closeTab', conversationId: active.id, panelId })}
            onClose={() => dispatch({ type: 'setPanelVisible', visible: false })}
            onJumpToMessage={(messageId) =>
              document
                .querySelector(`[data-message-id="${messageId}"]`)
                ?.scrollIntoView({ behavior: 'smooth', block: 'center' })
            }
          />
        )}
      </main>
      {settingsOpen && (
        <SettingsModal
          providers={providers}
          models={models}
          pluginsVersion={pluginsVersion}
          onClose={() => setSettingsOpen(false)}
          onProvidersChanged={refreshProviders}
        />
      )}
      {permission && (
        <PermissionDialog
          prompt={permission}
          queued={state.permissions.length}
          conversationTitle={state.conversations.find((c) => c.id === permission.conversationId)?.title}
          onDecide={(d) => decide(permission.requestId, d)}
        />
      )}
    </div>
  )
}

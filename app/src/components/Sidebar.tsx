import type { Conversation } from '../api'

interface Props {
  conversations: Conversation[]
  activeId: string | null
  runningIds: Set<string>
  onSelect: (id: string) => void
  onNew: () => void
  onDelete: (id: string) => void
  onSettings: () => void
  connection: { label: string; ok: boolean }
}

export function Sidebar({ conversations, activeId, runningIds, onSelect, onNew, onDelete, onSettings, connection }: Props) {
  return (
    <aside className="sidebar">
      <div className="sidebar-header">
        <span className="brand">
          sigm<span className="brand-ai">AI</span>
        </span>
        <button className="btn btn-primary btn-sm" onClick={onNew} title="New chat (⌘N)">
          + New
        </button>
      </div>
      <nav className="conv-list">
        {conversations.length === 0 && <div className="muted pad">No conversations yet.</div>}
        {conversations.map((c) => (
          <div
            key={c.id}
            className={`conv-item ${c.id === activeId ? 'active' : ''}`}
            onClick={() => onSelect(c.id)}
            title={c.workspaces.join('\n') || c.title}
          >
            <span className="conv-title">
              {runningIds.has(c.id) && <span className="dot-pulse" />}
              {c.title}
            </span>
            <button
              className="icon-btn conv-delete"
              title="Delete conversation"
              onClick={(e) => {
                e.stopPropagation()
                if (confirm(`Delete "${c.title}"?`)) onDelete(c.id)
              }}
            >
              ×
            </button>
          </div>
        ))}
      </nav>
      <div className="sidebar-footer">
        <button className="settings-btn" onClick={onSettings} title="Settings (⌘,)">
          <span className={`status-dot ${connection.ok ? 'ok' : 'bad'}`} />
          <span className="truncate">{connection.label}</span>
          <span className="gear">⚙</span>
        </button>
      </div>
    </aside>
  )
}

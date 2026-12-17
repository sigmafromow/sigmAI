import { open } from '@tauri-apps/plugin-dialog'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { Conversation, ModelInfo } from '../api'
import type { ConvView } from '../state'
import { MessageBubble } from './MessageBubble'

interface Props {
  conversation: Conversation
  view: ConvView | undefined
  models: ModelInfo[]
  connected: boolean
  onSend: (text: string) => void
  onCancel: () => void
  onOpenPanel: (panelId: string) => void
  onSetWorkspaces: (ws: string[]) => void
  onSetModel: (model: string | null) => void
  onRename: (title: string) => void
  onTogglePanel: () => void
  panelVisible: boolean
  hasPanels: boolean
}

function folderName(p: string) {
  return p.split('/').filter(Boolean).pop() ?? p
}

export function ChatPane(props: Props) {
  const { conversation, view, models } = props
  const [text, setText] = useState('')
  const [editingTitle, setEditingTitle] = useState(false)
  const listRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const stickToBottom = useRef(true)
  const running = view?.running ?? false

  useEffect(() => {
    inputRef.current?.focus()
    stickToBottom.current = true
  }, [conversation.id])

  useLayoutEffect(() => {
    const el = listRef.current
    if (el && stickToBottom.current) el.scrollTop = el.scrollHeight
  }, [view?.messages])

  const onScroll = () => {
    const el = listRef.current
    if (el) stickToBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80
  }

  const submit = () => {
    const t = text.trim()
    if (!t || running) return
    props.onSend(t)
    setText('')
    stickToBottom.current = true
  }

  const addFolders = async () => {
    const picked = await open({ directory: true, multiple: true, title: 'Add folders for the AI to work in' })
    if (!picked) return
    const list = Array.isArray(picked) ? picked : [picked]
    const next = [...conversation.workspaces, ...list.filter((p) => !conversation.workspaces.includes(p))]
    props.onSetWorkspaces(next)
  }

  const makePrimary = (p: string) =>
    props.onSetWorkspaces([p, ...conversation.workspaces.filter((w) => w !== p)])

  return (
    <section className="chat">
      <header className="chat-header">
        {editingTitle ? (
          <input
            className="title-input"
            autoFocus
            defaultValue={conversation.title}
            onBlur={(e) => {
              setEditingTitle(false)
              if (e.target.value.trim() && e.target.value !== conversation.title) props.onRename(e.target.value)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter') (e.target as HTMLInputElement).blur()
              if (e.key === 'Escape') setEditingTitle(false)
            }}
          />
        ) : (
          <h1 className="chat-title" onDoubleClick={() => setEditingTitle(true)} title="Double-click to rename">
            {conversation.title}
          </h1>
        )}
        <div className="header-actions">
          <select
            className="select"
            value={conversation.model ?? ''}
            onChange={(e) => props.onSetModel(e.target.value || null)}
            title="Model"
          >
            <option value="">Default model</option>
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name}
              </option>
            ))}
            {conversation.model && !models.some((m) => m.id === conversation.model) && (
              <option value={conversation.model}>{conversation.model}</option>
            )}
          </select>
          {props.hasPanels && (
            <button className="btn btn-sm" onClick={props.onTogglePanel} title="Toggle side panel (⌘\)">
              {props.panelVisible ? 'Hide panel' : 'Show panel'}
            </button>
          )}
        </div>
      </header>

      <div className="workspace-bar">
        <span className="muted small">Workspace:</span>
        {conversation.workspaces.length === 0 && <span className="muted small">none — the AI uses its default folder</span>}
        {conversation.workspaces.map((w, i) => (
          <span
            key={w}
            className={`chip ${i === 0 ? 'chip-primary' : ''}`}
            title={i === 0 ? `${w}\n(working directory)` : `${w}\nClick to make working directory`}
            onClick={() => i !== 0 && makePrimary(w)}
          >
            {i === 0 && '★ '}
            {folderName(w)}
            <button
              className="chip-x"
              onClick={(e) => {
                e.stopPropagation()
                props.onSetWorkspaces(conversation.workspaces.filter((x) => x !== w))
              }}
            >
              ×
            </button>
          </span>
        ))}
        <button className="link-btn small" onClick={addFolders}>
          + Add folder
        </button>
      </div>

      <div className="messages" ref={listRef} onScroll={onScroll}>
        {!view && <div className="muted pad">Loading…</div>}
        {view && view.messages.length === 0 && (
          <div className="empty">
            <div className="empty-logo">σ</div>
            <p>Ask anything. Short answers land here; full details open in the side panel.</p>
            {!props.connected && <p className="danger small">Not connected — open Settings to sign in to GitHub Copilot.</p>}
          </div>
        )}
        {view?.messages.map((m) => (
          <MessageBubble
            key={m.id}
            message={m}
            panel={m.panelId ? view.panels[m.panelId] : undefined}
            onOpenPanel={props.onOpenPanel}
          />
        ))}
      </div>

      <div className="composer">
        <textarea
          ref={inputRef}
          value={text}
          rows={Math.min(8, Math.max(1, text.split('\n').length))}
          placeholder={running ? 'Working… (type your next message)' : 'Message sigmAI…'}
          title="Enter to send · Shift+Enter for a new line"
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault()
              submit()
            }
          }}
        />
        {running ? (
          <button className="btn btn-danger" onClick={props.onCancel}>
            Stop
          </button>
        ) : (
          <button className="btn btn-primary" onClick={submit} disabled={!text.trim()}>
            Send
          </button>
        )}
      </div>
    </section>
  )
}

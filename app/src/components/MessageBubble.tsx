import { useState } from 'react'
import type { UiMessage, UiPanel } from '../state'
import { Markdown } from './Markdown'

interface Props {
  message: UiMessage
  panel?: UiPanel
  onOpenPanel: (panelId: string) => void
}

const ICON = { started: '◌', succeeded: '✓', failed: '✗' } as const

function ToolList({ message }: { message: UiMessage }) {
  const tools = message.tools ?? []
  const [open, setOpen] = useState(false)
  if (tools.length === 0) return null
  const running = tools.filter((t) => t.status === 'started')
  const failed = tools.filter((t) => t.status === 'failed').length
  return (
    <div className="tools">
      <button className="link-btn tools-toggle" onClick={() => setOpen(!open)}>
        {open ? '▾' : '▸'} {tools.length} tool call{tools.length === 1 ? '' : 's'}
        {failed > 0 && <span className="danger"> · {failed} failed</span>}
        {message.streaming && running.length > 0 && <span className="muted"> · running {running[running.length - 1].name}</span>}
      </button>
      {open && (
        <ul className="tool-list">
          {tools.map((t) => (
            <li key={t.id} className={`tool tool-${t.status}`}>
              <span className="tool-icon">{ICON[t.status]}</span>
              <code>{t.name}</code>
              {t.detail && <span className="muted truncate"> {t.detail}</span>}
              {t.error && <div className="danger small">{t.error}</div>}
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

export function MessageBubble({ message, panel, onOpenPanel }: Props) {
  if (message.role === 'user') {
    return (
      <div className="msg msg-user" data-message-id={message.id}>
        <div className="bubble">{message.content}</div>
      </div>
    )
  }
  if (message.role === 'error') {
    return (
      <div className="msg msg-error" data-message-id={message.id}>
        <div className="bubble">⚠️ {message.content}</div>
      </div>
    )
  }

  const thinking = message.streaming && !message.content.trim()
  const reasoningTail = message.reasoning?.trim().slice(-180)
  return (
    <div className="msg msg-assistant" data-message-id={message.id}>
      <div className="avatar">σ</div>
      <div className="msg-body">
        {thinking ? (
          <div className="thinking">
            <span className="dots">
              <i />
              <i />
              <i />
            </span>
            <span className="muted">{reasoningTail ? `…${reasoningTail}` : 'Thinking'}</span>
          </div>
        ) : (
          <div className={`bubble ${message.streaming ? 'streaming' : ''}`}>
            <Markdown text={message.content} highlight={false} />
          </div>
        )}
        <ToolList message={message} />
        {message.panelId && (
          <button className="panel-link" onClick={() => onOpenPanel(message.panelId!)}>
            <span>📄</span>
            <span className="truncate">{panel?.title || 'Full response'}</span>
            {panel?.streaming && <span className="dot-pulse" />}
            <span className="muted">Open →</span>
          </button>
        )}
      </div>
    </div>
  )
}

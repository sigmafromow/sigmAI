import { useCallback, useEffect, useRef, useState } from 'react'
import type { ConvView } from '../state'
import { Markdown } from './Markdown'

interface Props {
  view: ConvView
  onSelectTab: (panelId: string) => void
  onCloseTab: (panelId: string) => void
  onClose: () => void
  onJumpToMessage: (messageId: string) => void
}

const MIN = 320
const KEY = 'sigmai.panelWidth'

function tabTitle(title: string | null | undefined, content: string) {
  if (title) return title
  const heading = /^#{1,3}\s+(.+)$/m.exec(content)?.[1]
  return heading?.slice(0, 40) || 'Response'
}

export function SidePanel({ view, onSelectTab, onCloseTab, onClose, onJumpToMessage }: Props) {
  const [width, setWidth] = useState(() => Number(localStorage.getItem(KEY)) || Math.round(window.innerWidth * 0.45))
  const dragging = useRef(false)
  const bodyRef = useRef<HTMLDivElement>(null)
  const active = view.activeTab ? view.panels[view.activeTab] : undefined

  const onMove = useCallback((e: MouseEvent) => {
    if (!dragging.current) return
    const w = Math.min(window.innerWidth - 420, Math.max(MIN, window.innerWidth - e.clientX))
    setWidth(w)
  }, [])

  const onUp = useCallback(() => {
    if (!dragging.current) return
    dragging.current = false
    document.body.classList.remove('resizing')
    setWidth((w) => {
      localStorage.setItem(KEY, String(w))
      return w
    })
  }, [])

  useEffect(() => {
    window.addEventListener('mousemove', onMove)
    window.addEventListener('mouseup', onUp)
    return () => {
      window.removeEventListener('mousemove', onMove)
      window.removeEventListener('mouseup', onUp)
    }
  }, [onMove, onUp])

  useEffect(() => {
    bodyRef.current?.scrollTo({ top: 0 })
  }, [view.activeTab])

  const copyAll = () => active && navigator.clipboard.writeText(active.content)

  return (
    <aside className="side-panel" style={{ width }}>
      <div
        className="resize-handle"
        onMouseDown={() => {
          dragging.current = true
          document.body.classList.add('resizing')
        }}
      />
      <div className="tabs">
        <div className="tab-strip">
          {view.openTabs.map((id) => {
            const p = view.panels[id]
            if (!p) return null
            return (
              <div
                key={id}
                className={`tab ${id === view.activeTab ? 'active' : ''}`}
                onClick={() => onSelectTab(id)}
                title={tabTitle(p.title, p.content)}
              >
                {p.streaming && <span className="dot-pulse" />}
                <span className="truncate">{tabTitle(p.title, p.content)}</span>
                <button
                  className="tab-x"
                  onClick={(e) => {
                    e.stopPropagation()
                    onCloseTab(id)
                  }}
                >
                  ×
                </button>
              </div>
            )
          })}
        </div>
        <div className="tab-actions">
          {active && (
            <>
              <button className="link-btn small" onClick={() => onJumpToMessage(active.messageId)} title="Show in chat">
                ↖ chat
              </button>
              <button className="link-btn small" onClick={copyAll}>
                Copy
              </button>
            </>
          )}
          <button className="icon-btn" onClick={onClose} title="Hide panel (⌘\)">
            ⟩
          </button>
        </div>
      </div>
      <div className="panel-body" ref={bodyRef}>
        {active ? (
          <>
            {active.title && <h1 className="panel-title">{active.title}</h1>}
            <Markdown text={active.content} />
            {active.streaming && <span className="cursor" />}
          </>
        ) : (
          <div className="muted pad">No document selected.</div>
        )}
      </div>
    </aside>
  )
}

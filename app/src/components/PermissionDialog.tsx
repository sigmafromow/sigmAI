import { useState } from 'react'
import type { PermissionDecision } from '../api'
import type { PermissionPrompt } from '../state'

interface Props {
  prompt: PermissionPrompt
  queued: number
  conversationTitle?: string
  onDecide: (decision: PermissionDecision) => void
}

const KIND_LABEL: Record<string, string> = {
  shell: 'Run a command',
  write: 'Write a file',
  read: 'Read a file',
  url: 'Fetch a URL',
  mcp: 'Use an MCP tool',
  'custom-tool': 'Use a plugin tool',
  memory: 'Update memory',
}

export function PermissionDialog({ prompt, queued, conversationTitle, onDecide }: Props) {
  const [showDetails, setShowDetails] = useState(false)
  return (
    <div className="modal-backdrop">
      <div className="modal permission" role="dialog" aria-modal>
        <div className="modal-header">
          <h2>🔐 {KIND_LABEL[prompt.kind] ?? `Permission: ${prompt.kind}`}</h2>
          {queued > 1 && <span className="badge">{queued} pending</span>}
        </div>
        {conversationTitle && <div className="muted small">In “{conversationTitle}”</div>}
        <pre className="permission-summary">{prompt.summary}</pre>
        <button className="link-btn small" onClick={() => setShowDetails(!showDetails)}>
          {showDetails ? '▾ Hide details' : '▸ Details'}
        </button>
        {showDetails && <pre className="permission-details">{JSON.stringify(prompt.details, null, 2)}</pre>}
        <div className="modal-actions">
          <button className="btn btn-danger" onClick={() => onDecide('deny')}>
            Deny
          </button>
          <button className="btn" onClick={() => onDecide('approveAlways')} title={`Allow all "${prompt.kind}" requests until restart`}>
            Always allow {prompt.kind}
          </button>
          <button className="btn btn-primary" autoFocus onClick={() => onDecide('approve')}>
            Allow once
          </button>
        </div>
      </div>
    </div>
  )
}

import { openPath, revealItemInDir } from '@tauri-apps/plugin-opener'
import { useEffect, useState } from 'react'
import {
  api,
  errorText,
  type AppInfo,
  type ModelInfo,
  type PluginInfo,
  type ProviderView,
  type Settings,
  type ToolView,
} from '../api'

type Tab = 'connections' | 'plugins' | 'general'

interface Props {
  initialTab?: Tab
  providers: ProviderView[]
  models: ModelInfo[]
  pluginsVersion: number
  onClose: () => void
  onProvidersChanged: () => void
}

export function SettingsModal({ initialTab = 'connections', providers, models, pluginsVersion, onClose, onProvidersChanged }: Props) {
  const [tab, setTab] = useState<Tab>(initialTab)
  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal settings" role="dialog" aria-modal>
        <div className="modal-header">
          <h2>Settings</h2>
          <button className="icon-btn" onClick={onClose}>
            ×
          </button>
        </div>
        <div className="settings-tabs">
          {(['connections', 'plugins', 'general'] as Tab[]).map((t) => (
            <button key={t} className={`settings-tab ${tab === t ? 'active' : ''}`} onClick={() => setTab(t)}>
              {t[0].toUpperCase() + t.slice(1)}
            </button>
          ))}
        </div>
        <div className="settings-body">
          {tab === 'connections' && <Connections providers={providers} onChanged={onProvidersChanged} />}
          {tab === 'plugins' && <Plugins version={pluginsVersion} />}
          {tab === 'general' && <General models={models} />}
        </div>
      </div>
    </div>
  )
}

function Connections({ providers, onChanged }: { providers: ProviderView[]; onChanged: () => void }) {
  const [token, setToken] = useState('')
  const [busy, setBusy] = useState(false)
  const [msg, setMsg] = useState<string | null>(null)

  const signIn = async (providerId: string) => {
    setBusy(true)
    setMsg(null)
    try {
      const s = await api.signInWithToken(providerId, token)
      setMsg(s.connected ? `Signed in as ${s.account}` : (s.message ?? 'Sign-in did not complete'))
      setToken('')
      onChanged()
    } catch (e) {
      setMsg(errorText(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="stack">
      <p className="muted small">
        Connections are configured here and stored in your OS keychain — never in the repository or config files.
      </p>
      {providers.map((p) => (
        <div key={p.id} className="card">
          <div className="row between">
            <div>
              <div className="card-title">{p.displayName}</div>
              <div className="small">
                <span className={`status-dot ${p.status.connected ? 'ok' : 'bad'}`} />{' '}
                {p.status.connected ? `Connected as ${p.status.account ?? 'unknown'}` : 'Not connected'}
              </div>
              {!p.status.connected && p.status.message && <div className="muted small">{p.status.message}</div>}
            </div>
            <button className="btn btn-sm" onClick={onChanged}>
              Refresh
            </button>
          </div>
          {p.id === 'copilot' && (
            <div className="stack-sm">
              <div className="muted small">
                sigmAI uses your existing Copilot CLI login automatically (<code>copilot login</code> in a terminal). Or
                paste a GitHub token with Copilot access:
              </div>
              <div className="row">
                <input
                  className="input grow"
                  type="password"
                  placeholder="GitHub token (ghp_… / github_pat_…)"
                  value={token}
                  onChange={(e) => setToken(e.target.value)}
                />
                <button className="btn btn-primary btn-sm" disabled={!token.trim() || busy} onClick={() => signIn(p.id)}>
                  {busy ? 'Signing in…' : 'Sign in'}
                </button>
              </div>
              {msg && <div className="small">{msg}</div>}
            </div>
          )}
        </div>
      ))}
      <div className="muted small">More providers (OpenAI-compatible, local models…) plug in through the provider interface.</div>
    </div>
  )
}

function Plugins({ version }: { version: number }) {
  const [plugins, setPlugins] = useState<PluginInfo[]>([])
  const [tools, setTools] = useState<ToolView[]>([])
  const [info, setInfo] = useState<AppInfo | null>(null)
  const [expanded, setExpanded] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const refresh = async () => {
    const [p, t] = await Promise.all([api.listPlugins(), api.listTools()])
    setPlugins(p)
    setTools(t)
  }

  useEffect(() => {
    void refresh()
    void api.appInfo().then(setInfo)
  }, [version])

  const reload = async (id?: string) => {
    setBusy(true)
    try {
      setPlugins(await api.reloadPlugins(id))
      setTools(await api.listTools())
    } finally {
      setBusy(false)
    }
  }

  const toggle = async (p: PluginInfo) => {
    setPlugins(await api.setPluginEnabled(p.id, !p.enabled))
    setTools(await api.listTools())
  }

  return (
    <div className="stack">
      <div className="row between">
        <div className="muted small">
          Drop a folder with a <code>plugin.toml</code> into the plugins folder — it loads automatically. The AI can
          build plugins too (ask it to “create a sigmAI plugin that…”).
        </div>
        <div className="row">
          {info && (
            <button className="btn btn-sm" onClick={() => openPath(info.pluginsDir)}>
              Open folder
            </button>
          )}
          {info?.protocolDoc && (
            <button className="btn btn-sm" onClick={() => revealItemInDir(info.protocolDoc!)}>
              Protocol doc
            </button>
          )}
          <button className="btn btn-sm" disabled={busy} onClick={() => reload()}>
            {busy ? 'Reloading…' : 'Reload all'}
          </button>
        </div>
      </div>
      {plugins.length === 0 && <div className="muted">No plugins installed.</div>}
      {plugins.map((p) => (
        <div key={p.dir} className="card">
          <div className="row between">
            <div className="grow" onClick={() => setExpanded(expanded === p.dir ? null : p.dir)} style={{ cursor: 'pointer' }}>
              <div className="card-title">
                {p.name} <span className="muted small">{p.version && `v${p.version}`} · {p.kind}</span>
              </div>
              <div className="small">
                <span className={`badge badge-${p.status}`}>{p.status}</span>{' '}
                {p.tools.length > 0 && <span className="muted">{p.tools.length} tool(s)</span>}{' '}
                <span className="muted">{p.description}</span>
              </div>
            </div>
            <div className="row">
              <button className="btn btn-sm" onClick={() => reload(p.id)} disabled={busy}>
                Reload
              </button>
              <label className="switch" title={p.enabled ? 'Disable' : 'Enable'}>
                <input type="checkbox" checked={p.enabled} onChange={() => toggle(p)} />
                <span />
              </label>
            </div>
          </div>
          {p.error && <pre className="error-box">{p.error}</pre>}
          {expanded === p.dir && (
            <div className="stack-sm">
              <div className="muted small">
                <code>{p.dir}</code>
              </div>
              {p.tools.length > 0 && (
                <div className="small">
                  Tools: {p.tools.map((t) => <code key={t} className="tag">{t}</code>)}
                </div>
              )}
              <pre className="logs">{p.logs.length ? p.logs.join('\n') : 'No logs.'}</pre>
            </div>
          )}
        </div>
      ))}
      <details>
        <summary className="small">All tools available to the AI ({tools.length})</summary>
        <ul className="tool-index">
          {tools.map((t) => (
            <li key={t.name}>
              <code>{t.name}</code> <span className="muted small">[{t.source}]</span>
              <div className="muted small">{t.description}</div>
            </li>
          ))}
        </ul>
      </details>
    </div>
  )
}

function General({ models }: { models: ModelInfo[] }) {
  const [s, setS] = useState<Settings | null>(null)
  const [saved, setSaved] = useState(false)
  const [info, setInfo] = useState<AppInfo | null>(null)

  useEffect(() => {
    void api.getSettings().then(setS)
    void api.appInfo().then(setInfo)
  }, [])

  if (!s) return <div className="muted">Loading…</div>

  const save = async (next: Settings) => {
    setS(await api.saveSettings(next))
    setSaved(true)
    setTimeout(() => setSaved(false), 1200)
  }

  return (
    <div className="stack">
      <label className="row between card">
        <div>
          <div className="card-title">Auto-approve agent actions</div>
          <div className="muted small">Skip the permission prompt for commands, file writes and tool calls. Use with care.</div>
        </div>
        <span className="switch">
          <input type="checkbox" checked={s.autoApprove} onChange={(e) => save({ ...s, autoApprove: e.target.checked })} />
          <span />
        </span>
      </label>
      <div className="card stack-sm">
        <div className="card-title">Default model for new chats</div>
        <select className="select" value={s.defaultModel ?? ''} onChange={(e) => save({ ...s, defaultModel: e.target.value || null })}>
          <option value="">Provider default</option>
          {models.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name}
            </option>
          ))}
        </select>
      </div>
      <div className="card stack-sm">
        <div className="card-title">Custom instructions</div>
        <div className="muted small">Appended to the system prompt for every conversation.</div>
        <textarea
          className="input"
          rows={5}
          value={s.customInstructions}
          onChange={(e) => setS({ ...s, customInstructions: e.target.value })}
          placeholder="e.g. I mostly work in Rust and TypeScript. Prefer concise answers."
        />
        <div className="row">
          <button className="btn btn-primary btn-sm" onClick={() => save(s)}>
            Save
          </button>
          {saved && <span className="muted small">Saved</span>}
        </div>
      </div>
      {info && (
        <div className="muted small">
          sigmAI v{info.version} · data: <code>{info.dataDir}</code>
        </div>
      )}
    </div>
  )
}

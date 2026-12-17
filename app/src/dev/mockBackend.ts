// Dev-only fake backend so the UI can be developed/tested in a plain browser (`npm run dev`).
// Never bundled into the Tauri app: main.tsx only imports it when Tauri internals are absent in dev.
import { emit } from '@tauri-apps/api/event'
import { mockIPC } from '@tauri-apps/api/mocks'
import type { AppEvent, Conversation, Message, Panel, PluginInfo, Settings } from '../api'

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))
const send = (e: AppEvent) => emit('sigmai://event', e)

export function installMockBackend() {
  const conversations: Conversation[] = []
  const messages: Message[] = []
  const panels: Panel[] = []
  let settings: Settings = {
    autoApprove: false,
    defaultProvider: null,
    defaultModel: null,
    customInstructions: '',
    disabledPlugins: [],
  }
  const plugins: PluginInfo[] = [
    {
      id: 'hello-tool',
      name: 'Hello Tool',
      version: '0.1.0',
      description: 'Reference plugin',
      kind: 'process',
      dir: '/plugins/hello-tool',
      enabled: true,
      status: 'running',
      error: null,
      tools: ['hello_tool__greet', 'hello_tool__now'],
      logs: ['[info] initialized'],
    },
  ]
  const pending = new Map<string, (d: string) => void>()

  async function runTurn(conversationId: string, messageId: string, text: string) {
    await sleep(150)
    await send({ type: 'turnStarted', conversationId, messageId })
    await send({ type: 'reasoningDelta', conversationId, messageId, delta: 'Looking at the code paths involved…' })
    await sleep(300)
    await send({
      type: 'toolActivity',
      conversationId,
      messageId,
      toolCallId: 't1',
      toolName: 'grep',
      status: 'started',
      detail: 'pattern: lock',
    })
    if (/permission/i.test(text)) {
      const requestId = crypto.randomUUID()
      const decision = new Promise<string>((r) => pending.set(requestId, r))
      await send({
        type: 'permissionRequested',
        requestId,
        conversationId,
        kind: 'shell',
        summary: 'shell: cargo test -p worker',
        details: { fullCommandText: 'cargo test -p worker' },
      })
      const d = await decision
      await send({
        type: 'toolActivity',
        conversationId,
        messageId,
        toolCallId: 't1',
        toolName: 'grep',
        status: d === 'deny' ? 'failed' : 'succeeded',
        detail: d === 'deny' ? 'denied by user' : null,
      })
    } else {
      await sleep(300)
      await send({ type: 'toolActivity', conversationId, messageId, toolCallId: 't1', toolName: 'grep', status: 'succeeded', detail: null })
    }

    const chat = "It's a race condition: the worker reads `queue.len()` before taking the lock. "
    for (const chunk of chat.match(/.{1,12}/g) ?? []) {
      await send({ type: 'chatDelta', conversationId, messageId, delta: chunk })
      await sleep(25)
    }
    const panelId = crypto.randomUUID()
    const title = 'Race in worker queue'
    await send({ type: 'panelOpen', conversationId, messageId, panelId, title })
    const body = [
      '## What happens',
      '',
      '1. Thread A checks `queue.len() > 0`',
      '2. Thread B pops the last item',
      '3. Thread A unwraps `None` and panics',
      '',
      '## Fix',
      '',
      '```rust',
      'let item = {',
      '    let mut q = queue.lock().unwrap();',
      '    q.pop_front()',
      '};',
      'if let Some(item) = item {',
      '    process(item);',
      '}',
      '```',
      '',
      '| Before | After |',
      '|---|---|',
      '| check-then-act | single critical section |',
    ].join('\n')
    for (const chunk of body.match(/[\s\S]{1,40}/g) ?? []) {
      await send({ type: 'panelDelta', conversationId, panelId, delta: chunk })
      await sleep(20)
    }
    const now = Date.now()
    messages.push({ id: messageId, conversationId, role: 'assistant', content: chat.trim(), panelId, tools: [], createdAt: now })
    panels.push({ id: panelId, conversationId, messageId, title, content: body, createdAt: now })
    await send({ type: 'turnCompleted', conversationId, messageId, chatText: chat.trim(), panel: { id: panelId, title, content: body } })
  }

  mockIPC(
    async (cmd, args) => {
      const a = (args ?? {}) as Record<string, unknown>
      switch (cmd) {
        case 'app_info':
          return { version: '0.1.0-dev', dataDir: '/tmp/sigmai', pluginsDir: '/tmp/sigmai/plugins', protocolDoc: null }
        case 'get_settings':
          return settings
        case 'save_settings':
          settings = a.settings as Settings
          return settings
        case 'list_providers':
          return [{ id: 'copilot', displayName: 'GitHub Copilot', status: { connected: true, account: 'demo-user', message: null } }]
        case 'list_models':
          return [
            { id: 'gpt-5', name: 'GPT-5' },
            { id: 'claude-sonnet', name: 'Claude Sonnet' },
          ]
        case 'list_conversations':
          return [...conversations].sort((x, y) => y.updatedAt - x.updatedAt)
        case 'create_conversation': {
          const c: Conversation = {
            id: crypto.randomUUID(),
            title: 'New chat',
            providerId: 'copilot',
            model: null,
            workspaces: (a.workspaces as string[]) ?? [],
            providerSessionId: null,
            createdAt: Date.now(),
            updatedAt: Date.now(),
          }
          conversations.push(c)
          return c
        }
        case 'get_conversation': {
          const c = conversations.find((x) => x.id === a.id)!
          return {
            conversation: c,
            messages: messages.filter((m) => m.conversationId === c.id),
            panels: panels.filter((p) => p.conversationId === c.id),
            running: false,
          }
        }
        case 'delete_conversation':
          conversations.splice(conversations.findIndex((c) => c.id === a.id), 1)
          return null
        case 'rename_conversation':
        case 'set_conversation_workspaces':
        case 'set_conversation_model': {
          const c = conversations.find((x) => x.id === a.id)!
          if (cmd === 'rename_conversation') c.title = a.title as string
          if (cmd === 'set_conversation_workspaces') c.workspaces = a.workspaces as string[]
          if (cmd === 'set_conversation_model') c.model = (a.model as string) ?? null
          return { ...c }
        }
        case 'send_message': {
          const c = conversations.find((x) => x.id === a.conversationId)!
          const text = a.text as string
          if (c.title === 'New chat') c.title = text.slice(0, 60)
          c.updatedAt = Date.now()
          const userMessage: Message = {
            id: crypto.randomUUID(),
            conversationId: c.id,
            role: 'user',
            content: text,
            panelId: null,
            tools: null,
            createdAt: Date.now(),
          }
          messages.push(userMessage)
          const assistantMessageId = crypto.randomUUID()
          void runTurn(c.id, assistantMessageId, text)
          return { userMessage, assistantMessageId, conversation: { ...c } }
        }
        case 'cancel_turn':
          return null
        case 'permission_reply':
          pending.get(a.requestId as string)?.(a.decision as string)
          return true
        case 'list_plugins':
        case 'reload_plugins':
        case 'set_plugin_enabled':
          if (cmd === 'set_plugin_enabled') {
            const p = plugins.find((x) => x.id === a.id)!
            p.enabled = a.enabled as boolean
            p.status = p.enabled ? 'running' : 'disabled'
          }
          return plugins
        case 'list_tools':
          return [
            { name: 'hello_tool__greet', description: 'Greet someone', source: 'hello-tool' },
            { name: 'sigmai_plugins_list', description: 'List plugins', source: 'sigmai' },
          ]
        default:
          console.warn('mock: unhandled command', cmd, a)
          return null
      }
    },
    { shouldMockEvents: true },
  )
}

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use serde_json::{Value, json};
use sigmai_core::{ExtensionRegistry, Hook, McpServerSpec, Tool};
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::adapters::{PluginHook, PluginTool, parse_tools};
use crate::builtin;
use crate::manifest::{self, Manifest, PluginKind};
use crate::rpc::{PluginNotification, RpcProcess};

pub const PROTOCOL_VERSION: u32 = 1;
const LOG_LINES: usize = 100;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PluginStatus {
    Running,
    /// MCP server handed to the provider.
    Configured,
    Disabled,
    Error,
    Stopped,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub kind: PluginKind,
    pub dir: PathBuf,
    pub enabled: bool,
    pub status: PluginStatus,
    pub error: Option<String>,
    pub tools: Vec<String>,
    pub logs: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PluginHostConfig {
    /// Directories scanned for `<plugin>/plugin.toml`. The first one is the user plugin dir.
    pub roots: Vec<PathBuf>,
    /// Per-plugin persistent data lives under `<data_dir>/<plugin-id>`.
    pub data_dir: PathBuf,
    /// Path to the protocol spec, surfaced to the AI so it can write plugins.
    pub protocol_doc: Option<PathBuf>,
    pub disabled: HashSet<String>,
}

struct Entry {
    info: PluginInfo,
    fingerprint: String,
    proc: Option<Arc<RpcProcess>>,
    generation: u64,
    logs: VecDeque<String>,
}

pub struct PluginHost {
    registry: Arc<ExtensionRegistry>,
    cfg: Mutex<PluginHostConfig>,
    entries: tokio::sync::Mutex<BTreeMap<String, Entry>>,
    /// Invalid plugin dirs (manifest errors) to show in the UI.
    broken: Mutex<Vec<PluginInfo>>,
    on_change: Arc<dyn Fn() + Send + Sync>,
    generation: std::sync::atomic::AtomicU64,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    me: Weak<PluginHost>,
}

impl PluginHost {
    pub fn new(
        registry: Arc<ExtensionRegistry>,
        cfg: PluginHostConfig,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Arc<Self> {
        let host = Arc::new_cyclic(|me| Self {
            registry: registry.clone(),
            cfg: Mutex::new(cfg),
            entries: Default::default(),
            broken: Default::default(),
            on_change,
            generation: Default::default(),
            watcher: Mutex::new(None),
            me: me.clone(),
        });
        let tools: Vec<Arc<dyn Tool>> = builtin::tools(Arc::downgrade(&host));
        registry.replace_tools_from(builtin::SOURCE, tools);
        host
    }

    pub fn user_plugin_dir(&self) -> PathBuf {
        self.cfg.lock().unwrap().roots[0].clone()
    }

    pub fn protocol_doc(&self) -> Option<PathBuf> {
        self.cfg.lock().unwrap().protocol_doc.clone()
    }

    pub async fn list(&self) -> Vec<PluginInfo> {
        let entries = self.entries.lock().await;
        let mut v: Vec<PluginInfo> = entries
            .values()
            .map(|e| {
                let mut i = e.info.clone();
                i.logs = e.logs.iter().cloned().collect();
                i
            })
            .collect();
        v.extend(self.broken.lock().unwrap().iter().cloned());
        v
    }

    /// Bring running plugins in line with what's on disk: start new/changed, stop removed.
    pub async fn sync(&self) {
        let (roots, disabled) = {
            let c = self.cfg.lock().unwrap();
            (c.roots.clone(), c.disabled.clone())
        };
        for r in &roots {
            let _ = std::fs::create_dir_all(r);
        }
        let found = manifest::discover(&roots);
        let mut seen = HashSet::new();
        let mut broken = Vec::new();
        let mut to_start = Vec::new();

        {
            let entries = self.entries.lock().await;
            for (dir, m) in found {
                match m {
                    Ok(m) => {
                        if !seen.insert(m.id.clone()) {
                            broken.push(error_info(&dir, format!("duplicate plugin id '{}'", m.id)));
                            continue;
                        }
                        let fp = fingerprint(&dir, &m, disabled.contains(&m.id));
                        let unchanged = entries
                            .get(&m.id)
                            .is_some_and(|e| e.fingerprint == fp && e.info.status != PluginStatus::Error);
                        if !unchanged {
                            to_start.push((dir, m, fp));
                        }
                    }
                    Err(e) => broken.push(error_info(&dir, format!("{e:#}"))),
                }
            }
        }
        *self.broken.lock().unwrap() = broken;

        let removed: Vec<String> = {
            let entries = self.entries.lock().await;
            entries.keys().filter(|k| !seen.contains(*k)).cloned().collect()
        };
        for id in removed {
            self.stop(&id, true).await;
        }
        for (dir, m, fp) in to_start {
            self.stop(&m.id, true).await;
            let enabled = !disabled.contains(&m.id);
            self.start(dir, m, fp, enabled).await;
        }
        (self.on_change)();
    }

    pub async fn set_enabled(&self, id: &str, enabled: bool) {
        {
            let mut c = self.cfg.lock().unwrap();
            if enabled {
                c.disabled.remove(id);
            } else {
                c.disabled.insert(id.to_string());
            }
        }
        self.sync().await;
    }

    pub fn disabled(&self) -> HashSet<String> {
        self.cfg.lock().unwrap().disabled.clone()
    }

    /// Force-restart one plugin (or all when `id` is None).
    pub async fn reload(&self, id: Option<&str>) {
        {
            let mut entries = self.entries.lock().await;
            for (k, e) in entries.iter_mut() {
                if id.is_none_or(|i| i == k) {
                    e.fingerprint.clear();
                }
            }
        }
        self.sync().await;
    }

    pub async fn shutdown(&self) {
        self.watcher.lock().unwrap().take();
        let ids: Vec<String> = self.entries.lock().await.keys().cloned().collect();
        for id in ids {
            self.stop(&id, true).await;
        }
    }

    async fn stop(&self, id: &str, remove: bool) {
        let proc = {
            let mut entries = self.entries.lock().await;
            let proc = entries.get_mut(id).and_then(|e| {
                e.generation = u64::MAX; // ignore exit notifications from this process
                e.proc.take()
            });
            if remove {
                entries.remove(id);
            }
            proc
        };
        self.registry.unregister_source(id);
        if let Some(p) = proc {
            p.shutdown().await;
        }
    }

    async fn start(&self, dir: PathBuf, m: Manifest, fingerprint: String, enabled: bool) {
        let generation = self.generation.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut info = PluginInfo {
            id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            description: m.description.clone(),
            kind: m.kind,
            dir: dir.clone(),
            enabled,
            status: PluginStatus::Disabled,
            error: None,
            tools: vec![],
            logs: vec![],
        };
        let mut proc = None;

        if enabled {
            match m.kind {
                PluginKind::Mcp => {
                    self.registry.set_mcp_servers(
                        &m.id,
                        vec![McpServerSpec {
                            name: m.id.clone(),
                            command: m.resolved_command(&dir).display().to_string(),
                            args: m.args.clone(),
                            env: m.env.clone(),
                            cwd: Some(dir.clone()),
                        }],
                    );
                    info.status = PluginStatus::Configured;
                }
                PluginKind::Process => match self.launch(&dir, &m, generation).await {
                    Ok((p, tools)) => {
                        info.status = PluginStatus::Running;
                        info.tools = tools;
                        proc = Some(p);
                    }
                    Err(e) => {
                        warn!(plugin = %m.id, "failed to start: {e:#}");
                        info.status = PluginStatus::Error;
                        info.error = Some(format!("{e:#}"));
                    }
                },
            }
        }

        info!(plugin = %m.id, status = ?info.status, "plugin loaded");
        let mut entries = self.entries.lock().await;
        let logs = entries.remove(&m.id).map(|e| e.logs).unwrap_or_default();
        entries.insert(
            m.id.clone(),
            Entry { info, fingerprint, proc, generation, logs },
        );
    }

    async fn launch(&self, dir: &Path, m: &Manifest, generation: u64) -> anyhow::Result<(Arc<RpcProcess>, Vec<String>)> {
        let data_dir = self.cfg.lock().unwrap().data_dir.join(&m.id);
        std::fs::create_dir_all(&data_dir)?;
        let env = vec![
            ("SIGMAI_PLUGIN_ID".to_string(), m.id.clone()),
            ("SIGMAI_PLUGIN_DATA_DIR".to_string(), data_dir.display().to_string()),
        ];
        let (proc, notifications) = RpcProcess::spawn(m, dir, &env)?;
        self.spawn_notification_loop(m.id.clone(), generation, notifications);

        let init = proc
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "host": { "name": "sigmAI", "version": env!("CARGO_PKG_VERSION") },
                    "pluginId": m.id,
                    "pluginDir": dir,
                    "dataDir": data_dir,
                }),
                Duration::from_secs(15),
            )
            .await;
        let init = match init {
            Ok(v) => v,
            Err(e) => {
                proc.shutdown().await;
                return Err(e.context("initialize failed"));
            }
        };

        let tool_names = self.apply_tools(&m.id, &proc, init.get("tools"));
        let hooks: Vec<String> = init
            .get("hooks")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|h| h.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if !hooks.is_empty() {
            let hook: Arc<dyn Hook> = Arc::new(PluginHook {
                plugin_id: m.id.clone(),
                hooks: hooks.into_iter().collect(),
                proc: Arc::downgrade(&proc),
            });
            self.registry.register_hook(&m.id, hook);
        }
        let fragment = init.get("promptFragment").and_then(Value::as_str).map(str::to_string);
        self.registry.set_prompt_fragment(&m.id, fragment);
        Ok((proc, tool_names))
    }

    fn apply_tools(&self, plugin_id: &str, proc: &Arc<RpcProcess>, tools: Option<&Value>) -> Vec<String> {
        let tools: Vec<Arc<dyn Tool>> = parse_tools(plugin_id, tools)
            .into_iter()
            .map(|(raw, spec)| {
                Arc::new(PluginTool { raw_name: raw, spec, proc: Arc::downgrade(proc) }) as Arc<dyn Tool>
            })
            .collect();
        let names = tools.iter().map(|t| t.spec().name).collect();
        self.registry.replace_tools_from(plugin_id, tools);
        names
    }

    fn spawn_notification_loop(
        &self,
        id: String,
        generation: u64,
        mut rx: mpsc::UnboundedReceiver<PluginNotification>,
    ) {
        let me = self.me.clone();
        tokio::spawn(async move {
            while let Some(n) = rx.recv().await {
                let Some(host) = me.upgrade() else { break };
                let mut entries = host.entries.lock().await;
                // The entry may not exist yet while `initialize` is running; buffer logs anyway.
                let current = entries.get(&id).is_none_or(|e| e.generation == generation);
                if !current {
                    continue;
                }
                match n {
                    PluginNotification::Log { level, message } => {
                        if let Some(e) = entries.get_mut(&id) {
                            e.logs.push_back(format!("[{level}] {message}"));
                            while e.logs.len() > LOG_LINES {
                                e.logs.pop_front();
                            }
                        }
                    }
                    PluginNotification::ToolsChanged(tools) => {
                        if let Some(e) = entries.get_mut(&id)
                            && let Some(p) = e.proc.clone() {
                                e.info.tools = host.apply_tools(&id, &p, Some(&tools));
                            }
                        drop(entries);
                        (host.on_change)();
                    }
                    PluginNotification::PromptChanged(fragment) => {
                        host.registry.set_prompt_fragment(&id, fragment);
                    }
                    PluginNotification::Exited { code, stderr_tail } => {
                        if let Some(e) = entries.get_mut(&id) {
                            e.proc = None;
                            e.info.status = PluginStatus::Error;
                            e.info.tools.clear();
                            e.info.error = Some(format!(
                                "process exited (code {})\n{}",
                                code.map_or("?".into(), |c| c.to_string()),
                                stderr_tail
                            ));
                        }
                        drop(entries);
                        host.registry.unregister_source(&id);
                        (host.on_change)();
                        break;
                    }
                }
            }
        });
    }

    /// Watch plugin roots and hot-reload on changes (debounced).
    pub fn watch(&self) -> anyhow::Result<()> {
        use notify::{RecursiveMode, Watcher};
        let (tx, mut rx) = mpsc::unbounded_channel::<()>();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res
                && ev.paths.iter().any(|p| !is_ignored(p)) {
                    let _ = tx.send(());
                }
        })?;
        for root in self.cfg.lock().unwrap().roots.iter() {
            let _ = std::fs::create_dir_all(root);
            watcher.watch(root, RecursiveMode::Recursive)?;
        }
        *self.watcher.lock().unwrap() = Some(watcher);

        let me = self.me.clone();
        tokio::spawn(async move {
            while rx.recv().await.is_some() {
                // Debounce bursts of file events (editors, git checkouts, AI writing several files).
                tokio::time::sleep(Duration::from_millis(600)).await;
                while rx.try_recv().is_ok() {}
                let Some(host) = me.upgrade() else { break };
                info!("plugin files changed; syncing");
                host.sync().await;
            }
        });
        Ok(())
    }
}

fn error_info(dir: &Path, error: String) -> PluginInfo {
    let id = dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    PluginInfo {
        id: id.clone(),
        name: id,
        version: String::new(),
        description: String::new(),
        kind: PluginKind::Process,
        dir: dir.to_path_buf(),
        enabled: false,
        status: PluginStatus::Error,
        error: Some(error),
        tools: vec![],
        logs: vec![],
    }
}

const IGNORED_DIRS: &[&str] = &[".git", "node_modules", "target", "__pycache__", ".venv", "data"];

fn is_ignored(p: &Path) -> bool {
    p.components().any(|c| IGNORED_DIRS.contains(&c.as_os_str().to_string_lossy().as_ref()))
}

/// Identity of a plugin's on-disk state: manifest + newest file mtime + enabled flag.
fn fingerprint(dir: &Path, m: &Manifest, disabled: bool) -> String {
    fn newest(dir: &Path, depth: usize, acc: &mut SystemTime) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if is_ignored(&p) {
                continue;
            }
            if p.is_dir() {
                if depth > 0 {
                    newest(&p, depth - 1, acc);
                }
            } else if let Ok(t) = e.metadata().and_then(|m| m.modified())
                && t > *acc {
                    *acc = t;
                }
        }
    }
    let mut t = SystemTime::UNIX_EPOCH;
    newest(dir, 3, &mut t);
    let ts = t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{}|{ts}|{disabled}", serde_json::to_string(m).unwrap_or_default())
}

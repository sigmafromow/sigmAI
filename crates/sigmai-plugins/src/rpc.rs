//! Minimal JSON-RPC 2.0 client over a child process's stdio (newline-delimited JSON).

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot};

use crate::manifest::Manifest;

/// Messages a plugin sends to the host without being asked.
#[derive(Debug, Clone)]
pub enum PluginNotification {
    Log { level: String, message: String },
    ToolsChanged(Value),
    PromptChanged(Option<String>),
    Exited { code: Option<i32>, stderr_tail: String },
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

pub struct RpcProcess {
    stdin: tokio::sync::Mutex<ChildStdin>,
    pending: Pending,
    next_id: AtomicU64,
    child: tokio::sync::Mutex<Child>,
}

impl RpcProcess {
    pub fn spawn(
        manifest: &Manifest,
        dir: &Path,
        extra_env: &[(String, String)],
    ) -> anyhow::Result<(Arc<Self>, mpsc::UnboundedReceiver<PluginNotification>)> {
        let mut cmd = Command::new(manifest.resolved_command(dir));
        cmd.args(&manifest.args)
            .current_dir(dir)
            .envs(&manifest.env)
            .envs(extra_env.iter().cloned())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| anyhow::anyhow!("failed to launch `{}`: {e}", manifest.command))?;

        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let pending: Pending = Arc::default();
        let (ntx, nrx) = mpsc::unbounded_channel();

        let proc = Arc::new(Self {
            stdin: tokio::sync::Mutex::new(stdin),
            pending: pending.clone(),
            next_id: AtomicU64::new(1),
            child: tokio::sync::Mutex::new(child),
        });

        // stderr → rolling tail (for crash reports) + log notifications.
        let tail: Arc<Mutex<VecDeque<String>>> = Arc::default();
        {
            let tail = tail.clone();
            let ntx = ntx.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    {
                        let mut t = tail.lock().unwrap();
                        t.push_back(line.clone());
                        if t.len() > 20 {
                            t.pop_front();
                        }
                    }
                    let _ = ntx.send(PluginNotification::Log { level: "stderr".into(), message: line });
                }
            });
        }

        // stdout → responses / notifications.
        {
            let weak = Arc::downgrade(&proc);
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    let msg: Value = match serde_json::from_str(line) {
                        Ok(v) => v,
                        Err(_) => {
                            let _ = ntx.send(PluginNotification::Log {
                                level: "stdout".into(),
                                message: line.to_string(),
                            });
                            continue;
                        }
                    };
                    handle_incoming(msg, &pending, &ntx, &weak).await;
                }
                // EOF: fail everything still waiting.
                for (_, tx) in pending.lock().unwrap().drain() {
                    let _ = tx.send(Err("plugin process exited".into()));
                }
                let code = match weak.upgrade() {
                    Some(p) => p.child.lock().await.wait().await.ok().and_then(|s| s.code()),
                    None => None,
                };
                tokio::time::sleep(Duration::from_millis(50)).await;
                let stderr_tail = tail.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n");
                let _ = ntx.send(PluginNotification::Exited { code, stderr_tail });
            });
        }

        Ok((proc, nrx))
    }

    pub async fn request(&self, method: &str, params: Value, timeout: Duration) -> anyhow::Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(e) = self.write(&msg).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(e);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => Err(anyhow::anyhow!(e)),
            Ok(Err(_)) => Err(anyhow::anyhow!("plugin dropped the request")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(anyhow::anyhow!("plugin timed out on `{method}` after {timeout:?}"))
            }
        }
    }

    pub async fn notify(&self, method: &str, params: Value) -> anyhow::Result<()> {
        self.write(&json!({ "jsonrpc": "2.0", "method": method, "params": params })).await
    }

    async fn write(&self, msg: &Value) -> anyhow::Result<()> {
        let mut line = serde_json::to_vec(msg)?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(&line).await?;
        stdin.flush().await?;
        Ok(())
    }

    /// Polite shutdown, then kill.
    pub async fn shutdown(&self) {
        let _ = self.request("shutdown", json!({}), Duration::from_secs(2)).await;
        let mut child = self.child.lock().await;
        if tokio::time::timeout(Duration::from_secs(2), child.wait()).await.is_err() {
            let _ = child.kill().await;
        }
    }
}

async fn handle_incoming(
    msg: Value,
    pending: &Pending,
    ntx: &mpsc::UnboundedSender<PluginNotification>,
    proc: &std::sync::Weak<RpcProcess>,
) {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str);
    match (method, id) {
        // Response to one of our requests.
        (None, Some(id)) => {
            let Some(id) = id.as_u64() else { return };
            let Some(tx) = pending.lock().unwrap().remove(&id) else { return };
            let res = match msg.get("error") {
                Some(err) => Err(err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("plugin error")
                    .to_string()),
                None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = tx.send(res);
        }
        // Notification from the plugin.
        (Some(method), None) => {
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            let n = match method {
                "log" => PluginNotification::Log {
                    level: params.get("level").and_then(Value::as_str).unwrap_or("info").into(),
                    message: params.get("message").and_then(Value::as_str).unwrap_or_default().into(),
                },
                "tools/changed" => PluginNotification::ToolsChanged(params.get("tools").cloned().unwrap_or(Value::Null)),
                "prompt/changed" => PluginNotification::PromptChanged(
                    params.get("promptFragment").and_then(Value::as_str).map(str::to_string),
                ),
                _ => return,
            };
            let _ = ntx.send(n);
        }
        // Request from the plugin: no host API yet (reserved), reply "method not found".
        (Some(method), Some(id)) => {
            if let Some(p) = proc.upgrade() {
                let _ = p
                    .write(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32601, "message": format!("host method not found: {method}") }
                    }))
                    .await;
            }
        }
        (None, None) => {}
    }
}

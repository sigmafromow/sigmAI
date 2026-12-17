//! End-to-end tests through the real command layer (Tauri mock runtime, real IPC deserialisation,
//! real SQLite, real plugin host). The `live_` test also talks to GitHub Copilot and is ignored by
//! default: `cargo test -p sigmai-app --test e2e -- --ignored --nocapture`.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets};
use tauri::webview::InvokeRequest;
use tauri::{App, Listener, WebviewWindow, WebviewWindowBuilder};

struct Harness {
    app: App<MockRuntime>,
    webview: WebviewWindow<MockRuntime>,
    events: mpsc::Receiver<Value>,
    _dir: tempfile::TempDir,
}

impl Harness {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: set before the app (and any other thread reading env) starts; tests in this file run serially.
        // Skipping the warm-up keeps offline tests from starting Copilot (and its keychain prompts).
        unsafe {
            std::env::set_var("SIGMAI_DATA_DIR", dir.path());
            std::env::set_var("SIGMAI_NO_PROVIDER_WARMUP", "1");
        }
        let mut app = sigmai_app_lib::builder(mock_builder())
            .build(mock_context(noop_assets()))
            .expect("build app");
        // `setup` runs when the event loop starts; one iteration of the mock loop triggers it.
        #[allow(deprecated)]
        app.run_iteration(|_, _| {});
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        let (tx, events) = mpsc::channel();
        app.listen_any(sigmai_app_lib::EVENT_CHANNEL, move |e| {
            let _ = tx.send(serde_json::from_str::<Value>(e.payload()).unwrap());
        });
        Self { app, webview, events, _dir: dir }
    }

    fn invoke(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        get_ipc_response(
            &self.webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: tauri::ipc::InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<Value>().unwrap())
    }

    fn ok(&self, cmd: &str, args: Value) -> Value {
        self.invoke(cmd, args).unwrap_or_else(|e| panic!("{cmd} failed: {e}"))
    }

    fn wait_for_plugin(&self, id: &str) -> Value {
        let start = Instant::now();
        loop {
            let list = self.ok("list_plugins", json!({}));
            if let Some(p) = list.as_array().unwrap().iter().find(|p| p["id"] == id) {
                return p.clone();
            }
            assert!(start.elapsed() < Duration::from_secs(15), "plugin {id} never appeared");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        sigmai_app_lib::shutdown(self.app.handle());
    }
}

#[test]
fn commands_conversations_and_plugins() {
    let h = Harness::new();

    let ws = h._dir.path().display().to_string();
    let conv = h.ok("create_conversation", json!({ "workspaces": [ws] }));
    assert_eq!(conv["title"], "New chat");
    assert_eq!(conv["providerId"], "copilot");
    let id = conv["id"].as_str().unwrap().to_string();

    let renamed = h.ok("rename_conversation", json!({ "id": id, "title": "Bug hunt" }));
    assert_eq!(renamed["title"], "Bug hunt");
    let updated = h.ok("set_conversation_workspaces", json!({ "id": id, "workspaces": ["/tmp", ws] }));
    assert_eq!(updated["workspaces"][0], "/tmp");

    let detail = h.ok("get_conversation", json!({ "id": id }));
    assert_eq!(detail["messages"], json!([]));
    assert_eq!(detail["running"], false);
    assert_eq!(h.ok("list_conversations", json!({})).as_array().unwrap().len(), 1);

    assert!(h.invoke("send_message", json!({ "conversationId": id, "text": "   " })).is_err());

    let settings = h.ok("get_settings", json!({}));
    let mut s = settings.clone();
    s["customInstructions"] = json!("Be terse.");
    h.ok("save_settings", json!({ "settings": s }));
    assert_eq!(h.ok("get_settings", json!({}))["customInstructions"], "Be terse.");

    // Dev builds load the repo's plugins folder.
    let p = h.wait_for_plugin("hello-tool");
    assert_eq!(p["status"], "running", "{p}");
    let tools = h.ok("list_tools", json!({}));
    let names: Vec<&str> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"hello_tool__greet"), "{names:?}");
    assert!(names.contains(&"sigmai_plugins_reload"), "{names:?}");

    let after = h.ok("set_plugin_enabled", json!({ "id": "hello-tool", "enabled": false }));
    assert_eq!(after.as_array().unwrap().iter().find(|p| p["id"] == "hello-tool").unwrap()["status"], "disabled");
    assert_eq!(h.ok("get_settings", json!({}))["disabledPlugins"], json!(["hello-tool"]));
    h.ok("set_plugin_enabled", json!({ "id": "hello-tool", "enabled": true }));

    h.ok("delete_conversation", json!({ "id": id }));
    assert_eq!(h.ok("list_conversations", json!({})), json!([]));
}

#[test]
#[ignore = "talks to GitHub Copilot; run with --ignored"]
fn live_turn_with_plugin_tool_permission_and_panel() {
    let h = Harness::new();
    let providers = h.ok("list_providers", json!({}));
    let copilot = &providers[0];
    assert_eq!(copilot["status"]["connected"], true, "Copilot not signed in: {copilot}");
    assert_eq!(h.wait_for_plugin("hello-tool")["status"], "running");

    let conv = h.ok("create_conversation", json!({ "workspaces": [h._dir.path()] }));
    let id = conv["id"].as_str().unwrap().to_string();
    let sent = h.ok(
        "send_message",
        json!({
            "conversationId": id,
            "text": "Call the hello_tool__greet tool with name \"sigmAI\". Then reply: a one-sentence summary, \
                     and in the detail panel a short markdown section titled 'Greeting' containing the tool's \
                     exact output in a code block."
        }),
    );
    let mid = sent["assistantMessageId"].as_str().unwrap().to_string();
    assert!(sent["conversation"]["title"].as_str().unwrap().starts_with("Call the hello_tool"));

    let deadline = Instant::now() + Duration::from_secs(240);
    let mut seen = Vec::new();
    let completed = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let ev = h.events.recv_timeout(left).expect("timed out waiting for turn");
        let ty = ev["type"].as_str().unwrap_or_default().to_string();
        if ty != "chatDelta" && ty != "panelDelta" && ty != "reasoningDelta" {
            println!("event: {ev}");
        }
        if ty == "permissionRequested" {
            assert!(h.ok("permission_reply", json!({ "requestId": ev["requestId"], "decision": "approve" })).as_bool().unwrap());
        }
        if ty == "turnError" {
            panic!("turn failed: {ev}");
        }
        seen.push(ev.clone());
        if ty == "turnCompleted" && ev["messageId"] == mid {
            break ev;
        }
    };

    let chat = completed["chatText"].as_str().unwrap();
    let panel = &completed["panel"];
    println!("\nCHAT: {chat}\nPANEL: {}", panel["content"]);
    assert!(!chat.is_empty());
    assert!(!chat.contains("<<<PANEL"), "marker leaked into chat");
    assert!(panel["content"].as_str().unwrap().contains("Hello, sigmAI"), "panel: {panel}");
    assert!(seen.iter().any(|e| e["type"] == "panelOpen"));
    assert!(seen.iter().any(|e| e["type"] == "toolActivity"
        && e["toolName"] == "hello_tool__greet"
        && e["status"] == "succeeded"));

    // Persisted: user + assistant message, panel doc, provider session id for resume.
    let detail = h.ok("get_conversation", json!({ "id": id }));
    let msgs = detail["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2, "{msgs:?}");
    assert_eq!(msgs[1]["role"], "assistant");
    assert_eq!(msgs[1]["panelId"], panel["id"]);
    assert!(msgs[1]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "hello_tool__greet"));
    assert_eq!(detail["panels"].as_array().unwrap().len(), 1);
    assert!(detail["conversation"]["providerSessionId"].is_string());
}

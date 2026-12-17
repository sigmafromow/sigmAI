use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use sigmai_core::{ExtensionRegistry, ToolContext};
use sigmai_plugins::{PluginHost, PluginHostConfig, PluginStatus};

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap().flatten() {
        if e.path().is_file() {
            std::fs::copy(e.path(), dst.join(e.file_name())).unwrap();
        }
    }
}

fn example_plugin() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/hello-tool")
}

#[tokio::test(flavor = "multi_thread")]
async fn loads_calls_hot_reloads_and_unloads_plugins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    copy_dir(&example_plugin(), &root.join("hello-tool"));

    let registry = Arc::new(ExtensionRegistry::new());
    let host = PluginHost::new(
        registry.clone(),
        PluginHostConfig {
            roots: vec![root.clone()],
            data_dir: tmp.path().join("data"),
            protocol_doc: None,
            disabled: Default::default(),
        },
        Arc::new(|| {}),
    );
    host.sync().await;
    host.watch().unwrap();

    let list = host.list().await;
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0].status, PluginStatus::Running, "{:?}", list[0].error);
    assert!(list[0].tools.contains(&"hello_tool__greet".to_string()));

    // Tool call through the registry (as a provider would).
    let tool = registry
        .tools()
        .into_iter()
        .find(|t| t.spec().name == "hello_tool__greet")
        .unwrap();
    let out = tool
        .call(json!({"name": "Ada"}), ToolContext { conversation_id: None, tool_call_id: None })
        .await
        .unwrap();
    assert!(out.text.contains("Hello, Ada"), "{}", out.text);
    assert!(registry.tool_specs().iter().any(|t| t.name == "sigmai_plugins_list"));

    // Hot reload: edit the manifest; the watcher restarts the plugin with the new name.
    let manifest = root.join("hello-tool/plugin.toml");
    let text = std::fs::read_to_string(&manifest)
        .unwrap()
        .replace("name = \"Hello Tool\"", "name = \"Renamed\"");
    std::fs::write(&manifest, text).unwrap();
    let mut renamed = false;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if host.list().await.iter().any(|p| p.name == "Renamed" && p.status == PluginStatus::Running) {
            renamed = true;
            break;
        }
    }
    assert!(renamed, "watcher did not hot-reload the plugin");

    // A broken plugin shows up as an error without affecting the others.
    std::fs::create_dir_all(root.join("broken")).unwrap();
    std::fs::write(root.join("broken/plugin.toml"), "id = 'broken'\nname = 'B'\ncommand = './nope'\n").unwrap();
    host.reload(None).await;
    let list = host.list().await;
    let broken = list.iter().find(|p| p.id == "broken").unwrap();
    assert_eq!(broken.status, PluginStatus::Error);
    assert!(list.iter().any(|p| p.id == "hello-tool" && p.status == PluginStatus::Running));

    // Disabling unregisters its tools; enabling brings them back.
    host.set_enabled("hello-tool", false).await;
    assert!(!registry.tool_specs().iter().any(|t| t.name == "hello_tool__greet"));
    host.set_enabled("hello-tool", true).await;
    assert!(registry.tool_specs().iter().any(|t| t.name == "hello_tool__greet"));

    // Removing the folder unloads it.
    std::fs::remove_dir_all(root.join("hello-tool")).unwrap();
    host.sync().await;
    assert!(!host.list().await.iter().any(|p| p.id == "hello-tool"));
    assert!(!registry.tool_specs().iter().any(|t| t.name == "hello_tool__greet"));

    host.shutdown().await;
}

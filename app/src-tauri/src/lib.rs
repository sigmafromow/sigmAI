mod commands;
mod permissions;
mod sink;

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use commands::AppState;
use commands::load_settings;
use permissions::UiPermissionBroker;
use sigmai_core::{AppEvent, Engine, EventSink, ExtensionRegistry, PromptConfig};
use sigmai_plugins::{PluginHost, PluginHostConfig};
use sigmai_provider_copilot::CopilotProvider;
use sigmai_store::Store;
pub use sink::EVENT_CHANNEL;
use sink::AppSink;
use tauri::{AppHandle, Emitter, Manager, RunEvent, Runtime};
use tracing::warn;

const PROTOCOL_DOC: &str = include_str!("../../../docs/PLUGIN_PROTOCOL.md");
const EXAMPLE_MANIFEST: &str = include_str!("../../../plugins/hello-tool/plugin.toml");
const EXAMPLE_MAIN: &str = include_str!("../../../plugins/hello-tool/main.py");

/// Write the protocol doc (always, to keep it current) and seed the example plugin on first run.
fn install_assets(data_dir: &Path, plugins_dir: &Path, seed_example: bool) -> PathBuf {
    let doc = data_dir.join("PLUGIN_PROTOCOL.md");
    if let Err(e) = std::fs::write(&doc, PROTOCOL_DOC) {
        warn!("could not write protocol doc: {e}");
    }
    let marker = data_dir.join(".example-installed");
    if seed_example && !marker.exists() {
        let dir = plugins_dir.join("hello-tool");
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::write(dir.join("plugin.toml"), EXAMPLE_MANIFEST);
            let _ = std::fs::write(dir.join("main.py"), EXAMPLE_MAIN);
            let _ = std::fs::write(&marker, "");
        }
    }
    doc
}

fn setup<R: Runtime>(app: &mut tauri::App<R>) -> Result<(), Box<dyn std::error::Error>> {
    // `SIGMAI_DATA_DIR` lets you run isolated profiles (and is used by tests).
    let data_dir = match std::env::var_os("SIGMAI_DATA_DIR") {
        Some(d) => PathBuf::from(d),
        None => app.path().app_data_dir()?,
    };
    std::fs::create_dir_all(&data_dir)?;
    let plugins_dir = data_dir.join("plugins");
    std::fs::create_dir_all(&plugins_dir)?;

    // In dev builds the repo's `plugins/` folder is loaded directly (edit & hot-reload);
    // release builds get a copy of the example plugin in the user plugin folder instead.
    let dev_plugins = cfg!(debug_assertions)
        .then(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins"))
        .filter(|p| p.is_dir())
        .and_then(|p| p.canonicalize().ok());
    let protocol_doc = install_assets(&data_dir, &plugins_dir, dev_plugins.is_none());

    let store = Arc::new(Store::open(&data_dir.join("sigmai.db"))?);
    let settings = load_settings(&store);
    let sink: Arc<dyn EventSink> = Arc::new(AppSink::new(app.handle().clone(), store.clone()));
    let permissions = Arc::new(UiPermissionBroker::new(sink.clone(), settings.auto_approve));
    let registry = Arc::new(ExtensionRegistry::new());
    let copilot = Arc::new(CopilotProvider::new());
    registry.register_provider(copilot.clone());

    let mut roots = vec![plugins_dir];
    roots.extend(dev_plugins);
    let plugin_cfg = PluginHostConfig {
        roots,
        data_dir: data_dir.join("plugin-data"),
        protocol_doc: Some(protocol_doc),
        disabled: settings.disabled_plugins.iter().cloned().collect(),
    };

    let handle = app.handle().clone();
    let (engine, plugins) = tauri::async_runtime::block_on(async {
        let engine = Engine::new(registry.clone(), sink.clone(), permissions.clone());
        engine.set_prompt_config(PromptConfig {
            custom_instructions: settings.custom_instructions.clone(),
            ..Default::default()
        });
        let h = handle.clone();
        let plugins = PluginHost::new(
            registry.clone(),
            plugin_cfg,
            Arc::new(move || {
                let _ = h.emit(EVENT_CHANNEL, AppEvent::PluginsChanged);
            }),
        );
        if let Err(e) = plugins.watch() {
            warn!("plugin hot-reload disabled: {e:#}");
        }
        (engine, plugins)
    });

    {
        let plugins = plugins.clone();
        tauri::async_runtime::spawn(async move { plugins.sync().await });
    }
    if std::env::var_os("SIGMAI_NO_PROVIDER_WARMUP").is_none() {
        // Warm up the Copilot runtime so the first message is fast.
        let copilot = copilot.clone();
        tauri::async_runtime::spawn(async move {
            use sigmai_core::AiProvider;
            let _ = copilot.status().await;
            let _ = handle.emit(
                EVENT_CHANNEL,
                AppEvent::ProviderStatusChanged { provider_id: copilot.id().to_string() },
            );
        });
    }

    app.manage(copilot);
    app.manage(AppState { store, engine, registry, plugins, permissions, data_dir });
    Ok(())
}

/// The fully configured app builder (generic so tests can use Tauri's mock runtime).
pub fn builder<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::get_settings,
            commands::save_settings,
            commands::list_providers,
            commands::list_models,
            commands::sign_in_with_token,
            commands::list_conversations,
            commands::get_conversation,
            commands::create_conversation,
            commands::delete_conversation,
            commands::rename_conversation,
            commands::set_conversation_workspaces,
            commands::set_conversation_model,
            commands::send_message,
            commands::cancel_turn,
            commands::permission_reply,
            commands::list_plugins,
            commands::reload_plugins,
            commands::set_plugin_enabled,
            commands::list_tools,
        ])
}

/// Stop sessions, plugin processes and the Copilot runtime.
pub fn shutdown<R: Runtime>(app: &AppHandle<R>) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let copilot = app.try_state::<Arc<CopilotProvider>>().map(|c| c.inner().clone());
    let (engine, plugins) = (state.engine.clone(), state.plugins.clone());
    tauri::async_runtime::block_on(async move {
        engine.shutdown().await;
        plugins.shutdown().await;
        if let Some(c) = copilot {
            c.stop().await;
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sigmai=debug,sigmai_app_lib=debug".into()),
        )
        .init();

    builder(tauri::Builder::default())
        .build(tauri::generate_context!())
        .expect("error while building sigmAI")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                shutdown(app);
            }
        });
}

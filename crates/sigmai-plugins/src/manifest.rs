use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const MANIFEST_FILE: &str = "plugin.toml";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum PluginKind {
    /// sigmAI JSON-RPC protocol over stdio (see docs/PLUGIN_PROTOCOL.md).
    #[default]
    Process,
    /// A standard MCP server; handed to the AI provider, which manages it.
    Mcp,
}

/// `plugin.toml`
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub kind: PluginKind,
    /// Executable to launch (resolved on PATH, or relative to the plugin dir).
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
}

fn default_version() -> String {
    "0.0.0".into()
}

impl Manifest {
    pub fn load(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join(MANIFEST_FILE);
        let text = std::fs::read_to_string(&path)?;
        let m: Manifest = toml::from_str(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        m.validate()?;
        Ok(m)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if self.id.is_empty()
            || !self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            anyhow::bail!("plugin id '{}' must be non-empty and contain only [A-Za-z0-9_-]", self.id);
        }
        if self.command.trim().is_empty() {
            anyhow::bail!("plugin '{}' has an empty command", self.id);
        }
        Ok(())
    }

    /// Resolve `command`: if it looks like a relative path (`./x`, `bin/x`) use the plugin dir.
    pub fn resolved_command(&self, dir: &Path) -> PathBuf {
        let c = Path::new(&self.command);
        if c.is_relative() && self.command.contains('/') {
            dir.join(c)
        } else {
            c.to_path_buf()
        }
    }
}

/// Find every `<dir>/<plugin>/plugin.toml` in the given roots.
pub fn discover(roots: &[PathBuf]) -> Vec<(PathBuf, anyhow::Result<Manifest>)> {
    let mut out = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else { continue };
        let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            if dir.join(MANIFEST_FILE).is_file() {
                let m = Manifest::load(&dir);
                out.push((dir, m));
            }
        }
    }
    out
}

/// Turn a plugin id + tool name into a provider-safe, globally unique tool name.
pub fn qualified_tool_name(plugin_id: &str, tool: &str) -> String {
    let clean = |s: &str| {
        s.chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .collect::<String>()
    };
    format!("{}__{}", clean(plugin_id), clean(tool))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates() {
        let m: Manifest = toml::from_str(
            r#"
            id = "hello-tool"
            name = "Hello"
            command = "python3"
            args = ["main.py"]
            "#,
        )
        .unwrap();
        m.validate().unwrap();
        assert_eq!(m.kind, PluginKind::Process);
        assert_eq!(qualified_tool_name(&m.id, "greet"), "hello_tool__greet");

        let bad = Manifest { id: "bad id".into(), ..m.clone() };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn resolves_relative_commands() {
        let m: Manifest = toml::from_str("id='a'\nname='a'\ncommand='./run.sh'").unwrap();
        assert_eq!(m.resolved_command(Path::new("/p")), PathBuf::from("/p/./run.sh"));
        let m: Manifest = toml::from_str("id='a'\nname='a'\ncommand='node'").unwrap();
        assert_eq!(m.resolved_command(Path::new("/p")), PathBuf::from("node"));
    }
}

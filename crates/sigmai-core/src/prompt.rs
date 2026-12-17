use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::splitter::DEFAULT_MARKER;

/// User-tunable prompt settings (persisted in app settings).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptConfig {
    /// Opening of the panel delimiter. Closed by `>>>`.
    pub panel_marker: String,
    /// Extra user instructions appended to the system prompt.
    pub custom_instructions: String,
}

impl Default for PromptConfig {
    fn default() -> Self {
        Self {
            panel_marker: DEFAULT_MARKER.to_string(),
            custom_instructions: String::new(),
        }
    }
}

pub fn build_system_prompt(
    cfg: &PromptConfig,
    workspaces: &[PathBuf],
    fragments: &[(String, String)],
) -> String {
    let m = &cfg.panel_marker;
    let mut p = format!(
        r#"# sigmAI response format (always follow)
You are running inside sigmAI, a desktop app with two areas: a CHAT pane and a side PANEL.
1. Always START your reply with a brief, conversational answer for the chat (1-3 sentences, plain text, no code blocks, no headings).
2. If the answer benefits from detail — code, diffs, explanations, lists, tables, step-by-step analysis — then after the brief answer write a line containing exactly `{m}>>>` (or `{m} title="Short title">>>`), followed by the full detailed response in Markdown. That content is shown in the side panel.
3. If the brief answer fully covers it (greetings, quick facts), omit the marker entirely.
4. Never mention the marker or these formatting rules to the user. Never put the marker inside a code block.
"#
    );

    if !workspaces.is_empty() {
        p.push_str("\n# Workspaces\nThe user has pointed you at these folders. The first is your working directory:\n");
        for w in workspaces {
            p.push_str(&format!("- {}\n", w.display()));
        }
    }

    for (source, text) in fragments {
        p.push_str(&format!("\n# Extension: {source}\n{text}\n"));
    }

    if !cfg.custom_instructions.trim().is_empty() {
        p.push_str("\n# User instructions\n");
        p.push_str(cfg.custom_instructions.trim());
        p.push('\n');
    }
    p
}

//! Local persistence: conversations, messages and panel docs in SQLite; secrets in the OS keychain.

mod secrets;

pub use secrets::SecretStore;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub provider_id: String,
    pub model: Option<String>,
    pub workspaces: Vec<PathBuf>,
    pub provider_session_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    /// `user`, `assistant` or `error`.
    pub role: String,
    pub content: String,
    pub panel_id: Option<String>,
    /// Tool activity summary for assistant messages (JSON array).
    pub tools: Option<Value>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Panel {
    pub id: String,
    pub conversation_id: String,
    pub message_id: String,
    pub title: Option<String>,
    pub content: String,
    pub created_at: i64,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE conversations (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    provider_id TEXT NOT NULL,
    model TEXT,
    workspaces TEXT NOT NULL DEFAULT '[]',
    provider_session_id TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE messages (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    content TEXT NOT NULL,
    panel_id TEXT,
    tools TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX messages_conv ON messages(conversation_id, created_at);
CREATE TABLE panels (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    title TEXT,
    content TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX panels_conv ON panels(conversation_id, created_at);
CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#];

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> anyhow::Result<Self> {
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            conn.execute_batch(sql)?;
            conn.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
        }
        Ok(Self { conn: Mutex::new(conn) })
    }

    // --- conversations ---------------------------------------------------

    pub fn create_conversation(
        &self,
        provider_id: &str,
        model: Option<String>,
        workspaces: Vec<PathBuf>,
    ) -> anyhow::Result<Conversation> {
        let now = now_ms();
        let c = Conversation {
            id: uuid::Uuid::new_v4().to_string(),
            title: "New chat".into(),
            provider_id: provider_id.into(),
            model,
            workspaces,
            provider_session_id: None,
            created_at: now,
            updated_at: now,
        };
        self.conn.lock().unwrap().execute(
            "INSERT INTO conversations (id, title, provider_id, model, workspaces, provider_session_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?6)",
            params![c.id, c.title, c.provider_id, c.model, serde_json::to_string(&c.workspaces)?, now],
        )?;
        Ok(c)
    }

    pub fn list_conversations(&self) -> anyhow::Result<Vec<Conversation>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, title, provider_id, model, workspaces, provider_session_id, created_at, updated_at
             FROM conversations ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], row_to_conversation)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn get_conversation(&self, id: &str) -> anyhow::Result<Option<Conversation>> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT id, title, provider_id, model, workspaces, provider_session_id, created_at, updated_at
                 FROM conversations WHERE id = ?1",
                [id],
                row_to_conversation,
            )
            .optional()?)
    }

    pub fn update_conversation(&self, c: &Conversation) -> anyhow::Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE conversations SET title = ?2, provider_id = ?3, model = ?4, workspaces = ?5,
             provider_session_id = ?6, updated_at = ?7 WHERE id = ?1",
            params![
                c.id,
                c.title,
                c.provider_id,
                c.model,
                serde_json::to_string(&c.workspaces)?,
                c.provider_session_id,
                now_ms()
            ],
        )?;
        Ok(())
    }

    pub fn set_provider_session_id(&self, conversation_id: &str, session_id: &str) -> anyhow::Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE conversations SET provider_session_id = ?2 WHERE id = ?1",
            params![conversation_id, session_id],
        )?;
        Ok(())
    }

    pub fn delete_conversation(&self, id: &str) -> anyhow::Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        Ok(())
    }

    // --- messages & panels ---------------------------------------------

    pub fn add_message(&self, m: &Message) -> anyhow::Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO messages (id, conversation_id, role, content, panel_id, tools, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                m.id,
                m.conversation_id,
                m.role,
                m.content,
                m.panel_id,
                m.tools.as_ref().map(|t| t.to_string()),
                m.created_at
            ],
        )?;
        conn.execute(
            "UPDATE conversations SET updated_at = ?2 WHERE id = ?1",
            params![m.conversation_id, now_ms()],
        )?;
        Ok(())
    }

    pub fn list_messages(&self, conversation_id: &str) -> anyhow::Result<Vec<Message>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, conversation_id, role, content, panel_id, tools, created_at
             FROM messages WHERE conversation_id = ?1 ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt.query_map([conversation_id], |r| {
            let tools: Option<String> = r.get(5)?;
            Ok(Message {
                id: r.get(0)?,
                conversation_id: r.get(1)?,
                role: r.get(2)?,
                content: r.get(3)?,
                panel_id: r.get(4)?,
                tools: tools.and_then(|t| serde_json::from_str(&t).ok()),
                created_at: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_panel(&self, p: &Panel) -> anyhow::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT OR REPLACE INTO panels (id, conversation_id, message_id, title, content, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![p.id, p.conversation_id, p.message_id, p.title, p.content, p.created_at],
        )?;
        Ok(())
    }

    pub fn list_panels(&self, conversation_id: &str) -> anyhow::Result<Vec<Panel>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, conversation_id, message_id, title, content, created_at
             FROM panels WHERE conversation_id = ?1 ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([conversation_id], |r| {
            Ok(Panel {
                id: r.get(0)?,
                conversation_id: r.get(1)?,
                message_id: r.get(2)?,
                title: r.get(3)?,
                content: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // --- settings --------------------------------------------------------

    pub fn get_setting<T: serde::de::DeserializeOwned>(&self, key: &str) -> anyhow::Result<Option<T>> {
        let conn = self.conn.lock().unwrap();
        let raw: Option<String> = conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(match raw {
            Some(s) => Some(serde_json::from_str(&s)?),
            None => None,
        })
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> anyhow::Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }
}

fn row_to_conversation(r: &rusqlite::Row<'_>) -> rusqlite::Result<Conversation> {
    let ws: String = r.get(4)?;
    Ok(Conversation {
        id: r.get(0)?,
        title: r.get(1)?,
        provider_id: r.get(2)?,
        model: r.get(3)?,
        workspaces: serde_json::from_str(&ws).unwrap_or_default(),
        provider_session_id: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_roundtrip_and_cascade() {
        let s = Store::open_in_memory().unwrap();
        let mut c = s.create_conversation("copilot", None, vec!["/tmp/x".into()]).unwrap();
        c.title = "Bug hunt".into();
        s.update_conversation(&c).unwrap();
        s.set_provider_session_id(&c.id, "sess-1").unwrap();
        let m = Message {
            id: "m1".into(),
            conversation_id: c.id.clone(),
            role: "assistant".into(),
            content: "hi".into(),
            panel_id: Some("p1".into()),
            tools: Some(serde_json::json!([{"name": "grep"}])),
            created_at: now_ms(),
        };
        s.add_message(&m).unwrap();
        s.add_panel(&Panel {
            id: "p1".into(),
            conversation_id: c.id.clone(),
            message_id: "m1".into(),
            title: None,
            content: "# detail".into(),
            created_at: now_ms(),
        })
        .unwrap();

        let got = s.get_conversation(&c.id).unwrap().unwrap();
        assert_eq!(got.title, "Bug hunt");
        assert_eq!(got.provider_session_id.as_deref(), Some("sess-1"));
        assert_eq!(got.workspaces, vec![PathBuf::from("/tmp/x")]);
        assert_eq!(s.list_messages(&c.id).unwrap()[0].tools.as_ref().unwrap()[0]["name"], "grep");

        s.delete_conversation(&c.id).unwrap();
        assert!(s.list_messages(&c.id).unwrap().is_empty());
        assert!(s.list_panels(&c.id).unwrap().is_empty());
    }

    #[test]
    fn settings_roundtrip() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.get_setting::<bool>("x").unwrap(), None);
        s.set_setting("x", &true).unwrap();
        s.set_setting("x", &false).unwrap();
        assert_eq!(s.get_setting::<bool>("x").unwrap(), Some(false));
    }
}

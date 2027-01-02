//! Resumable CLI sessions, one per agent × room. A row is only a cache of the
//! CLI's private conversation; `messages` stays the source of truth.

use super::WorkspaceDb;
use crate::error::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS agent_sessions (
        agent_id TEXT NOT NULL,
        room_id TEXT NOT NULL,
        provider_kind TEXT NOT NULL,
        session_id TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        last_message_id TEXT,
        last_reply_id TEXT,
        context_tokens INTEGER NOT NULL DEFAULT 0,
        context_window INTEGER NOT NULL DEFAULT 0,
        started_at TEXT NOT NULL,
        last_used_at TEXT NOT NULL,
        turns INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (agent_id, room_id)
    );";

pub(crate) fn install(conn: &mut Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AgentSession {
    pub agent_id: String,
    pub room_id: String,
    pub provider_kind: String,
    pub session_id: String,
    pub fingerprint: String,
    /// Newest room message already delivered to the session.
    pub last_message_id: Option<String>,
    /// The agent's own reply from the last turn (already in the session).
    pub last_reply_id: Option<String>,
    pub context_tokens: u64,
    pub context_window: u64,
    pub started_at: String,
    pub last_used_at: String,
    pub turns: i64,
}

impl WorkspaceDb {
    pub fn agent_session(&self, agent_id: &str, room_id: &str) -> Result<Option<AgentSession>> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT agent_id, room_id, provider_kind, session_id, fingerprint, last_message_id,
                        last_reply_id, context_tokens, context_window, started_at, last_used_at, turns
                 FROM agent_sessions WHERE agent_id = ?1 AND room_id = ?2",
                params![agent_id, room_id],
                |row| {
                    Ok(AgentSession {
                        agent_id: row.get(0)?,
                        room_id: row.get(1)?,
                        provider_kind: row.get(2)?,
                        session_id: row.get(3)?,
                        fingerprint: row.get(4)?,
                        last_message_id: row.get(5)?,
                        last_reply_id: row.get(6)?,
                        context_tokens: row.get::<_, i64>(7)?.max(0) as u64,
                        context_window: row.get::<_, i64>(8)?.max(0) as u64,
                        started_at: row.get(9)?,
                        last_used_at: row.get(10)?,
                        turns: row.get(11)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn save_agent_session(&self, s: &AgentSession) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO agent_sessions (agent_id, room_id, provider_kind, session_id, fingerprint,
                 last_message_id, last_reply_id, context_tokens, context_window, started_at,
                 last_used_at, turns)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(agent_id, room_id) DO UPDATE SET
                 provider_kind = excluded.provider_kind, session_id = excluded.session_id,
                 fingerprint = excluded.fingerprint, last_message_id = excluded.last_message_id,
                 last_reply_id = excluded.last_reply_id, context_tokens = excluded.context_tokens,
                 context_window = excluded.context_window, started_at = excluded.started_at,
                 last_used_at = excluded.last_used_at, turns = excluded.turns",
            params![
                s.agent_id,
                s.room_id,
                s.provider_kind,
                s.session_id,
                s.fingerprint,
                s.last_message_id,
                s.last_reply_id,
                s.context_tokens.min(i64::MAX as u64) as i64,
                s.context_window.min(i64::MAX as u64) as i64,
                s.started_at,
                s.last_used_at,
                s.turns,
            ],
        )?;
        Ok(())
    }

    pub fn list_agent_sessions(&self, agent_id: &str) -> Result<Vec<AgentSession>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT agent_id, room_id, provider_kind, session_id, fingerprint, last_message_id,
                    last_reply_id, context_tokens, context_window, started_at, last_used_at, turns
             FROM agent_sessions
             WHERE agent_id = ?1
             ORDER BY last_used_at DESC, rowid DESC",
        )?;
        let rows = stmt.query_map(params![agent_id], |row| {
            Ok(AgentSession {
                agent_id: row.get(0)?,
                room_id: row.get(1)?,
                provider_kind: row.get(2)?,
                session_id: row.get(3)?,
                fingerprint: row.get(4)?,
                last_message_id: row.get(5)?,
                last_reply_id: row.get(6)?,
                context_tokens: row.get::<_, i64>(7)?.max(0) as u64,
                context_window: row.get::<_, i64>(8)?.max(0) as u64,
                started_at: row.get(9)?,
                last_used_at: row.get(10)?,
                turns: row.get(11)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn delete_agent_session(&self, agent_id: &str, room_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM agent_sessions WHERE agent_id = ?1 AND room_id = ?2",
            params![agent_id, room_id],
        )?;
        Ok(())
    }

    pub fn delete_all_agent_sessions(&self, agent_id: &str) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "DELETE FROM agent_sessions WHERE agent_id = ?1",
            params![agent_id],
        )?;
        Ok(n)
    }
}

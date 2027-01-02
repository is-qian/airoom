//! Tracks completed memory consolidation runs (synthesizing episodes into notes).

use super::WorkspaceDb;
use crate::error::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS memory_consolidations (
        id TEXT PRIMARY KEY,
        agent_id TEXT NOT NULL,
        mode TEXT NOT NULL,
        episodes_json TEXT NOT NULL,
        notes_json TEXT NOT NULL,
        summary TEXT NOT NULL,
        created_at TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_memory_consolidations_agent
        ON memory_consolidations(agent_id, created_at DESC);";

pub(crate) fn install(conn: &mut Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryConsolidation {
    pub id: String,
    pub agent_id: String,
    /// `"llm"`, `"rule"`, or `"rule_fallback"`.
    pub mode: String,
    pub episodes: Vec<String>,
    pub notes: Vec<String>,
    pub summary: String,
    pub created_at: String,
}

impl WorkspaceDb {
    pub fn record_consolidation(&self, rec: &MemoryConsolidation) -> Result<()> {
        let episodes_json = serde_json::to_string(&rec.episodes)?;
        let notes_json = serde_json::to_string(&rec.notes)?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO memory_consolidations
                (id, agent_id, mode, episodes_json, notes_json, summary, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                rec.id,
                rec.agent_id,
                rec.mode,
                episodes_json,
                notes_json,
                rec.summary,
                rec.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_consolidations(
        &self,
        agent_id: &str,
        limit: usize,
    ) -> Result<Vec<MemoryConsolidation>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, agent_id, mode, episodes_json, notes_json, summary, created_at
             FROM memory_consolidations
             WHERE agent_id = ?1
             ORDER BY created_at DESC, rowid DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![agent_id, limit.clamp(1, 200) as i64], |row| {
            let episodes_raw: String = row.get(3)?;
            let notes_raw: String = row.get(4)?;
            Ok(MemoryConsolidation {
                id: row.get(0)?,
                agent_id: row.get(1)?,
                mode: row.get(2)?,
                episodes: serde_json::from_str(&episodes_raw).unwrap_or_default(),
                notes: serde_json::from_str(&notes_raw).unwrap_or_default(),
                summary: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn consolidated_episode_paths(&self, agent_id: &str) -> Result<HashSet<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT episodes_json FROM memory_consolidations WHERE agent_id = ?1",
        )?;
        let rows = stmt.query_map(params![agent_id], |row| row.get::<_, String>(0))?;
        let mut out = HashSet::new();
        for raw in rows.flatten() {
            if let Ok(paths) = serde_json::from_str::<Vec<String>>(&raw) {
                out.extend(paths);
            }
        }
        Ok(out)
    }

    /// Records token usage for a background LLM call (such as memory consolidation)
    /// directly in `api_usage` so it appears in the usage dashboard.
    pub fn record_background_api_usage(
        &self,
        id: &str,
        agent_id: &str,
        provider_kind: &str,
        model: &str,
        usage: &crate::models::TokenUsage,
    ) -> Result<()> {
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO api_usage
                (trace_id, started_at, agent_id, provider_kind, model, is_estimated,
                 input_tokens, output_tokens, cached_input_tokens, total_tokens, cost_usd)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                id,
                now,
                agent_id,
                provider_kind,
                model,
                usage.is_estimated as i32,
                usage.input_tokens as i64,
                usage.output_tokens as i64,
                usage.cached_input_tokens as i64,
                usage.total_tokens as i64,
                usage.cost_usd,
            ],
        )?;
        Ok(())
    }
}

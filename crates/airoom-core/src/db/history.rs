//! History lookup for agent memory: scoped full-text search, id resolution,
//! neighbourhood reads and per-agent episode cursors.

use super::{make_snippet, WorkspaceDb};
use crate::error::Result;
use crate::models::{Attachment, Message, SenderKind, ToolCallRecord};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;

/// Queries shorter than this cannot use the trigram index and fall back to `instr`.
pub(crate) const TRIGRAM_MIN_CHARS: usize = 3;

const MESSAGE_COLUMNS: &str = "m.id, m.room_id, m.sender_kind, m.sender_id, m.sender_name, m.content, m.tool_calls_json, m.attachments_json, m.reply_to_id, m.created_at";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HistoryHit {
    pub message_id: String,
    pub room_id: String,
    pub room_name: String,
    pub sender_name: String,
    pub snippet: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ConversationStat {
    pub room_id: String,
    pub room_name: String,
    pub kind: String,
    pub message_count: i64,
    pub own_message_count: i64,
    pub first_at: Option<String>,
    pub last_at: Option<String>,
}

/// Quote one literal term as an FTS5 phrase.
pub(crate) fn fts_phrase(term: &str) -> String {
    format!("\"{}\"", term.replace('"', "\"\""))
}

/// Builds an FTS5 prefilter for literal terms. Terms shorter than the trigram
/// window are skipped here and must still be checked with `instr`.
pub(crate) fn fts_prefilter(terms: &[String], column: Option<&str>) -> Option<String> {
    let parts: Vec<String> = terms
        .iter()
        .filter(|t| t.chars().count() >= TRIGRAM_MIN_CHARS)
        .map(|t| match column {
            Some(col) => format!("{col} : {}", fts_phrase(t)),
            None => fts_phrase(t),
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" AND "))
}

/// Recreates `messages_fts` with the trigram tokenizer (CJK and identifiers
/// become searchable) when an older unicode61 index is found.
pub(crate) fn migrate_fts_to_trigram(conn: &mut Connection) -> Result<()> {
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = 'messages_fts'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if sql.as_deref().is_some_and(|s| s.contains("trigram")) {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "DROP TABLE IF EXISTS messages_fts;
         CREATE VIRTUAL TABLE messages_fts USING fts5(
             message_id UNINDEXED,
             room_id UNINDEXED,
             sender_name,
             content,
             tokenize='trigram'
         );
         INSERT INTO messages_fts (message_id, room_id, sender_name, content)
             SELECT id, room_id, sender_name, content FROM messages;",
    )?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn row_to_message(row: &Row<'_>) -> rusqlite::Result<Message> {
    let kind_str: String = row.get(2)?;
    let tc_json: String = row.get(6)?;
    let att_json: String = row.get(7)?;
    let sender_kind = match kind_str.as_str() {
        "user" => SenderKind::User,
        "agent" => SenderKind::Agent,
        _ => SenderKind::System,
    };
    let tool_calls: Vec<ToolCallRecord> = serde_json::from_str(&tc_json).unwrap_or_default();
    let attachments: Vec<Attachment> = serde_json::from_str(&att_json).unwrap_or_default();
    Ok(Message {
        id: row.get(0)?,
        room_id: row.get(1)?,
        sender_kind,
        sender_id: row.get(3)?,
        sender_name: row.get(4)?,
        content: row.get(5)?,
        tool_calls,
        attachments,
        reply_to_id: row.get(8)?,
        created_at: row.get(9)?,
    })
}

pub struct HistoryQuery<'a> {
    pub room_ids: &'a [String],
    pub terms: &'a [String],
    pub sender: Option<&'a str>,
    pub since: Option<&'a str>,
    pub until: Option<&'a str>,
    pub limit: usize,
}

impl WorkspaceDb {
    /// Literal AND search over message bodies, limited to `room_ids`.
    pub fn search_history(&self, q: &HistoryQuery<'_>) -> Result<Vec<HistoryHit>> {
        if q.room_ids.is_empty() || (q.terms.is_empty() && q.sender.is_none()) {
            return Ok(Vec::new());
        }
        let rooms = serde_json::to_string(q.room_ids)?;
        let fts = fts_prefilter(q.terms, Some("content"));
        let mut sql = String::from(
            "SELECT m.id, m.room_id, r.name, m.sender_name, m.content, m.created_at
             FROM messages m JOIN rooms r ON r.id = m.room_id
             WHERE m.room_id IN (SELECT value FROM json_each(?1))
               AND (?2 IS NULL OR m.id IN (SELECT message_id FROM messages_fts WHERE messages_fts MATCH ?2))
               AND (?3 IS NULL OR instr(lower(m.sender_name), lower(?3)))
               AND (?4 IS NULL OR julianday(m.created_at) >= julianday(?4))
               AND (?5 IS NULL OR julianday(m.created_at) < julianday(?5))",
        );
        for i in 0..q.terms.len() {
            sql.push_str(&format!(" AND instr(lower(m.content), lower(?{}))", i + 7));
        }
        sql.push_str(" ORDER BY m.created_at DESC, m.rowid DESC LIMIT ?6");
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&sql)?;
        let mut values: Vec<rusqlite::types::Value> = vec![
            rooms.into(),
            fts.into(),
            q.sender.map(str::to_owned).into(),
            q.since.map(str::to_owned).into(),
            q.until.map(str::to_owned).into(),
            (q.limit.clamp(1, 100) as i64).into(),
        ];
        values.extend(q.terms.iter().map(|t| rusqlite::types::Value::from(t.clone())));
        let first = q.terms.first().cloned().unwrap_or_default();
        let rows = stmt.query_map(rusqlite::params_from_iter(values), |row| {
            Ok(HistoryHit {
                message_id: row.get(0)?,
                room_id: row.get(1)?,
                room_name: row.get(2)?,
                sender_name: row.get(3)?,
                snippet: make_snippet(&row.get::<_, String>(4)?, &first),
                created_at: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Resolves a full id or a unique id prefix (at least 4 chars) within `room_ids`.
    /// Returns `Ok(None)` when nothing or more than one message matches.
    pub fn resolve_message(&self, room_ids: &[String], id_or_prefix: &str) -> Result<Option<Message>> {
        let needle = id_or_prefix.trim().trim_start_matches('#');
        if needle.chars().count() < 4 || room_ids.is_empty() {
            return Ok(None);
        }
        let rooms = serde_json::to_string(room_ids)?;
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {MESSAGE_COLUMNS} FROM messages m
             WHERE m.room_id IN (SELECT value FROM json_each(?1))
               AND (m.id = ?2 OR substr(m.id, 1, length(?2)) = ?2)
             ORDER BY (m.id = ?2) DESC LIMIT 2"
        ))?;
        let found: Vec<Message> = stmt
            .query_map(params![rooms, needle], row_to_message)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(match found.as_slice() {
            [only] => Some(only.clone()),
            [exact, _] if exact.id == needle => Some(exact.clone()),
            _ => None,
        })
    }

    /// `before` messages preceding the anchor, the anchor, and `after` following ones (ascending).
    pub fn messages_around(&self, room_id: &str, message_id: &str, before: usize, after: usize) -> Result<Vec<Message>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "WITH anchor AS (
                SELECT created_at, rowid FROM messages WHERE room_id = ?1 AND id = ?2
             ), earlier AS (
                SELECT rowid FROM messages
                WHERE room_id = ?1 AND (created_at, rowid) < (SELECT * FROM anchor)
                ORDER BY created_at DESC, rowid DESC LIMIT ?3
             ), later AS (
                SELECT rowid FROM messages
                WHERE room_id = ?1 AND (created_at, rowid) >= (SELECT * FROM anchor)
                ORDER BY created_at, rowid LIMIT ?4
             )
             SELECT {MESSAGE_COLUMNS} FROM messages m
             WHERE m.rowid IN (SELECT * FROM earlier UNION ALL SELECT * FROM later)
             ORDER BY m.created_at, m.rowid"
        ))?;
        let rows = stmt.query_map(
            params![room_id, message_id, before as i64, (after + 1) as i64],
            row_to_message,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Messages strictly after `after_id` (ascending). When the cursor message no
    /// longer exists the caller gets `None` and should restart from recent history.
    pub fn messages_after(&self, room_id: &str, after_id: &str, limit: usize) -> Result<Option<Vec<Message>>> {
        let conn = self.conn.lock().unwrap();
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE room_id = ?1 AND id = ?2)",
            params![room_id, after_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        let mut stmt = conn.prepare(&format!(
            "SELECT {MESSAGE_COLUMNS} FROM messages m
             WHERE m.room_id = ?1 AND (m.created_at, m.rowid) > (
                 SELECT created_at, rowid FROM messages WHERE room_id = ?1 AND id = ?2
             )
             ORDER BY m.created_at, m.rowid LIMIT ?3"
        ))?;
        let rows = stmt.query_map(params![room_id, after_id, limit as i64], row_to_message)?;
        Ok(Some(rows.collect::<rusqlite::Result<_>>()?))
    }

    pub fn conversation_stats(
        &self,
        room_ids: &[String],
        agent_id: &str,
        since: Option<&str>,
        until: Option<&str>,
    ) -> Result<Vec<ConversationStat>> {
        let rooms = serde_json::to_string(room_ids)?;
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT r.id, r.name, r.kind, COUNT(m.id),
                    COALESCE(SUM(m.sender_id = ?2), 0), MIN(m.created_at), MAX(m.created_at)
             FROM rooms r LEFT JOIN messages m ON m.room_id = r.id
               AND (?3 IS NULL OR julianday(m.created_at) >= julianday(?3))
               AND (?4 IS NULL OR julianday(m.created_at) < julianday(?4))
             WHERE r.id IN (SELECT value FROM json_each(?1))
             GROUP BY r.id ORDER BY MAX(m.created_at) DESC",
        )?;
        let rows = stmt.query_map(params![rooms, agent_id, since, until], |row| {
            Ok(ConversationStat {
                room_id: row.get(0)?,
                room_name: row.get(1)?,
                kind: row.get(2)?,
                message_count: row.get(3)?,
                own_message_count: row.get(4)?,
                first_at: row.get(5)?,
                last_at: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn memory_cursor(&self, agent_id: &str, room_id: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT last_message_id FROM memory_cursors WHERE agent_id = ?1 AND room_id = ?2",
                params![agent_id, room_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn set_memory_cursor(&self, agent_id: &str, room_id: &str, message_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO memory_cursors (agent_id, room_id, last_message_id, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(agent_id, room_id) DO UPDATE SET
                last_message_id = excluded.last_message_id, updated_at = excluded.updated_at",
            params![agent_id, room_id, message_id, chrono::Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_unicode61_index_is_rebuilt_as_trigram() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("chat.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE messages (id TEXT PRIMARY KEY, room_id TEXT NOT NULL, sender_kind TEXT NOT NULL,
                    sender_id TEXT, sender_name TEXT NOT NULL, content TEXT NOT NULL,
                    tool_calls_json TEXT NOT NULL, attachments_json TEXT NOT NULL DEFAULT '[]',
                    reply_to_id TEXT, created_at TEXT NOT NULL);
                 CREATE VIRTUAL TABLE messages_fts USING fts5(message_id UNINDEXED, room_id UNINDEXED,
                    sender_name, content, tokenize='unicode61');
                 INSERT INTO messages VALUES ('m1','r','user',NULL,'U','串口重连上限 30 秒','[]','[]',NULL,'2027-01-01T00:00:00Z');
                 INSERT INTO messages_fts VALUES ('m1','r','U','串口重连上限 30 秒');",
            )
            .unwrap();
        }
        let mut conn = Connection::open(&path).unwrap();
        migrate_fts_to_trigram(&mut conn).unwrap();
        migrate_fts_to_trigram(&mut conn).unwrap();
        let hit: String = conn
            .query_row(
                "SELECT message_id FROM messages_fts WHERE messages_fts MATCH ?1",
                [fts_prefilter(&["重连上".into()], Some("content")).unwrap()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hit, "m1");
    }

    #[test]
    fn prefilter_quotes_terms_and_skips_short_ones() {
        let terms = vec!["重连".to_string(), "a\"b\"c".to_string(), "CRC_50%".to_string()];
        assert_eq!(
            fts_prefilter(&terms, None).unwrap(),
            "\"a\"\"b\"\"c\" AND \"CRC_50%\""
        );
        assert!(fts_prefilter(&["重连".into()], None).is_none());
    }
}

use super::WorkspaceDb;
use crate::error::{AiRoomError, Result};
use crate::runtime::AppRuntime;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

type Fields = BTreeMap<String, String>;

#[derive(Deserialize)]
pub struct RecordRequest {
    plugin_id: String,
    generation: String,
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Operation {
    List {
        query: String,
        #[serde(default)]
        offset: u32,
    },
    Read {
        id: String,
    },
    Create {
        fields: Fields,
        message_id: Option<String>,
    },
    Update {
        id: String,
        revision: i64,
        fields: Fields,
    },
    Delete {
        id: String,
        revision: i64,
    },
}

#[derive(Serialize)]
pub struct RecordSummary {
    id: String,
    revision: i64,
    fields: Fields,
    updated_at: i64,
    message_id: Option<String>,
    room_id: Option<String>,
    room_name: Option<String>,
    sender: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordResponse {
    List {
        records: Vec<RecordSummary>,
        more: bool,
    },
    Detail {
        fields: Fields,
        revision: i64,
    },
    Saved,
    Conflict,
}

impl AppRuntime {
    pub fn extension_records(
        &self,
        workspace_id: &str,
        request: RecordRequest,
    ) -> Result<RecordResponse> {
        self.plugins()
            .check_workspace_records(&request.plugin_id, &request.generation)?;
        self.get_or_load_workspace(workspace_id)?
            .db
            .records(&request.plugin_id, request.operation)
    }
}

fn encode(fields: Fields) -> Result<String> {
    if fields.len() > 16 || fields.keys().any(|k| k.is_empty() || k.len() > 128) {
        return Err(AiRoomError::InvalidInput("Invalid record fields".into()));
    }
    let data = serde_json::to_string(&fields)?;
    if data.len() > 16 * 1024 * 1024 {
        return Err(AiRoomError::InvalidInput("Record too large".into()));
    }
    Ok(data)
}

impl WorkspaceDb {
    fn records(&self, plugin: &str, op: Operation) -> Result<RecordResponse> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().timestamp_millis();
        let changed = match op {
            Operation::List { query, offset } => {
                const PAGE: usize = 50;
                let mut stmt = conn.prepare(
                    "SELECT e.id, e.revision, e.updated_at, m.id, r.id, r.name, m.sender_name,
                            (SELECT json_group_object(key, substr(value, 1, 256)) FROM json_each(e.fields))
                     FROM extension_records e LEFT JOIN messages m ON e.message_id = m.id
                     LEFT JOIN rooms r ON m.room_id = r.id
                     WHERE e.plugin_id = ?1 AND (?2 = '' OR EXISTS (
                        SELECT 1 FROM json_each(e.fields) WHERE instr(lower(value), lower(?2))))
                     ORDER BY e.updated_at DESC, e.rowid DESC LIMIT ?3 OFFSET ?4",
                )?;
                let mut rows = stmt.query(params![plugin, query.trim(), PAGE + 1, offset])?;
                let mut records = Vec::new();
                while let Some(row) = rows.next()? {
                    if records.len() == PAGE {
                        return Ok(RecordResponse::List {
                            records,
                            more: true,
                        });
                    }
                    records.push(RecordSummary {
                        id: row.get(0)?,
                        revision: row.get(1)?,
                        updated_at: row.get(2)?,
                        message_id: row.get(3)?,
                        room_id: row.get(4)?,
                        room_name: row.get(5)?,
                        sender: row.get(6)?,
                        fields: serde_json::from_str(&row.get::<_, String>(7)?)?,
                    });
                }
                return Ok(RecordResponse::List {
                    records,
                    more: false,
                });
            }
            Operation::Read { id } => {
                let entry = conn.query_row(
                    "SELECT fields, revision FROM extension_records WHERE plugin_id = ?1 AND id = ?2",
                    params![plugin, id], |row| Ok((row.get::<_, String>(0)?, row.get(1)?))
                ).optional()?;
                return Ok(match entry {
                    Some((json, revision)) => RecordResponse::Detail {
                        fields: serde_json::from_str(&json)?,
                        revision,
                    },
                    None => RecordResponse::Conflict,
                });
            }
            Operation::Create { fields, message_id } => conn.execute(
                "INSERT INTO extension_records (plugin_id, id, fields, message_id, updated_at)
                 VALUES (?1, ?2, ?3, (SELECT id FROM messages WHERE id = ?4), ?5)",
                params![
                    plugin,
                    Uuid::new_v4().to_string(),
                    encode(fields)?,
                    message_id,
                    now
                ],
            )?,
            Operation::Update {
                id,
                revision,
                fields,
            } => conn.execute(
                "UPDATE extension_records SET fields = ?4, updated_at = ?5, revision = revision + 1
                 WHERE plugin_id = ?1 AND id = ?2 AND revision = ?3",
                params![plugin, id, revision, encode(fields)?, now],
            )?,
            Operation::Delete { id, revision } => conn.execute(
                "DELETE FROM extension_records WHERE plugin_id = ?1 AND id = ?2 AND revision = ?3",
                params![plugin, id, revision],
            )?,
        };
        Ok(if changed == 1 {
            RecordResponse::Saved
        } else {
            RecordResponse::Conflict
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Operation::*;

    fn list(db: &WorkspaceDb, plugin: &str, query: &str) -> Vec<RecordSummary> {
        let RecordResponse::List { records, .. } = db
            .records(
                plugin,
                List {
                    query: query.into(),
                    offset: 0,
                },
            )
            .unwrap()
        else {
            panic!()
        };
        records
    }

    fn create(db: &WorkspaceDb, message_id: Option<String>) {
        db.records(
            "sample",
            Create {
                fields: Fields::from([
                    ("label".into(), "Release".into()),
                    (
                        "text".into(),
                        format!("{}\n  摘录 100%_\n", "a".repeat(70000)),
                    ),
                ]),
                message_id,
            },
        )
        .unwrap();
    }

    #[test]
    fn isolated_persistent_records_keep_text_after_source_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("one.db");
        let db = WorkspaceDb::open(&path, &[], 3, "en").unwrap();
        let room = db.list_rooms().unwrap().remove(0);
        let msg = db.list_messages(&room.id, 1).unwrap().remove(0);
        create(&db, Some(msg.id.clone()));
        let entry = list(&db, "sample", "release").remove(0);
        assert_eq!(entry.room_name, Some(room.name));
        assert_eq!(entry.message_id, Some(msg.id.clone()));
        assert_eq!(entry.sender, Some(msg.sender_name));
        assert_eq!(entry.fields["text"].len(), 256);
        assert!(list(&db, "sample", "0_x").is_empty());
        assert!(list(&db, "other", "").is_empty());
        assert!(list(
            &WorkspaceDb::open(&dir.path().join("two.db"), &[], 3, "en").unwrap(),
            "sample",
            ""
        )
        .is_empty());
        db.delete_room(&room.id).unwrap();
        drop(db);
        let db = WorkspaceDb::open(&path, &[], 3, "en").unwrap();
        let orphan = list(&db, "sample", "摘录 100%_").remove(0);
        assert_eq!(orphan.id, entry.id);
        assert!(orphan.message_id.is_none());
        let RecordResponse::Detail { fields, .. } =
            db.records("sample", Read { id: entry.id }).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            fields["text"],
            format!("{}\n  摘录 100%_\n", "a".repeat(70000))
        );
        create(&db, Some(msg.id));
        assert_eq!(list(&db, "sample", "").len(), 2);
    }

    #[test]
    fn paginate_matching_records_and_reject_invalid_fields() {
        let db = WorkspaceDb::open(std::path::Path::new(":memory:"), &[], 3, "en").unwrap();
        let insert = |key: &str, n: usize| {
            db.records(
                "sample",
                Create {
                    fields: Fields::from([(key.into(), format!("row {n}"))]),
                    message_id: None,
                },
            )
        };
        assert!(insert("", 0).is_err());
        assert!(insert(&"a".repeat(129), 0).is_err());
        for n in 0..51 {
            insert("name", n).unwrap();
        }
        let page = |offset| {
            let RecordResponse::List { records, more } = db
                .records(
                    "sample",
                    List {
                        query: "row".into(),
                        offset,
                    },
                )
                .unwrap()
            else {
                panic!()
            };
            (records, more)
        };
        let (first, more) = page(0);
        assert!(more);
        assert_eq!(first.len(), 50);
        let (last, more) = page(50);
        assert!(!more);
        assert_eq!(last.len(), 1);
        assert!(!first.iter().any(|r| r.id == last[0].id));
    }

    #[test]
    fn reject_cross_plugin_access_and_stale_writes() {
        let db = WorkspaceDb::open(std::path::Path::new(":memory:"), &[], 3, "en").unwrap();
        create(&db, None);
        let entry = list(&db, "sample", "").remove(0);
        let id = entry.id;
        let update = || Update {
            id: id.clone(),
            revision: entry.revision,
            fields: Fields::from([("text".into(), "  code\n".into())]),
        };
        let delete = |revision| Delete {
            id: id.clone(),
            revision,
        };
        for op in [Read { id: id.clone() }, update(), delete(entry.revision)] {
            assert!(matches!(
                db.records("other", op).unwrap(),
                RecordResponse::Conflict
            ));
        }
        assert!(matches!(
            db.records("sample", update()).unwrap(),
            RecordResponse::Saved
        ));
        for op in [update(), delete(entry.revision)] {
            assert!(matches!(
                db.records("sample", op).unwrap(),
                RecordResponse::Conflict
            ));
        }
        let RecordResponse::Detail { fields, revision } =
            db.records("sample", Read { id: id.clone() }).unwrap()
        else {
            panic!()
        };
        assert_eq!(fields["text"], "  code\n");
        assert_eq!(revision, entry.revision + 1);
        assert!(matches!(
            db.records("sample", delete(revision)).unwrap(),
            RecordResponse::Saved
        ));
        assert!(list(&db, "sample", "").is_empty());
    }
}

use rusqlite::{Connection, Result, TransactionBehavior};

// Keep the old table intact for rollback. Never replay it after a record is deleted.
pub(super) fn import_records(conn: &mut Connection) -> Result<()> {
    if !conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='notes')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS extension_imports (source TEXT PRIMARY KEY);
         INSERT INTO extension_records(plugin_id, id, fields, message_id, updated_at, revision)
         SELECT 'notebook', id, json_object('title', title, 'body', body), message_id, updated_at, revision
         FROM notes WHERE NOT EXISTS (SELECT 1 FROM extension_imports WHERE source = 'notes')
         ORDER BY rowid;
         INSERT OR IGNORE INTO extension_imports VALUES ('notes');",
    )?;
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::super::WorkspaceDb;
    use rusqlite::Connection;

    #[test]
    fn import_once_and_keep_original() -> crate::error::Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let open = || WorkspaceDb::open(&path, &[], 3, "en");
        let db = open()?;
        let message = db.list_messages(&db.list_rooms()?[0].id, 1)?.remove(0);
        {
            let conn = db.conn.lock().unwrap();
            conn.execute_batch(
                "CREATE TABLE notes(id, title, body, message_id, updated_at, revision);",
            )?;
            conn.execute(
                "INSERT INTO notes VALUES ('x', 'Title', '  code', ?1, 17, 3)",
                [&message.id],
            )?;
        }
        drop(db);
        let db = open()?;
        let conn = db.conn.lock().unwrap();
        let count = |db: &Connection, sql| db.query_row(sql, [], |r| r.get::<_, i64>(0));
        assert_eq!(
            count(
                &conn,
                "SELECT count(*) FROM extension_records WHERE plugin_id='notebook'
            AND id='x' AND fields->>'title'='Title' AND fields->>'body'='  code'
            AND message_id IS NOT NULL AND updated_at=17 AND revision=3"
            )?,
            1
        );
        conn.execute("DELETE FROM extension_records", [])?;
        drop(conn);
        drop(db);
        let db = open()?;
        let conn = db.conn.lock().unwrap();
        assert_eq!(count(&conn, "SELECT count(*) FROM extension_records")?, 0);
        assert_eq!(count(&conn, "SELECT count(*) FROM notes")?, 1);
        Ok(())
    }
}

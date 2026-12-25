use airoom_core::db::WorkspaceDb;
use airoom_core::models::{AgentTurnTrace, TokenUsage};

#[test]
fn usage_survives_trace_pruning_and_clearing_without_double_counting() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("test.db");
    let open = || WorkspaceDb::open(&file, &[], 1, "en").unwrap();
    let db = open();
    let mut trace = AgentTurnTrace {
        id: String::new(),
        room_id: "room".into(),
        agent_id: "agent".into(),
        message_id: None,
        provider_kind: "OpenAI Compatible".into(),
        model: "model".into(),
        cli_command: None,
        status: "running".into(),
        duration_ms: 0,
        usage: TokenUsage {
            input_tokens: 10,
            output_tokens: 5,
            total_tokens: 15,
            ..Default::default()
        },
        context_messages: vec![],
        steps: vec![],
        stderr_log: String::new(),
        created_at: String::new(),
    };
    for n in 0..35 {
        trace.id = n.to_string();
        trace.created_at = format!("2026-01-01T00:00:{n:02}Z");
        trace.status = "running".into();
        trace.usage.is_estimated = n >= 32;
        db.insert_agent_trace(&trace).unwrap();
        if n == 0 {
            assert!(db.api_usage(0).unwrap().is_empty());
        }
        trace.status = match n {
            31 | 34 => "canceled",
            33 => "error",
            _ => "completed",
        }
        .into();
        assert!(db.update_agent_trace(&trace).unwrap());
        db.update_agent_trace(&trace).unwrap();
    }
    assert_eq!(db.clear_agent_traces("agent", None).unwrap(), 30);
    drop(db);
    let db = open();
    let rows = db.api_usage(0).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().find(|r| r.is_estimated).unwrap().turns, 1);
    let exact = rows.iter().find(|r| !r.is_estimated).unwrap();
    assert_eq!(exact.turns, 32);
    assert_eq!(exact.total_tokens, 480);
    let since = chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:32Z").unwrap();
    let recent = db.api_usage(since.timestamp()).unwrap();
    assert_eq!(recent.len(), 1);
    assert!(recent[0].is_estimated);
}

#[test]
fn retained_history_is_imported_once_on_upgrade() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("old.db");
    let open = || WorkspaceDb::open(&file, &[], 1, "en").unwrap();
    drop(open());
    let conn = rusqlite::Connection::open(&file).unwrap();
    conn.execute_batch(
        "DROP TRIGGER record_api_usage;
         DROP TABLE api_usage;
         ALTER TABLE agent_traces DROP COLUMN last_context_tokens;
         ALTER TABLE agent_traces DROP COLUMN cost_usd;
         INSERT INTO agent_traces (id, agent_id, room_id, provider_kind, model, status, created_at, total_tokens)
         VALUES ('old', 'agent', 'room', 'OpenAI Compatible', 'model', 'completed', '2026-01-01T00:00:00Z', 30);",
    ).unwrap();
    drop(conn);
    for _ in 0..2 {
        let rows = open().api_usage(0).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].total_tokens, 30);
        assert_eq!(rows[0].cost_usd, None);
    }
}

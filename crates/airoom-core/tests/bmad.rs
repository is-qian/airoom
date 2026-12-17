use airoom_core::bmad::{Action, Command, Flow, Spec, Status, Task};
use airoom_core::config::ConfigStore;
use airoom_core::db::WorkspaceDb;
use airoom_core::models::{GlobalConfig, RoomKind};
use airoom_core::runtime::AppRuntime;
use tokio::time::{sleep, timeout, Duration};

fn spec(member: &str) -> Spec {
    Spec {
        flow: Flow::Feature,
        goal: "Test task".into(),
        criteria: vec!["Verified".into()],
        members: vec![member.into(); 4],
        auto_fix_limit: 0,
    }
}

fn command(t: &Task, action: Action) -> Command {
    Command {
        id: t.id.clone(),
        version: t.version,
        action,
    }
}

async fn wait_for(runtime: &AppRuntime, ws: &str, room: &str, status: Status) -> Task {
    timeout(Duration::from_secs(5), async {
        loop {
            let t = runtime.bmad_tasks(ws, room).unwrap().remove(0);
            if t.status == status {
                return t;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn dm_rejects_creation_but_existing_tasks_remain_usable() {
    let temp = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(temp.path().join("config")).unwrap();
    let runtime = AppRuntime::with_config_store(store).unwrap();
    let snapshot = runtime.open_workspace(temp.path()).unwrap();
    let ws = &snapshot.workspace.id;
    let dm = snapshot
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Dm)
        .unwrap();
    let mut task = Task::new(&dm.id, spec(&dm.member_ids[0]));
    let create = Action::Create {
        spec: task.spec.clone(),
    };
    let err = runtime
        .bmad_command(ws, &dm.id, command(&task, create))
        .unwrap_err();
    assert!(err.to_string().contains("群聊"));
    assert!(runtime.bmad_tasks(ws, &dm.id).unwrap().is_empty());

    let db = WorkspaceDb::open(
        &ConfigStore::workspace_db_path(&snapshot.workspace.path),
        &GlobalConfig::default().agent_templates,
        4,
        "en",
    )
    .unwrap();
    db.save_bmad_task(&mut task).unwrap();
    runtime
        .bmad_command(ws, &dm.id, command(&task, Action::Start))
        .unwrap();
    let t = wait_for(&runtime, ws, &dm.id, Status::Confirm).await;
    runtime
        .bmad_command(ws, &dm.id, command(&t, Action::Drop))
        .unwrap();
    assert_eq!(
        runtime.bmad_tasks(ws, &dm.id).unwrap()[0].status,
        Status::Dropped
    );
}

#[tokio::test]
async fn mock_run_pauses_resumes_and_survives_reopening() {
    let temp = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(temp.path().join("config")).unwrap();
    let runtime = AppRuntime::with_config_store(store.clone()).unwrap();
    let snapshot = runtime.open_workspace(temp.path()).unwrap();
    let ws = &snapshot.workspace.id;
    let room = snapshot
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap();
    let id = &room.id;
    let draft = Task::new(id, spec(&room.member_ids[0]));
    let create = || {
        command(
            &draft,
            Action::Create {
                spec: draft.spec.clone(),
            },
        )
    };
    runtime.bmad_command(ws, id, create()).unwrap();
    assert!(runtime.bmad_command(ws, id, create()).is_err());
    let t = wait_for(&runtime, ws, id, Status::Ready).await;
    runtime
        .bmad_command(ws, id, command(&t, Action::Start))
        .unwrap();
    assert!(runtime
        .bmad_command(ws, id, command(&t, Action::Start))
        .is_err());
    let t = wait_for(&runtime, ws, id, Status::Running).await;
    runtime
        .bmad_command(ws, id, command(&t, Action::Pause))
        .unwrap();
    let t = wait_for(&runtime, ws, id, Status::Paused).await;
    runtime
        .bmad_command(ws, id, command(&t, Action::Start))
        .unwrap();
    let t = wait_for(&runtime, ws, id, Status::Confirm).await;
    drop(runtime);
    let runtime = AppRuntime::with_config_store(store).unwrap();
    runtime
        .bmad_command(ws, id, command(&t, Action::Confirm))
        .unwrap();
    let t = wait_for(&runtime, ws, id, Status::Acceptance).await;
    assert!(t.demo);
    assert!(runtime
        .bmad_command(ws, id, command(&t, Action::Accept))
        .is_err());
    runtime
        .bmad_command(
            ws,
            id,
            command(
                &t,
                Action::Save {
                    evidence: vec!["demo".into()],
                },
            ),
        )
        .unwrap();
    let t = wait_for(&runtime, ws, id, Status::Acceptance).await;
    runtime
        .bmad_command(ws, id, command(&t, Action::Accept))
        .unwrap();
    wait_for(&runtime, ws, id, Status::Done).await;
    runtime.bmad_command(ws, id, create()).unwrap();
    assert_eq!(runtime.bmad_tasks(ws, id).unwrap().len(), 2);
}

#[test]
fn abandoned_checkpoint_recovers_without_replaying_model_or_stale_edits() {
    let temp = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(temp.path().join("config")).unwrap();
    let runtime = AppRuntime::with_config_store(store).unwrap();
    let snapshot = runtime.open_workspace(temp.path()).unwrap();
    let room = snapshot
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap();
    let db = WorkspaceDb::open(
        &ConfigStore::workspace_db_path(&snapshot.workspace.path),
        &GlobalConfig::default().agent_templates,
        4,
        "en",
    )
    .unwrap();
    let mut task = Task::new(&room.id, spec(&room.member_ids[0]));
    task.apply(Action::Start).unwrap();
    db.save_bmad_task(&mut task).unwrap();
    let recovered = runtime
        .bmad_tasks(&snapshot.workspace.id, &room.id)
        .unwrap();
    assert_eq!(recovered[0].status, Status::Paused);
    assert!(db.save_bmad_task(&mut task).is_err());
    db.delete_room(&room.id).unwrap();
    assert!(db.bmad_tasks(&room.id).unwrap().is_empty());
}

#[tokio::test]
async fn streamed_api_handoff_excludes_chat_and_silence_blocks_review() {
    use std::net::Ipv4Addr;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(temp.path().join("config")).unwrap();
    let mut cfg = store.load_global_config().unwrap();
    let provider = cfg.providers.iter_mut().find(|p| p.id == "openai").unwrap();
    provider.base_url = format!("http://{}", listener.local_addr().unwrap());
    for member in &mut cfg.agent_templates {
        member.provider_id = provider.id.clone();
    }
    store.save_global_config(&cfg).unwrap();
    let server = tokio::spawn(async move {
        let answers = [
            "Build report\n[BMAD_OK]",
            "First issue\n[BMAD_FIX]",
            "First fix\n[BMAD_OK]",
            "Second issue\n[BMAD_FIX]",
            "Second fix\n[BMAD_OK]",
            "[PASS]",
        ];
        for (turn, answer) in answers.iter().enumerate() {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut header = String::new();
            let mut length = 0usize;
            loop {
                header.clear();
                assert_ne!(reader.read_line(&mut header).await.unwrap(), 0);
                if header == "\r\n" {
                    break;
                }
                if let Some(s) = header.to_lowercase().strip_prefix("content-length:") {
                    length = s.trim().parse().unwrap();
                }
            }
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes).await.unwrap();
            let request: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 2);
            let system = messages[0]["content"].as_str().unwrap();
            assert!(!system.contains("## bmad-task-brief"));
            assert_eq!(system.contains("## architecture-design"), turn % 2 == 0);
            assert_eq!(messages[1]["role"], "user");
            let text = messages[1]["content"].as_str().unwrap();
            assert!(text.contains("Test task") && text.contains("Verified"));
            assert_eq!(text.contains("Build report"), turn > 0);
            if turn > 0 {
                assert!(text.contains(answers[turn - 1].lines().next().unwrap()));
            }
            let data = serde_json::json!({"choices":[{"delta":{"content":answer}}]});
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {data}\n\ndata: [DONE]\n\n");
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        }
    });
    let runtime = AppRuntime::with_config_store(store).unwrap();
    let snapshot = runtime.open_workspace(temp.path()).unwrap();
    let ws = &snapshot.workspace.id;
    let room = snapshot
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap();
    let mut spec = spec(&room.member_ids[0]);
    spec.flow = Flow::Fix;
    spec.auto_fix_limit = 2;
    let architect = snapshot.agents.iter().find(|a| a.name == "Winston").unwrap();
    spec.members = vec![architect.id.clone(), room.member_ids[1].clone()];
    runtime
        .bmad_command(
            ws,
            &room.id,
            Command {
                id: String::new(),
                version: 0,
                action: Action::Create { spec },
            },
        )
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::Ready).await;
    runtime
        .bmad_command(ws, &room.id, command(&t, Action::Start))
        .unwrap();
    timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::Blocked).await;
    assert_eq!(t.step, 1);
    assert_eq!(serde_json::to_value(&t).unwrap()["retries"], 2);
    assert!(!t.demo);
}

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
        extras: vec![],
        test_serial: false,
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
    let mut input = spec(&room.member_ids[0]);
    input.members = room.member_ids.clone();
    input.members.insert(0, room.member_ids[0].clone());
    let draft = Task::new(id, input);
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
            "Confirm preview\n[BMAD_CONFIRM]",
            "Build report\n[BMAD_OK]",
            "Test report\n[BMAD_OK]",
            "First issue\n[BMAD_FIX]",
            "First fix\n[BMAD_OK]",
            "Second issue\n[BMAD_FIX]",
            "Second fix\n[BMAD_OK]",
            "Retest\n[BMAD_OK]",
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
            let serial = request["tools"].as_array().is_some_and(|tools| {
                tools
                    .iter()
                    .any(|t| t["function"]["name"] == "serial_write")
            });
            assert_eq!(serial, matches!(turn, 2 | 5 | 7));
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 2);
            let system = messages[0]["content"].as_str().unwrap();
            assert_eq!(
                system.contains("## independent-testing"),
                matches!(turn, 2 | 5 | 7)
            );
            assert_eq!(system.contains("## code-review"), matches!(turn, 3 | 8));
            assert!(!system.contains("## bmad-task-brief"));
            assert!(!system.contains("## architecture-design"));
            assert!(!system.contains("## bmad-team-planning"));
            assert_eq!(
                system.contains("## code-analysis"),
                matches!(turn, 0 | 1 | 4 | 6)
            );
            assert_eq!(messages[1]["role"], "user");
            let text = messages[1]["content"].as_str().unwrap();
            assert!(text.contains("Test task") && text.contains("Verified"));
            assert!(text.contains("[BMAD_CONFIRM]"));
            assert_eq!(text.contains("Keep this preview"), turn > 0);
            assert_eq!(
                text.contains("本轮职责：独立测试验收"),
                matches!(turn, 2 | 5 | 7)
            );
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
    spec.test_serial = true;
    let architect = snapshot.agents.iter().find(|a| a.name == "Alice").unwrap();
    spec.members = vec![
        architect.id.clone(),
        room.member_ids[2].clone(),
        room.member_ids[3].clone(),
    ];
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
    let t = wait_for(&runtime, ws, &room.id, Status::AwaitingUser).await;
    assert!(runtime
        .bmad_command(ws, &room.id, command(&t, Action::Start))
        .is_err());
    let respond = || {
        command(
            &t,
            Action::Respond {
                approved: true,
                note: "Keep this preview".into(),
            },
        )
    };
    runtime.bmad_command(ws, &room.id, respond()).unwrap();
    assert!(runtime.bmad_command(ws, &room.id, respond()).is_err());
    timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::Blocked).await;
    assert_eq!(t.step, 2);
    assert_eq!(serde_json::to_value(&t).unwrap()["retries"], 2);
    assert!(!t.demo);
}

#[tokio::test]
async fn optional_team_is_atomic_and_preview_must_be_approved() {
    use airoom_core::bmad::Stage::*;
    let temp = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(temp.path().join("config")).unwrap();
    let runtime = AppRuntime::with_config_store(store).unwrap();
    let snapshot = runtime.open_workspace(temp.path()).unwrap();
    let ws = &snapshot.workspace.id;
    let room = snapshot
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap();
    let id = &room.id;
    let a = &room.member_ids;
    let mut plan = spec(&a[0]);
    plan.extras = vec![Breakdown, Business, UiDesign, Product];
    plan.members = vec![
        "new:bmad-analyst".into(),
        "new:bmad-pm".into(),
        a[0].clone(),
        "new:bmad-ux".into(),
        "new:bmad-po".into(),
        a[1].clone(),
        a[2].clone(),
        a[3].clone(),
    ];
    let create = |spec: Spec| {
        runtime.bmad_command(
            ws,
            id,
            Command {
                id: String::new(),
                version: 0,
                action: Action::Create { spec },
            },
        )
    };
    let mut invalid = plan.clone();
    invalid.criteria.clear();
    assert!(create(invalid).is_err());
    let db = WorkspaceDb::open(
        &ConfigStore::workspace_db_path(&snapshot.workspace.path),
        &[],
        4,
        "en",
    )
    .unwrap();
    assert_eq!(db.list_agents().unwrap().len(), 4);
    assert_eq!(db.get_room(id).unwrap().unwrap().member_ids.len(), 4);
    assert!(db.bmad_tasks(id).unwrap().is_empty());
    create(plan).unwrap();
    let t = wait_for(&runtime, ws, id, Status::Ready).await;
    assert_eq!(
        t.spec.stages(),
        [Business, Product, Design, UiDesign, Breakdown, Build, Test, Review]
    );
    assert_eq!(db.list_agents().unwrap().len(), 8);
    assert_eq!(db.get_room(id).unwrap().unwrap().member_ids.len(), 8);
    for (index, name) in [
        "Mary", "John", "Alice", "Sally", "Sofia", "Amelia", "Bob", "Carol",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            db.get_agent(&t.spec.members[index]).unwrap().unwrap().name,
            *name
        );
    }
    runtime
        .bmad_command(ws, id, command(&t, Action::Start))
        .unwrap();
    let t = wait_for(&runtime, ws, id, Status::Confirm).await;
    assert_eq!(t.stage(), UiDesign);
    runtime
        .bmad_command(ws, id, command(&t, Action::Confirm))
        .unwrap();
    for approved in [false, true] {
        let t = wait_for(&runtime, ws, id, Status::AwaitingUser).await;
        assert_eq!(t.stage(), UiDesign);
        assert!(runtime
            .bmad_command(ws, id, command(&t, Action::Start))
            .is_err());
        runtime
            .bmad_command(
                ws,
                id,
                command(
                    &t,
                    Action::Respond {
                        approved,
                        note: "Preview response".into(),
                    },
                ),
            )
            .unwrap();
    }
    let t = wait_for(&runtime, ws, id, Status::Acceptance).await;
    assert!(t.prompt().contains("Preview response"));
    assert!(t.prompt().contains("界面预览"));
}

#[test]
fn extras_and_serial_require_compatible_stages() {
    use airoom_core::bmad::Stage::*;
    let mut s = spec("a");
    let people = ["a".into(), "b".into()];
    s.test_serial = true;
    assert!(s.validate(&people).is_err());
    s.members = ["a", "a", "a", "a", "b", "a"].map(String::from).to_vec();
    s.extras = vec![UiDesign];
    s.validate(&people).unwrap();
    for extras in [vec![Build], vec![UiDesign, UiDesign]] {
        s.extras = extras;
        assert!(s.validate(&people).is_err());
    }
    s.flow = Flow::Fix;
    s.extras = vec![UiDesign];
    s.members = ["a", "b", "a"].map(String::from).to_vec();
    assert!(s.validate(&people).is_err());
}

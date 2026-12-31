use airoom_core::bmad::{Action, Command, Flow, Spec, Status, Task};
use airoom_core::config::ConfigStore;
use airoom_core::db::WorkspaceDb;
use airoom_core::models::{GlobalConfig, RoomKind, RuntimeEvent};
use airoom_core::runtime::AppRuntime;
use tokio::time::{sleep, timeout, Duration};

fn spec(member: &str) -> Spec {
    Spec {
        flow: Flow::Feature,
        goal: "Test task".into(),
        criteria: vec!["Verified".into()],
        members: vec![member.into(); 4],
        duties: vec![],
        extras: vec![],
        extra_positions: vec![],
        preview_before_build: false,
        plugin_stages: vec![],
        specialist_roles: vec![],
        specialist_positions: vec![],
        build_serial: false,
        test_serial: false,
        auto_fix_limit: 0,
        extension: None,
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
    let mut events = runtime.subscribe();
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
    timeout(Duration::from_secs(2), async {
        let mut reports = 0;
        loop {
            let event = events.recv().await.unwrap();
            match &event {
                RuntimeEvent::MessageCompleted { bmad, .. } => {
                    assert!(bmad);
                    reports += 1;
                }
                RuntimeEvent::BmadChanged { update } if update.status == Status::Confirm => {
                    assert_eq!(reports, 2);
                    let json = serde_json::to_value(&event).unwrap();
                    assert_eq!(json["type"], "bmad_changed");
                    assert_eq!(json["workspace_id"], *ws);
                    assert_eq!(json["room_id"], *id);
                    assert_eq!(json["task_id"], t.id);
                    assert_eq!(json["version"], t.version);
                    assert_eq!(json["status"], "confirm");
                    assert!(json.get("spec").is_none());
                    break;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    drop(runtime);
    let runtime = AppRuntime::with_config_store(store).unwrap();
    let restored = runtime.active_bmad_updates().unwrap();
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].status, Status::Confirm);
    assert_eq!(restored[0].task_id, t.id);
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
    assert!(runtime.active_bmad_updates().unwrap().is_empty());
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

async fn read_request(
    listener: &tokio::net::TcpListener,
) -> (tokio::net::TcpStream, serde_json::Value) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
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
    (reader.into_inner(), request)
}

#[tokio::test]
async fn mixed_team_resumes_with_only_the_assigned_steps_simulated() {
    use airoom_core::models::ProviderKind;
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(temp.path().join("config")).unwrap();
    let mut cfg = store.load_global_config().unwrap();
    let provider = cfg.providers.iter_mut().find(|p| p.id == "openai").unwrap();
    provider.base_url = format!("http://{}", listener.local_addr().unwrap());
    for member in &mut cfg.agent_templates {
        if matches!(member.name.as_str(), "Alice" | "Carol") {
            member.provider_id = provider.id.clone();
        }
    }
    store.save_global_config(&cfg).unwrap();
    let server = tokio::spawn(async move {
        for stage in ["Analyze", "Design", "Review"] {
            let (mut stream, request) = read_request(&listener).await;
            let text = request["messages"][1]["content"].as_str().unwrap();
            assert!(text.contains(&format!(" · {stage}\n")));
            if stage == "Review" {
                assert!(text.contains("已模拟测试交接"));
                assert!(text.contains("不可作为实际交付"));
            }
            let data = serde_json::json!({"choices":[{"delta":{"content":format!("{stage} API\n[BMAD_OK]")}}]});
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {data}\n\ndata: [DONE]\n\n");
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let runtime = AppRuntime::with_config_store(store.clone()).unwrap();
    let snapshot = runtime.open_workspace(temp.path()).unwrap();
    let ws = &snapshot.workspace.id;
    let room = snapshot
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap();
    let id = &room.id;
    let mut input = spec("");
    input.members = ["Alice", "Alice", "Amelia", "Bob", "Carol"]
        .map(|name| {
            snapshot
                .agents
                .iter()
                .find(|a| a.name == name)
                .unwrap()
                .id
                .clone()
        })
        .to_vec();
    let draft = Task::new(id, input.clone());
    runtime
        .bmad_command(ws, id, command(&draft, Action::Create { spec: input }))
        .unwrap();
    let task = wait_for(&runtime, ws, id, Status::Ready).await;
    runtime
        .bmad_command(ws, id, command(&task, Action::Start))
        .unwrap();
    let task = wait_for(&runtime, ws, id, Status::Confirm).await;
    assert!(task.demo);
    assert_eq!(
        serde_json::to_value(&task).unwrap()["demo_steps"],
        serde_json::json!([2, 3])
    );
    drop(runtime);

    let runtime = AppRuntime::with_config_store(store.clone()).unwrap();
    let mut changed = cfg.clone();
    changed
        .providers
        .iter_mut()
        .find(|p| p.id == "openai")
        .unwrap()
        .kind = ProviderKind::Mock;
    store.save_global_config(&changed).unwrap();
    let confirm = || runtime.bmad_command(ws, id, command(&task, Action::Confirm));
    assert!(confirm()
        .unwrap_err()
        .to_string()
        .contains("模型模式已变更"));
    store.save_global_config(&cfg).unwrap();
    confirm().unwrap();
    let task = wait_for(&runtime, ws, id, Status::Acceptance).await;
    timeout(Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
    let data = serde_json::to_value(&task).unwrap();
    let reports = data["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 5);
    for (step, report) in reports.iter().enumerate() {
        let text = report["content"].as_str().unwrap();
        assert_eq!(text.starts_with("【BMAD 演示】"), matches!(step, 2 | 3));
    }
    assert!(runtime
        .bmad_command(ws, id, command(&task, Action::Accept))
        .is_err());
}

#[tokio::test]
#[ignore = "requires AIROOM_TEST_PLUGIN_DIR with signed extensions"]
async fn streamed_api_handoff_excludes_chat_and_silence_blocks_review() {
    use std::net::Ipv4Addr;
    use tokio::io::AsyncWriteExt;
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
        if member.name == "Alice" {
            member.can_use_serial = true;
            member.skill_ids.push("serial-diagnostics".into());
        }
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
            let (mut stream, request) = read_request(&listener).await;
            let serial = request["tools"].as_array().is_some_and(|tools| {
                tools
                    .iter()
                    .any(|t| t["function"]["name"] == "serial_write")
            });
            assert_eq!(serial, matches!(turn, 1 | 2 | 4 | 5 | 6 | 7));
            let has_tool = |name: &str| {
                request["tools"]
                    .as_array()
                    .is_some_and(|tools| tools.iter().any(|t| t["function"]["name"] == name))
            };
            assert_eq!(has_tool("write_file"), matches!(turn, 0 | 1 | 4 | 6));
            assert_eq!(has_tool("run_command"), matches!(turn, 2 | 5 | 7));
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 2);
            let system = messages[0]["content"].as_str().unwrap();
            assert_eq!(
                system.contains("## independent-testing"),
                matches!(turn, 2 | 5 | 7)
            );
            assert_eq!(system.contains("## code-review"), matches!(turn, 3 | 8));
            assert!(!system.contains("## bmad-task-brief"));
            assert!(!system.contains("[BMAD_TEAM_CATALOG]"));
            assert!(!system.contains("## architecture-design"));
            assert_eq!(system.contains("## serial-diagnostics"), serial);
            assert!(!system.contains("## bmad-team-planning"));
            assert_eq!(
                system.contains("## code-analysis"),
                matches!(turn, 0 | 1 | 4 | 6)
            );
            assert_eq!(messages[1]["role"], "user");
            let text = messages[1]["content"].as_str().unwrap();
            assert!(text.contains("Test task") && text.contains("Verified"));
            assert!(text.contains("[BMAD_CONFIRM]"));
            assert_eq!(text.contains("serial_open"), serial);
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
            stream.write_all(response.as_bytes())
                .await
                .unwrap();
        }
    });
    let runtime = AppRuntime::with_config_store(store).unwrap();
    support::install(&runtime,"serial");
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
    runtime
        .bmad_command(
            ws,
            &room.id,
            command(&t, Action::SetBuildSerial { enabled: true }),
        )
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::AwaitingUser).await;
    assert!(t.spec.build_serial && t.spec.test_serial);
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
    let runtime = std::sync::Arc::new(runtime);
    let analyst = runtime.agent_templates("en").unwrap().into_iter()
        .find(|role| role.id == "bmad-analyst").unwrap();
    runtime.manage_skills(airoom_core::skills::SkillRequest::RoleSkills {
        language: "en".into(),
        changes: vec![airoom_core::skills::RoleChange {
            id: analyst.id,
            previous: analyst.skill_ids,
            skill_ids: vec!["code-analysis".into()],
        }],
    }).await.unwrap();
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
    assert_eq!(
        db.get_agent(&t.spec.members[0]).unwrap().unwrap().skill_ids,
        ["code-analysis"]
    );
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

#[test]
fn test_serial_changes_preserve_progress_and_cannot_bypass_the_stage() {
    let mut plan = spec("developer");
    plan.flow = Flow::Fix;
    plan.members = ["developer", "tester", "reviewer"]
        .map(String::from)
        .to_vec();
    let mut task = Task::new("group", plan);
    let enable = || Action::SetTestSerial { enabled: true };
    task.apply(Action::Start).unwrap();
    assert!(task.apply(enable()).is_err());
    task.finish("Amelia".into(), "Build report\n[BMAD_OK]");
    assert!(task.prompt().contains("禁止操作硬件"));
    task.finish("Bob".into(), "Software passed\n[BMAD_BLOCKED]");
    let mut expected = serde_json::to_value(&task).unwrap();
    expected["spec"]["test_serial"] = true.into();
    task.apply(enable()).unwrap();
    assert_eq!(serde_json::to_value(&task).unwrap(), expected);
    task.apply(Action::Start).unwrap();
    assert!(task.prompt().contains("serial_read_logs"));
    task.finish("Bob".into(), "Confirm target\n[BMAD_CONFIRM]");
    task.apply(Action::SetTestSerial { enabled: false })
        .unwrap();
    assert_eq!(task.status, Status::AwaitingUser);
    assert!(task.prompt().contains("禁止操作硬件"));
    assert!(task.apply(Action::Start).is_err());
    task.apply(Action::Drop).unwrap();
    assert!(task.apply(enable()).is_err());
    assert!(Task::new("group", spec("legacy")).apply(enable()).is_err());
}

#[test]
fn serial_confirmation_resumes_the_requesting_stage_without_rework() {
    let mut plan = spec("developer");
    plan.flow = Flow::Fix;
    plan.members = ["developer", "tester", "reviewer"]
        .map(String::from)
        .to_vec();
    let mut task = Task::new("group", plan);
    task.apply(Action::Start).unwrap();
    for (step, name, grant) in [
        (0, "Amelia", Action::SetBuildSerial { enabled: true }),
        (1, "Bob", Action::SetTestSerial { enabled: true }),
    ] {
        let prompt = task.prompt();
        assert!(prompt.contains("禁止操作硬件"));
        assert!(!prompt.contains("不能验证时写 [BMAD_BLOCKED]"));
        task.finish(name.into(), "Need serial access\n[BMAD_CONFIRM]");
        task.apply(grant).unwrap();
        assert_eq!(task.status, Status::AwaitingUser);
        task.apply(Action::Respond {
            approved: true,
            note: String::new(),
        })
        .unwrap();
        assert_eq!(
            (task.step, task.revision, task.status),
            (step, 1, Status::Running)
        );
        assert!(task.prompt().contains("serial_open"));
        let saved = serde_json::to_value(&task).unwrap();
        assert_eq!(saved["reports"].as_array().unwrap().len(), step * 3 + 2);
        task.finish(name.into(), "Verified\n[BMAD_OK]");
    }
    assert_eq!(task.step, 2);
    assert!(!task.prompt().contains("serial_open"));
}

#[test]
fn repeated_test_question_needs_new_input_and_keeps_the_current_build() {
    let mut plan = spec("developer");
    plan.flow = Flow::Fix;
    plan.members = ["developer", "tester", "reviewer"]
        .map(String::from)
        .to_vec();
    let mut task = Task::new("group", plan);
    task.apply(Action::Start).unwrap();
    task.finish("Amelia".into(), "Build A17\n[BMAD_OK]");
    let respond = |note: &str| Action::Respond {
        approved: true,
        note: note.into(),
    };
    for round in 1..=3 {
        task.finish("Bob".into(), &format!(
            "Round {round}\n{}\nRegression passed A17\n### 待用户确认\nWhich target?\n[BMAD_CONFIRM]",
            "x".repeat(5000)
        ));
        assert_eq!(task.status, Status::AwaitingUser);
        task = serde_json::from_value(serde_json::to_value(&task).unwrap()).unwrap();
        if round > 1 {
            let before = serde_json::to_value(&task).unwrap();
            assert!(task.apply(respond("  ")).is_err());
            assert_eq!(before, serde_json::to_value(&task).unwrap());
        }
        if round == 3 {
            assert!(task.apply(respond("device A")).is_err());
        }
        task.apply(respond(
            ["", "device A", "device B, A17 deployed"][round - 1],
        ))
        .unwrap();
    }
    let prompt = task.prompt();
    assert!(prompt.contains("Build A17") && prompt.contains("device B, A17 deployed"));
    assert!(prompt.contains("Regression passed A17"));
    assert_eq!((task.step, task.revision), (1, 1));
    task.finish("Bob".into(), "Verified\n[BMAD_OK]");
    assert_eq!(task.stage(), airoom_core::bmad::Stage::Review);
    task.finish("Carol".into(), "Reviewed\n[BMAD_OK]");
    assert_eq!(task.status, Status::Acceptance);
}

#[test]
fn serial_grants_are_independent_and_old_tasks_never_gain_build_access() {
    let mut plan = spec("developer");
    plan.flow = Flow::Fix;
    plan.members = ["developer", "tester", "reviewer"]
        .map(String::from)
        .to_vec();
    plan.test_serial = true;
    let mut saved = serde_json::to_value(&plan).unwrap();
    saved.as_object_mut().unwrap().remove("build_serial");
    let mut task = Task::new("group", serde_json::from_value(saved).unwrap());
    assert!(!task.spec.build_serial && task.spec.test_serial);
    assert!(!task.prompt().contains("serial_open"));
    let enable = || Action::SetBuildSerial { enabled: true };
    task.apply(Action::SetTestSerial { enabled: false })
        .unwrap();
    task.apply(Action::Start).unwrap();
    assert!(task.apply(enable()).is_err());
    task.finish("Amelia".into(), "Need target\n[BMAD_BLOCKED]");
    let mut expected = serde_json::to_value(&task).unwrap();
    expected["spec"]["build_serial"] = true.into();
    task.apply(enable()).unwrap();
    assert_eq!(serde_json::to_value(&task).unwrap(), expected);
    task.apply(Action::Start).unwrap();
    assert!(task.prompt().contains("serial_open"));
    task.finish("Amelia".into(), "Built\n[BMAD_OK]");
    assert!(!task.prompt().contains("serial_open"));
    task.finish("Bob".into(), "Verified\n[BMAD_OK]");
    assert!(!task.prompt().contains("serial_open"));
    assert!(Task::new("group", spec("legacy")).apply(enable()).is_err());
    let mut review = spec("reviewer");
    review.members.truncate(1);
    review.flow = Flow::Review;
    review.build_serial = true;
    assert!(review.validate(&review.members).is_err());
    assert!(Task::new("group", review).apply(enable()).is_err());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
#[ignore = "requires AIROOM_TEST_PLUGIN_DIR with signed extensions"]
async fn codex_serial_requires_stage_permission_and_each_write_needs_approval() {
    for build in [true, false] {
        check_codex_serial(build, false).await;
        check_codex_serial(build, true).await;
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn codex_runtime(temp: &tempfile::TempDir, sandboxed: bool) -> AppRuntime {
    use std::os::unix::fs::PermissionsExt;
    let store = ConfigStore::with_global_dir(temp.path().join("config")).unwrap();
    let mut cfg = store.load_global_config().unwrap();
    let script = temp.path().join("codex_stub");
    let python = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("python3"))
        .find(|p| p.is_file())
        .unwrap();
    let stub = r#"
import json, sys

def send(**data):
    print(json.dumps(data), flush=True)

for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        send(id=msg["id"], result={})
    elif method == "thread/start":
        params = msg["params"]
        tools = {t["name"] for t in params.get("dynamicTools", [])}
        send(id=msg["id"], result={"thread":{"id":"thread"}})
    elif method == "turn/start":
        send(id=msg["id"], result={"turn":{"id":"turn"}})
        review = " · Review" in json.dumps(msg, ensure_ascii=False)
        expected = "workspace-write" if sandboxed else "danger-full-access"
        assert params["sandbox"] == ("read-only" if review else expected)
        assert params["approvalPolicy"] == ("on-request" if sandboxed and not review else "never")
        if sandboxed and not review:
            for i in range(2):
                send(id=10+i, method="item/commandExecution/requestApproval", params={
                    "threadId":"thread","turnId":"turn","itemId":str(i),
                    "command":"echo " + str(i),"availableDecisions":["accept","decline"]})
                assert json.loads(next(sys.stdin))["result"]["decision"] == "accept"
        if tools and "Serial recovery scenario" in json.dumps(msg):
            resume = "target test-port at 115200" in json.dumps(msg)
            tool = "serial_open" if resume else "serial_read_logs"
            args = {"port_name":open("port").read(),"baud_rate":115200} if resume else {}
            send(id=4, method="item/tool/call", params={"tool":tool,"arguments":args,
                "threadId":"thread","turnId":"turn","callId":"call"})
            result = json.loads(next(sys.stdin))["result"]
            assert result["success"] == resume
            if not resume:
                assert "serial_open" in result["contentItems"][0]["text"]
                send(method="item/agentMessage/delta", params={"delta":"Open approval pending\n[BMAD_CONFIRM]"})
                send(method="turn/completed", params={"turn":{"status":"completed"}})
                break
        elif tools:
            assert not review
            assert tools == {"serial_list_ports","serial_open","serial_read_logs","serial_write","serial_set_control_lines"}
            send(id=4, method="item/tool/call", params={"tool":"serial_write","arguments":{"data":"PING"},
                "threadId":"thread","turnId":"turn","callId":"call"})
            response = json.loads(next(sys.stdin))
            assert response["id"] == 4 and response["result"]["contentItems"][0]["type"] == "inputText"
        send(method="item/agentMessage/delta", params={"delta":"Report\n[BMAD_OK]"})
        send(method="turn/completed", params={"turn":{"status":"completed"}})
        break
"#;
    let mode = if sandboxed { "True" } else { "False" };
    std::fs::write(
        &script,
        format!("#!{}\nsandboxed = {mode}{stub}", python.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let provider = cfg
        .providers
        .iter_mut()
        .find(|p| p.id == "codex-cli")
        .unwrap();
    provider.base_url = script.to_string_lossy().into();
    for agent in &mut cfg.agent_templates {
        agent.provider_id = provider.id.clone();
        agent.require_approval_for_write = false;
        agent.extra_cli_args = if sandboxed {
            "--sandbox workspace-write"
        } else {
            "--dangerously-bypass-approvals-and-sandbox"
        }
        .into();
    }
    store.save_global_config(&cfg).unwrap();
    let rt=AppRuntime::with_config_store(store).unwrap();
    support::install(&rt,"serial");
    rt
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
#[ignore = "requires AIROOM_TEST_PLUGIN_DIR with signed extensions"]
async fn serial_log_failure_cannot_create_a_phantom_approval_or_restart_without_input() {
    let temp = tempfile::tempdir().unwrap();
    let rt = codex_runtime(&temp, false);
    let snap = rt.open_workspace(temp.path()).unwrap();
    let ws = &snap.workspace.id;
    let room = snap
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap();
    let id = &room.id;
    let mut plan = spec("developer");
    plan.goal = "Serial recovery scenario".into();
    plan.flow = Flow::Fix;
    plan.members = room.member_ids[1..].to_vec();
    plan.test_serial = true;
    let mut task = Task::new(id, plan);
    task.apply(Action::Start).unwrap();
    task.finish("Amelia".into(), "Build ready\n[BMAD_OK]");
    task.apply(Action::Pause).unwrap();
    let db = WorkspaceDb::open(
        &ConfigStore::workspace_db_path(&snap.workspace.path),
        &[],
        4,
        "en",
    )
    .unwrap();
    db.save_bmad_task(&mut task).unwrap();
    let mut events = rt.subscribe();
    rt.bmad_command(ws, id, command(&task, Action::Start))
        .unwrap();
    let waiting = wait_for(&rt, ws, id, Status::AwaitingUser).await;
    let data = serde_json::to_value(&waiting).unwrap();
    assert_eq!(data["reports"][1]["test_wait"], "serial_not_opened");
    assert!(data["reports"][1]["content"]
        .as_str()
        .unwrap()
        .contains("未调用 serial_open"));
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, RuntimeEvent::ApprovalRequested { .. }));
    }
    let respond = |note: &str| {
        command(
            &waiting,
            Action::Respond {
                approved: true,
                note: note.into(),
            },
        )
    };
    assert!(rt.bmad_command(ws, id, respond(" ")).is_err());
    assert_eq!(rt.bmad_tasks(ws, id).unwrap()[0].version, waiting.version);

    let (_device, host) = tokio_serial::SerialStream::pair().unwrap();
    let port=tokio_serial::SerialPort::name(&host).unwrap();
    drop(host);
    std::fs::write(temp.path().join("port"), &port).unwrap();
    rt.bmad_command(ws, id, respond("target test-port at 115200"))
        .unwrap();
    let request = next_approval(&mut events).await;
    assert_eq!(request.tool_name, "serial_open");
    assert_eq!(request.agent_name, "Bob");
    assert_eq!(request.arguments["port_name"], port);
    rt.resolve_approval(ws, &request.id, true).unwrap();
    let final_task = wait_for(&rt, ws, id, Status::Acceptance).await;
    assert_eq!(final_task.revision, 1);
    assert_eq!(
        serde_json::to_value(&final_task).unwrap()["reports"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    rt.close_serial_port(ws).await.unwrap();
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn check_codex_serial(build: bool, sandboxed: bool) {
    use tokio::io::AsyncReadExt;
    let temp = tempfile::tempdir().unwrap();
    let rt = codex_runtime(&temp, sandboxed);
    let snap = rt.open_workspace(temp.path()).unwrap();
    let ws = &snap.workspace.id;
    let room = snap
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap();
    let id = &room.id;
    let db = WorkspaceDb::open(
        &ConfigStore::workspace_db_path(&snap.workspace.path),
        &[],
        4,
        "en",
    )
    .unwrap();
    let mut plan = spec("developer");
    plan.flow = Flow::Fix;
    plan.members = room.member_ids[1..].to_vec();
    let mut invalid = plan.clone();
    let step = usize::from(!build);
    invalid.members[step] = room.member_ids[0].clone();
    invalid.build_serial = build;
    invalid.test_serial = !build;
    assert!(rt
        .bmad_command(
            ws,
            id,
            Command {
                id: String::new(),
                version: 0,
                action: Action::Create { spec: invalid },
            }
        )
        .unwrap_err()
        .to_string()
        .contains("串口权限"));
    let mut task = Task::new(id, plan);
    task.apply(Action::Start).unwrap();
    let name = if build { "Amelia" } else { "Bob" };
    if !build {
        task.finish("Amelia".into(), "Build ready\n[BMAD_OK]");
    }
    task.finish(name.into(), "Needs serial\n[BMAD_BLOCKED]");
    db.save_bmad_task(&mut task).unwrap();
    let action = if build {
        Action::SetBuildSerial { enabled: true }
    } else {
        Action::SetTestSerial { enabled: true }
    };
    let enable = command(&task, action);
    rt.bmad_command(ws, id, enable).unwrap();
    assert!(rt
        .bmad_command(ws, id, command(&task, Action::Start))
        .is_err());
    let (mut device, host) = tokio_serial::SerialStream::pair().unwrap();
    let port=tokio_serial::SerialPort::name(&host).unwrap();
    drop(host);
    rt.open_serial_port(ws,&port,115200).await.unwrap();
    let mut events = rt.subscribe();
    for approve in [false, true] {
        let t = wait_for(&rt, ws, id, Status::Blocked).await;
        assert_eq!((t.step, t.revision), (step, 1));
        assert_eq!((t.spec.build_serial, t.spec.test_serial), (build, !build));
        if approve {
            assert!(t.error.contains("拒绝"));
            assert!(rt
                .plugins()
                .read_recent_logs(ws, 10)
                .unwrap()
                .iter()
                .all(|entry| entry.direction != "tx"));
        }
        rt.bmad_command(ws, id, command(&t, Action::Start)).unwrap();
        if sandboxed {
            approve_turn(&rt, ws, &mut events, name).await;
        }
        let request = next_approval(&mut events).await;
        assert_eq!(request.tool_name, "serial_write");
        assert_eq!(request.agent_name, name);
        assert!(request.options.is_empty());
        rt.resolve_approval(ws, &request.id, approve).unwrap();
    }
    if sandboxed && build {
        approve_turn(&rt, ws, &mut events, "Bob").await;
    }
    let mut data = [0; 6];
    timeout(Duration::from_secs(5), device.read_exact(&mut data))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&data, b"PING\r\n");
    let final_task = wait_for(&rt, ws, id, Status::Acceptance).await;
    assert_eq!(final_task.revision, 1);
    assert!(final_task.prompt().contains("Needs serial"));
    rt.close_serial_port(ws).await.unwrap();
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn approve_turn(
    rt: &AppRuntime,
    ws: &str,
    events: &mut tokio::sync::broadcast::Receiver<RuntimeEvent>,
    name: &str,
) {
    let request = next_approval(events).await;
    assert_eq!(request.agent_name, name);
    assert_eq!(request.tool_name, "codex_exec_command");
    assert_eq!(request.arguments["command"], "echo 0");
    assert_eq!(request.options[1].id, "approve_commands_for_turn");
    rt.resolve_interaction(ws, &request.id, true, Some(request.options[1].id.clone()))
        .unwrap();
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn next_approval(
    events: &mut tokio::sync::broadcast::Receiver<RuntimeEvent>,
) -> airoom_core::models::ApprovalRequest {
    timeout(Duration::from_secs(5), async {
        loop {
            if let RuntimeEvent::ApprovalRequested { approval } = events.recv().await.unwrap() {
                return approval;
            }
        }
    })
    .await
    .expect("expected a pending approval")
}

#[test]
fn specialist_roles_validate_and_survive_handoffs_and_edits() {
    use airoom_core::bmad::Stage::*;
    let mut plan = spec("a");
    plan.specialist_roles = (0..8).map(|i| format!("Expert {i}")).collect();
    plan.members = vec!["a".into(); 13];
    plan.members[11] = "b".into();
    let members = ["a".into(), "b".into()];
    plan.validate(&members).unwrap();
    for bad in ["  ", "expert 0", "bad\nrole", &"x".repeat(81)] {
        let mut invalid = plan.clone();
        invalid.specialist_roles[1] = bad.into();
        assert!(invalid.validate(&members).is_err());
    }
    let mut t = Task::new("group", plan);
    t.apply(Action::Start).unwrap();
    t.finish("a".into(), "Requirements\n[BMAD_OK]");
    for i in 0..8 {
        assert_eq!(t.stage(), Specialist(i));
        assert!(t
            .prompt()
            .contains(&format!(r#""specialist_role":"Expert {i}""#)));
        assert!(t.prompt().contains("禁止操作硬件"));
        t.finish("a".into(), &format!("Constraint {i}\n[BMAD_OK]"));
    }
    assert_eq!(t.stage(), Design);
    assert!(t.prompt().contains("Constraint 0"));
    t.finish("a".into(), "Design\n[BMAD_OK]");
    assert_eq!(t.status, Status::Confirm);
    let mut t: Task = serde_json::from_value(serde_json::to_value(t).unwrap()).unwrap();
    assert_eq!(t.stage(), Build);
    assert!(t.prompt().contains("Constraint 0"));
    assert!(t.prompt().contains("Constraint 7"));
    let mut next = t.spec.clone();
    next.specialist_roles[0] = "Other".into();
    t.apply(Action::Edit { spec: next }).unwrap();
    assert_eq!(
        serde_json::to_value(t).unwrap()["reports"][1]["role"],
        "Expert 0"
    );
}

#[tokio::test]
async fn specialist_invites_are_atomic_and_review_keeps_its_owner() {
    let temp = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(temp.path().join("config")).unwrap();
    let runtime = AppRuntime::with_config_store(store).unwrap();
    let snapshot = runtime.open_workspace(temp.path()).unwrap();
    let ws = &snapshot.workspace.id;
    let db = WorkspaceDb::open(
        &ConfigStore::workspace_db_path(&snapshot.workspace.path),
        &[],
        4,
        "en",
    )
    .unwrap();
    let mut room = snapshot
        .rooms
        .into_iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap();
    let id = &room.id;
    let outside = room.member_ids.remove(0);
    db.update_room(&room).unwrap();
    let reviewer = room.member_ids[0].clone();
    let mut plan = spec(&reviewer);
    plan.flow = Flow::Review;
    plan.specialist_roles = vec!["ID".into(), "PCBA".into()];
    plan.members = vec![
        format!("invite:{outside}"),
        "new:bmad-ux".into(),
        reviewer.clone(),
    ];
    let create = |spec| {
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
    assert!(create(plan.clone()).is_err());
    assert_eq!(
        db.get_room(id).unwrap().unwrap().member_ids,
        room.member_ids
    );
    plan.members[1] = room.member_ids[1].clone();
    create(plan).unwrap();
    let t = wait_for(&runtime, ws, id, Status::Ready).await;
    assert_eq!(t.spec.members[0], outside);
    assert!(db
        .get_room(id)
        .unwrap()
        .unwrap()
        .member_ids
        .contains(&outside));
    runtime
        .bmad_command(ws, id, command(&t, Action::Start))
        .unwrap();
    let t = wait_for(&runtime, ws, id, Status::Acceptance).await;
    assert_eq!(t.spec.members[t.step], reviewer);
    let reports = &serde_json::to_value(&t).unwrap()["reports"];
    assert_eq!(reports[0]["role"], "ID");
    assert_eq!(reports[0]["stage"]["specialist"], 0);
    assert_eq!(reports[1]["role"], "PCBA");
    assert_eq!(reports[2]["stage"], "review");
}

#[test]
fn positioned_specialists_keep_testing_independent_and_rework_in_order() {
    use airoom_core::bmad::Stage::*;
    let mut plan = spec("a");
    plan.flow = Flow::Fix;
    plan.specialist_roles = vec!["Before".into(), "Between".into(), "After".into()];
    plan.specialist_positions = vec![0, 2, 5];
    plan.members = ["c", "a", "b", "b", "c", "a"].map(String::from).to_vec();
    plan.auto_fix_limit = 1;
    let members = ["a".into(), "b".into(), "c".into()];
    plan.validate(&members).unwrap();
    assert_eq!(
        plan.stages(),
        [
            Specialist(0),
            Build,
            Specialist(1),
            Test,
            Review,
            Specialist(2)
        ]
    );
    for bad in [
        vec![0, 2],
        vec![0, 0, 5],
        vec![2, 0, 5],
        vec![0, 2, 6],
        vec![0, 2, usize::MAX],
    ] {
        let mut invalid = plan.clone();
        invalid.specialist_positions = bad;
        assert!(invalid.validate(&members).is_err());
    }
    let mut invalid = plan.clone();
    invalid.members[3] = "a".into();
    assert!(invalid.validate(&members).is_err());

    let mut t = Task::new("group", plan);
    t.apply(Action::Start).unwrap();
    let pass = |t: &mut Task| t.finish("Agent".into(), "Report\n[BMAD_OK]");
    pass(&mut t);
    for attempt in 0..2 {
        assert_eq!(t.stage(), Build);
        pass(&mut t);
        assert_eq!(t.stage(), Specialist(1));
        pass(&mut t);
        assert_eq!(t.stage(), Test);
        pass(&mut t);
        assert_eq!(t.stage(), Review);
        if attempt == 0 {
            t.finish("Agent".into(), "Bug\n[BMAD_FIX]");
        } else {
            pass(&mut t);
        }
    }
    assert_eq!((t.stage(), t.status), (Specialist(2), Status::Running));
    pass(&mut t);
    assert_eq!(t.status, Status::Acceptance);
    t.apply(Action::Rework {
        reason: "Revise".into(),
    })
    .unwrap();
    assert_eq!((t.stage(), t.status), (Build, Status::Ready));
}

#[test]
fn approving_last_specialist_ends_review_without_losing_findings() {
    let mut plan = spec("a");
    plan.flow = Flow::Review;
    plan.members.truncate(2);
    plan.specialist_roles = vec!["Expert".into()];
    plan.specialist_positions = vec![1];
    let mut t = Task::new("group", plan);
    t.apply(Action::Start).unwrap();
    t.finish("Reviewer".into(), "Issue\n[BMAD_FIX]");
    assert_eq!((t.step, t.status), (1, Status::Running));
    t.finish("Expert".into(), "Question\n[BMAD_CONFIRM]");
    t.apply(Action::Respond {
        approved: false,
        note: "Revise".into(),
    })
    .unwrap();
    t.finish("Expert".into(), "Revised\n[BMAD_OK]");
    assert_eq!(t.status, Status::AwaitingUser);
    let mut t: Task = serde_json::from_value(serde_json::to_value(t).unwrap()).unwrap();
    t.apply(Action::Respond {
        approved: true,
        note: String::new(),
    })
    .unwrap();
    assert_eq!((t.step, t.status), (1, Status::Acceptance));
    assert!(t.error.contains("发现需修改的问题"));
    assert_eq!(t.stage(), airoom_core::bmad::Stage::Specialist(0));
}

#[tokio::test]
async fn mock_run_calls_specialists_at_saved_positions_including_after_review() {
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
    let mut plan = spec(&room.member_ids[0]);
    plan.members = [0, 0, 1, 3, 2, 3, 2]
        .map(|i| room.member_ids[i].clone())
        .to_vec();
    plan.specialist_roles = vec!["During".into(), "Last".into()];
    plan.specialist_positions = vec![3, 6];
    let draft = Task::new(&room.id, plan.clone());
    runtime
        .bmad_command(ws, &room.id, command(&draft, Action::Create { spec: plan }))
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::Ready).await;
    runtime
        .bmad_command(ws, &room.id, command(&t, Action::Start))
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::Confirm).await;
    drop(runtime);
    let runtime = AppRuntime::with_config_store(store).unwrap();
    runtime
        .bmad_command(ws, &room.id, command(&t, Action::Confirm))
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::Acceptance).await;
    assert_eq!(t.step, 6);
    let reports = serde_json::to_value(&t).unwrap()["reports"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(reports.len(), 7);
    assert_eq!(reports[3]["role"], "During");
    assert_eq!(reports[4]["stage"], "test");
    assert_eq!(reports[5]["stage"], "review");
    assert_eq!(reports[6]["role"], "Last");
    assert_eq!(reports[6]["author"], reports[4]["author"]);
    assert_eq!(reports[3]["author"], reports[5]["author"]);
}

#[test]
fn movable_workflow_roles_share_positions_with_specialists_and_keep_required_steps() {
    use airoom_core::bmad::Stage::*;
    let mut plan = spec("a");
    plan.extras = vec![Breakdown, Business, Product, UiDesign];
    plan.extra_positions = vec![0, 3, 5, 10];
    plan.specialist_roles = vec!["First".into(), "Second".into()];
    plan.specialist_positions = vec![2, 7];
    plan.members = vec!["a".into(); 11];
    plan.members[8] = "b".into();
    let people = ["a".into(), "b".into()];
    plan.validate(&people).unwrap();
    assert_eq!(
        plan.stages(),
        [
            Breakdown,
            Analyze,
            Specialist(0),
            Business,
            Design,
            Product,
            Build,
            Specialist(1),
            Test,
            Review,
            UiDesign
        ]
    );
    for bad in [
        vec![0, 3],
        vec![0, 2, 5, 10],
        vec![0, 3, 3, 10],
        vec![0, 3, 5, 11],
        vec![3, 0, 5, 10],
    ] {
        let mut invalid = plan.clone();
        invalid.extra_positions = bad;
        assert!(invalid.validate(&people).is_err());
    }
    let mut invalid = plan.clone();
    invalid.preview_before_build = true;
    assert!(invalid.validate(&people).is_err());
    invalid.extra_positions[3] = 6;
    invalid.validate(&people).unwrap();
    invalid = plan.clone();
    invalid.specialist_positions.clear();
    assert!(invalid.validate(&people).is_err());
    invalid = plan.clone();
    invalid.members[8] = "a".into();
    assert!(invalid.validate(&people).is_err());

    let mut task = Task::new("group", plan);
    task.apply(Action::Start).unwrap();
    for step in 0..11 {
        assert_eq!((task.step, task.status), (step, Status::Running));
        if task.stage() == Build {
            assert!(!task.prompt().contains("开发时遵循已确认设计"));
        }
        task.finish("Agent".into(), "Report\n[BMAD_OK]");
        if step == 4 {
            assert_eq!(task.status, Status::Confirm);
            task.apply(Action::Confirm).unwrap();
        }
    }
    assert_eq!(task.status, Status::AwaitingUser);
    task.apply(Action::Respond {
        approved: true,
        note: String::new(),
    })
    .unwrap();
    assert_eq!(task.status, Status::Acceptance);
}

#[tokio::test]
async fn saved_business_and_product_positions_survive_restart_and_template_creation() {
    use airoom_core::bmad::Stage::*;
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
    let a = &room.member_ids;
    let mut plan = spec(&a[0]);
    plan.extras = vec![Product, Business];
    plan.extra_positions = vec![0, 7];
    plan.specialist_roles = vec!["Check".into()];
    plan.specialist_positions = vec![4];
    plan.members = vec![
        "new:bmad-pm".into(),
        a[0].clone(),
        a[0].clone(),
        a[1].clone(),
        a[0].clone(),
        a[2].clone(),
        a[3].clone(),
        "new:bmad-analyst".into(),
    ];
    let draft = Task::new(&room.id, plan.clone());
    runtime
        .bmad_command(ws, &room.id, command(&draft, Action::Create { spec: plan }))
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::Ready).await;
    runtime
        .bmad_command(ws, &room.id, command(&t, Action::Start))
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::Confirm).await;
    drop(runtime);
    let runtime = AppRuntime::with_config_store(store).unwrap();
    runtime
        .bmad_command(ws, &room.id, command(&t, Action::Confirm))
        .unwrap();
    let t = wait_for(&runtime, ws, &room.id, Status::Acceptance).await;
    assert_eq!(
        t.spec.stages(),
        [
            Product,
            Analyze,
            Design,
            Build,
            Specialist(0),
            Test,
            Review,
            Business
        ]
    );
    let json = serde_json::to_value(&t).unwrap();
    let reports = json["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 8);
    for (report, stage) in reports.iter().zip(t.spec.stages()) {
        assert_eq!(report["stage"], serde_json::to_value(stage).unwrap());
    }
    assert_eq!(reports[0]["author"], "John");
    assert_eq!(reports[7]["author"], "Mary");
}

mod support;

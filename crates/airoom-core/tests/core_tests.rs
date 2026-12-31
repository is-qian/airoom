use airoom_core::cli_protocols::claude_stream::{
    build_claude_stream_args, build_claude_stream_args_with_effort,
};
use airoom_core::cli_protocols::codex_app_server::map_codex_policies;
use airoom_core::config::ConfigStore;
use airoom_core::db::WorkspaceDb;
use airoom_core::llm::{
    build_agy_exec_args, build_claude_exec_args, build_codex_exec_args, parse_claude_json_output,
    resolve_codex_executable,
};
use airoom_core::media::{decode_base64, encode_base64, resolve_attachment_abs_path};
use airoom_core::models::{
    CreateRoomInput, GlobalConfig, Message, ProviderConfig, ProviderKind, RoomKind, RoutingMode,
    RuntimeEvent, SendImageInput, SenderKind, UpsertAgentInput,
};
use airoom_core::runtime::AppRuntime;
use airoom_core::web::start_web_server;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::{timeout, Duration};
mod support;
use tokio_serial::{SerialPort,SerialStream};

fn make_runtime() -> (TempDir, TempDir, TempDir, AppRuntime) {
    let global_dir = TempDir::new().unwrap();
    let ws1_dir = TempDir::new().unwrap();
    let ws2_dir = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(global_dir.path().to_path_buf()).unwrap();
    let rt = AppRuntime::with_config_store(store).unwrap();
    (global_dir, ws1_dir, ws2_dir, rt)
}

#[test]
fn file_manager_paths_stay_inside_the_project() {
    let (_g, ws, outside, rt) = make_runtime();
    let id = rt.open_workspace(ws.path()).unwrap().workspace.id;
    let root = ws.path().canonicalize().unwrap();
    let resolve = |path| rt.project_entry_path_in_room(&id, None, path);
    std::fs::create_dir(root.join("资料 space")).unwrap();
    std::fs::write(root.join("资料 space/test #1.txt"), "").unwrap();

    for path in ["", "资料 space", "资料 space/test #1.txt"] {
        assert_eq!(resolve(path).unwrap(), root.join(path));
    }
    assert!(resolve("missing").is_err());
    assert!(resolve("..").is_err());
    assert!(resolve(outside.path().to_str().unwrap()).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
        assert!(resolve("link").is_err());
    }
}

#[test]
fn project_directory_listing_is_sorted_and_confined_to_workspace() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    std::fs::create_dir(ws1.path().join("src")).unwrap();
    std::fs::create_dir(ws1.path().join("Assets")).unwrap();
    std::fs::write(ws1.path().join("README.md"), "demo").unwrap();
    std::fs::write(ws1.path().join("src/main.rs"), "fn main() {}").unwrap();
    let snap = rt.open_workspace(ws1.path()).unwrap();

    let root = rt
        .list_project_directory(&snap.workspace.id, None)
        .unwrap();
    assert_eq!(root.path, "");
    assert_eq!(root.parent, None);
    let names = root
        .entries
        .iter()
        .map(|e| e.name.as_str())
        .collect::<Vec<_>>();
    let assets = names.iter().position(|name| *name == "Assets").unwrap();
    let src = names.iter().position(|name| *name == "src").unwrap();
    let readme = names.iter().position(|name| *name == "README.md").unwrap();
    assert!(assets < src && src < readme);

    let nested = rt
        .list_project_directory(&snap.workspace.id, Some("src"))
        .unwrap();
    assert_eq!(nested.parent.as_deref(), Some(""));
    assert_eq!(nested.entries[0].path, "src/main.rs");
    assert!(!nested.entries[0].is_dir);
    assert!(rt
        .list_project_directory(&snap.workspace.id, Some("../outside"))
        .is_err());
    assert!(rt
        .list_project_directory(&snap.workspace.id, Some(ws1.path().to_str().unwrap()))
        .is_err());
}

#[tokio::test]
async fn multi_workspace_isolation_and_seeded_chatrooms() {
    let (_g, ws1, ws2, rt) = make_runtime();

    let snap1 = rt.open_workspace(ws1.path()).unwrap();
    let snap2 = rt.open_workspace(ws2.path()).unwrap();

    assert_ne!(snap1.workspace.id, snap2.workspace.id);
    assert!(snap1.workspace.color.is_some());
    assert!(snap2.workspace.color.is_some());
    assert_ne!(snap1.workspace.color, snap2.workspace.color);

    let custom_colored = rt
        .set_workspace_color(&snap1.workspace.id, "#ec4899".to_string())
        .unwrap();
    assert_eq!(custom_colored.color.as_deref(), Some("#ec4899"));
    assert_eq!(
        rt.get_workspace_snapshot(&snap1.workspace.id)
            .unwrap()
            .workspace
            .color
            .as_deref(),
        Some("#ec4899")
    );

    // Reorder workspaces and verify order persists even after re-opening ws1
    let reordered = rt
        .reorder_workspaces(vec![snap2.workspace.id.clone(), snap1.workspace.id.clone()])
        .unwrap();
    assert_eq!(
        reordered.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
        vec![snap2.workspace.id.as_str(), snap1.workspace.id.as_str()]
    );
    let _ = rt.open_workspace(ws1.path()).unwrap();
    let after_open = rt.list_workspaces().unwrap();
    assert_eq!(
        after_open.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
        vec![snap2.workspace.id.as_str(), snap1.workspace.id.as_str()]
    );
    assert_eq!(snap1.agents.len(), 4);
    assert!(snap1.rooms.iter().any(|r| r.kind == RoomKind::Group));
    assert_eq!(
        snap1
            .rooms
            .iter()
            .filter(|r| r.kind == RoomKind::Dm)
            .count(),
        4
    );

    // Send a message in workspace 1 and verify it does not leak into workspace 2
    let group1 = snap1
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap()
        .clone();
    let group2 = snap2
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap()
        .clone();

    rt.send_message(&snap1.workspace.id, &group1.id, "项目A的独家串口测试指令", None)
        .await
        .unwrap();

    // Wait briefly for mock agents to respond
    tokio::time::sleep(Duration::from_millis(350)).await;

    let msgs1 = rt.list_messages(&snap1.workspace.id, &group1.id, 50).unwrap();
    let msgs2 = rt.list_messages(&snap2.workspace.id, &group2.id, 50).unwrap();

    assert!(msgs1.iter().any(|m| m.content.contains("项目A的独家串口测试指令")));
    assert!(!msgs2.iter().any(|m| m.content.contains("项目A的独家串口测试指令")));

    // Cross-workspace Chinese search should find hit in workspace 1
    let hits = rt.search_messages(None, "独家串口测试", 20).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].workspace_id, snap1.workspace.id);
}

#[test]
fn sidebar_search_limits_after_ordering_all_literal_matches() {
    let tmp = TempDir::new().unwrap();
    let db = WorkspaceDb::open(&tmp.path().join("chat.db"), &[], 4, "en").unwrap();
    let room = &db.list_rooms().unwrap()[0].id;
    for i in 0..42 {
        db.insert_message(&Message {
            id: format!("msg-{i}"),
            room_id: room.clone(),
            sender_kind: SenderKind::User,
            sender_id: None,
            sender_name: if i == 41 { "蓝牙测试" } else { "Test" }.into(),
            content: match i {
                40 => "蓝牙记录",
                41 => "hello",
                _ => "蓝牙",
            }
            .into(),
            tool_calls: vec![],
            attachments: vec![],
            reply_to_id: None,
            created_at: "2026-01-01T00:00:00Z".into(),
        })
        .unwrap();
    }
    let hits = db.search_messages("ws", "Test", "蓝牙", 40).unwrap();
    assert_eq!(hits.len(), 40);
    for (i, hit) in hits.iter().enumerate() {
        assert_eq!(hit.message_id, format!("msg-{}", 41 - i));
    }
}

#[test]
fn input_history_pages_only_local_user_text_before_the_room_cursor() {
    let tmp = TempDir::new().unwrap();
    let templates = GlobalConfig::default().agent_templates;
    let db = WorkspaceDb::open(&tmp.path().join("chat.db"), &templates, 4, "en").unwrap();
    let rooms = db.list_rooms().unwrap();
    let room = &rooms[0].id;
    let other = &rooms[1].id;
    for i in 0..160 {
        db.insert_message(&Message {
            id: format!("msg-{i}"),
            room_id: if i == 31 { other } else { room }.clone(),
            sender_kind: if i < 34 {
                SenderKind::User
            } else {
                SenderKind::Agent
            },
            sender_id: (i == 32).then(|| "feishu".into()),
            sender_name: "Test".into(),
            content: if i == 33 {
                " \n".into()
            } else {
                format!("line\n{i}")
            },
            tool_calls: vec![],
            attachments: vec![],
            reply_to_id: None,
            created_at: "2026-01-01T00:00:00Z".into(),
        })
        .unwrap();
    }
    let recent = db.list_messages(room, 120).unwrap();
    let page = db.list_input_history(room, &recent[0].id).unwrap();
    assert_eq!(page.len(), 30);
    assert_eq!(page[0].1, "line\n30");
    let last = db.list_input_history(room, &page[29].0).unwrap();
    assert_eq!(last, vec![("msg-0".into(), "line\n0".into())]);
    assert!(db.list_input_history(room, "msg-31").unwrap().is_empty());
}

#[test]
fn room_search_pages_and_centers_old_messages_without_crossing_rooms() {
    let tmp = TempDir::new().unwrap();
    let templates = GlobalConfig::default().agent_templates;
    let db = WorkspaceDb::open(&tmp.path().join("chat.db"), &templates, 4, "en").unwrap();
    let rooms = db.list_rooms().unwrap();
    let dm = &rooms.iter().find(|r| r.kind == RoomKind::Dm).unwrap().id;
    let group = &rooms.iter().find(|r| r.kind == RoomKind::Group).unwrap().id;
    for i in 0..=160 {
        db.insert_message(&Message {
            id: format!("msg-{i}"),
            room_id: if i == 160 { group } else { dm }.clone(),
            sender_kind: SenderKind::User,
            sender_id: None,
            sender_name: "Test Sender".into(),
            content: if i < 20 || i == 160 {
                format!("蓝牙记录 CRC_50% {i}")
            } else {
                "蓝牙记录 CRCX50".into()
            },
            tool_calls: vec![],
            attachments: vec![],
            reply_to_id: None,
            created_at: "2026-01-01T00:00:00Z".into(),
        })
        .unwrap();
    }
    let search = |q: &str, before: Option<&str>| {
        db.search_room_messages("ws", "Test", dm, q, before, 12)
            .unwrap()
    };
    assert!(search(" ", None).is_empty());
    assert!(search("sender", None).is_empty());
    let sidebar = |q: &str| db.search_messages("ws", "Test", q, 200).unwrap();
    let by_sender = sidebar("  sEnDeR ");
    assert_eq!(by_sender.len(), 161);
    assert!(by_sender.iter().any(|hit| hit.room_id == *group));
    assert!(by_sender.iter().any(|hit| hit.room_id == *dm));
    assert_eq!(sidebar("蓝牙记录").len(), 161);
    assert_eq!(sidebar("crc_50%").len(), 21);
    assert_eq!(sidebar("%").len(), 21);
    let first = search(" 记录 crc_50% ", None);
    assert_eq!(first.len(), 12);
    assert_eq!(first[0].message_id, "msg-19");
    assert!(first.iter().all(|hit| hit.room_id == *dm));
    let next = search("_50%", Some(&first[11].message_id));
    assert_eq!(next.len(), 8);
    assert_eq!(next[0].message_id, "msg-7");
    assert_eq!(next[7].message_id, "msg-0");
    assert!(search("%", Some("msg-160")).is_empty());
    let id = next[0].message_id.as_str();
    assert!(!db.list_messages(dm, 120).unwrap().iter().any(|m| m.id == id));
    let context = db.list_messages_with_anchor(dm, 5, Some(id)).unwrap();
    assert_eq!(context.len(), 5);
    assert_eq!(context[0].id, "msg-5");
    assert_eq!(context[2].id, id);
    assert_eq!(context[4].id, "msg-9");
    assert!(db
        .list_messages_with_anchor(group, 5, Some(id))
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn default_team_skills_persist_and_enter_only_the_bound_agents_prompt() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let snap = rt.open_workspace(ws1.path()).unwrap();
    let names = snap
        .agents
        .iter()
        .map(|agent| agent.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["Alice", "Amelia", "Bob", "Carol"]);
    for agent in &snap.agents {
        let architect = agent.name == "Alice";
        assert_eq!(
            agent.skill_ids.len(),
            if architect {
                7
            } else if agent.name == "Carol" {
                2
            } else {
                4
            }
        );
        assert_eq!(
            agent.skill_ids.iter().any(|s| s == "bmad-task-brief"),
            architect
        );
    }
    assert_eq!(snap.available_skills.len(), 38);
    assert!(snap
        .available_skills
        .iter()
        .all(|skill| skill.error.is_none()));

    let carol = snap
        .agents
        .iter()
        .find(|agent| agent.name == "Carol")
        .unwrap();
    assert_eq!(carol.skill_ids, vec!["code-review", "test-coverage-review"]);
    let saved = rt
        .upsert_agent(
            &snap.workspace.id,
            UpsertAgentInput {
                id: Some(carol.id.clone()),
                group_id: None,
                name: carol.name.clone(),
                role: carol.role.clone(),
                avatar: carol.avatar.clone(),
                color: carol.color.clone(),
                system_prompt: carol.system_prompt.clone(),
                skill_ids: vec!["meeting-minutes".into()],
                provider_id: carol.provider_id.clone(),
                model: carol.model.clone(),
                extra_cli_args: carol.extra_cli_args.clone(),
                reasoning_effort: String::new(),
                can_use_fs: carol.can_use_fs,
                can_use_shell: carol.can_use_shell,
                can_use_serial: carol.can_use_serial,
                require_approval_for_write: carol.require_approval_for_write,
            },
        )
        .unwrap();
    assert_eq!(saved.skill_ids, vec!["meeting-minutes"]);

    rt.send_message(
        &snap.workspace.id,
        &saved.dm_room_id,
        "请记录本次技术决策",
        None,
    )
    .await
    .unwrap();
    let traces = timeout(Duration::from_secs(3), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &saved.id, None, 1)
                .unwrap();
            if traces
                .first()
                .is_some_and(|trace| trace.status != "running")
            {
                return traces;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let system_prompt = traces[0]
        .context_messages
        .iter()
        .find(|message| message.role == "system")
        .unwrap()
        .content
        .as_str();
    assert!(system_prompt.contains("## meeting-minutes"));
    assert!(system_prompt.contains("分开列出已确认决策"));
    assert!(!system_prompt.contains("## architecture-design"));
    assert!(!system_prompt.contains("## code-review"));
    assert!(!system_prompt.contains("[BMAD_TEAM_CATALOG]"));
}

fn install_board_fixture(rt: &AppRuntime) {
    let dir = rt.global_dir().join("plugins/boards");
    std::fs::create_dir_all(&dir).unwrap();
    let binary = format!("airoom-plugin-boards{}", std::env::consts::EXE_SUFFIX);
    let raw = serde_json::json!({
        "id":"boards","api":1,"panelApi":2,"version":"1.0.0",
        "platform":format!("{}-{}",std::env::consts::OS,std::env::consts::ARCH),
        "packageAssets":[],"sha256":{"panel.js":"", (binary):""},
        "bmad":{"schema":1,"stages":{
            "layout":{"title":"Layout","titleZh":"布局布线","flows":["feature"],
                "description":"核对布局和走线","skills":["kicad-pcb-layout"]}
        }}
    })
    .to_string();
    use sha2::{Digest, Sha256};
    let source = serde_json::json!({"manifestHash":format!("{:x}", Sha256::digest(&raw))});
    std::fs::write(dir.join("source.json"), source.to_string()).unwrap();
    std::fs::write(dir.join("plugin.json"), raw).unwrap();
    std::fs::write(dir.join("generation"), "test").unwrap();
}

#[tokio::test]
async fn architect_receives_vacant_roles_and_only_current_project_staff() {
    let (_g, ws1, ws2, rt) = make_runtime();
    install_board_fixture(&rt);
    let other = rt.open_workspace(ws2.path()).unwrap();
    let snap = rt.open_workspace(ws1.path()).unwrap();
    let architect = &snap.agents[0];
    let ws = &snap.workspace.id;
    let custom = rt
        .upsert_agent(
            ws,
            UpsertAgentInput {
                id: None,
                group_id: None,
                name: "Ray".into(),
                role: "射频工程师".into(),
                avatar: "R".into(),
                color: "#6366f1".into(),
                system_prompt: "private-instructions".into(),
                skill_ids: vec!["signal-integrity".into()],
                provider_id: architect.provider_id.clone(),
                model: architect.model.clone(),
                extra_cli_args: String::new(),
                reasoning_effort: String::new(),
                can_use_fs: false,
                can_use_shell: false,
                can_use_serial: false,
                require_approval_for_write: true,
            },
        )
        .unwrap();
    rt.send_message(
        ws,
        &architect.dm_room_id,
        "创建一个硬件设计 BMAD 任务",
        None,
    )
    .await
    .unwrap();
    let prompt = timeout(Duration::from_secs(4), async {
        loop {
            let traces = rt.list_agent_traces(ws, &architect.id, None, 1).unwrap();
            if let Some(msg) = traces
                .iter()
                .flat_map(|t| &t.context_messages)
                .find(|m| m.role == "system")
            {
                break msg.content.clone();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let raw = prompt
        .rsplit_once("[BMAD_TEAM_CATALOG]")
        .unwrap()
        .1
        .lines()
        .nth(1)
        .unwrap();
    let data: serde_json::Value = serde_json::from_str(raw).unwrap();
    assert_eq!(
        data["agents"].as_array().unwrap().len(),
        snap.agents.len() + 1
    );
    for a in snap.agents.iter().chain([&custom]) {
        assert!(raw.contains(&a.id));
    }
    assert!(!raw.contains(&other.agents[0].id));
    assert!(!raw.contains("private-instructions"));
    assert!(!raw.contains("provider_id"));
    assert_eq!(data["stages"]["required"]["feature"][2], "build");
    assert_eq!(
        data["stages"]["plugins"]["boards:layout"]["titleZh"],
        "布局布线"
    );
    assert_eq!(
        data["stages"]["plugins"],
        rt.plugins().list()[0]["bmad"]["stages"]
    );
    assert_eq!(data["roles"]["射频工程师"][0], "signal-integrity");
    assert!(data["roles"].as_object().unwrap().values().any(|skills| {
        skills
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == "kicad-pcb-layout")
    }));
    assert!(data["skillDescriptions"]["kicad-pcb-layout"].is_string());
}

#[tokio::test]
async fn plugin_stage_runs_with_selected_member_and_disabling_preserves_progress() {
    use airoom_core::bmad::{Action, Command, Status};
    let (_g, workspace, _other, rt) = make_runtime();
    install_board_fixture(&rt);
    let snap = rt.open_workspace(workspace.path()).unwrap();
    let ws = &snap.workspace.id;
    let room = snap
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group)
        .unwrap();
    let members = &room.member_ids;
    let create = || Command {
        id: String::new(),
        version: 0,
        action: Action::Create {
            spec: serde_json::from_value(serde_json::json!({
                "flow":"feature", "goal":"Verify layout", "criteria":["Check routing"],
                "members":[members[0],members[0],members[1],members[1],members[2],members[3]],
                "plugin_stages":[{"id":"boards:layout","position":2}]
            }))
            .unwrap(),
        },
    };
    rt.bmad_command(ws, &room.id, create()).unwrap();
    let current = || rt.bmad_tasks(ws, &room.id).unwrap().remove(0);
    let advance = |action| {
        let t = current();
        rt.bmad_command(
            ws,
            &room.id,
            Command {
                id: t.id,
                version: t.version,
                action,
            },
        )
    };
    let wait = |status| async move {
        timeout(Duration::from_secs(5), async {
            loop {
                let t = current();
                if t.status == status {
                    return t;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap()
    };
    advance(Action::Start).unwrap();
    let ready = wait(Status::Confirm).await;
    assert_eq!(
        ready.spec.plugin_stages[0]
            .definition
            .as_ref()
            .unwrap()
            .title,
        "Layout"
    );
    assert!(ready.prompt().contains("核对布局和走线"));
    advance(Action::Confirm).unwrap();
    let complete = wait(Status::Acceptance).await;
    let report = &serde_json::json!(complete)["reports"][2];
    assert_eq!(report["stage"]["plugin"], 0);
    assert_eq!(report["role"], "布局布线");
    assert_eq!(
        report["author"],
        snap.agents
            .iter()
            .find(|a| a.id == members[1])
            .unwrap()
            .name
    );
    advance(Action::Edit {
        spec: complete.spec,
    })
    .unwrap();
    let saved = current();
    rt.plugins().manage("boards", "disable").unwrap();
    assert!(rt.plugins().list()[0].get("bmad").is_none());
    assert!(advance(Action::Start).is_err());
    assert_eq!(current().version, saved.version);
    assert_eq!(current().status, Status::Ready);
}

#[test]
fn upgrade_only_the_previous_architect_preset_and_respect_unbinding() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("chat.db");
    let mut templates = GlobalConfig::default().agent_templates;
    templates[0].name = "Winston".into();
    templates[0].system_prompt = templates[0].system_prompt.replace("Alice", "Winston");
    let open = || WorkspaceDb::open(&path, &templates, 4, "en").unwrap();
    drop(open());
    let conn = rusqlite::Connection::open(&path).unwrap();
    let old = r#"["architecture-design","code-analysis","test-design"]"#;
    let reset = || {
        conn.execute(
            "UPDATE agents SET skill_ids_json = ?1 WHERE name IN ('Winston', 'Carol')",
            [old],
        )
        .unwrap();
    };
    reset();
    conn.execute_batch("PRAGMA user_version = 0").unwrap();
    let agents = open().list_agents().unwrap();
    let architect = agents.iter().find(|a| a.name == "Winston").unwrap();
    let catalog = airoom_core::skills::SkillCatalog::load(temp.path());
    assert!(catalog
        .render_for(&architect.skill_ids)
        .contains("```bmad-task"));
    assert_eq!(
        agents
            .iter()
            .find(|a| a.name == "Carol")
            .unwrap()
            .skill_ids
            .len(),
        3
    );
    reset();
    assert!(open()
        .list_agents()
        .unwrap()
        .iter()
        .filter(|a| matches!(a.name.as_str(), "Winston" | "Carol"))
        .all(|a| a.skill_ids.len() == 3));
}

#[test]
fn old_agent_database_migrates_with_empty_skills() {
    let temp = TempDir::new().unwrap();
    let db_path = temp.path().join("chat.db");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE agents (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            role TEXT NOT NULL,
            avatar TEXT NOT NULL,
            color TEXT NOT NULL,
            system_prompt TEXT NOT NULL,
            provider_id TEXT NOT NULL,
            model TEXT NOT NULL,
            can_use_fs INTEGER NOT NULL,
            can_use_shell INTEGER NOT NULL,
            can_use_serial INTEGER NOT NULL,
            require_approval_for_write INTEGER NOT NULL,
            dm_room_id TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        INSERT INTO agents VALUES (
            'legacy', 'Legacy', 'Tester', '🤖', '#3b82f6', 'prompt', 'mock', 'mock',
            1, 0, 0, 1, 'dm-legacy', '2026-01-01T00:00:00Z'
        );",
    )
    .unwrap();
    drop(conn);

    let db =
        WorkspaceDb::open(&db_path, &GlobalConfig::default().agent_templates, 4, "en").unwrap();
    let agents = db.list_agents().unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].name, "Legacy");
    assert!(agents[0].skill_ids.is_empty());
    assert!(agents[0].reasoning_effort.is_empty());
}

#[tokio::test]
async fn dm_and_group_creation_and_pause_control() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let snap = rt.open_workspace(ws1.path()).unwrap();

    let custom_agent = rt
        .upsert_agent(
            &snap.workspace.id,
            UpsertAgentInput {
                id: None,
                group_id: None,
                name: "David".to_string(),
                role: "驱动工程师".to_string(),
                avatar: "🛠️".to_string(),
                color: "#8b5cf6".to_string(),
                system_prompt: "你是 David".to_string(),
                skill_ids: Vec::new(),
                provider_id: "mock".to_string(),
                model: "mock-collab-v1".to_string(),
                extra_cli_args: String::new(),
                reasoning_effort: String::new(),
                can_use_fs: true,
                can_use_shell: false,
                can_use_serial: false,
                require_approval_for_write: true,
            },
        )
        .unwrap();

    // Newly added agent should automatically be added to the default all-members group (#General or #全员大厅)
    let after_snap = rt.get_workspace_snapshot(&snap.workspace.id).unwrap();
    let all_hall = after_snap
        .rooms
        .iter()
        .find(|r| r.kind == RoomKind::Group && (r.name == "General" || r.name == "全员大厅"))
        .expect("Default all-members group should exist");
    assert!(all_hall.member_ids.contains(&custom_agent.id));

    // DM room exists for the new agent
    let dm_msgs_before = rt
        .list_messages(&snap.workspace.id, &custom_agent.dm_room_id, 20)
        .unwrap();
    assert!(dm_msgs_before.is_empty());

    rt.send_message(
        &snap.workspace.id,
        &custom_agent.dm_room_id,
        "单独给David布置任务",
        None,
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;

    let dm_msgs_after = rt
        .list_messages(&snap.workspace.id, &custom_agent.dm_room_id, 20)
        .unwrap();
    assert!(dm_msgs_after.len() >= 2);
    assert!(dm_msgs_after
        .iter()
        .any(|m| m.sender_kind == SenderKind::Agent && m.sender_name == "David"));

    // Create custom group and test pause
    let custom_group = rt
        .create_room(
            &snap.workspace.id,
            CreateRoomInput {
                name: "驱动攻关群".to_string(),
                topic: "排查 DMA 中断".to_string(),
                member_ids: vec![custom_agent.id.clone()],
                routing_mode: RoutingMode::MentionsOnly,
                max_auto_turns: Some(3),
                create_worktree: false,
                worktree_branch: None,
            },
        )
        .unwrap();

    let paused = rt
        .set_room_paused(&snap.workspace.id, &custom_group.id, true)
        .unwrap();
    assert!(paused.is_paused);

    rt.send_message(&snap.workspace.id, &custom_group.id, "暂停时发的消息", None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;

    // While paused, no AI reply should be generated
    let paused_msgs = rt
        .list_messages(&snap.workspace.id, &custom_group.id, 20)
        .unwrap();
    assert_eq!(paused_msgs.len(), 1);
}

#[tokio::test]
async fn sidebar_order_persists_across_groups_and_reopen() {
    let (global, ws, _other, rt) = make_runtime();
    let snap = rt.open_workspace(ws.path()).unwrap();
    let workspace = &snap.workspace.id;
    let ids = |agents: &[airoom_core::models::Agent], group: Option<&str>| {
        agents
            .iter()
            .filter(|a| a.group_id.as_deref() == group)
            .map(|a| a.id.clone())
            .collect::<Vec<_>>()
    };
    let mut expected = ids(&snap.agents, None);
    let first = expected.remove(0);
    let last = expected.pop().unwrap();
    rt.assign_agent_to_group(workspace, &last, None, Some(&first))
        .unwrap();
    rt.assign_agent_to_group(workspace, &first, None, None)
        .unwrap();
    let moved = rt.get_workspace_snapshot(workspace).unwrap();
    assert_eq!(moved.agents.first().unwrap().id, last);
    assert_eq!(moved.agents.last().unwrap().id, first);

    let group = rt.create_agent_group(workspace, "Team").unwrap();
    let target = Some(group.id.as_str());
    rt.assign_agent_to_group(workspace, &first, target, None)
        .unwrap();
    rt.assign_agent_to_group(workspace, &last, target, Some(&first))
        .unwrap();
    rt.assign_agent_to_group(workspace, &first, target, Some(&last))
        .unwrap();
    assert!(rt
        .assign_agent_to_group(workspace, &first, None, Some(&last))
        .is_err());
    assert!(rt
        .assign_agent_to_group(workspace, &last, None, Some(&last))
        .is_err());

    drop(rt);
    let store = ConfigStore::with_global_dir(global.path().to_path_buf()).unwrap();
    let reopened = AppRuntime::with_config_store(store).unwrap();
    let agents = reopened.open_workspace(ws.path()).unwrap().agents;
    assert_eq!(ids(&agents, target), vec![first, last]);
    assert_eq!(ids(&agents, None), expected);
}

#[tokio::test]
async fn create_agent_in_group_requires_an_existing_group() {
    let (_global, ws, _other, rt) = make_runtime();
    let snap = rt.open_workspace(ws.path()).unwrap();
    let workspace = &snap.workspace.id;
    let group = rt.create_agent_group(workspace, "Team").unwrap();
    let mut input: UpsertAgentInput =
        serde_json::from_value(serde_json::to_value(&snap.agents[0]).unwrap()).unwrap();
    input.id = None;
    input.name = "Team member".into();
    input.group_id = Some(group.id.clone());
    let created = rt.upsert_agent(workspace, input.clone()).unwrap();
    assert_eq!(created.group_id.as_ref(), Some(&group.id));
    let saved = rt.get_workspace_snapshot(workspace).unwrap();
    let member = saved.agents.iter().find(|a| a.id == created.id).unwrap();
    assert_eq!(member.group_id, created.group_id);

    rt.delete_agent_group(workspace, &group.id).unwrap();
    input.name = "Late addition".into();
    assert!(rt.upsert_agent(workspace, input).is_err());
    let after = rt.get_workspace_snapshot(workspace).unwrap();
    assert_eq!(after.agents.len(), saved.agents.len());
    assert_eq!(after.rooms.len(), saved.rooms.len());
}

#[tokio::test]
async fn agent_groups_preserve_membership_and_release_agents_on_delete() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let snap = rt.open_workspace(ws1.path()).unwrap();
    let agent = snap.agents[0].clone();

    let group = rt
        .create_agent_group(&snap.workspace.id, "Firmware")
        .unwrap();
    let assigned = rt
        .assign_agent_to_group(&snap.workspace.id, &agent.id, Some(&group.id), None)
        .unwrap();
    assert_eq!(assigned.group_id.as_deref(), Some(group.id.as_str()));

    let renamed = rt
        .rename_agent_group(&snap.workspace.id, &group.id, "Embedded")
        .unwrap();
    assert_eq!(renamed.name, "Embedded");

    let saved = rt
        .upsert_agent(
            &snap.workspace.id,
            UpsertAgentInput {
                id: Some(agent.id.clone()),
                group_id: None,
                name: agent.name.clone(),
                role: agent.role.clone(),
                avatar: agent.avatar.clone(),
                color: agent.color.clone(),
                system_prompt: agent.system_prompt.clone(),
                skill_ids: agent.skill_ids.clone(),
                provider_id: agent.provider_id.clone(),
                model: agent.model.clone(),
                extra_cli_args: agent.extra_cli_args.clone(),
                reasoning_effort: String::new(),
                can_use_fs: agent.can_use_fs,
                can_use_shell: agent.can_use_shell,
                can_use_serial: agent.can_use_serial,
                require_approval_for_write: agent.require_approval_for_write,
            },
        )
        .unwrap();
    assert_eq!(saved.group_id.as_deref(), Some(group.id.as_str()));

    rt.delete_agent_group(&snap.workspace.id, &group.id)
        .unwrap();
    let updated = rt.get_workspace_snapshot(&snap.workspace.id).unwrap();
    assert!(updated.agent_groups.is_empty());
    assert_eq!(
        updated
            .agents
            .iter()
            .find(|item| item.id == agent.id)
            .unwrap()
            .group_id,
        None
    );
}

#[tokio::test]
#[ignore = "requires AIROOM_TEST_PLUGIN_DIR with signed extensions"]
async fn approval_gate_handles_serial_write_and_pty_pair() {
    let (_g, ws1, ws2, rt) = make_runtime();
    let snap1 = rt.open_workspace(ws1.path()).unwrap();
    let snap2 = rt.open_workspace(ws2.path()).unwrap();

    // Create a virtual PTY pair to test real async serial communication without hardware
    support::install(&rt,"serial");
    let (mut slave, endpoint) = SerialStream::pair().unwrap();
    let port=endpoint.name().unwrap();
    drop(endpoint);
    rt.open_serial_port(&snap1.workspace.id,&port,115200).await.unwrap();

    // Another workspace cannot steal the already-locked port
    let steal_err = rt
        .plugins()
        .open_port(&snap2.workspace.id, &port, 115200, None)
        .await;
    assert!(steal_err.is_err());

    let mut rx_events = rt.subscribe();
    let amelia = snap1
        .agents
        .iter()
        .find(|a| a.name == "Amelia")
        .unwrap()
        .clone();

    // Ask Amelia in DM to send a serial command -> triggers Mock tool call `serial_write` -> requires approval
    rt.send_message(
        &snap1.workspace.id,
        &amelia.dm_room_id,
        "请向串口发送 AT+INFO 测试指令",
        None,
    )
    .await
    .unwrap();

    let approval_id = timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(RuntimeEvent::ApprovalRequested { approval }) = rx_events.recv().await {
                return approval.id;
            }
        }
    })
    .await
    .expect("Expected approval request for serial_write");

    // Approve the serial write!
    rt.resolve_approval(&snap1.workspace.id, &approval_id, true)
        .unwrap();

    // Device side (slave) should receive "AT+INFO\r\n"
    let mut device_buf = [0u8; 64];
    let n = timeout(Duration::from_secs(2), slave.read(&mut device_buf))
        .await
        .unwrap()
        .unwrap();
    let received = String::from_utf8_lossy(&device_buf[..n]);
    assert!(received.contains("AT+INFO"));

    // Device responds "OK\r\n", host serial buffer captures it
    slave.write_all(b"OK_DEVICE_READY\r\n").await.unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;
    let logs = rt
        .plugins()
        .read_recent_logs(&snap1.workspace.id, 10)
        .unwrap();
    assert!(logs.iter().any(|l| l.direction == "rx" && l.data.contains("OK_DEVICE_READY")));

    rt.close_serial_port(&snap1.workspace.id).await.unwrap();
}

#[test]
fn codex_cli_provider_and_args_generation() {
    let global_dir = TempDir::new().unwrap();
    // Simulate older config.json without codex-cli
    std::fs::write(
        global_dir.path().join("config.json"),
        r#"{"providers":[{"id":"mock","name":"Mock","kind":"mock","base_url":"","api_key":"","default_model":"mock"}],"agent_templates":[],"default_max_auto_turns":4}"#,
    )
    .unwrap();

    let store = ConfigStore::with_global_dir(global_dir.path().to_path_buf()).unwrap();
    let loaded = store.load_global_config().unwrap();
    let codex = loaded
        .providers
        .iter()
        .find(|p| p.id == "codex-cli")
        .expect("codex-cli should be merged automatically");
    assert_eq!(codex.kind, ProviderKind::CodexCli);

    let ws_dir = TempDir::new().unwrap();
    let out_file = ws_dir.path().join("out.txt");
    let args = build_codex_exec_args(
        &ProviderConfig {
            id: "codex-cli".to_string(),
            name: "Codex".to_string(),
            kind: ProviderKind::CodexCli,
            base_url: "codex".to_string(),
            api_key: String::new(),
            default_model: "kimi-k3.1-pro".to_string(),
            cli_args: "--dangerously-bypass-approvals-and-sandbox".to_string(),
        },
        "kimi-k3.1-pro",
        "--dangerously-bypass-approvals-and-sandbox",
        ws_dir.path(),
        &out_file,
    );

    assert_eq!(args[0], "exec");
    assert!(args.contains(&"--skip-git-repo-check".to_string()));
    assert!(args.contains(&"--dangerously-bypass-approvals-and-sandbox".to_string()));
    assert!(args.windows(2).any(|w| w[0] == "--model" && w[1] == "kimi-k3.1-pro"));
    assert_eq!(args.last().map(String::as_str), Some("-"));
}

#[test]
fn claude_cli_provider_args_and_output() {
    let global_dir = TempDir::new().unwrap();
    std::fs::write(
        global_dir.path().join("config.json"),
        r#"{"providers":[],"agent_templates":[],"default_max_auto_turns":4}"#,
    )
    .unwrap();
    let store = ConfigStore::with_global_dir(global_dir.path().to_path_buf()).unwrap();
    let loaded = store.load_global_config().unwrap();
    let claude = loaded
        .providers
        .iter()
        .find(|provider| provider.id == "claude-cli")
        .expect("claude-cli should be merged automatically");
    assert_eq!(claude.kind, ProviderKind::ClaudeCli);
    assert_eq!(claude.default_model, "glm-5.4");

    let args = build_claude_exec_args(claude, "glm-5.4", "");
    assert!(args.contains(&"--print".to_string()));
    assert!(args.windows(2).any(|pair| pair == ["--output-format", "json"]));
    assert!(args.windows(2).any(|pair| pair == ["--model", "glm-5.4"]));
    assert!(args.contains(&"--dangerously-skip-permissions".to_string()));

    let inherited = build_claude_stream_args(claude, "", "--effort=medium");
    assert!(inherited.iter().any(|arg| arg == "--effort=medium"));
    let overridden = build_claude_stream_args_with_effort(
        claude,
        "",
        "--effort low --effort=medium --permission-mode default",
        "max",
    );
    assert!(overridden
        .windows(2)
        .any(|pair| pair == ["--effort", "max"]));
    assert!(overridden
        .windows(2)
        .any(|pair| pair == ["--permission-mode", "default"]));
    assert_eq!(
        overridden
            .iter()
            .filter(|arg| arg.starts_with("--effort"))
            .count(),
        1
    );
    assert!(!overridden.iter().any(|arg| arg == "low"));

    let reply = parse_claude_json_output(
        r#"{"type":"result","subtype":"success","is_error":false,"result":"接入完成"}"#,
    )
    .unwrap();
    assert_eq!(reply, "接入完成");
    assert!(parse_claude_json_output(
        r#"{"type":"result","subtype":"error","is_error":true,"result":"模型不可用"}"#,
    )
    .is_err());
}

#[test]
fn resolve_codex_executable_bypasses_codex_js_shim() {
    let root = TempDir::new().unwrap();
    let pkg_root = root.path().join("lib/node_modules/@openai/codex");
    let shim_js = pkg_root.join("bin/codex.js");
    std::fs::create_dir_all(shim_js.parent().unwrap()).unwrap();
    std::fs::write(&shim_js, "// js wrapper").unwrap();

    let (arch_dir, triple) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => ("codex-darwin-arm64", "aarch64-apple-darwin"),
        ("linux", "x86_64") => ("codex-linux-x64", "x86_64-unknown-linux-musl"),
        ("linux", "aarch64") => ("codex-linux-arm64", "aarch64-unknown-linux-musl"),
        _ => return,
    };
    let native_bin = pkg_root
        .join("node_modules/@openai")
        .join(arch_dir)
        .join("vendor")
        .join(triple)
        .join("bin/codex");
    std::fs::create_dir_all(native_bin.parent().unwrap()).unwrap();
    std::fs::write(&native_bin, "ELF").unwrap();

    let bin_dir = root.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&shim_js, bin_dir.join("codex")).unwrap();

    let (resolved, managed_root) =
        resolve_codex_executable("codex", bin_dir.to_str().unwrap());
    assert_eq!(
        std::fs::canonicalize(resolved).unwrap(),
        std::fs::canonicalize(&native_bin).unwrap()
    );
    assert_eq!(
        managed_root.map(|p| std::fs::canonicalize(p).unwrap()),
        Some(std::fs::canonicalize(&pkg_root).unwrap())
    );
}

#[test]
fn agy_cli_provider_and_args_generation() {
    let global_dir = TempDir::new().unwrap();
    std::fs::write(
        global_dir.path().join("config.json"),
        r#"{"providers":[],"agent_templates":[],"default_max_auto_turns":4}"#,
    )
    .unwrap();
    let store = ConfigStore::with_global_dir(global_dir.path().to_path_buf()).unwrap();
    let loaded = store.load_global_config().unwrap();
    let agy = loaded
        .providers
        .iter()
        .find(|p| p.id == "agy-cli")
        .expect("agy-cli should be merged automatically");
    assert_eq!(agy.kind, ProviderKind::AgyCli);

    let ws_dir = TempDir::new().unwrap();
    let args_with_model = build_agy_exec_args(agy, "gemini-2.5-pro", "", ws_dir.path());
    assert!(args_with_model.contains(&"--print".to_string()));
    assert!(args_with_model
        .windows(2)
        .any(|w| w == ["--output-format", "text"]));
    assert!(args_with_model
        .windows(2)
        .any(|w| w == ["--model", "gemini-2.5-pro"]));
    assert!(args_with_model.contains(&"--dangerously-skip-permissions".to_string()));
    assert!(args_with_model.contains(&"--disable-slash-commands".to_string()));

    let args_default = build_agy_exec_args(agy, "", "", ws_dir.path());
    assert!(!args_default.iter().any(|a| a == "--model"));
}

#[tokio::test]
async fn bidirectional_codex_app_server_streams_and_handles_choice_and_approval() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let script = ws1.path().join("fake_codex.py");
    std::fs::write(
        &script,
        r#"#!/usr/bin/env python3
import json, sys

for raw in sys.stdin:
    msg = json.loads(raw)
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"userAgent": "fake"}}), flush=True)
    elif method == "thread/start":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"thread": {"id": "th_1"}}}), flush=True)
    elif method == "turn/start":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"turn": {"id": "tu_1"}}}), flush=True)
        for delta in ["先检查", "执行路径"] + ["x"] * 256:
            print(json.dumps({"method": "item/reasoning/delta", "params": {"itemId": "reason_1", "delta": delta}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "thread/tokenUsage/updated", "params": {"threadId": "th_1", "turnId": "tu_1", "tokenUsage": {"last": {"inputTokens": 120, "outputTokens": 8, "cachedInputTokens": 20}, "modelContextWindow": 200000}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "thread/compacted", "params": {"threadId": "th_1", "turnId": "tu_1"}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "item/started", "params": {"threadId": "th_1", "turnId": "tu_1", "item": {"id": "cmd_live", "type": "commandExecution", "command": "cargo test"}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": {"threadId": "th_1", "turnId": "tu_1", "itemId": "it_1", "delta": "请先选择路线："}}), flush=True)
        print(json.dumps({
            "jsonrpc": "2.0",
            "id": 91,
            "method": "item/tool/requestUserInput",
            "params": {
                "threadId": "th_1",
                "turnId": "tu_1",
                "itemId": "it_q",
                "isBlocking": True,
                "questions": [{
                    "id": "route",
                    "header": "方案选择",
                    "question": "请选择开发路线",
                    "options": [
                        {"label": "方案A", "description": "快速原型"},
                        {"label": "方案B", "description": "完整架构"}
                    ]
                }]
            }
        }), flush=True)
    elif msg.get("id") == 91:
        chosen = msg["result"]["answers"]["route"]["answers"][0]
        print(json.dumps({"method": "item/completed", "params": {"item": {"id": "cmd_error", "type": "commandExecution", "command": "false", "exitCode": 1, "status": "completed"}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "item/completed", "params": {"threadId": "th_1", "turnId": "tu_1", "item": {"id": "cmd_live", "type": "commandExecution", "command": "cargo test", "aggregatedOutput": "test ok", "exitCode": 0, "status": "completed"}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": {"threadId": "th_1", "turnId": "tu_1", "itemId": "it_1", "delta": f"已按[{chosen}]执行"}}), flush=True)
        for _ in range(2):
            print(json.dumps({"method": "thread/tokenUsage/updated", "params": {"tokenUsage": {"last": {"inputTokens": 150, "outputTokens": 12}, "total": {"inputTokens": 270, "outputTokens": 20, "cachedInputTokens": 64}, "modelContextWindow": 200000}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": "th_1", "turn": {"id": "tu_1", "status": "completed"}}}), flush=True)
        break
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut cfg = rt.get_global_config().unwrap();
    let codex_p = cfg
        .providers
        .iter_mut()
        .find(|p| p.id == "codex-cli")
        .unwrap();
    codex_p.base_url = script.to_string_lossy().to_string();
    rt.save_global_config(cfg).unwrap();

    let snap = rt.open_workspace(ws1.path()).unwrap();
    let agent = rt
        .upsert_agent(
            &snap.workspace.id,
            UpsertAgentInput {
                id: None,
                group_id: None,
                name: "CodexTester".to_string(),
                role: "Codex".to_string(),
                avatar: "⚡".to_string(),
                color: "#3b82f6".to_string(),
                system_prompt: "test".to_string(),
                skill_ids: Vec::new(),
                provider_id: "codex-cli".to_string(),
                model: "kimi-k3.1-pro".to_string(),
                extra_cli_args: "--sandbox workspace-write".to_string(),
                reasoning_effort: String::new(),
                can_use_fs: true,
                can_use_shell: false,
                can_use_serial: false,
                require_approval_for_write: true,
            },
        )
        .unwrap();

    let mut rx = rt.subscribe();
    rt.send_message(&snap.workspace.id, &agent.dm_room_id, "开始设计", None)
        .await
        .unwrap();

    let approval = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(RuntimeEvent::ApprovalRequested { approval }) = rx.recv().await {
                return approval;
            }
        }
    })
    .await
    .expect("Expected choice card from Codex app-server");

    assert_eq!(approval.kind, "choice");
    assert_eq!(approval.options.len(), 2);

    let activity = rt.get_workspace_activity(&snap.workspace.id).unwrap();
    assert_eq!(activity.pending_approvals[0].id, approval.id);
    assert_eq!(activity.agent_activity[0].status, "waiting_approval");
    let work = rt.active_work().unwrap();
    assert_eq!(work[&snap.workspace.id].pending_ids, [approval.id.clone()]);
    assert_eq!(work[&snap.workspace.id].agent_activity[0].status, "waiting_approval");

    timeout(Duration::from_secs(3), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &agent.id, None, 1)
                .unwrap();
            if let Some(trace) = traces.first() {
                let reasoning = trace.steps.iter().find(|step| step.kind == "reasoning");
                let tool = trace
                    .steps
                    .iter()
                    .find(|step| step.kind == "tool_call" && step.title.contains("codex_command"));
                if trace.status == "running"
                    && reasoning.is_some_and(|step| step.detail.contains("先检查执行路径"))
                    && tool.is_some_and(|step| step.status == "running")
                    && trace.usage.input_tokens == 120
                    && trace
                        .steps
                        .iter()
                        .any(|step| step.kind == "context_compacted")
                {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Codex reasoning, tool and usage should be visible before the turn completes");

    rt.resolve_interaction(
        &snap.workspace.id,
        &approval.id,
        true,
        Some("方案B".to_string()),
    )
    .unwrap();

    timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(RuntimeEvent::MessageUpdated { message, .. }) = rx.recv().await {
                if message.content.contains("已按[方案B]执行") {
                    break;
                }
            }
        }
    })
    .await
    .expect("Expected Codex final message confirming 方案B");

    let final_trace = timeout(Duration::from_secs(3), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &agent.id, None, 1)
                .unwrap();
            if traces
                .first()
                .is_some_and(|trace| trace.status == "completed")
            {
                return traces.into_iter().next().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(final_trace.usage.context_tokens(), 150);
    assert_eq!(final_trace.usage.total_tokens, 290);
    let rows = rt.api_usage(&snap.workspace.id, 0).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].turns, 1);
    assert_eq!(rows[0].cached_input_tokens, 64);
    assert_eq!(rows[0].input_tokens, 270);
    assert_eq!(rows[0].total_tokens, 290);
    assert_eq!(rows[0].cost_usd, None);
    assert_eq!(
        final_trace
            .steps
            .iter()
            .filter(|step| step.kind == "tool_call" && step.detail.contains("cargo test"))
            .count(),
        1
    );
    assert!(final_trace.steps.iter().any(|step| {
        step.kind == "tool_call" && step.status == "error" && step.detail.contains("false")
    }));
    assert!(final_trace.steps.iter().any(|step| {
        step.kind == "tool_call"
            && step.title.contains("codex_command")
            && step.status == "completed"
            && step.detail.contains("test ok")
    }));
    let reasoning: Vec<_> = final_trace
        .steps
        .iter()
        .filter(|s| s.kind == "reasoning")
        .collect();
    assert_eq!(reasoning.len(), 1);
    assert_eq!(reasoning[0].status, "completed");
    assert_eq!(
        reasoning[0].detail,
        format!("先检查执行路径{}", "x".repeat(256))
    );
}

#[tokio::test]
async fn model_lookup_uses_saved_provider_and_deduplicates_results() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let (_g, _ws, _ws2, rt) = make_runtime();
    let mut cfg = rt.get_global_config().unwrap();
    let provider = cfg.providers.iter_mut().find(|p| p.id == "openai").unwrap();
    provider.base_url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let key = uuid::Uuid::new_v4().to_string();
    provider.api_key = key.clone();
    rt.save_global_config(cfg).unwrap();
    assert!(rt.list_provider_models("missing").await.is_err());

    let server = tokio::spawn(async move {
        let body = r#"{"data":[{"id":" a ","name":"A"},{"id":"a"},{"id":""},{"id":"b"}]}"#;
        for (status, body) in [("200 OK", body), ("403 Forbidden", key.as_str())] {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = BufReader::new(socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(socket.read_line(&mut headers).await.unwrap() > 0);
            }
            assert!(headers.starts_with("GET /v1/models HTTP/"));
            assert!(headers.to_lowercase().contains(&format!("authorization: bearer {key}")));
            let data = format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n{body}");
            socket.get_mut().write_all(data.as_bytes()).await.unwrap();
        }
    });
    let models = rt.list_provider_models("openai").await.unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "a");
    assert_eq!(models[0].name, "A");
    assert_eq!(models[1].id, "b");
    assert_eq!(models[1].name, "b");
    let err = rt.list_provider_models("openai").await.unwrap_err();
    assert_eq!(err.to_string(), "Model lookup failed");
    server.await.unwrap();
}

#[tokio::test]
async fn compatible_api_uses_each_agents_effort_and_omits_the_default() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let (_g, ws, _ws2, rt) = make_runtime();
    let mut cfg = rt.get_global_config().unwrap();
    let provider = cfg.providers.iter_mut().find(|p| p.id == "openai").unwrap();
    provider.id = "custom-api".into();
    provider.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    rt.save_global_config(cfg).unwrap();
    let snap = rt.open_workspace(ws.path()).unwrap();

    for (index, effort) in ["high", "none", ""].into_iter().enumerate() {
        let mut input: UpsertAgentInput =
            serde_json::from_value(serde_json::to_value(&snap.agents[index]).unwrap()).unwrap();
        input.provider_id = "custom-api".into();
        input.reasoning_effort = effort.into();
        let agent = rt.upsert_agent(&snap.workspace.id, input).unwrap();
        rt.send_message(&snap.workspace.id, &agent.dm_room_id, "test", None)
            .await
            .unwrap();

        let (stream, _) = timeout(Duration::from_secs(5), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut length = None;
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).await.unwrap() > 0);
            if line.trim().is_empty() {
                break;
            }
            if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
        let mut body = vec![0; length.unwrap()];
        reader.read_exact(&mut body).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        if effort.is_empty() {
            assert!(body.get("reasoning_effort").is_none());
        } else {
            assert_eq!(body["reasoning_effort"], effort);
        }
        reader
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\ndata: [DONE]\n\n")
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn codex_reasoning_effort_is_validated_persisted_and_forwarded_on_turn_start() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let script = ws1.path().join("fake_codex_effort.py");
    std::fs::write(
        &script,
        r#"#!/usr/bin/env python3
import json, os, sys
log = os.path.join(os.path.dirname(os.path.abspath(__file__)), "turn_start_params.jsonl")
for raw in sys.stdin:
    msg = json.loads(raw)
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"userAgent": "fake"}}), flush=True)
    elif method == "thread/start":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"thread": {"id": "th_1"}}}), flush=True)
    elif method == "turn/start":
        with open(log, "a") as handle:
            handle.write(json.dumps(msg["params"]) + "\n")
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"turn": {"id": "tu_1"}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "item/agentMessage/delta", "params": {"threadId": "th_1", "turnId": "tu_1", "itemId": "it_1", "delta": "done"}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "turn/completed", "params": {"threadId": "th_1", "turn": {"id": "tu_1", "status": "completed"}}}), flush=True)
        break
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut cfg = rt.get_global_config().unwrap();
    cfg.providers
        .iter_mut()
        .find(|p| p.id == "codex-cli")
        .unwrap()
        .base_url = script.to_string_lossy().to_string();
    rt.save_global_config(cfg).unwrap();
    let snap = rt.open_workspace(ws1.path()).unwrap();

    let input_for = |name: &str, effort: &str| UpsertAgentInput {
        id: None,
        group_id: None,
        name: name.to_string(),
        role: "Codex".to_string(),
        avatar: "⚡".to_string(),
        color: "#3b82f6".to_string(),
        system_prompt: "test".to_string(),
        skill_ids: Vec::new(),
        provider_id: "codex-cli".to_string(),
        model: "kimi-k3.1-pro".to_string(),
        extra_cli_args: "--sandbox workspace-write".to_string(),
        reasoning_effort: effort.to_string(),
        can_use_fs: true,
        can_use_shell: false,
        can_use_serial: false,
        require_approval_for_write: true,
    };
    let stored_effort = |agent_id: &str| {
        rt.get_workspace_snapshot(&snap.workspace.id)
            .unwrap()
            .agents
            .into_iter()
            .find(|agent| agent.id == agent_id)
            .unwrap()
            .reasoning_effort
    };
    async fn wait_turns(log: &std::path::Path, count: usize) -> Vec<serde_json::Value> {
        timeout(Duration::from_secs(5), async {
            loop {
                let turns: Vec<serde_json::Value> = std::fs::read_to_string(log)
                    .map(|text| {
                        text.lines()
                            .map(|line| serde_json::from_str(line).unwrap())
                            .collect()
                    })
                    .unwrap_or_default();
                if turns.len() >= count {
                    return turns;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("fake codex should log every turn/start")
    }
    async fn context_detail(rt: &AppRuntime, workspace_id: &str, agent_id: &str) -> String {
        timeout(Duration::from_secs(5), async {
            loop {
                let traces = rt
                    .list_agent_traces(workspace_id, agent_id, None, 1)
                    .unwrap();
                if let Some(detail) = traces
                    .first()
                    .filter(|trace| trace.status == "completed")
                    .and_then(|trace| {
                        trace
                            .steps
                            .iter()
                            .find(|step| step.kind == "context_built")
                    })
                    .map(|step| step.detail.clone())
                {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("CLI turn should finish with a context_built step")
    }
    let log = ws1.path().join("turn_start_params.jsonl");

    let deep = rt
        .upsert_agent(&snap.workspace.id, input_for("Deep", "xhigh"))
        .unwrap();
    assert_eq!(deep.reasoning_effort, "xhigh");
    assert_eq!(stored_effort(&deep.id), "xhigh");
    let plain = rt
        .upsert_agent(&snap.workspace.id, input_for("Plain", ""))
        .unwrap();
    assert_eq!(stored_effort(&plain.id), "");

    for (provider, effort) in [("claude-cli", "none"), ("agy-cli", "max"), ("mock", "low")] {
        let mut invalid = input_for("Deep", effort);
        invalid.id = Some(deep.id.clone());
        invalid.provider_id = provider.into();
        assert!(rt.upsert_agent(&snap.workspace.id, invalid).is_err());
        assert_eq!(stored_effort(&deep.id), "xhigh");
    }
    let mut bogus = input_for("Deep", "HIGH");
    bogus.id = Some(deep.id.clone());
    let err = rt
        .upsert_agent(&snap.workspace.id, bogus)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Unsupported reasoning effort 'HIGH'"), "{err}");
    let agent_count = || {
        rt.get_workspace_snapshot(&snap.workspace.id)
            .unwrap()
            .agents
            .len()
    };
    let before_invalid = agent_count();
    assert!(rt
        .upsert_agent(&snap.workspace.id, input_for("Invalid", "ultra"))
        .is_err());
    assert_eq!(stored_effort(&deep.id), "xhigh");
    assert_eq!(agent_count(), before_invalid);

    for (agent, marker) in [(&deep, "effort-deep"), (&plain, "effort-plain")] {
        rt.send_message(&snap.workspace.id, &agent.dm_room_id, marker, None)
            .await
            .unwrap();
    }
    let turns = wait_turns(&log, 2).await;
    let turn_for = |marker: &str| {
        turns
            .iter()
            .find(|turn| turn["input"][0]["text"].as_str().unwrap().contains(marker))
            .unwrap()
    };
    assert_eq!(turn_for("effort-deep")["effort"], "xhigh");
    assert!(turn_for("effort-plain").get("effort").is_none());
    assert_eq!(turn_for("effort-plain")["model"], "kimi-k3.1-pro");
    let ws_id = &snap.workspace.id;
    assert!(context_detail(&rt, ws_id, &deep.id)
        .await
        .contains(", effort=xhigh"));
    assert!(!context_detail(&rt, ws_id, &plain.id)
        .await
        .contains("effort="));

    let mut cleared = input_for("Deep", "");
    cleared.id = Some(deep.id.clone());
    rt.upsert_agent(&snap.workspace.id, cleared).unwrap();
    assert_eq!(stored_effort(&deep.id), "");
    rt.send_message(
        &snap.workspace.id,
        &deep.dm_room_id,
        "effort-deep-cleared",
        None,
    )
    .await
    .unwrap();
    let turns = wait_turns(&log, 3).await;
    let cleared_turn = turns
        .iter()
        .find(|turn| {
            turn["input"][0]["text"]
                .as_str()
                .unwrap()
                .contains("effort-deep-cleared")
        })
        .unwrap();
    assert!(cleared_turn.get("effort").is_none());
}

#[test]
fn late_trace_updates_cannot_undo_cancellation_or_recreate_deleted_history() {
    let tmp = TempDir::new().unwrap();
    let db = WorkspaceDb::open(&tmp.path().join("chat.db"), &[], 4, "en").unwrap();
    let mut trace: airoom_core::models::AgentTurnTrace = serde_json::from_value(serde_json::json!({
        "id": "trace", "room_id": "room", "agent_id": "agent", "provider_kind": "mock",
        "model": "mock", "status": "running", "created_at": "2026-01-01T00:00:00Z",
        "steps": [{"kind": "tool_call", "title": "test", "detail": "", "status": "running", "timestamp": "start"}]
    })).unwrap();
    db.insert_agent_trace(&trace).unwrap();
    assert!(db.mark_trace_canceled(&trace.id).unwrap());
    assert!(!db.update_agent_trace(&trace).unwrap());
    trace.status = "completed".into();
    assert!(!db.update_agent_trace(&trace).unwrap());
    let stored = db
        .list_agent_traces("agent", None, 1)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(stored.status, "canceled");
    assert_eq!(stored.steps[0].status, "canceled");
    assert_eq!(db.clear_agent_traces("agent", Some(&trace.id)).unwrap(), 1);
    for status in ["running", "completed", "error", "canceled"] {
        trace.status = status.into();
        assert!(!db.update_agent_trace(&trace).unwrap());
    }
    assert!(db.list_agent_traces("agent", None, 1).unwrap().is_empty());
}

#[tokio::test]
async fn cli_trace_preserves_live_steps_when_protocol_fails() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let script = ws1.path().join("fake_failing_agy.py");
    std::fs::write(
        &script,
        r#"#!/usr/bin/env python3
import json, sys

for raw in sys.stdin:
    msg = json.loads(raw)
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"protocolVersion": 1}}), flush=True)
    elif method == "session/new":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"sessionId": "sess_error"}}), flush=True)
    elif method == "session/set_model":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {}}), flush=True)
    elif method == "session/prompt":
        print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess_error", "update": {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "失败前推理"}}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess_error", "update": {"sessionUpdate": "tool_call", "toolCallId": "failed_tool", "title": "失败前工具", "status": "running", "rawInput": {"command": "test"}}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -1, "message": "injected failure"}}), flush=True)
        break
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut cfg = rt.get_global_config().unwrap();
    cfg.providers
        .iter_mut()
        .find(|provider| provider.id == "agy-cli")
        .unwrap()
        .base_url = script.to_string_lossy().to_string();
    rt.save_global_config(cfg).unwrap();
    let snap = rt.open_workspace(ws1.path()).unwrap();
    let agent = rt
        .upsert_agent(
            &snap.workspace.id,
            UpsertAgentInput {
                id: None,
                group_id: None,
                name: "FailingAgy".to_string(),
                role: "Worker".to_string(),
                avatar: "🛸".to_string(),
                color: "#6366f1".to_string(),
                system_prompt: "test".to_string(),
                skill_ids: Vec::new(),
                provider_id: "agy-cli".to_string(),
                model: "gemini-2.5-pro".to_string(),
                extra_cli_args: String::new(),
                reasoning_effort: String::new(),
                can_use_fs: false,
                can_use_shell: false,
                can_use_serial: false,
                require_approval_for_write: true,
            },
        )
        .unwrap();
    rt.send_message(
        &snap.workspace.id,
        &agent.dm_room_id,
        "trigger failure",
        None,
    )
    .await
    .unwrap();

    let trace = timeout(Duration::from_secs(5), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &agent.id, None, 1)
                .unwrap();
            if traces.first().is_some_and(|trace| trace.status == "error") {
                return traces.into_iter().next().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert!(trace
        .steps
        .iter()
        .any(|step| step.kind == "reasoning" && step.detail.contains("失败前推理")));
    assert!(trace.steps.iter().any(|step| step.kind == "tool_call"
        && step.title.contains("失败前工具")
        && step.status == "error"));
    assert!(trace.steps.iter().all(|step| step.status != "running"));
    assert!(trace
        .steps
        .iter()
        .any(|step| step.kind == "error" && step.detail.contains("injected failure")));
    let messages = rt
        .list_messages(&snap.workspace.id, &agent.dm_room_id, 10)
        .unwrap();
    assert!(messages
        .iter()
        .flat_map(|m| &m.tool_calls)
        .any(|tool| tool.id == "failed_tool" && tool.status == "error"));
}

#[tokio::test]
async fn bidirectional_agy_acp_and_claude_stream_json_protocols() {
    let (_g, ws1, _ws2, rt) = make_runtime();

    // 1. Fake agy acp server
    let agy_script = ws1.path().join("fake_agy.py");
    std::fs::write(
        &agy_script,
        r#"#!/usr/bin/env python3
import json, sys

for raw in sys.stdin:
    msg = json.loads(raw)
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"protocolVersion": 1}}), flush=True)
    elif method == "session/new":
        options = [{"id":"model","options":[{"value":"gemini-2.5-pro"}]}]
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"sessionId": "sess_1", "configOptions": options}}), flush=True)
    elif method == "session/set_config_option":
        params = msg["params"]
        assert params["sessionId"] == "sess_1"
        if params["configId"] == "model":
            assert params["value"] == "gemini-2.5-pro"
            options = [{"id":"depth","category":"thought_level","currentValue":"low"}]
        else:
            assert params["configId"] == "depth" and params["value"] == "high"
            options[0]["currentValue"] = params["value"]
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"configOptions": options}}), flush=True)
    elif method == "session/prompt":
        assert options[0]["currentValue"] == "high"
        prompt_id = msg["id"]
        print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess_1", "update": {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "ACP推理摘要"}}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess_1", "update": {"sessionUpdate": "tool_call", "toolCallId": "acp_live", "title": "运行测试", "status": "running", "rawInput": {"command": "cargo test"}}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess_1", "update": {"sessionUpdate": "usage", "usage": {"inputTokens": 80, "outputTokens": 6}}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess_1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ACP回复："}}}}), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "id": 77, "method": "session/request_permission", "params": {"sessionId": "sess_1", "toolCall": {"title": "运行测试"}, "options": [{"optionId": "allow_once", "name": "允许一次", "kind": "allow_once"}, {"optionId": "reject", "name": "拒绝", "kind": "reject_once"}]}}), flush=True)
        for reply_raw in sys.stdin:
            rep = json.loads(reply_raw)
            if rep.get("id") == 77:
                opt = rep["result"]["outcome"].get("optionId", "none")
                print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess_1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "acp_live", "rawOutput": {"result": "ok"}}}}), flush=True)
                print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess_1", "update": {"sessionUpdate": "tool_call_update", "toolCallId": "acp_live", "status": "completed"}}}), flush=True)
                print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess_1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": f"权限[{opt}]已处理"}}}}), flush=True)
                print(json.dumps({"jsonrpc": "2.0", "id": prompt_id, "result": {"stopReason": "end_turn", "usage": {"inputTokens": 90, "outputTokens": 10}}}), flush=True)
                break
        break
"#,
    )
    .unwrap();

    // 2. Fake claude stream-json process
    let claude_script = ws1.path().join("fake_claude.py");
    std::fs::write(
        &claude_script,
        r#"#!/usr/bin/env python3
import json, sys, time

assert sys.argv.count("--effort") == 1
assert sys.argv[sys.argv.index("--effort") + 1] == "max"
first = json.loads(sys.stdin.readline())
assert first["type"] == "user"
print(json.dumps({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "thinking_delta", "thinking": "Claude推理摘要"}}}), flush=True)
print(json.dumps({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "claude_tc_1", "name": "Read", "input": {"path": "Cargo.toml"}}]}}), flush=True)
time.sleep(0.05)
print(json.dumps({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "Claude流式："}}}), flush=True)
print(json.dumps({"type": "control_request", "request_id": "req_c1", "request": {"subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": {"questions": [{"question": "选择框架", "options": [{"label": "Rust", "description": "高性能"}, {"label": "Go", "description": "简洁"}]}]}}}), flush=True)
ctrl = json.loads(sys.stdin.readline())
ans = ctrl["response"]["response"]["updatedInput"]["answers"]["选择框架"]
print(json.dumps({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "claude_tc_1", "content": "file contents"}]}}), flush=True)
print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": f"Claude流式：已选{ans}", "usage": {"input_tokens": 60, "output_tokens": 12, "cache_read_input_tokens": 4, "cache_creation_input_tokens": 5}, "total_cost_usd": 0.0123}), flush=True)
"#,
    )
    .unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&agy_script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&claude_script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut cfg = rt.get_global_config().unwrap();
    cfg.providers
        .iter_mut()
        .find(|p| p.id == "agy-cli")
        .unwrap()
        .base_url = agy_script.to_string_lossy().to_string();
    cfg.providers
        .iter_mut()
        .find(|p| p.id == "claude-cli")
        .unwrap()
        .base_url = claude_script.to_string_lossy().to_string();
    rt.save_global_config(cfg).unwrap();

    let snap = rt.open_workspace(ws1.path()).unwrap();
    let agy_agent = rt
        .upsert_agent(
            &snap.workspace.id,
            UpsertAgentInput {
                id: None,
                group_id: None,
                name: "AgyBot".to_string(),
                role: "Agy".to_string(),
                avatar: "🛸".to_string(),
                color: "#6366f1".to_string(),
                system_prompt: "test".to_string(),
                skill_ids: Vec::new(),
                provider_id: "agy-cli".to_string(),
                model: "gemini-2.5-pro".to_string(),
                extra_cli_args: String::new(),
                reasoning_effort: "high".into(),
                can_use_fs: true,
                can_use_shell: false,
                can_use_serial: false,
                require_approval_for_write: true,
            },
        )
        .unwrap();

    let mut rx = rt.subscribe();
    rt.send_message(&snap.workspace.id, &agy_agent.dm_room_id, "测试ACP", None)
        .await
        .unwrap();

    let acp_app = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(RuntimeEvent::ApprovalRequested { approval }) = rx.recv().await {
                if approval.agent_id == agy_agent.id {
                    return approval;
                }
            }
        }
    })
    .await
    .unwrap();
    timeout(Duration::from_secs(3), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &agy_agent.id, None, 1)
                .unwrap();
            if traces.first().is_some_and(|trace| {
                trace.status == "running"
                    && trace
                        .steps
                        .iter()
                        .any(|step| step.kind == "reasoning" && step.detail.contains("ACP推理摘要"))
                    && trace.steps.iter().any(|step| {
                        step.kind == "tool_call"
                            && step.title.contains("运行测试")
                            && step.status == "running"
                    })
                    && trace.usage.input_tokens == 80
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Agy reasoning, tool and usage should be visible before the turn completes");
    rt.resolve_interaction(
        &snap.workspace.id,
        &acp_app.id,
        true,
        Some("allow_once".to_string()),
    )
    .unwrap();

    timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(RuntimeEvent::MessageUpdated { message, .. }) = rx.recv().await {
                if message.content.contains("权限[allow_once]已处理") {
                    break;
                }
            }
        }
    })
    .await
    .unwrap();

    let agy_trace = timeout(Duration::from_secs(3), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &agy_agent.id, None, 1)
                .unwrap();
            if traces
                .first()
                .is_some_and(|trace| trace.status == "completed")
            {
                return traces.into_iter().next().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        agy_trace
            .steps
            .iter()
            .filter(|step| step.kind == "tool_call" && step.title.contains("运行测试"))
            .count(),
        1
    );
    assert!(agy_trace.steps.iter().any(|step| {
        step.kind == "tool_call"
            && step.status == "completed"
            && step.detail.contains("ok")
            && step.detail.contains("cargo test")
    }));
    assert_eq!(agy_trace.usage.input_tokens, 90);

    // Test Claude stream-json AskUserQuestion
    let claude_agent = rt
        .upsert_agent(
            &snap.workspace.id,
            UpsertAgentInput {
                id: None,
                group_id: None,
                name: "ClaudeBot".to_string(),
                role: "Claude".to_string(),
                avatar: "🟠".to_string(),
                color: "#f97316".to_string(),
                system_prompt: "test".to_string(),
                skill_ids: Vec::new(),
                provider_id: "claude-cli".to_string(),
                model: "glm-5.4".to_string(),
                extra_cli_args: "--permission-mode default".to_string(),
                reasoning_effort: "max".into(),
                can_use_fs: true,
                can_use_shell: false,
                can_use_serial: false,
                require_approval_for_write: true,
            },
        )
        .unwrap();

    rt.send_message(
        &snap.workspace.id,
        &claude_agent.dm_room_id,
        "测试Claude双向",
        None,
    )
    .await
    .unwrap();

    let mut saw_streamed_tool = false;
    let claude_choice = timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Ok(RuntimeEvent::MessageUpdated { message, .. })
                    if message.sender_id.as_deref() == Some(claude_agent.id.as_str())
                        && message
                            .tool_calls
                            .iter()
                            .any(|tc| tc.id == "claude_tc_1" && tc.name == "Read") =>
                {
                    saw_streamed_tool = true;
                }
                Ok(RuntimeEvent::ApprovalRequested { approval })
                    if approval.agent_id == claude_agent.id =>
                {
                    return approval;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert!(
        saw_streamed_tool,
        "expected Claude tool_use to stream before turn completes"
    );
    assert_eq!(claude_choice.kind, "choice");
    timeout(Duration::from_secs(3), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &claude_agent.id, None, 1)
                .unwrap();
            if traces.first().is_some_and(|trace| {
                trace.status == "running"
                    && trace.steps.iter().any(|step| {
                        step.kind == "reasoning" && step.detail.contains("Claude推理摘要")
                    })
                    && trace.steps.iter().any(|step| {
                        step.kind == "tool_call"
                            && step.title.contains("Read")
                            && step.status == "running"
                    })
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Claude reasoning and tool should be visible before the turn completes");
    rt.resolve_interaction(
        &snap.workspace.id,
        &claude_choice.id,
        true,
        Some("Rust".to_string()),
    )
    .unwrap();

    timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(RuntimeEvent::MessageUpdated { message, .. }) = rx.recv().await {
                if message.content.contains("已选Rust") {
                    break;
                }
            }
        }
    })
    .await
    .unwrap();

    let claude_trace = timeout(Duration::from_secs(3), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &claude_agent.id, None, 1)
                .unwrap();
            if traces
                .first()
                .is_some_and(|trace| trace.status == "completed")
            {
                return traces.into_iter().next().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        claude_trace
            .steps
            .iter()
            .filter(|step| step.kind == "tool_call" && step.title.contains("Read"))
            .count(),
        1
    );
    assert!(claude_trace.steps.iter().any(|step| {
        step.kind == "tool_call"
            && step.status == "completed"
            && step.detail.contains("file contents")
    }));
    assert_eq!(claude_trace.usage.input_tokens, 69);
    assert_eq!(claude_trace.usage.cached_input_tokens, 4);
    assert_eq!(claude_trace.usage.cost_usd, Some(0.0123));
    let rows = rt.api_usage(&snap.workspace.id, 0).unwrap();
    let claude = rows.iter().find(|r| r.agent_id == claude_agent.id).unwrap();
    assert_eq!(claude.cost_usd, Some(0.0123));
    assert_eq!(claude.priced_turns, 1);
    assert_eq!(claude.total_tokens, 81);

    // Also verify policy & args helpers
    assert_eq!(
        map_codex_policies(&["--sandbox".into(), "read-only".into()]),
        ("on-request", "read-only")
    );
    let stream_args = build_claude_stream_args(
        &ProviderConfig {
            id: "claude-cli".into(),
            name: "Claude".into(),
            kind: ProviderKind::ClaudeCli,
            base_url: "claude".into(),
            api_key: String::new(),
            default_model: "glm-5.4".into(),
            cli_args: "--permission-mode default".into(),
        },
        "glm-5.4",
        "",
    );
    assert!(stream_args.contains(&"stdio".to_string()));
}

#[tokio::test]
async fn language_config_defaults_to_en_and_switches_seed_rooms() {
    let global_dir = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(global_dir.path().to_path_buf()).unwrap();
    let cfg = store.load_global_config().unwrap();
    assert_eq!(cfg.language, "en");
    assert!(cfg.agent_templates.iter().any(|t| t.name == "Alice"));

    let rt_en = AppRuntime::with_config_store(store.clone()).unwrap();
    let ws_en = TempDir::new().unwrap();
    let snap_en = rt_en.open_workspace(ws_en.path()).unwrap();
    assert!(snap_en
        .rooms
        .iter()
        .any(|r| r.kind == RoomKind::Group && r.name == "General"));

    let mut zh_cfg = cfg;
    zh_cfg.language = "zh-CN".to_string();
    let carol = zh_cfg
        .agent_templates
        .iter_mut()
        .find(|template| template.id == "tpl-reviewer")
        .unwrap();
    carol.role = "自定义审查角色".to_string();
    carol.system_prompt = "自定义审查提示词".to_string();
    store.save_global_config(&zh_cfg).unwrap();

    let rt_zh = AppRuntime::with_config_store(store).unwrap();
    let ws_zh = TempDir::new().unwrap();
    let snap_zh = rt_zh.open_workspace(ws_zh.path()).unwrap();
    assert!(snap_zh
        .rooms
        .iter()
        .any(|r| r.kind == RoomKind::Group && r.name == "全员大厅"));
    let alice = snap_zh
        .agents
        .iter()
        .find(|agent| agent.name == "Alice")
        .unwrap();
    assert_eq!(alice.role, "系统架构师");
    assert!(alice.system_prompt.starts_with("你是 Alice"));
    let amelia = snap_zh
        .agents
        .iter()
        .find(|agent| agent.name == "Amelia")
        .unwrap();
    assert_eq!(amelia.role, "开发工程师 / 嵌入式");
    assert!(amelia.system_prompt.starts_with("你是 Amelia"));
    let carol = snap_zh
        .agents
        .iter()
        .find(|agent| agent.name == "Carol")
        .unwrap();
    assert_eq!(carol.role, "自定义审查角色");
    assert_eq!(carol.system_prompt, "自定义审查提示词");
    let group = snap_zh
        .rooms
        .iter()
        .find(|room| room.kind == RoomKind::Group)
        .unwrap();
    let messages = rt_zh
        .list_messages(&snap_zh.workspace.id, &group.id, 10)
        .unwrap();
    assert_eq!(messages[0].sender_name, "系统");
}

#[tokio::test]
async fn image_attachments_persist_hydrate_and_trigger_mock_reply() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let snap = rt.open_workspace(ws1.path()).unwrap();
    let alice = snap.agents.iter().find(|a| a.name == "Alice").unwrap();
    let mut rx = rt.subscribe();

    // Minimal valid 1x1 transparent PNG
    let sample_b64 =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let decoded = decode_base64(sample_b64).unwrap();
    assert_eq!(encode_base64(&decoded), sample_b64);

    let msg = rt
        .send_message_with_images(
            &snap.workspace.id,
            &alice.dm_room_id,
            "",
            vec![SendImageInput {
                name: "board-photo.png".to_string(),
                mime_type: "image/png".to_string(),
                data_base64: format!("data:image/png;base64,{sample_b64}"),
            }],
            None,
        )
        .await
        .unwrap();

    assert_eq!(msg.attachments.len(), 1);
    assert_eq!(msg.attachments[0].name, "board-photo.png");
    assert!(msg.attachments[0]
        .data_url
        .as_deref()
        .unwrap_or("")
        .starts_with("data:image/png;base64,"));
    assert!(ws1.path().join(&msg.attachments[0].rel_path).is_file());
    assert!(resolve_attachment_abs_path(ws1.path(), "../secret.png").is_none());

    let listed = rt
        .list_messages(&snap.workspace.id, &alice.dm_room_id, 20)
        .unwrap();
    let saved = listed.iter().find(|m| m.id == msg.id).unwrap();
    assert_eq!(saved.attachments.len(), 1);
    assert!(saved.attachments[0]
        .data_url
        .as_deref()
        .unwrap_or("")
        .contains(sample_b64));

    let agent_reply = timeout(Duration::from_secs(5), async {
        let mut seen_updated = false;
        loop {
            match rx.recv().await {
                Ok(RuntimeEvent::MessageUpdated { message, .. })
                    if message.sender_kind == SenderKind::Agent
                        && message.content.contains("board-photo.png") =>
                {
                    seen_updated = true;
                }
                Ok(RuntimeEvent::MessageCompleted { message, .. })
                    if message.sender_kind == SenderKind::Agent
                        && message.content.contains("board-photo.png") =>
                {
                    assert!(
                        seen_updated,
                        "MessageCompleted should follow MessageUpdated"
                    );
                    return message;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert!(agent_reply.content.contains("image/png"));

    // Verify execution trace, exact context snapshot, and room token stats were persisted
    let traces = rt
        .list_agent_traces(&snap.workspace.id, &alice.id, Some(&alice.dm_room_id), 10)
        .unwrap();
    assert_eq!(traces.len(), 1);
    assert_eq!(traces[0].message_id.as_deref(), Some(agent_reply.id.as_str()));
    assert!(!traces[0].context_messages.is_empty());
    assert!(traces[0]
        .context_messages
        .iter()
        .any(|m| m.image_names.contains(&"board-photo.png".to_string())));
    assert!(traces[0].usage.total_tokens > 0);
    assert!(traces[0].usage.is_estimated);
    assert!(rt.api_usage(&snap.workspace.id, 0).unwrap().is_empty());

    let after_snap = rt.get_workspace_snapshot(&snap.workspace.id).unwrap();
    let dm_stats = after_snap
        .room_agent_stats
        .iter()
        .find(|s| s.room_id == alice.dm_room_id && s.agent_id == alice.id)
        .expect("DM stats should be recorded");
    assert_eq!(dm_stats.turn_count, 1);
    assert!(dm_stats.total_tokens_consumed >= traces[0].usage.total_tokens);
}

#[tokio::test]
async fn remote_web_server_enforces_token_and_serves_api_and_sse() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let rt = Arc::new(rt);
    let snap = rt.open_workspace(ws1.path()).unwrap();

    let assets: airoom_core::web::AssetLookup = Arc::new(|p| {
        if p == "index.html" {
            Some((
                "text/html; charset=utf-8".to_string(),
                b"<html>airoom</html>".to_vec(),
            ))
        } else {
            None
        }
    });

    let srv = start_web_server(
        Arc::clone(&rt),
        "127.0.0.1:0",
        "secret-token-123".to_string(),
        Some(snap.workspace.id.clone()),
        assets,
    )
    .await
    .unwrap();

    let base = srv.status.urls[0].clone();
    let client = reqwest::Client::new();

    // Public HTML & health endpoint work without token
    let html = client.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(html.status().as_u16(), 200);
    assert!(html.text().await.unwrap().contains("airoom"));

    // Protected API rejects missing or wrong token
    let unauth = client
        .get(format!("{base}/api/workspaces"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    // Valid Bearer token retrieves workspaces
    let authed = client
        .get(format!("{base}/api/workspaces"))
        .bearer_auth("secret-token-123")
        .send()
        .await
        .unwrap();
    assert_eq!(authed.status().as_u16(), 200);
    let body_text = authed.text().await.unwrap();
    assert!(body_text.contains(&snap.workspace.id));

    let usage = client
        .get(format!("{base}/api/workspaces/{}/usage?since=0", snap.workspace.id))
        .bearer_auth(&srv.status.token)
        .send()
        .await
        .unwrap();
    assert_eq!(usage.status().as_u16(), 200);
    assert_eq!(usage.json::<serde_json::Value>().await.unwrap(), serde_json::json!([]));

    let usage_url = format!("{base}/api/workspaces/{}/usage/24h", snap.workspace.id);
    assert_eq!(client.get(&usage_url).send().await.unwrap().status().as_u16(), 401);
    let db = rusqlite::Connection::open(ConfigStore::workspace_db_path(&snap.workspace.path)).unwrap();
    db.execute_batch(
        "INSERT INTO api_usage VALUES
         ('old', unixepoch() - 86401, 'a', 'CLI', 'm', 0, 100, 2, 5, 102, NULL),
         ('recent', unixepoch() - 86340, 'a', 'CLI', 'm', 0, 10, 2, 5, 12, NULL),
         ('latest', unixepoch(), 'a', 'CLI', 'm', 0, 20, 4, 8, 24, 0.01),
         ('future', unixepoch() + 3600, 'a', 'CLI', 'm', 0, 50, 2, 5, 52, NULL);",
    )
    .unwrap();
    let usage = client
        .get(&usage_url)
        .bearer_auth(&srv.status.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Vec<serde_json::Value>>()
        .await
        .unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0]["turns"], 2);
    assert_eq!(usage[0]["total_tokens"], 36);
    assert_eq!(usage[0]["cached_input_tokens"], 13);
    assert_eq!(usage[0]["priced_turns"], 1);
    assert_eq!(rt.api_usage(&snap.workspace.id, 0).unwrap()[0].turns, 4);

    let models = client
        .get(format!("{base}/api/providers/mock/models"))
        .bearer_auth(&srv.status.token)
        .send()
        .await
        .unwrap();
    assert_eq!(models.status().as_u16(), 200);
    let models = models.json::<serde_json::Value>().await.unwrap();
    assert_eq!(models[0]["id"], "mock-collab-v1");

    let templates = client
        .get(format!("{base}/api/agent-templates?language=zh-CN"))
        .bearer_auth(&srv.status.token)
        .send()
        .await
        .unwrap()
        .json::<Vec<airoom_core::models::AgentTemplate>>()
        .await
        .unwrap();
    assert_eq!(templates.len(), 15);
    let mechanical = templates.iter().find(|t| t.id == "hw-mechanical").unwrap();
    assert_eq!(mechanical.role, "机械结构工程师");
    assert!(mechanical.skill_ids.iter().any(|s| s == "hardware-design"));
    assert_eq!(templates[8].role, "硬件架构师");
    assert!(templates[8..].iter().all(|t| t.id.starts_with("hw-")));
    assert_eq!(snap.agents.len(), 4);
    for (template, agent) in templates.iter().zip(&snap.agents) {
        assert_eq!(template.name, agent.name);
        assert_eq!(template.skill_ids, agent.skill_ids);
        assert_eq!(template.can_use_shell, agent.can_use_shell);
        assert_eq!(template.can_use_serial, agent.can_use_serial);
        assert!(template.system_prompt.starts_with(&format!("你是 {}，", agent.name)));
    }
    assert_eq!(templates[3].role, "质量审查 / 纪要记录");

    // Browse host directory works
    let fs_res = client
        .get(format!("{base}/api/fs/list?path={}", ws1.path().display()))
        .bearer_auth("secret-token-123")
        .send()
        .await
        .unwrap();
    assert_eq!(fs_res.status().as_u16(), 200);

    let project_res = client
        .get(format!(
            "{base}/api/workspaces/{}/project",
            snap.workspace.id
        ))
        .bearer_auth("secret-token-123")
        .send()
        .await
        .unwrap();
    assert_eq!(project_res.status().as_u16(), 200);
    assert!(project_res
        .text()
        .await
        .unwrap()
        .contains(".airoom"));

    std::fs::write(ws1.path().join("hello.rs"), "fn main() { println!(\"hi\"); }\n").unwrap();
    let file_res = client
        .get(format!(
            "{base}/api/workspaces/{}/project/file?path=hello.rs",
            snap.workspace.id
        ))
        .bearer_auth("secret-token-123")
        .send()
        .await
        .unwrap();
    assert_eq!(file_res.status().as_u16(), 200);
    let file_body = file_res.text().await.unwrap();
    assert!(file_body.contains("println!"));
    assert!(file_body.contains("\"is_binary\":false"));

    // SSE stream connects and streams connected comment + events
    let sse_resp = client
        .get(format!("{base}/api/events"))
        .bearer_auth("secret-token-123")
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status().as_u16(), 200);

    let bound_addr = srv.status.bind_addr.clone();
    srv.stop_and_wait().await;

    // Verify immediate re-bind on the same address succeeds without EADDRINUSE
    let srv2 = start_web_server(
        Arc::clone(&rt),
        &bound_addr,
        "secret-token-123".to_string(),
        Some(snap.workspace.id.clone()),
        Arc::new(|_| None),
    )
    .await
    .unwrap();
    srv2.stop_and_wait().await;
}

#[test]
fn project_file_preview_reads_text_binary_image_and_rejects_traversal() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let snap = rt.open_workspace(ws1.path()).unwrap();
    std::fs::create_dir_all(ws1.path().join("src")).unwrap();
    std::fs::write(ws1.path().join("src/lib.rs"), "pub fn add(a: i32, b: i32) -> i32 { a + b }")
        .unwrap();
    std::fs::write(ws1.path().join("firmware.bin"), [0u8, 1, 2, 3, 255]).unwrap();
    std::fs::write(ws1.path().join("logo.png"), [137u8, 80, 78, 71, 13, 10, 26, 10]).unwrap();

    let text_prev = rt.read_project_file(&snap.workspace.id, "src/lib.rs").unwrap();
    assert!(!text_prev.is_binary);
    assert!(!text_prev.truncated);
    assert_eq!(text_prev.path, "src/lib.rs");
    assert_eq!(text_prev.name, "lib.rs");
    assert!(text_prev.content.contains("pub fn add"));

    let bin_prev = rt.read_project_file(&snap.workspace.id, "firmware.bin").unwrap();
    assert!(bin_prev.is_binary);
    assert!(bin_prev.content.is_empty());

    let img_prev = rt.read_project_file(&snap.workspace.id, "logo.png").unwrap();
    assert!(!img_prev.is_binary);
    assert_eq!(img_prev.mime_type, "image/png");
    assert!(img_prev.content.starts_with("data:image/png;base64,"));

    let err = rt.read_project_file(&snap.workspace.id, "../outside.txt");
    assert!(err.is_err());

    // Import local file & uploaded file into workspace directory
    let external = tempfile::tempdir().unwrap();
    let ext_file = external.path().join("dropped.txt");
    std::fs::write(&ext_file, "hello drop").unwrap();
    let imported = rt
        .import_project_paths(
            &snap.workspace.id,
            "src",
            vec![ext_file.to_string_lossy().to_string()],
        )
        .unwrap();
    assert_eq!(imported, vec!["src/dropped.txt"]);
    assert_eq!(
        std::fs::read_to_string(ws1.path().join("src/dropped.txt")).unwrap(),
        "hello drop"
    );

    let uploaded = rt
        .save_uploaded_project_files(
            &snap.workspace.id,
            "",
            vec![airoom_core::models::UploadProjectFileInput {
                name: "uploaded.txt".to_string(),
                data_base64: "aGVsbG8gdXBsb2Fk".to_string(),
            }],
        )
        .unwrap();
    assert_eq!(uploaded, vec!["uploaded.txt"]);
    assert_eq!(
        std::fs::read_to_string(ws1.path().join("uploaded.txt")).unwrap(),
        "hello upload"
    );

    // Create, rename, and delete files & directories inside workspace
    let created_dir = rt
        .create_project_entry(&snap.workspace.id, "src", "drivers", true)
        .unwrap();
    assert!(created_dir.is_dir);
    assert_eq!(created_dir.path, "src/drivers");

    let created_file = rt
        .create_project_entry(&snap.workspace.id, "src/drivers", "uart.rs", false)
        .unwrap();
    assert!(!created_file.is_dir);
    assert_eq!(created_file.path, "src/drivers/uart.rs");

    let renamed = rt
        .rename_project_entry(&snap.workspace.id, "src/drivers/uart.rs", "spi.rs")
        .unwrap();
    assert_eq!(renamed.path, "src/drivers/spi.rs");
    assert!(!ws1.path().join("src/drivers/uart.rs").exists());
    assert!(ws1.path().join("src/drivers/spi.rs").is_file());

    // Reject invalid names & root deletion
    assert!(rt
        .create_project_entry(&snap.workspace.id, "", "../escape.txt", false)
        .is_err());
    assert!(rt.delete_project_entry(&snap.workspace.id, "").is_err());

    rt.delete_project_entry(&snap.workspace.id, "src/drivers")
        .unwrap();
    assert!(!ws1.path().join("src/drivers").exists());
}

#[tokio::test]
#[ignore = "requires AIROOM_TEST_PLUGIN_DIR with signed extensions"]
async fn workspace_terminal_runs_in_project_dir_and_streams_output() {
    let (_g, ws1, _ws2, rt) = make_runtime();
    let snap = rt.open_workspace(ws1.path()).unwrap();
    let mut rx = rt.subscribe();

    support::install(&rt,"terminal");
    let st = rt.start_terminal(&snap.workspace.id, 80, 24).unwrap();
    assert!(st.running);
    assert_eq!(st.cwd, snap.workspace.path);

    rt.write_terminal(&snap.workspace.id, "pwd && echo AIROOM_PTY_OK\n")
        .unwrap();

    let mut collected = String::new();
    let expected = ws1.path().file_name().unwrap().to_string_lossy().to_string();
    let found = timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Ok(RuntimeEvent::TerminalOutput { workspace_id, data }) if workspace_id == snap.workspace.id => collected.push_str(&data),
                Ok(RuntimeEvent::WorkspacePluginEvent { plugin_id, workspace_id, name, data, .. })
                    if plugin_id == "terminal" && workspace_id == snap.workspace.id && name == "output" =>
                    collected.push_str(data.as_str().unwrap()),
                _ => continue,
            }
            if collected.contains(&expected) && collected.contains("AIROOM_PTY_OK") {
                return true;
            }
        }
    })
    .await
    .unwrap_or(false);
    assert!(found, "expected terminal output, got: {collected}");

    let closed = rt.close_terminal(&snap.workspace.id).unwrap();
    assert!(!closed.running);
}

#[tokio::test]
async fn cancel_room_stops_active_turn_without_pausing_room() {
    let (_g, ws1, ws2, rt) = make_runtime();

    let slow_claude = ws1.path().join("slow_claude.py");
    std::fs::write(
        &slow_claude,
        r#"#!/usr/bin/env python3
import json, sys, time

req = json.loads(sys.stdin.readline())
prompt = req["message"]["content"]
if "SLOW" in prompt and "FAST" not in prompt:
    print(json.dumps({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "开始处理中..."}}}), flush=True)
    time.sleep(20)
else:
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": "CANCEL后恢复正常"}), flush=True)
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&slow_claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut cfg = rt.get_global_config().unwrap();
    cfg.providers
        .iter_mut()
        .find(|p| p.id == "claude-cli")
        .unwrap()
        .base_url = slow_claude.to_string_lossy().to_string();
    rt.save_global_config(cfg).unwrap();

    let snap = rt.open_workspace(ws1.path()).unwrap();
    let agent = rt
        .upsert_agent(
            &snap.workspace.id,
            UpsertAgentInput {
                id: None,
                group_id: None,
                name: "SlowClaude".to_string(),
                role: "Tester".to_string(),
                avatar: "🟠".to_string(),
                color: "#f97316".to_string(),
                system_prompt: "test".to_string(),
                skill_ids: Vec::new(),
                provider_id: "claude-cli".to_string(),
                model: "glm-5.4".to_string(),
                extra_cli_args: String::new(),
                reasoning_effort: String::new(),
                can_use_fs: false,
                can_use_shell: false,
                can_use_serial: false,
                require_approval_for_write: false,
            },
        )
        .unwrap();

    let mut rx = rt.subscribe();
    rt.send_message(&snap.workspace.id, &agent.dm_room_id, "请执行 SLOW 任务", None)
        .await
        .unwrap();

    let first_id = timeout(Duration::from_secs(5), async {
        let mut started = None;
        loop {
            match rx.recv().await.unwrap() {
                RuntimeEvent::AgentStatusChanged {
                    trace_id, status, ..
                } if status == "thinking" => {
                    started = Some(trace_id);
                }
                RuntimeEvent::MessageDelta { room_id, .. } if room_id == agent.dm_room_id => {
                    break started.unwrap();
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();

    let active_snap = rt.get_workspace_snapshot(&snap.workspace.id).unwrap();
    assert!(active_snap.agent_activity.iter().any(|activity| {
        activity.agent_id == agent.id
            && activity.room_id == agent.dm_room_id
            && activity.trace_id == first_id
            && activity.status == "thinking"
    }));

    let other = rt.open_workspace(ws2.path()).unwrap();
    assert!(other.agent_activity.is_empty());
    let work = rt.active_work().unwrap();
    assert_eq!(work.len(), 1);
    assert_eq!(work[&snap.workspace.id].agent_activity[0].trace_id, first_id);

    // Replace the turn without waiting for cancellation to finish.
    rt.send_message(&snap.workspace.id, &agent.dm_room_id, "SLOW again", None)
        .await
        .unwrap();
    let second_id = timeout(Duration::from_secs(5), async {
        let mut started = None;
        let mut first_finished = false;
        let mut streaming = false;
        while !first_finished || !streaming {
            match rx.recv().await.unwrap() {
                RuntimeEvent::AgentStatusChanged {
                    trace_id, status, ..
                } if status == "thinking" => {
                    assert_ne!(trace_id, first_id);
                    started = Some(trace_id);
                }
                RuntimeEvent::AgentStatusChanged {
                    trace_id, status, ..
                } if status == "idle" => {
                    assert_eq!(trace_id, first_id);
                    first_finished = true;
                }
                RuntimeEvent::MessageDelta { room_id, .. } if room_id == agent.dm_room_id => {
                    streaming = true;
                }
                RuntimeEvent::Error { message, .. } => panic!("{message}"),
                _ => {}
            }
        }
        started.unwrap()
    })
    .await
    .unwrap();
    let active = rt.get_workspace_activity(&snap.workspace.id).unwrap();
    assert_eq!(active.agent_activity.len(), 1);
    assert_eq!(active.agent_activity[0].trace_id, second_id);
    assert_eq!(active.agent_activity[0].status, "thinking");

    assert!(rt
        .cancel_room(&snap.workspace.id, &agent.dm_room_id)
        .unwrap());

    // Ensure agent returns to idle without emitting RuntimeEvent::Error
    let got_idle = timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Ok(RuntimeEvent::Error { message, .. }) => {
                    panic!("unexpected RuntimeEvent::Error on manual cancel: {message}");
                }
                Ok(RuntimeEvent::AgentStatusChanged {
                    trace_id,
                    agent_id,
                    status,
                    room_id,
                    ..
                }) if trace_id == second_id
                    && agent_id == agent.id
                    && status == "idle"
                    && room_id.as_deref() == Some(agent.dm_room_id.as_str()) =>
                {
                    return true;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert!(got_idle);

    // Room must remain unpaused so a follow-up message works immediately
    let snap_after = rt.get_workspace_snapshot(&snap.workspace.id).unwrap();
    assert!(snap_after.agent_activity.is_empty());
    assert!(rt.active_work().unwrap().is_empty());
    let dm_room = snap_after
        .rooms
        .into_iter()
        .find(|r| r.id == agent.dm_room_id)
        .unwrap();
    assert!(!dm_room.is_paused);

    rt.send_message(&snap.workspace.id, &agent.dm_room_id, "FAST", None)
        .await
        .unwrap();
    let got_reply = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(RuntimeEvent::MessageCompleted { message, .. }) = rx.recv().await {
                if message.room_id == agent.dm_room_id
                    && message.content.contains("CANCEL后恢复正常")
                {
                    return true;
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(got_reply);
}

#[tokio::test]
async fn room_worktree_isolates_directory_and_exposes_git_diff_and_web_api() {
    use airoom_core::models::{GitDiffFile, GitStatusResponse};
    use std::fs;
    use std::process::Command;

    let tmp = TempDir::new().unwrap();
    let cfg_dir = tmp.path().join("cfg");
    let ws_dir = tmp.path().join("repo");
    std::fs::create_dir_all(&ws_dir).unwrap();

    assert!(Command::new("git").arg("init").current_dir(&ws_dir).status().unwrap().success());
    assert!(Command::new("git")
        .args(["config", "user.email", "test@airoom.local"])
        .current_dir(&ws_dir)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args(["config", "user.name", "AiRoom Test"])
        .current_dir(&ws_dir)
        .status()
        .unwrap()
        .success());
    fs::write(ws_dir.join("app.rs"), "fn main() {\n    println!(\"v1\");\n}\n").unwrap();
    assert!(Command::new("git")
        .args(["add", "app.rs"])
        .current_dir(&ws_dir)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args(["commit", "-m", "init"])
        .current_dir(&ws_dir)
        .status()
        .unwrap()
        .success());

    let store = ConfigStore::with_global_dir(cfg_dir).unwrap();
    let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
    let snap = rt.open_workspace(&ws_dir).unwrap();
    let agent_id = snap.agents[0].id.clone();

    let wt_room = rt
        .create_room(
            &snap.workspace.id,
            CreateRoomInput {
                name: "Worktree Feature".to_string(),
                topic: "Isolated branch".to_string(),
                member_ids: vec![agent_id],
                routing_mode: RoutingMode::MentionsOnly,
                max_auto_turns: Some(4),
                create_worktree: true,
                worktree_branch: Some("feat/wt-test".to_string()),
            },
        )
        .unwrap();
    let wt_path = wt_room.worktree_path.clone().expect("worktree_path set");
    assert_eq!(wt_room.worktree_branch.as_deref(), Some("feat/wt-test"));
    assert!(std::path::Path::new(&wt_path).is_dir());

    // Edit file inside room worktree only
    fs::write(
        std::path::Path::new(&wt_path).join("app.rs"),
        "fn main() {\n    println!(\"v2\");\n}\n",
    )
    .unwrap();
    fs::write(std::path::Path::new(&wt_path).join("only_in_wt.txt"), "hello\n").unwrap();

    // Main workspace stays clean; worktree listing & status show changes
    let main_list = rt.list_project_directory_in_room(&snap.workspace.id, None, Some("")).unwrap();
    assert!(!main_list.entries.iter().any(|e| e.name == "only_in_wt.txt"));
    let wt_list = rt
        .list_project_directory_in_room(&snap.workspace.id, Some(&wt_room.id), Some(""))
        .unwrap();
    assert!(wt_list.entries.iter().any(|e| e.name == "only_in_wt.txt"));
    let target = rt
        .project_entry_path_in_room(&snap.workspace.id, Some(&wt_room.id), "only_in_wt.txt")
        .unwrap();
    assert_eq!(target, fs::canonicalize(&wt_path).unwrap().join("only_in_wt.txt"));

    let st = rt
        .get_git_status(&snap.workspace.id, Some(&wt_room.id))
        .unwrap();
    assert!(st.repo.is_worktree);
    assert_eq!(st.changes.len(), 2);

    // Verify HTTP web server endpoints
    let assets: airoom_core::web::AssetLookup = Arc::new(|_| None);
    let srv = airoom_core::web::start_web_server(
        Arc::clone(&rt),
        "127.0.0.1:0",
        "wt-token".to_string(),
        Some(snap.workspace.id.clone()),
        assets,
    )
    .await
    .unwrap();

    let base_url = srv.status.urls[0].clone();
    let client = reqwest::Client::new();
    let status_resp: GitStatusResponse = client
        .get(format!(
            "{base_url}/api/workspaces/{}/git/status?room_id={}",
            snap.workspace.id, wt_room.id
        ))
        .bearer_auth("wt-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(status_resp.repo.is_worktree);
    assert_eq!(status_resp.changes.len(), 2);

    let diff_resp: GitDiffFile = client
        .get(format!(
            "{base_url}/api/workspaces/{}/git/diff?room_id={}&path=app.rs",
            snap.workspace.id, wt_room.id
        ))
        .bearer_auth("wt-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(diff_resp
        .lines
        .iter()
        .any(|l| l.kind == "add" && l.content.contains("v2")));

    srv.stop_and_wait().await;

    if std::env::var_os("AIROOM_TEST_PLUGIN_DIR").is_some() {
        let board = "board.kicad_pcb";
        fs::write(ws_dir.join(board), "(kicad_pcb (version 1))").unwrap();
        fs::write(std::path::Path::new(&wt_path).join(board), "(kicad_pcb (version 2))").unwrap();
        let request = || serde_json::from_value(serde_json::json!({
            "action": "source", "path": board,
        })).unwrap();
        support::install(&rt,"hardware");
        let main = rt.hardware_query(&snap.workspace.id, None, request()).await.unwrap();
        let branch = rt.hardware_query(&snap.workspace.id, Some(&wt_room.id), request()).await.unwrap();
        assert_ne!(main["revision"], branch["revision"]);
        assert_eq!(branch["source"], "(kicad_pcb (version 2))");
    }

    // Deleting room cleans up its worktree directory
    rt.delete_room(&snap.workspace.id, &wt_room.id).unwrap();
    assert!(!std::path::Path::new(&wt_path).exists());
}

#[tokio::test]
async fn feishu_webhook_verifies_routes_group_mentions_and_deduplicates() {
    let tmp = TempDir::new().unwrap();
    let cfg_dir = tmp.path().join("cfg");
    let ws_dir = tmp.path().join("ws");
    std::fs::create_dir_all(&ws_dir).unwrap();

    let store = ConfigStore::with_global_dir(cfg_dir).unwrap();
    let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
    let snap = rt.open_workspace(&ws_dir).unwrap();
    let group_room = snap
        .rooms
        .iter()
        .find(|r| r.kind == airoom_core::models::RoomKind::Group)
        .unwrap()
        .clone();

    let mut cfg = rt.get_global_config().unwrap();
    cfg.feishu.enabled = true;
    cfg.feishu.mode = "webhook".to_string();
    cfg.feishu.verification_token = "verify-secret-123".to_string();
    cfg.feishu.default_workspace_id = Some(snap.workspace.id.clone());
    cfg.feishu.default_room_id = Some(group_room.id.clone());
    rt.save_global_config(cfg).unwrap();

    let assets: airoom_core::web::AssetLookup = Arc::new(|_| None);
    let srv = airoom_core::web::start_web_server(
        Arc::clone(&rt),
        "127.0.0.1:0",
        "web-tok".to_string(),
        Some(snap.workspace.id.clone()),
        assets,
    )
    .await
    .unwrap();
    let base_url = srv.status.urls[0].clone();
    let client = reqwest::Client::new();

    // 1. url_verification challenge succeeds with valid token and fails with wrong token
    let bad_resp = client
        .post(format!("{base_url}/api/connectors/feishu/webhook"))
        .json(&serde_json::json!({
            "type": "url_verification",
            "token": "wrong",
            "challenge": "abc"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_resp.status().as_u16(), 403);

    let challenge_resp: serde_json::Value = client
        .post(format!("{base_url}/api/connectors/feishu/webhook"))
        .json(&serde_json::json!({
            "type": "url_verification",
            "token": "verify-secret-123",
            "challenge": "challenge-xyz"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(challenge_resp["challenge"], "challenge-xyz");

    // 2. im.message.receive_v1 event routes into airoom group and strips @_user_1 mention
    let event_body = serde_json::json!({
        "schema": "2.0",
        "header": {
            "event_id": "evt-feishu-001",
            "event_type": "im.message.receive_v1",
            "token": "verify-secret-123"
        },
        "event": {
            "sender": { "sender_type": "user" },
            "message": {
                "message_id": "om_1",
                "chat_id": "oc_group_1",
                "chat_type": "group",
                "message_type": "text",
                "content": "{\"text\":\"@_user_1 @Amelia 请检查串口超时\"}",
                "mentions": [
                    { "key": "@_user_1", "id": { "open_id": "ou_bot" }, "name": "airoom" }
                ]
            }
        }
    });

    let ev_resp = client
        .post(format!("{base_url}/api/connectors/feishu/webhook"))
        .json(&event_body)
        .send()
        .await
        .unwrap();
    assert_eq!(ev_resp.status().as_u16(), 200);

    // 3. Duplicate event_id is ignored cleanly
    let dup_resp: serde_json::Value = client
        .post(format!("{base_url}/api/connectors/feishu/webhook"))
        .json(&event_body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dup_resp["dedup"], true);

    timeout(Duration::from_secs(3), async {
        loop {
            let messages = rt
                .list_messages(&snap.workspace.id, &group_room.id, 50)
                .unwrap();
            if messages.iter().any(|m| m.sender_kind == SenderKind::Agent) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let msgs = rt
        .list_messages(&snap.workspace.id, &group_room.id, 50)
        .unwrap();
    assert!(
        msgs.iter()
            .any(|m| m.sender_kind == SenderKind::User
                && m.content == "[飞书] @Amelia 请检查串口超时")
    );
    assert!(msgs.iter().any(|m| m.sender_kind == SenderKind::Agent));

    srv.stop_and_wait().await;
}

#[tokio::test]
async fn cancel_individual_agent_trace_and_clear_traces() {
    let (_g, ws1, _ws2, rt) = make_runtime();

    let slow_claude = ws1.path().join("fake_slow_claude.py");
    std::fs::write(
        &slow_claude,
        r#"#!/usr/bin/env python3
import json, sys, time

_ = json.loads(sys.stdin.readline())
print(json.dumps({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "开始长任务..."}}}), flush=True)
print(json.dumps({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "thinking_delta", "thinking": "取消前的推理"}}}), flush=True)
print(json.dumps({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "slow_tool", "name": "Bash", "input": {"command": "sleep 10"}}]}}), flush=True)
time.sleep(10)
print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": "完成"}), flush=True)
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&slow_claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut cfg = rt.get_global_config().unwrap();
    cfg.providers
        .iter_mut()
        .find(|p| p.id == "claude-cli")
        .unwrap()
        .base_url = slow_claude.to_string_lossy().to_string();
    rt.save_global_config(cfg).unwrap();

    let snap = rt.open_workspace(ws1.path()).unwrap();
    let agent = rt
        .upsert_agent(
            &snap.workspace.id,
            UpsertAgentInput {
                id: None,
                group_id: None,
                name: "SlowClaude".to_string(),
                role: "Worker".to_string(),
                avatar: "🐢".to_string(),
                color: "#6366f1".to_string(),
                system_prompt: "test".to_string(),
                skill_ids: Vec::new(),
                provider_id: "claude-cli".to_string(),
                model: "claude-sonnet".to_string(),
                extra_cli_args: String::new(),
                reasoning_effort: String::new(),
                can_use_fs: false,
                can_use_shell: false,
                can_use_serial: false,
                require_approval_for_write: true,
            },
        )
        .unwrap();

    // Also add a mock agent turn trace on a second agent? No, create a Mock trace first by temporarily using mock, or run slow turn
    rt.send_message(&snap.workspace.id, &agent.dm_room_id, "run slow", None)
        .await
        .unwrap();

    let running_trace_id = timeout(Duration::from_secs(5), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &agent.id, None, 10)
                .unwrap();
            if let Some(tr) = traces.iter().find(|t| {
                t.status == "running"
                    && t.steps.iter().any(|step| {
                        step.kind == "reasoning" && step.detail.contains("取消前的推理")
                    })
                    && t.steps
                        .iter()
                        .any(|step| step.kind == "tool_call" && step.title.contains("Bash"))
            }) {
                return tr.id.clone();
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("Expected running trace to be recorded");

    let canceled = rt
        .cancel_agent_trace(&snap.workspace.id, &running_trace_id)
        .unwrap();
    assert!(canceled);

    let canceled_trace = timeout(Duration::from_secs(3), async {
        loop {
            let traces = rt
                .list_agent_traces(&snap.workspace.id, &agent.id, None, 10)
                .unwrap();
            if let Some(tr) = traces.iter().find(|t| t.id == running_trace_id) {
                if tr.status == "canceled" && tr.steps.iter().any(|step| step.kind == "canceled") {
                    return tr.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("Expected canceled status on trace");
    assert!(canceled_trace
        .steps
        .iter()
        .any(|step| { step.kind == "reasoning" && step.detail.contains("取消前的推理") }));
    assert!(canceled_trace
        .steps
        .iter()
        .all(|step| step.status != "running"));
    assert!(canceled_trace
        .steps
        .iter()
        .any(|step| step.kind == "tool_call"
            && step.title.contains("Bash")
            && step.status == "canceled"));
    let messages = rt
        .list_messages(&snap.workspace.id, &agent.dm_room_id, 10)
        .unwrap();
    assert!(messages
        .iter()
        .flat_map(|m| &m.tool_calls)
        .any(|tool| tool.id == "slow_tool" && tool.status == "canceled"));
    assert!(canceled_trace
        .steps
        .iter()
        .any(|step| step.kind == "canceled"));

    // Start a second turn, wait for running, test HTTP endpoints for cancel and clear all
    let rt_arc = Arc::new(rt);
    let srv = start_web_server(
        Arc::clone(&rt_arc),
        "127.0.0.1:0",
        "trace-test-token".to_string(),
        Some(snap.workspace.id.clone()),
        Arc::new(|_| None),
    )
    .await
    .unwrap();
    let base_url = srv.status.urls[0].clone();
    let client = reqwest::Client::new();

    rt_arc
        .send_message(&snap.workspace.id, &agent.dm_room_id, "run slow 2", None)
        .await
        .unwrap();

    let second_trace_id = timeout(Duration::from_secs(5), async {
        loop {
            let traces = rt_arc
                .list_agent_traces(&snap.workspace.id, &agent.id, None, 10)
                .unwrap();
            if let Some(tr) = traces.iter().find(|t| t.status == "running") {
                return tr.id.clone();
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();

    let activity: airoom_core::models::WorkspaceActivity = client
        .get(format!(
            "{base_url}/api/workspaces/{}/activity",
            snap.workspace.id
        ))
        .bearer_auth(&srv.status.token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(activity.agent_activity.len(), 1);
    assert_eq!(activity.agent_activity[0].trace_id, second_trace_id);
    let work: serde_json::Value = client
        .get(format!("{base_url}/api/active_work"))
        .bearer_auth(&srv.status.token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let project = &work[&snap.workspace.id];
    assert_eq!(project["agent_activity"][0]["trace_id"], second_trace_id);
    assert_eq!(project["pending_ids"], serde_json::json!([]));
    assert!(project.get("pending_approvals").is_none());

    let cancel_resp: serde_json::Value = client
        .post(format!(
            "{base_url}/api/workspaces/{}/agents/{}/traces/{}/cancel",
            snap.workspace.id, agent.id, second_trace_id
        ))
        .header("Authorization", "Bearer trace-test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancel_resp["canceled"], true);

    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        rt_arc
            .list_agent_traces(&snap.workspace.id, &agent.id, None, 10)
            .unwrap()
            .len(),
        2
    );

    let clear_resp: serde_json::Value = client
        .delete(format!(
            "{base_url}/api/workspaces/{}/agents/{}/traces",
            snap.workspace.id, agent.id
        ))
        .header("Authorization", "Bearer trace-test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(clear_resp["deleted"].as_u64().unwrap_or(0) >= 2);
    assert!(rt_arc
        .list_agent_traces(&snap.workspace.id, &agent.id, None, 10)
        .unwrap()
        .is_empty());

    srv.stop_and_wait().await;
}

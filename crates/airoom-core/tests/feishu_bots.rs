use airoom_core::config::ConfigStore;
use airoom_core::db::WorkspaceDb;
use airoom_core::feishu::{encode_frame, PbFrame};
use airoom_core::models::{
    CreateRoomInput, FeishuConfig, GlobalConfig, RoomKind, RoutingMode, SenderKind,
};
use airoom_core::runtime::AppRuntime;
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

fn webhook(app: &str) -> FeishuConfig {
    FeishuConfig {
        app_id: app.into(),
        enabled: true,
        mode: "webhook".into(),
        verification_token: Uuid::new_v4().to_string(),
        ..Default::default()
    }
}

fn event(bot: &FeishuConfig, id: &str, text: &str) -> Value {
    json!({
        "header": {
            "app_id": bot.app_id, "token": bot.verification_token,
            "event_id": id, "event_type": "im.message.receive_v1"
        },
        "event": {"message": {
            "chat_id": "shared", "content": json!({"text": text}).to_string()
        }}
    })
}

#[test]
fn legacy_config_keeps_bindings_and_rejects_ambiguous_bots() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(tmp.path().into()).unwrap();
    let mut legacy = serde_json::to_value(GlobalConfig::default()).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("additional_feishu_bots");
    legacy
        .as_object_mut()
        .unwrap()
        .remove("feishu_bindings_revision");
    legacy["feishu"] = json!({
        "app_id":"first", "mode":"webhook", "enabled":true,
        "bindings":[{"chat_id":"existing", "workspace_id":"ws", "room_id":"room"}]
    });
    std::fs::write(tmp.path().join("config.json"), legacy.to_string()).unwrap();
    let rt = AppRuntime::with_config_store(store).unwrap();
    let mut cfg = rt.get_global_config().unwrap();
    assert!(cfg.additional_feishu_bots.is_empty());
    assert!(cfg.feishu.subscriptions.is_empty());
    assert!(
        cfg.feishu.forward_agent_replies
            && cfg.feishu.forward_approvals
            && cfg.feishu.forward_errors
    );
    assert!(!cfg.feishu.forward_user_messages && !cfg.feishu.forward_progress);
    cfg.additional_feishu_bots.push(webhook("second"));
    assert!(rt.save_global_config(cfg.clone()).is_err());
    cfg.feishu.verification_token = cfg.additional_feishu_bots[0].verification_token.clone();
    assert!(rt.save_global_config(cfg.clone()).is_err());
    cfg.feishu.verification_token = Uuid::new_v4().to_string();
    cfg.additional_feishu_bots[0].app_id = " first ".into();
    assert!(rt.save_global_config(cfg.clone()).is_err());
    assert_eq!(rt.get_feishu_statuses().len(), 1);
    cfg.additional_feishu_bots[0].app_id = "second".into();
    rt.save_global_config(cfg).unwrap();
    let saved = rt.get_global_config().unwrap();
    assert_eq!(saved.feishu.bindings[0].chat_id, "existing");
    assert!(saved.additional_feishu_bots[0].bindings.is_empty());
}

#[test]
fn stale_settings_cannot_overwrite_subscriptions_or_other_bot_changes() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(tmp.path().into()).unwrap();
    let desktop = AppRuntime::with_config_store(store.clone()).unwrap();
    let other = AppRuntime::with_config_store(store).unwrap();
    let mut cfg = desktop.get_global_config().unwrap();
    cfg.feishu = webhook("first");
    cfg.additional_feishu_bots.push(webhook("second"));
    desktop.save_global_config(cfg).unwrap();

    let mut stale = other.get_global_config().unwrap();
    let mut current = desktop.get_global_config().unwrap();
    current.additional_feishu_bots[0].subscriptions.push(
        serde_json::from_value(json!({
            "workspace_id":"ws", "room_id":"room", "chat_id":"subscriber"
        }))
        .unwrap(),
    );
    desktop.save_global_config(current).unwrap();
    stale.feishu.forward_progress = true;
    assert!(other.save_global_config(stale).is_err());

    let mut fresh = other.get_global_config().unwrap();
    assert_eq!(fresh.additional_feishu_bots[0].subscriptions.len(), 1);
    assert!(!fresh.feishu.forward_progress);
    let revision = fresh.feishu_bindings_revision;
    fresh.default_max_auto_turns += 1;
    other.save_global_config(fresh.clone()).unwrap();
    assert_eq!(
        desktop
            .get_global_config()
            .unwrap()
            .feishu_bindings_revision,
        revision
    );
    fresh.feishu.forward_progress = true;
    other.save_global_config(fresh).unwrap();
    assert!(
        desktop
            .get_global_config()
            .unwrap()
            .feishu_bindings_revision
            > revision
    );
}

#[tokio::test]
async fn webhooks_isolate_same_chat_and_event_ids_and_preserve_concurrent_binds() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
    let rt = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
    let mut cfg = rt.get_global_config().unwrap();
    cfg.feishu = webhook("a");
    cfg.additional_feishu_bots.push(webhook("b"));
    let mut rooms = Vec::new();
    for bot in cfg.feishu_bots_mut() {
        let path = tmp.path().join(&bot.app_id);
        std::fs::create_dir_all(&path).unwrap();
        let snap = rt.open_workspace(&path).unwrap();
        let room = snap
            .rooms
            .iter()
            .find(|r| r.kind == RoomKind::Group)
            .unwrap();
        bot.default_workspace_id = Some(snap.workspace.id.clone());
        rooms.push((snap.workspace.id, room.id.clone()));
    }
    rt.save_global_config(cfg).unwrap();
    let cfg = rt.get_global_config().unwrap();
    let first = &cfg.feishu;
    let second = &cfg.additional_feishu_bots[0];
    let challenge =
        json!({"type":"url_verification","token":second.verification_token,"challenge":"ok"});
    assert_eq!(
        rt.handle_feishu_webhook(challenge).await.unwrap()["challenge"],
        "ok"
    );
    let mut wrong = event(first, "same", "wrong");
    wrong["header"]["token"] = json!(second.verification_token);
    assert!(rt.handle_feishu_webhook(wrong).await.is_err());
    for (bot, (ws, room)) in cfg.feishu_bots().zip(&rooms) {
        let msg = event(bot, "same", &bot.app_id);
        rt.handle_feishu_webhook(msg.clone()).await.unwrap();
        assert_eq!(rt.handle_feishu_webhook(msg).await.unwrap()["dedup"], true);
        let messages = rt.list_messages(ws, room, 10).unwrap();
        let users: Vec<_> = messages
            .iter()
            .filter(|m| m.sender_kind == SenderKind::User)
            .collect();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].content, format!("[飞书] {}", bot.app_id));
    }
    let bind = |bot, index: usize| event(bot, "bind", &format!("/bind {}", rooms[index].1));
    let (a, b) = tokio::join!(
        rt.handle_feishu_webhook(bind(first, 1)),
        rt.handle_feishu_webhook(bind(second, 0))
    );
    a.unwrap();
    b.unwrap();
    assert!(rt.save_global_config(cfg.clone()).is_err());
    let mut saved = rt.get_global_config().unwrap();
    assert_eq!(saved.feishu.bindings[0].workspace_id, rooms[1].0);
    assert_eq!(
        saved.additional_feishu_bots[0].bindings[0].workspace_id,
        rooms[0].0
    );
    let reloaded = AppRuntime::with_config_store(store).unwrap();
    assert!(reloaded
        .get_feishu_statuses()
        .iter()
        .all(|s| s.active_bindings == 1));
    saved.feishu.enabled = false;
    rt.save_global_config(saved).unwrap();
    let mut saved = rt.get_global_config().unwrap();
    assert!(rt
        .handle_feishu_webhook(event(first, "disabled", "x"))
        .await
        .is_err());
    assert_eq!(
        rt.handle_feishu_webhook(event(second, "same", "x"))
            .await
            .unwrap()["dedup"],
        true
    );
    saved.additional_feishu_bots.clear();
    rt.save_global_config(saved).unwrap();
    assert!(rt
        .handle_feishu_webhook(event(second, "removed", "x"))
        .await
        .is_err());
}

#[tokio::test]
async fn bind_in_one_runtime_redirects_the_next_message_in_another() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
    let server = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
    let snap = server.open_workspace(tmp.path()).unwrap();
    let ws = &snap.workspace.id;
    let old = &snap.agents[0].dm_room_id;
    let new = &snap.agents[1].dm_room_id;
    for room in [old, new] {
        server.set_room_paused(ws, room, true).unwrap();
    }
    let mut cfg = server.get_global_config().unwrap();
    cfg.feishu = webhook("a");
    cfg.feishu.bindings = serde_json::from_value(json!([
        {"workspace_id":ws, "room_id":old, "chat_id":"shared"}
    ]))
    .unwrap();
    server.save_global_config(cfg.clone()).unwrap();
    let desktop = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
    let observer = AppRuntime::with_config_store(store).unwrap();
    let bot = &cfg.feishu;
    let index = snap.rooms.iter().position(|r| &r.id == new).unwrap() + 1;
    server
        .handle_feishu_webhook(event(bot, "bind", &format!("/bind 1:{index}")))
        .await
        .unwrap();
    assert_eq!(server.get_feishu_status().fixed_bindings[0].room_id, *new);
    desktop
        .handle_feishu_webhook(event(bot, "after", "after rebind"))
        .await
        .unwrap();
    let received = |room| {
        desktop
            .list_messages(ws, room, 10)
            .unwrap()
            .iter()
            .any(|m| m.content == "[飞书] after rebind")
    };
    assert!(!received(old));
    assert!(received(new));
    assert_eq!(
        observer.get_feishu_statuses()[0].fixed_bindings[0].room_id,
        *new
    );
    assert_eq!(desktop.get_feishu_status().fixed_bindings[0].room_id, *new);
}

#[tokio::test]
async fn unreadable_routes_block_dispatch_until_the_same_event_can_be_retried() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
    let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
    let snap = rt.open_workspace(tmp.path()).unwrap();
    let ws = &snap.workspace.id;
    let room = &snap.agents[0].dm_room_id;
    rt.set_room_paused(ws, room, true).unwrap();
    let mut cfg = rt.get_global_config().unwrap();
    cfg.feishu = webhook("a");
    cfg.feishu.default_workspace_id = Some(ws.clone());
    cfg.feishu.default_room_id = Some(room.clone());
    let payload = event(&cfg.feishu, "retry", "retry message");
    rt.save_global_config(cfg).unwrap();
    let path = rt.global_dir().join("config.json");
    let saved = std::fs::read(&path).unwrap();
    std::fs::write(&path, "{").unwrap();
    assert!(rt.handle_feishu_webhook(payload.clone()).await.is_err());
    assert!(rt.get_feishu_status().last_error.is_some());
    std::fs::write(&path, saved).unwrap();
    rt.handle_feishu_webhook(payload).await.unwrap();
    assert_eq!(
        rt.list_messages(ws, room, 10)
            .unwrap()
            .iter()
            .filter(|m| m.content == "[飞书] retry message")
            .count(),
        1
    );
}

#[tokio::test]
async fn approval_cards_require_the_originating_bot_and_bound_chat() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
    let rt = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
    let snap = rt.open_workspace(tmp.path()).unwrap();
    let mut cfg = rt.get_global_config().unwrap();
    cfg.feishu = webhook("a");
    cfg.additional_feishu_bots.push(webhook("b"));
    let room = &snap.rooms[0].id;
    let workspace = &snap.workspace.id;
    for bot in cfg.feishu_bots_mut() {
        bot.bindings.push(
            serde_json::from_value(json!({
                "workspace_id": workspace, "room_id": room, "chat_id": "shared"
            }))
            .unwrap(),
        );
    }
    rt.save_global_config(cfg).unwrap();
    let mut cfg = rt.get_global_config().unwrap();
    let mut readonly = cfg.feishu.bindings[0].clone();
    readonly.chat_id = "subscriber".into();
    cfg.feishu.subscriptions.push(readonly.clone());
    readonly.workspace_id = "*".into();
    readonly.room_id = "*".into();
    cfg.feishu.subscriptions.push(readonly);
    rt.save_global_config(cfg.clone()).unwrap();
    let db = WorkspaceDb::open(
        &ConfigStore::workspace_db_path(&snap.workspace.path),
        &cfg.agent_templates,
        cfg.default_max_auto_turns,
        &cfg.language,
    )
    .unwrap();
    db.insert_approval(
        &serde_json::from_value(json!({
            "id":"req","workspace_id":workspace, "room_id":room, "message_id":"msg",
            "agent_id":"agent", "agent_name":"agent", "tool_name":"test", "arguments":{},
            "description":"test", "status":"pending", "created_at":"now"
        }))
        .unwrap(),
    )
    .unwrap();
    let card = |bot: &FeishuConfig, chat: &str| {
        json!({
            "header":{"app_id":bot.app_id, "event_type":"card.action.trigger", "token":bot.verification_token},
            "event":{
                "context":{"open_chat_id":chat},
                "action":{"value":{
                    "app_id":"a","chat_id":"shared","workspace_id":workspace,"approval_id":"req","approved":false
                }}
            }
        })
    };
    assert!(rt
        .handle_feishu_webhook(card(&cfg.additional_feishu_bots[0], "shared"))
        .await
        .is_err());
    assert!(rt
        .handle_feishu_webhook(card(&cfg.feishu, "different"))
        .await
        .is_err());
    let mut forged = card(&cfg.feishu, "subscriber");
    forged["event"]["action"]["value"]["chat_id"] = json!("subscriber");
    assert!(rt.handle_feishu_webhook(forged).await.is_err());
    let other = AppRuntime::with_config_store(store).unwrap();
    let mut changed = other.get_global_config().unwrap();
    changed.feishu.bindings[0].room_id = snap.rooms[1].id.clone();
    other.save_global_config(changed).unwrap();
    assert!(rt
        .handle_feishu_webhook(card(&cfg.feishu, "shared"))
        .await
        .is_err());
    assert_eq!(db.list_pending_approvals().unwrap().len(), 1);
    let mut restored = other.get_global_config().unwrap();
    restored.feishu.bindings[0].room_id = room.clone();
    other.save_global_config(restored).unwrap();
    rt.handle_feishu_webhook(card(&cfg.feishu, "shared"))
        .await
        .unwrap();
    assert!(db.list_pending_approvals().unwrap().is_empty());
}

async fn respond(listener: &TcpListener, body: Value) -> String {
    respond_bytes(listener, "application/json", body.to_string().as_bytes()).await
}

async fn respond_bytes(listener: &TcpListener, mime: &str, body: &[u8]) -> String {
    let (socket, _) = listener.accept().await.unwrap();
    let mut stream = BufReader::new(socket);
    let mut headers = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert!(stream.read_line(&mut line).await.unwrap() > 0);
        if line.trim().is_empty() {
            break;
        }
        if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
            length = n.trim().parse().unwrap();
        }
        headers.push_str(&line);
    }
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await.unwrap();
    let reply = format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: {mime}\r\n\r\n");
    stream.get_mut().write_all(reply.as_bytes()).await.unwrap();
    stream.get_mut().write_all(body).await.unwrap();
    headers.push_str("\r\n");
    headers.push_str(&String::from_utf8(bytes).unwrap());
    headers
}

#[tokio::test]
async fn websocket_dispatch_and_replies_stay_with_the_receiving_bot() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
        let api = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let ws = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("a");
        let bot = FeishuConfig {
            enabled: true,
            app_id: "b".into(),
            app_secret: Uuid::new_v4().to_string(),
            domain: format!("http://{}", api.local_addr().unwrap()),
            ..Default::default()
        };
        cfg.additional_feishu_bots.push(bot.clone());
        rt.start_connectors();
        rt.save_global_config(cfg).unwrap();
        let token = Uuid::new_v4().to_string();
        respond(&api, json!({"code":0,"tenant_access_token":token})).await;
        respond(
            &api,
            json!({"code":0,"bot":{"open_id":"bot-b","app_name":"B"}}),
        )
        .await;
        respond(
            &api,
            json!({"code":0,"data":{"URL":format!("ws://{}",ws.local_addr().unwrap())}}),
        )
        .await;
        let (stream, _) = ws.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        let mut changed = store.load_global_config().unwrap();
        changed.additional_feishu_bots[0].bindings = serde_json::from_value(json!([
            {"workspace_id":"project", "room_id":"updated-room", "chat_id":"shared"}
        ]))
        .unwrap();
        store.save_global_config(&changed).unwrap();
        for (id, mention) in [("other", "bot-a"), ("own", "bot-b")] {
            let mut payload = event(&bot, id, "@bot /help");
            payload["event"]["message"]["chat_type"] = json!("group");
            payload["event"]["message"]["mentions"] =
                json!([{"key":"@bot","id":{"open_id":mention}}]);
            let frame = PbFrame {
                method: 1,
                payload: Some(payload.to_string().into_bytes()),
                ..Default::default()
            };
            socket
                .send(Message::Binary(encode_frame(&frame).into()))
                .await
                .unwrap();
        }
        let request = respond(&api, json!({"code":0})).await;
        assert!(request.starts_with("POST /open-apis/im/v1/messages"));
        assert!(request.contains(&format!("Bearer {token}")));
        assert!(request.contains("project / updated-room"));
        let statuses = rt.get_feishu_statuses();
        assert!(statuses[0].last_event_at.is_none());
        assert!(statuses[1].connected && statuses[1].last_event_at.is_some());
        assert!(timeout(Duration::from_millis(100), api.accept())
            .await
            .is_err());
        let mut cfg = rt.get_global_config().unwrap();
        cfg.additional_feishu_bots.clear();
        rt.save_global_config(cfg).unwrap();
        while let Some(Ok(Message::Binary(_))) = socket.next().await {}
        assert_eq!(rt.get_feishu_statuses().len(), 1);
    })
    .await
    .unwrap();
}

async fn receive_notice(listener: &TcpListener) -> (String, String) {
    let request = respond(listener, json!({"code":0})).await;
    let (_, body) = request.split_once("\r\n\r\n").unwrap();
    let payload: Value = serde_json::from_str(body).unwrap();
    (
        payload["receive_id"].as_str().unwrap().into(),
        payload["content"].as_str().unwrap().into(),
    )
}

async fn start_mock_bot(rt: &Arc<AppRuntime>, cfg: &mut GlobalConfig) -> TcpListener {
    let api = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    cfg.feishu.app_secret = Uuid::new_v4().to_string();
    cfg.feishu.domain = format!("http://{}", api.local_addr().unwrap());
    rt.save_global_config(cfg.clone()).unwrap();
    *cfg = rt.get_global_config().unwrap();
    rt.start_connectors();
    respond(
        &api,
        json!({"code":0,"tenant_access_token":Uuid::new_v4().to_string()}),
    )
    .await;
    respond(
        &api,
        json!({"code":0,"bot":{"open_id":"bot","app_name":"test"}}),
    )
    .await;
    api
}

async fn command_reply(
    rt: &Arc<AppRuntime>,
    api: &TcpListener,
    bot: &FeishuConfig,
    command: &str,
) -> String {
    let payload = event(bot, &Uuid::new_v4().to_string(), command);
    let request = rt.handle_feishu_webhook(payload);
    tokio::pin!(request);
    let mut text = String::new();
    loop {
        tokio::select! {
            result = &mut request => {
                result.unwrap();
                return text;
            }
            (chat, content) = receive_notice(api) => {
                assert_eq!(chat, "shared");
                let body: Value = serde_json::from_str(&content).unwrap();
                let part = body["text"].as_str().unwrap();
                assert!(part.chars().count() <= 4000);
                text.push_str(part);
            }
        }
    }
}

#[tokio::test]
async fn rooms_browses_projects_then_lists_and_binds_their_conversations() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("a");
        let api = start_mock_bot(&rt, &mut cfg).await;
        let bot = &cfg.feishu;
        assert!(command_reply(&rt, &api, bot, "/bind").await.contains("尚未绑定"));
        assert!(command_reply(&rt, &api, bot, "/rooms")
            .await
            .contains("暂无项目"));

        let open = |name: &str| {
            let path = tmp.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            rt.open_workspace(&path).unwrap()
        };
        let first = open("Alpha");
        let second = open("Beta 测试");
        let projects = command_reply(&rt, &api, bot, "/rooms").await;
        assert_eq!(projects, command_reply(&rt, &api, bot, "/room").await);
        assert_eq!(
            projects.lines().skip(1).collect::<Vec<_>>(),
            ["1. Alpha", "2. Beta 测试"]
        );
        let rooms = command_reply(&rt, &api, bot, "/rooms   beta 测试").await;
        assert_eq!(rooms, command_reply(&rt, &api, bot, "/rooms 2").await);
        assert_eq!(rooms, command_reply(&rt, &api, bot, "/room 2").await);
        assert_eq!(rooms, command_reply(&rt, &api, bot, "/room Beta 测试").await);
        assert_eq!(rooms.lines().count(), second.rooms.len() + 1);
        assert!(rooms.contains("[群聊]") && rooms.contains("[私聊]"));
        assert!(rooms.contains("/rooms 2:1  /bind 2:1"));
        assert!(!rooms.contains("/bind 1:"));
        assert!(command_reply(&rt, &api, bot, "/rooms unknown")
            .await
            .contains("未找到项目"));
        let current = command_reply(&rt, &api, bot, "/bind").await;
        assert!(current.contains("尚未绑定") && current.contains("1:1 · Alpha /"));
        assert_eq!(rt.get_feishu_status().active_bindings, 0);
        command_reply(&rt, &api, bot, "/bind 2:1").await;
        let current = command_reply(&rt, &api, bot, "/bind").await;
        assert!(current.contains("固定绑定") && current.contains("2:1 · Beta 测试 /"));
        assert!(current.contains(&second.rooms[0].name));
        let help = command_reply(&rt, &api, bot, "/help").await;
        assert!(help.contains(&current) && help.contains("也可用 /room"));
        assert_eq!(
            rt.get_feishu_status().fixed_bindings[0].room_id,
            second.rooms[0].id
        );

        open("other/Alpha");
        assert!(command_reply(&rt, &api, bot, "/rooms Alpha")
            .await
            .contains("多个"));
        for i in 1..=32 {
            rt.create_room(
                &first.workspace.id,
                CreateRoomInput {
                    name: format!("测试群{i}{}", "长".repeat(130)),
                    topic: String::new(),
                    member_ids: vec![],
                    routing_mode: RoutingMode::MentionsOnly,
                    max_auto_turns: None,
                    create_worktree: false,
                    worktree_branch: None,
                },
            )
            .unwrap();
        }
        let all = command_reply(&rt, &api, bot, "/rooms 1").await;
        assert!(all.contains("[群聊] 测试群32") && all.contains("[私聊]"));
        assert_eq!(all.lines().count(), first.rooms.len() + 33);
        assert_eq!(
            rt.get_feishu_status().fixed_bindings[0].room_id,
            second.rooms[0].id
        );
        command_reply(&rt, &api, bot, "/bind 1").await;
        assert_eq!(
            rt.get_feishu_status().fixed_bindings[0].room_id,
            first.rooms[0].id
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn bind_and_notifications_follow_room_renumbering_without_changing_the_target() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
        let snap = rt.open_workspace(tmp.path()).unwrap();
        let ws = &snap.workspace.id;
        let (index, dm) = snap
            .rooms
            .iter()
            .enumerate()
            .find(|(_, room)| room.kind == RoomKind::Dm)
            .unwrap();
        rt.set_room_paused(ws, &dm.id, true).unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("renumber");
        cfg.feishu.forward_user_messages = true;
        let api = start_mock_bot(&rt, &mut cfg).await;
        let bot = &cfg.feishu;
        command_reply(&rt, &api, bot, &format!("/bind 1:{}", index + 1)).await;
        rt.create_room(
            ws,
            CreateRoomInput {
                name: "新群".into(),
                topic: String::new(),
                member_ids: vec![],
                routing_mode: RoutingMode::MentionsOnly,
                max_auto_turns: None,
                create_worktree: false,
                worktree_branch: None,
            },
        )
        .unwrap();

        let number = format!("1:{}", index + 2);
        let current = command_reply(&rt, &api, bot, "/bind").await;
        assert!(current.contains(&number) && current.contains(&dm.name));
        assert_eq!(rt.get_feishu_status().fixed_bindings[0].room_id, dm.id);
        rt.send_message(ws, &dm.id, "check", None).await.unwrap();
        let (_, body) = receive_notice(&api).await;
        assert!(body.contains(&format!("[{number} · ")) && body.contains(&dm.name));
        let reply = command_reply(&rt, &api, bot, &format!("/room {number} reply")).await;
        assert!(reply.contains(&dm.name));
        assert!(rt.list_messages(ws, &dm.id, 10).unwrap().iter()
            .any(|msg| msg.content == "[飞书] reply"));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn rooms_sends_once_without_creating_or_changing_bindings() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
        let open = |name: &str| {
            let path = tmp.path().join(name);
            std::fs::create_dir(&path).unwrap();
            let snap = rt.open_workspace(&path).unwrap();
            let mut group = snap.rooms[0].clone();
            assert_eq!(group.kind, RoomKind::Group);
            group.member_ids.clear();
            rt.update_room(&snap.workspace.id, group).unwrap();
            snap
        };
        let first = open("Alpha");
        let second = open("Beta");
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("once");
        let api = start_mock_bot(&rt, &mut cfg).await;
        let bot = &cfg.feishu;
        let messages = |ws: &str, room: &str| {
            rt.list_messages(ws, room, 20)
                .unwrap()
                .into_iter()
                .filter(|m| m.sender_id.as_deref() == Some("feishu"))
                .map(|m| m.content)
                .collect::<Vec<_>>()
        };

        let ws = &second.workspace.id;
        let reply = command_reply(&rt, &api, bot, "/rooms  2:1   第一行\n第二行  继续").await;
        assert!(reply.contains("已发送到「Beta /") && reply.contains("2:1"));
        assert_eq!(messages(ws, &second.rooms[0].id), ["[飞书] 第一行\n第二行  继续"]);
        assert_eq!(rt.get_feishu_status().active_bindings, 0);

        command_reply(&rt, &api, bot, "/bind 1:1").await;
        let dm = second.rooms.iter().position(|r| r.kind == RoomKind::Dm).unwrap();
        let room = &second.rooms[dm];
        rt.set_room_paused(ws, &room.id, true).unwrap();
        let command = format!("/room 2：{}\n/resume", dm + 1);
        let reply = command_reply(&rt, &api, bot, &command).await;
        assert!(reply.contains(&room.name) && reply.contains("暂停"));
        assert_eq!(messages(ws, &room.id), ["[飞书] /resume"]);
        assert!(command_reply(&rt, &api, bot, "/bind").await.contains("1:1 · Alpha /"));
        assert_eq!(rt.get_feishu_status().fixed_bindings[0].room_id, first.rooms[0].id);
        assert!(command_reply(&rt, &api, bot, "继续原对话").await.is_empty());
        assert_eq!(
            messages(&first.workspace.id, &first.rooms[0].id),
            ["[飞书] 继续原对话"]
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn rooms_rejects_invalid_messages_without_falling_back_to_the_bound_room() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
        let snap = rt.open_workspace(tmp.path()).unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("invalid");
        let api = start_mock_bot(&rt, &mut cfg).await;
        let bot = &cfg.feishu;
        command_reply(&rt, &api, bot, "/bind 1:1").await;
        for (command, hint) in [
            ("/rooms 1:1  ", "消息内容"),
            ("/room 1:1", "消息内容"),
            ("/room 1:999 内容", "未找到对话"),
            ("/rooms 1:abc 内容", "编号格式"),
            ("/rooms 1:0 内容", "未找到对话"),
            ("/rooms 0:1 内容", "未找到对话"),
            ("/rooms 1:999 内容", "未找到对话"),
            ("/rooms 999:1 内容", "未找到对话"),
        ] {
            assert!(command_reply(&rt, &api, bot, command).await.contains(hint));
        }
        let post = attachment_event(bot, "direct", "post", json!({"content":[[
            {"tag":"text","text":"/rooms 1:2 图片"},
            {"tag":"img","image_key":"img_x"}
        ]]}));
        let (result, request) = tokio::join!(
            rt.handle_feishu_webhook(post),
            respond(&api, json!({"code":0}))
        );
        result.unwrap();
        assert!(request.contains("均未转交"));
        assert!(!tmp.path().join(".airoom/attachments/feishu").exists());
        assert!(rt.list_messages(&snap.workspace.id, &snap.rooms[0].id, 20)
            .unwrap()
            .iter()
            .all(|m| m.sender_kind != SenderKind::User));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn outbound_notices_follow_external_rebind_without_an_inbound_event() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
        let snap = rt.open_workspace(tmp.path()).unwrap();
        let ws = &snap.workspace.id;
        let old = &snap.agents[0].dm_room_id;
        let new = &snap.agents[1].dm_room_id;
        for room in [old, new] {
            rt.set_room_paused(ws, room, true).unwrap();
        }
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("a");
        cfg.feishu.forward_user_messages = true;
        cfg.feishu.bindings = serde_json::from_value(json!([
            {"workspace_id":ws, "room_id":old, "chat_id":"shared"}
        ]))
        .unwrap();
        let api = start_mock_bot(&rt, &mut cfg).await;
        cfg.feishu.bindings[0].room_id = new.clone();
        store.save_global_config(&cfg).unwrap();
        rt.send_message(ws, old, "old target", None).await.unwrap();
        rt.send_message(ws, new, "new target", None).await.unwrap();
        let (chat, body) = receive_notice(&api).await;
        assert_eq!(chat, "shared");
        assert!(body.contains("new target"));
        assert!(timeout(Duration::from_millis(150), api.accept())
            .await
            .is_err());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn default_switch_retargets_live_chats_without_echoing_or_moving_pinned_chats() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
        let snap = rt.open_workspace(tmp.path()).unwrap();
        let ws = &snap.workspace.id;
        let mut old = snap
            .rooms
            .iter()
            .find(|r| r.kind == RoomKind::Group)
            .unwrap()
            .clone();
        old.member_ids.clear();
        rt.update_room(ws, old.clone()).unwrap();
        let new = &snap.agents[0].dm_room_id;
        rt.set_room_paused(ws, new, true).unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("a");
        cfg.feishu.default_workspace_id = Some(ws.clone());
        cfg.feishu.forward_user_messages = true;
        cfg.feishu.bindings.push(
            serde_json::from_value(json!({
                "workspace_id":ws,"room_id":old.id,"chat_id":"pinned"
            }))
            .unwrap(),
        );
        let api = start_mock_bot(&rt, &mut cfg).await;
        rt.handle_feishu_webhook(event(&cfg.feishu, "first", "hello"))
            .await
            .unwrap();
        assert_eq!(rt.get_feishu_status().temporary_bindings[0].room_id, old.id);
        cfg.feishu.default_room_id = Some(new.clone());
        rt.save_global_config(cfg).unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        let status = rt.get_feishu_status();
        assert_eq!(status.active_bindings, 2);
        assert_eq!(status.temporary_bindings[0].room_id, *new);
        assert_eq!(status.fixed_bindings[0].room_id, old.id);
        let current = command_reply(&rt, &api, &cfg.feishu, "/bind").await;
        let index = snap.rooms.iter().position(|r| &r.id == new).unwrap() + 1;
        assert!(current.contains("临时绑定") && current.contains(&format!("1:{index} · ")));
        assert_eq!(rt.get_feishu_status().fixed_bindings.len(), 1);
        rt.send_message(ws, new, "new target", None).await.unwrap();
        rt.send_message(ws, &old.id, "original target", None)
            .await
            .unwrap();
        let (chat, body) = receive_notice(&api).await;
        assert_eq!(chat, "shared");
        assert!(body.contains("new target") && body.contains(&snap.workspace.name));
        let (chat, body) = receive_notice(&api).await;
        assert_eq!(chat, "pinned");
        assert!(body.contains("original target"));
        cfg.feishu.default_room_id = None;
        rt.save_global_config(cfg).unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        assert_eq!(rt.get_feishu_status().temporary_bindings[0].room_id, old.id);
        cfg.feishu.forward_user_messages = false;
        rt.save_global_config(cfg).unwrap();
        rt.send_message(ws, &old.id, "disabled", None)
            .await
            .unwrap();
        assert!(timeout(Duration::from_millis(150), api.accept())
            .await
            .is_err());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn wildcard_subscriptions_follow_new_workspaces_and_deduplicate_overlaps() {
    timeout(Duration::from_secs(10), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
        let snap = rt.open_workspace(tmp.path()).unwrap();
        let ws = &snap.workspace.id;
        let room = &snap.agents[0].dm_room_id;
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("a");
        cfg.feishu.forward_user_messages = true;
        cfg.feishu.subscriptions = serde_json::from_value(json!([
            {"chat_id":"project","workspace_id":ws,"room_id":"*"},
            {"chat_id":"shared","workspace_id":"*","room_id":"*"},
            {"chat_id":"shared","workspace_id":ws,"room_id":"*"},
            {"chat_id":"shared","workspace_id":ws,"room_id":room}
        ]))
        .unwrap();
        let api = start_mock_bot(&rt, &mut cfg).await;
        rt.set_room_paused(ws, room, true).unwrap();
        rt.send_message(ws, room, "first", None).await.unwrap();
        let mut chats = Vec::new();
        for _ in 0..2 {
            let (chat, body) = receive_notice(&api).await;
            assert!(body.contains("first"));
            chats.push(chat);
        }
        chats.sort();
        assert_eq!(chats, ["project", "shared"]);

        let next = TempDir::new().unwrap();
        let snap = rt.open_workspace(next.path()).unwrap();
        let ws = &snap.workspace.id;
        let room = &snap.agents[0].dm_room_id;
        rt.set_room_paused(ws, room, true).unwrap();
        rt.send_message(ws, room, "new workspace", None)
            .await
            .unwrap();
        let (chat, body) = receive_notice(&api).await;
        assert_eq!(chat, "shared");
        assert!(body.contains("new workspace"));
        let index = snap.rooms.iter().position(|r| &r.id == room).unwrap() + 1;
        assert!(body.contains(&format!("[2:{index} · {} /", snap.workspace.name)));
        assert!(timeout(Duration::from_millis(150), api.accept())
            .await
            .is_err());
        let saved = AppRuntime::with_config_store(store)
            .unwrap()
            .get_global_config()
            .unwrap();
        assert_eq!(saved.feishu.subscriptions, cfg.feishu.subscriptions);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn subscriptions_fan_out_once_and_keep_inbound_messages_in_the_primary_room() {
    timeout(Duration::from_secs(10), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
        let snap = rt.open_workspace(tmp.path()).unwrap();
        let ws = &snap.workspace.id;
        let mut primary = snap
            .rooms
            .iter()
            .find(|r| r.kind == RoomKind::Group)
            .unwrap()
            .clone();
        primary.member_ids.clear();
        rt.update_room(ws, primary.clone()).unwrap();
        let other = &snap.agents[0].dm_room_id;
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("a");
        cfg.feishu.forward_progress = true;
        let route = |room: &str| {
            serde_json::from_value(json!({
                "workspace_id":ws,"room_id":room,"chat_id":"shared"
            }))
            .unwrap()
        };
        cfg.feishu.bindings.push(route(&primary.id));
        cfg.feishu.subscriptions = vec![route(other), route(&primary.id)];
        let api = start_mock_bot(&rt, &mut cfg).await;
        let (status, (_, body)) = tokio::join!(
            rt.handle_feishu_webhook(event(&cfg.feishu, "status", "/status")),
            receive_notice(&api)
        );
        status.unwrap();
        assert!(body.contains("固定绑定") && body.contains("执行进度") && body.contains(other));
        rt.handle_feishu_webhook(event(&cfg.feishu, "inbound", "inbound text"))
            .await
            .unwrap();
        assert!(rt
            .list_messages(ws, &primary.id, 10)
            .unwrap()
            .iter()
            .any(|m| m.content.contains("inbound text")));
        let index = snap.rooms.iter().position(|r| &r.id == other).unwrap() + 1;
        let direct = event(&cfg.feishu, "direct", &format!("/rooms 1:{index} hello"));
        let (result, notices) = tokio::join!(rt.handle_feishu_webhook(direct), async {
            let mut notices = Vec::new();
            for _ in 0..4 {
                let (chat, body) = receive_notice(&api).await;
                assert_eq!(chat, "shared");
                assert!(body.contains(&snap.agents[0].name));
                assert!(body.contains(&format!("1:{index}")));
                notices.push(body);
            }
            notices
        });
        result.unwrap();
        for expected in ["已发送到", "开始执行", "本轮执行结束", "markdown"] {
            assert!(notices.iter().any(|n| n.contains(expected)), "missing {expected}");
        }
        cfg.feishu.forward_agent_replies = false;
        cfg.feishu.forward_user_messages = true;
        rt.save_global_config(cfg.clone()).unwrap();
        rt.send_message(ws, other, "second", None).await.unwrap();
        for expected in ["second", "开始执行", "本轮执行结束"] {
            assert!(receive_notice(&api).await.1.contains(expected));
        }
        rt.send_message(ws, &primary.id, "only once", None)
            .await
            .unwrap();
        assert!(receive_notice(&api).await.1.contains("only once"));
        assert!(timeout(Duration::from_millis(150), api.accept())
            .await
            .is_err());
        let reloaded = AppRuntime::with_config_store(store)
            .unwrap()
            .get_global_config()
            .unwrap();
        assert_eq!(reloaded.feishu.subscriptions[0].room_id, *other);
        assert!(!reloaded.feishu.forward_agent_replies);
    })
    .await
    .unwrap();
}

fn attachment_event(bot: &FeishuConfig, id: &str, kind: &str, body: Value) -> Value {
    let mut payload = event(bot, id, "");
    let message = &mut payload["event"]["message"];
    message["message_type"] = json!(kind);
    message["message_id"] = json!(format!("om_{id}"));
    message["content"] = json!(body.to_string());
    payload
}

#[tokio::test]
async fn inbound_attachments_stay_in_the_bound_project_and_survive_reload() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("files");
        let mut rooms = vec![];
        for chat in ["shared", "second"] {
            let path = tmp.path().join(chat);
            std::fs::create_dir(&path).unwrap();
            let snap = rt.open_workspace(&path).unwrap();
            let ws = snap.workspace.id;
            let mut room = snap.rooms.into_iter().find(|r| r.kind == RoomKind::Group).unwrap();
            room.member_ids.clear();
            rt.update_room(&ws, room.clone()).unwrap();
            cfg.feishu.bindings.push(serde_json::from_value(json!({
                "workspace_id":ws,"room_id":room.id,"chat_id":chat
            })).unwrap());
            rooms.push((ws, room.id, path));
        }
        let api = start_mock_bot(&rt, &mut cfg).await;
        for (id, chat) in [("first", "shared"), ("again", "shared"), ("other", "second")] {
            let mut msg = attachment_event(&cfg.feishu, id, "file", json!({
                "file_key":"file_v2-example", "file_name":"../../日志.txt"
            }));
            msg["event"]["message"]["chat_id"] = json!(chat);
            let (result, req) = tokio::join!(
                rt.handle_feishu_webhook(msg.clone()),
                respond_bytes(&api, "application/octet-stream", id.as_bytes())
            );
            result.unwrap();
            assert!(req.starts_with(&format!("GET /open-apis/im/v1/messages/om_{id}/resources/file_v2-example?type=file ")));
            assert!(req.to_lowercase().contains("authorization: bearer "));
            assert_eq!(rt.handle_feishu_webhook(msg).await.unwrap()["dedup"], true);
        }
        let png = airoom_core::media::decode_base64(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        ).unwrap();
        for (kind, body) in [
            ("image", json!({"image_key":"img_example"})),
            ("post", json!({"content":[[{"tag":"text","text":"检查显示"},{"tag":"img","image_key":"img_example"}]]})),
        ] {
            let msg = attachment_event(&cfg.feishu, kind, kind, body);
            let (result, req) = tokio::join!(
                rt.handle_feishu_webhook(msg),
                respond_bytes(&api, "application/octet-stream", &png)
            );
            result.unwrap();
            assert!(req.contains("/resources/img_example?type=image "));
        }

        let reloaded = AppRuntime::with_config_store(store).unwrap();
        for (i, (ws, room, path)) in rooms.iter().enumerate() {
            let messages = reloaded.list_messages(ws, room, 20).unwrap();
            let messages: Vec<_> = messages.iter().filter(|m| m.sender_kind == SenderKind::User).collect();
            assert_eq!(messages.len(), if i == 0 { 4 } else { 1 });
            assert_eq!(
                std::fs::read_to_string(path.join(".airoom/attachments/feishu/.gitignore")).unwrap(),
                "*\n"
            );
            for msg in &messages {
                assert_eq!(msg.attachments.len(), 1);
                assert!(!msg.content.contains("_key"));
                let att = &msg.attachments[0];
                assert!(att.rel_path.starts_with(".airoom/attachments/feishu/"));
                assert!(!att.rel_path.contains(".."));
                assert!(!rooms[1 - i].2.join(&att.rel_path).exists());
                let data = std::fs::read(path.join(&att.rel_path)).unwrap();
                if att.kind == "file" {
                    assert_eq!(att.name, "日志.txt");
                    assert!(att.data_url.is_none());
                    assert_eq!(data == b"other", i == 1);
                } else {
                    assert_eq!(data, png);
                    assert!(att.data_url.as_ref().unwrap().starts_with("data:image/png;base64,"));
                }
            }
            if i == 0 {
                assert!(messages.iter().any(|m| m.content == "[飞书] 检查显示"));
                let mut bodies: Vec<_> = messages.iter()
                    .map(|msg| &msg.attachments[0])
                    .filter(|att| att.kind == "file")
                    .map(|att| std::fs::read_to_string(path.join(&att.rel_path)).unwrap())
                    .collect();
                bodies.sort();
                assert_eq!(bodies, ["again", "first"]);
            }
        }
    }).await.unwrap();
}

#[tokio::test]
async fn attachments_require_a_target_and_roll_back_an_incomplete_post() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
        let snap = rt.open_workspace(tmp.path()).unwrap();
        let ws = &snap.workspace.id;
        let room = &snap.agents[0].dm_room_id;
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("files");
        let api = start_mock_bot(&rt, &mut cfg).await;
        let msg = attachment_event(
            &cfg.feishu,
            "unbound",
            "image",
            json!({"image_key":"img_x"}),
        );
        let (result, (_, reply)) =
            tokio::join!(rt.handle_feishu_webhook(msg), receive_notice(&api));
        result.unwrap();
        assert!(reply.contains("/rooms"));
        assert!(!tmp.path().join(".airoom/attachments/feishu").exists());

        cfg.feishu.default_workspace_id = Some(ws.clone());
        cfg.feishu.default_room_id = Some(room.clone());
        rt.save_global_config(cfg.clone()).unwrap();
        let msg = attachment_event(&cfg.feishu, "oversize", "file", json!({"file_key":"file_x","file_name":"data.bin"}));
        let (result, (_, reply)) = tokio::join!(rt.handle_feishu_webhook(msg), async {
            let (mut stream, _) = api.accept().await.unwrap();
            let mut request = [0; 1024];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 104857601\r\n\r\n").await.unwrap();
            receive_notice(&api).await
        });
        result.unwrap();
        assert!(reply.contains("100 MiB"));

        let msg = attachment_event(
            &cfg.feishu,
            "failed",
            "post",
            json!({"content":[[
                {"tag":"text","text":"检查两张图"},
                {"tag":"img","image_key":"img_x"}, {"tag":"img","image_key":"img_y"}
            ]]}),
        );
        let (result, (_, reply)) = tokio::join!(rt.handle_feishu_webhook(msg), async {
            respond_bytes(&api, "image/gif", b"GIF89a").await;
            respond(&api, json!({"code": 999, "msg": "private details"})).await;
            receive_notice(&api).await
        });
        result.unwrap();
        assert!(reply.contains("未保存附件") && !reply.contains("private details"));
        let base = tmp.path().join(".airoom/attachments/feishu");
        for entry in base
            .read_dir()
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_dir())
        {
            assert_eq!(entry.path().read_dir().unwrap().count(), 0);
        }
        assert!(rt
            .list_messages(ws, room, 10)
            .unwrap()
            .iter()
            .all(|m| m.sender_kind != SenderKind::User));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn switching_projects_during_attachment_download_discards_the_message() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store.clone()).unwrap());
        let other = AppRuntime::with_config_store(store).unwrap();
        let open = |name| {
            let path = tmp.path().join(name);
            std::fs::create_dir(&path).unwrap();
            rt.open_workspace(&path).unwrap()
        };
        let a = open("Alpha");
        let b = open("Beta");
        let mut cfg = rt.get_global_config().unwrap();
        cfg.feishu = webhook("files");
        cfg.feishu.default_workspace_id = Some(a.workspace.id.clone());
        let api = start_mock_bot(&rt, &mut cfg).await;
        let msg = attachment_event(
            &cfg.feishu,
            "move",
            "file",
            json!({"file_key":"file_x","file_name":"test.txt"}),
        );
        let (result, (_, reply)) = tokio::join!(rt.handle_feishu_webhook(msg), async {
            let (mut stream, _) = api.accept().await.unwrap();
            let mut request = [0; 1024];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            let mut updated = other.get_global_config().unwrap();
            updated.feishu.default_workspace_id = Some(b.workspace.id.clone());
            other.save_global_config(updated).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 4\r\n\r\ndata")
                .await
                .unwrap();
            receive_notice(&api).await
        });
        result.unwrap();
        assert!(reply.contains("绑定已变化"));
        for snap in [a, b] {
            for room in snap.rooms {
                assert!(rt
                    .list_messages(&snap.workspace.id, &room.id, 10)
                    .unwrap()
                    .iter()
                    .all(|m| m.sender_kind != SenderKind::User));
            }
        }
        assert!(!tmp.path().join("Beta/.airoom/attachments/feishu").exists());
        let base = tmp.path().join("Alpha/.airoom/attachments/feishu");
        for entry in base
            .read_dir()
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_dir())
        {
            assert_eq!(entry.path().read_dir().unwrap().count(), 0);
        }
    })
    .await
    .unwrap();
}

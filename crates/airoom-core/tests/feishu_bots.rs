use airoom_core::config::ConfigStore;
use airoom_core::db::WorkspaceDb;
use airoom_core::feishu::{encode_frame, PbFrame};
use airoom_core::models::{FeishuConfig, GlobalConfig, RoomKind, SenderKind};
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
    rt.save_global_config(cfg.clone()).unwrap();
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
    rt.save_global_config(saved.clone()).unwrap();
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
async fn approval_cards_require_the_originating_bot_and_bound_chat() {
    let tmp = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
    let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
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
    assert_eq!(db.list_pending_approvals().unwrap().len(), 1);
    rt.handle_feishu_webhook(card(&cfg.feishu, "shared"))
        .await
        .unwrap();
    assert!(db.list_pending_approvals().unwrap().is_empty());
}

async fn respond(listener: &TcpListener, body: Value) -> String {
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
    let reply = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}");
    stream.get_mut().write_all(reply.as_bytes()).await.unwrap();
    headers.push_str("\r\n");
    headers.push_str(&String::from_utf8(bytes).unwrap());
    headers
}

#[tokio::test]
async fn websocket_dispatch_and_replies_stay_with_the_receiving_bot() {
    timeout(Duration::from_secs(8), async {
        let tmp = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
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

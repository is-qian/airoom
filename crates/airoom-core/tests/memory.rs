use airoom_core::config::ConfigStore;
use airoom_core::db::WorkspaceDb;
use airoom_core::models::{Message, SenderKind};
use airoom_core::runtime::AppRuntime;
use tempfile::TempDir;
use tokio::time::{sleep, Duration, Instant};

fn user_message(i: usize, room: &str, content: String) -> Message {
    Message {
        id: format!("{i:08x}-seed-0000-0000-000000000000"),
        room_id: room.into(),
        sender_kind: SenderKind::User,
        sender_id: None,
        sender_name: "You".into(),
        content,
        tool_calls: vec![],
        attachments: vec![],
        reply_to_id: None,
        created_at: format!("2027-01-01T00:{:02}:{:02}Z", i / 60, i % 60),
    }
}

#[tokio::test]
async fn chat_turn_uses_budgeted_ids_and_writes_an_episode() {
    let global = TempDir::new().unwrap();
    let ws = TempDir::new().unwrap();
    let store = ConfigStore::with_global_dir(global.path().to_path_buf()).unwrap();
    let rt = AppRuntime::with_config_store(store).unwrap();
    let snap = rt.open_workspace(ws.path()).unwrap();
    let ws_id = snap.workspace.id.clone();
    let agent = snap.agents[0].clone();
    let room = agent.dm_room_id.clone();
    let root = ws.path().canonicalize().unwrap();

    // Seed an old history straight into the project database.
    let db = WorkspaceDb::open(&root.join(".airoom/chat.db"), &[], 4, "zh").unwrap();
    db.insert_message(&user_message(0, &room, format!("很长的日志{}", "x".repeat(12_000)))).unwrap();
    for i in 1..40 {
        db.insert_message(&user_message(i, &room, format!("第 {i} 条：串口重连讨论"))).unwrap();
    }
    drop(db);

    rt.send_message(&ws_id, &room, "最新的问题：重连上限是多少？", None)
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let trace = loop {
        let traces = rt.list_agent_traces(&ws_id, &agent.id, Some(&room), 1).unwrap();
        if let Some(t) = traces.into_iter().find(|t| t.status != "running") {
            break t;
        }
        assert!(Instant::now() < deadline, "agent turn did not finish");
        sleep(Duration::from_millis(50)).await;
    };

    let context: Vec<&str> = trace.context_messages.iter().map(|m| m.content.as_str()).collect();
    let system = context[0];
    assert!(system.contains("[长期记忆]") && system.contains("history_search"), "{system}");
    assert!(context.iter().any(|c| c.starts_with("[Human Supervisor · #00000001 · ")), "{context:?}");
    let latest = context.last().unwrap();
    assert!(latest.contains("最新的问题：重连上限是多少？"), "{latest}");
    let cut = context.iter().find(|c| c.contains("很长的日志")).expect("old long message");
    assert!(cut.contains("原文见 #00000000") && cut.chars().count() < 4_000, "{cut}");

    // 40 seeded + 1 new user message crossed the episode threshold.
    let mem_dir = root.join(".airoom/memory").join(&agent.id);
    let deadline = Instant::now() + Duration::from_secs(5);
    let episode = loop {
        let found = std::fs::read_dir(mem_dir.join("episodes"))
            .ok()
            .and_then(|mut d| d.next())
            .and_then(|e| e.ok())
            .map(|e| std::fs::read_to_string(e.path()).unwrap());
        if let Some(body) = found {
            break body;
        }
        assert!(Instant::now() < deadline, "episode was not written");
        sleep(Duration::from_millis(50)).await;
    };
    assert!(episode.contains("generator: airoom-rule-v1"), "{episode}");
    assert!(episode.contains("#00000027") && episode.contains("串口重连讨论"), "{episode}");
    let ignore = std::fs::read_to_string(root.join(".airoom/.gitignore")).unwrap();
    assert!(ignore.lines().any(|l| l == "memory/"));

    let listing = rt.agent_memory(&ws_id, &agent.id, "", 20).unwrap();
    assert!(listing["entries"][0]["path"].as_str().unwrap().starts_with("episodes/"));
    let path = listing["entries"][0]["path"].as_str().unwrap().to_string();
    assert!(rt.agent_memory_file(&ws_id, &agent.id, &path).unwrap().contains("airoom-rule-v1"));
    assert!(rt.agent_memory_file(&ws_id, &agent.id, "../../chat.db").is_err());
    assert!(rt.agent_memory(&ws_id, "missing-agent", "", 5).is_err());

    // The next turn sees the episode in its system prompt.
    rt.send_message(&ws_id, &room, "再确认一次", None).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let traces = rt.list_agent_traces(&ws_id, &agent.id, Some(&room), 1).unwrap();
        if let Some(t) = traces.first().filter(|t| t.id != trace.id && t.status != "running") {
            assert!(t.context_messages[0].content.contains("[本会话最近一段经历 · episodes/"));
            break;
        }
        assert!(Instant::now() < deadline, "second turn did not finish");
        sleep(Duration::from_millis(50)).await;
    }
}

mod api_agent {
    use airoom_core::config::ConfigStore;
    use airoom_core::models::{ProviderConfig, ProviderKind, UpsertAgentInput};
    use airoom_core::runtime::AppRuntime;
    use serde_json::{json, Value};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::{sleep, Duration, Instant};

    type Shared = Arc<(Mutex<Vec<Value>>, Mutex<VecDeque<Value>>)>;

    async fn fake_openai(responses: Vec<Value>) -> (String, Shared) {
        let state: Shared = Arc::new((Mutex::new(Vec::new()), Mutex::new(responses.into())));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let st = state.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let st = st.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 8192];
                    let body = loop {
                        let n = stream.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                            continue;
                        };
                        let head = String::from_utf8_lossy(&buf[..end]).to_lowercase();
                        let len = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if buf.len() >= end + 4 + len {
                            break buf[end + 4..end + 4 + len].to_vec();
                        }
                    };
                    if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                        st.0.lock().unwrap().push(v);
                    }
                    let next = st.1.lock().unwrap().pop_front().unwrap_or_else(|| reply("ACK"));
                    let sse = format!("data: {next}\n\ndata: [DONE]\n\n");
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        sse.len()
                    );
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(sse.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        (format!("http://{addr}/v1"), state)
    }

    fn reply(content: &str) -> Value {
        json!({"choices": [{"delta": {"role": "assistant", "content": content}, "finish_reason": "stop"}]})
    }

    fn call(idx: usize, id: &str, name: &str, args: Value) -> Value {
        json!({"index": idx, "id": id, "type": "function",
               "function": {"name": name, "arguments": args.to_string()}})
    }

    #[tokio::test]
    async fn api_agent_remembers_and_searches_history_with_tools() {
        let tmp = tempfile::tempdir().unwrap();
        let (base_url, state) = fake_openai(vec![
            json!({"choices": [{"delta": {"role": "assistant", "tool_calls": [
                call(0, "c1", "history_search", json!({"query": "蓝鲸-7731"})),
                call(1, "c2", "memory_remember", json!({
                    "title": "暗号", "content": "暗号是 蓝鲸-7731", "kind": "fact"
                })),
            ]}, "finish_reason": "tool_calls"}]}),
            reply("记住了"),
        ])
        .await;
        let rt = AppRuntime::with_config_store(
            ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap(),
        )
        .unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        cfg.providers.push(ProviderConfig {
            id: "fake".into(),
            name: "Fake".into(),
            kind: ProviderKind::OpenAiCompatible,
            base_url,
            api_key: "k".into(),
            default_model: "fake-model".into(),
            cli_args: String::new(),
        });
        rt.save_global_config(cfg).unwrap();
        let project = tmp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let ws = rt.open_workspace(&project).unwrap().workspace;
        let agent = rt
            .upsert_agent(
                &ws.id,
                UpsertAgentInput {
                    id: None,
                    group_id: None,
                    name: "Mem".into(),
                    role: "tester".into(),
                    avatar: "🤖".into(),
                    color: "#3b82f6".into(),
                    system_prompt: "You are Mem.".into(),
                    skill_ids: vec![],
                    provider_id: "fake".into(),
                    model: "fake-model".into(),
                    extra_cli_args: String::new(),
                    reasoning_effort: String::new(),
                    can_use_fs: true,
                    can_use_shell: false,
                    can_use_serial: false,
                    require_approval_for_write: true,
                },
            )
            .unwrap();
        rt.send_message(&ws.id, &agent.dm_room_id, "请记住暗号 蓝鲸-7731", None)
            .await
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while state.0.lock().unwrap().len() < 2 {
            assert!(Instant::now() < deadline, "second model request never came");
            sleep(Duration::from_millis(50)).await;
        }
        let reqs = state.0.lock().unwrap().clone();
        let tools: Vec<&str> = reqs[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["function"]["name"].as_str())
            .collect();
        assert!(tools.contains(&"history_search") && tools.contains(&"memory_remember"), "{tools:?}");
        let tool_outputs: Vec<&str> = reqs[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .filter_map(|m| m["content"].as_str())
            .collect();
        assert!(tool_outputs[0].contains("蓝鲸-7731") && tool_outputs[0].contains("只读数据"), "{tool_outputs:?}");
        assert!(tool_outputs[1].contains("已记住：notes/"), "{tool_outputs:?}");
        let index = std::fs::read_to_string(
            project.canonicalize().unwrap().join(".airoom/memory").join(&agent.id).join("MEMORY.md"),
        )
        .unwrap();
        assert!(index.contains("暗号"), "{index}");
    }
}

/// Live check against locally installed CLIs (model calls, not run by default):
/// `AIROOM_MCP_BRIDGE_EXE=target/debug/airoom-server cargo test -p airoom-core --test memory live_cli -- --ignored --nocapture`
mod live_cli {
    use super::user_message;
    use airoom_core::config::ConfigStore;
    use airoom_core::db::WorkspaceDb;
    use airoom_core::models::{ProviderConfig, ProviderKind, UpsertAgentInput};
    use airoom_core::runtime::AppRuntime;
    use tokio::time::{sleep, Duration, Instant};

    async fn run(kind: ProviderKind, bin: &str) {
        let tmp = tempfile::tempdir().unwrap();
        let rt = AppRuntime::with_config_store(
            ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap(),
        )
        .unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        cfg.providers.push(ProviderConfig {
            id: "live".into(),
            name: "Live".into(),
            kind,
            base_url: String::new(),
            api_key: String::new(),
            default_model: String::new(),
            cli_args: String::new(),
        });
        rt.save_global_config(cfg).unwrap();
        let project = tmp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let ws = rt.open_workspace(&project).unwrap().workspace;
        let agent = rt
            .upsert_agent(
                &ws.id,
                UpsertAgentInput {
                    id: None,
                    group_id: None,
                    name: "Mem".into(),
                    role: "tester".into(),
                    avatar: "🤖".into(),
                    color: "#3b82f6".into(),
                    system_prompt: "You are Mem.".into(),
                    skill_ids: vec![],
                    provider_id: "live".into(),
                    model: String::new(),
                    extra_cli_args: String::new(),
                    reasoning_effort: String::new(),
                    can_use_fs: true,
                    can_use_shell: false,
                    can_use_serial: false,
                    require_approval_for_write: true,
                },
            )
            .unwrap();
        let db = WorkspaceDb::open(
            &project.canonicalize().unwrap().join(".airoom/chat.db"),
            &[],
            4,
            "zh",
        )
        .unwrap();
        db.insert_message(&user_message(1, &agent.dm_room_id, "项目暗号定为 白鹭-5521".into()))
            .unwrap();
        // Push the secret out of the recent window.
        for i in 2..260 {
            db.insert_message(&user_message(i, &agent.dm_room_id, format!("闲聊 {i}"))).unwrap();
        }
        drop(db);
        rt.send_message(
            &ws.id,
            &agent.dm_room_id,
            "上下文里看不到早期消息。请用 history_search 工具搜索“暗号”，只回复暗号本身和它的消息 id。",
            None,
        )
        .await
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(240);
        loop {
            let traces = rt.list_agent_traces(&ws.id, &agent.id, None, 1).unwrap();
            let Some(t) = traces.first().filter(|t| t.status != "running") else {
                assert!(Instant::now() < deadline, "{bin} did not finish");
                sleep(Duration::from_millis(500)).await;
                continue;
            };
            println!("[{bin}] status={} steps={:?}", t.status, t.steps.iter().map(|s| format!("{}:{}", s.kind, s.title)).collect::<Vec<_>>());
            let msgs = rt.list_messages(&ws.id, &agent.dm_room_id, 5).unwrap();
            let m = msgs.iter().rev().find(|m| m.sender_id.as_deref() == Some(agent.id.as_str())).expect("reply");
            println!("[{bin}] reply: {}\n tools: {:?}", m.content, m.tool_calls.iter().map(|t| &t.name).collect::<Vec<_>>());
            assert!(m.content.contains("白鹭-5521"), "{}", m.content);
            break;
        }
    }

    #[tokio::test]
    #[ignore]
    async fn live_cli_agy() {
        run(ProviderKind::AgyCli, "agy").await;
    }

    #[tokio::test]
    #[ignore]
    async fn live_cli_claude() {
        run(ProviderKind::ClaudeCli, "claude").await;
    }

    #[tokio::test]
    #[ignore]
    async fn live_cli_codex() {
        run(ProviderKind::CodexCli, "codex").await;
    }

    async fn run_session_reuse(kind: ProviderKind, bin: &str) {
        let tmp = tempfile::tempdir().unwrap();
        let rt = AppRuntime::with_config_store(
            ConfigStore::with_global_dir(tmp.path().join("cfg")).unwrap(),
        )
        .unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        cfg.providers.push(ProviderConfig {
            id: "live".into(),
            name: "Live".into(),
            kind,
            base_url: String::new(),
            api_key: String::new(),
            default_model: String::new(),
            cli_args: String::new(),
        });
        rt.save_global_config(cfg).unwrap();
        let project = tmp.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let ws = rt.open_workspace(&project).unwrap().workspace;
        let agent = rt
            .upsert_agent(
                &ws.id,
                UpsertAgentInput {
                    id: None,
                    group_id: None,
                    name: "Sess".into(),
                    role: "tester".into(),
                    avatar: "🤖".into(),
                    color: "#3b82f6".into(),
                    system_prompt: "You are Sess.".into(),
                    skill_ids: vec![],
                    provider_id: "live".into(),
                    model: String::new(),
                    extra_cli_args: String::new(),
                    reasoning_effort: String::new(),
                    can_use_fs: true,
                    can_use_shell: false,
                    can_use_serial: false,
                    require_approval_for_write: true,
                },
            )
            .unwrap();
        let root = project.canonicalize().unwrap();
        // Seed an older message pushed out of the initial window to also test tools on resumed turns.
        {
            let db = WorkspaceDb::open(&root.join(".airoom/chat.db"), &[], 4, "zh").unwrap();
            db.insert_message(&user_message(1, &agent.dm_room_id, "远古档案编号：青铜-3190".into()))
                .unwrap();
            for i in 2..220 {
                db.insert_message(&user_message(i, &agent.dm_room_id, format!("记录 {i}"))).unwrap();
            }
        }

        let wait_trace = |prev_id: Option<String>| {
            let rt = &rt;
            let ws_id = ws.id.clone();
            let agent_id = agent.id.clone();
            async move {
                let deadline = Instant::now() + Duration::from_secs(240);
                loop {
                    let traces = rt.list_agent_traces(&ws_id, &agent_id, None, 1).unwrap();
                    if let Some(t) = traces
                        .into_iter()
                        .next()
                        .filter(|t| t.status != "running" && Some(&t.id) != prev_id.as_ref())
                    {
                        return t;
                    }
                    assert!(Instant::now() < deadline, "{bin} turn timed out");
                    sleep(Duration::from_millis(500)).await;
                }
            }
        };

        // Turn 1: fresh session with a temporary phrase not persisted to notes.
        rt.send_message(
            &ws.id,
            &agent.dm_room_id,
            "记住一个临时暗号：琥珀-8842。不要调用任何工具，也不要写任何文件，只回复 OK。",
            None,
        )
        .await
        .unwrap();
        let t1 = wait_trace(None).await;
        assert_eq!(t1.status, "completed", "[{bin}] t1 failed: {:?}", t1.steps);
        let db = WorkspaceDb::open(&root.join(".airoom/chat.db"), &[], 4, "zh").unwrap();
        let s1 = db
            .agent_session(&agent.id, &agent.dm_room_id)
            .unwrap()
            .expect("session saved after turn 1");
        assert_eq!(s1.turns, 1);
        println!("[{bin}] t1 session={} ctx={}/{}", s1.session_id, s1.context_tokens, s1.context_window);

        // Turn 2: resumed session with ONLY the 1-message delta.
        rt.send_message(
            &ws.id,
            &agent.dm_room_id,
            "刚才上一句我让你记住的临时暗号是什么？不要调用工具，直接回复暗号。",
            None,
        )
        .await
        .unwrap();
        let t2 = wait_trace(Some(t1.id.clone())).await;
        assert_eq!(t2.status, "completed", "[{bin}] t2 failed: {:?}", t2.steps);
        assert_eq!(
            t2.context_messages.len(),
            1,
            "[{bin}] expected 1 delta message on resume, got {:?}",
            t2.context_messages
        );
        let s2 = db.agent_session(&agent.id, &agent.dm_room_id).unwrap().unwrap();
        assert_eq!(s2.session_id, s1.session_id);
        assert_eq!(s2.turns, 2);
        let msgs = rt.list_messages(&ws.id, &agent.dm_room_id, 4).unwrap();
        let r2 = msgs.iter().rev().find(|m| m.sender_id.as_deref() == Some(agent.id.as_str())).unwrap();
        println!("[{bin}] t2 reply={} ctx={}/{}", r2.content.trim(), s2.context_tokens, s2.context_window);
        assert!(r2.content.contains("琥珀-8842"), "[{bin}] forgot turn 1 on resume: {}", r2.content);

        // Turn 3: resumed session still has history_search tool wired (MCP / dynamicTools).
        rt.send_message(
            &ws.id,
            &agent.dm_room_id,
            "请调用 history_search 搜索“远古档案编号”，只回复找到的编号。",
            None,
        )
        .await
        .unwrap();
        let t3 = wait_trace(Some(t2.id.clone())).await;
        assert_eq!(t3.status, "completed", "[{bin}] t3 failed: {:?}", t3.steps);
        let s3 = db.agent_session(&agent.id, &agent.dm_room_id).unwrap().unwrap();
        assert_eq!(s3.session_id, s1.session_id);
        assert_eq!(s3.turns, 3);
        let msgs = rt.list_messages(&ws.id, &agent.dm_room_id, 4).unwrap();
        let r3 = msgs.iter().rev().find(|m| m.sender_id.as_deref() == Some(agent.id.as_str())).unwrap();
        println!("[{bin}] t3 reply={} tools={:?}", r3.content.trim(), r3.tool_calls.iter().map(|t| &t.name).collect::<Vec<_>>());
        assert!(r3.content.contains("青铜-3190"), "[{bin}] tool failed on resumed turn: {}", r3.content);
    }

    #[tokio::test]
    #[ignore]
    async fn live_cli_session_reuse_agy() {
        run_session_reuse(ProviderKind::AgyCli, "agy").await;
    }

    #[tokio::test]
    #[ignore]
    async fn live_cli_session_reuse_claude() {
        run_session_reuse(ProviderKind::ClaudeCli, "claude").await;
    }

    #[tokio::test]
    #[ignore]
    async fn live_cli_session_reuse_codex() {
        run_session_reuse(ProviderKind::CodexCli, "codex").await;
    }
}

#[cfg(unix)]
mod cli_sessions {
    use airoom_core::config::ConfigStore;
    use airoom_core::db::WorkspaceDb;
    use airoom_core::models::{
        Agent, ProviderConfig, ProviderKind, UpsertAgentInput,
    };
    use airoom_core::runtime::AppRuntime;
    use serde_json::Value;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use tokio::time::{sleep, Duration, Instant};

    fn write_stub(dir: &Path, name: &str, script: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn read_jsonl(path: &Path) -> Vec<Value> {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn setup_agent(
        tmp: &Path,
        kind: ProviderKind,
        stub_bin: &Path,
    ) -> (AppRuntime, String, PathBuf, Agent) {
        let rt = AppRuntime::with_config_store(
            ConfigStore::with_global_dir(tmp.join("cfg")).unwrap(),
        )
        .unwrap();
        let mut cfg = rt.get_global_config().unwrap();
        cfg.providers.push(ProviderConfig {
            id: "stub".into(),
            name: "Stub".into(),
            kind,
            base_url: stub_bin.to_string_lossy().into_owned(),
            api_key: String::new(),
            default_model: "stub-model".into(),
            cli_args: String::new(),
        });
        rt.save_global_config(cfg).unwrap();
        let project = tmp.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let ws = rt.open_workspace(&project).unwrap().workspace;
        let agent = rt
            .upsert_agent(
                &ws.id,
                UpsertAgentInput {
                    id: None,
                    group_id: None,
                    name: "Bot".into(),
                    role: "dev".into(),
                    avatar: "🤖".into(),
                    color: "#3b82f6".into(),
                    system_prompt: "You are Bot.".into(),
                    skill_ids: vec![],
                    provider_id: "stub".into(),
                    model: "stub-model".into(),
                    extra_cli_args: String::new(),
                    reasoning_effort: String::new(),
                    can_use_fs: true,
                    can_use_shell: false,
                    can_use_serial: false,
                    require_approval_for_write: true,
                },
            )
            .unwrap();
        (rt, ws.id, project.canonicalize().unwrap(), agent)
    }

    async fn wait_next_trace(
        rt: &AppRuntime,
        ws_id: &str,
        agent_id: &str,
        room_id: &str,
        prev_id: Option<&str>,
    ) -> airoom_core::models::AgentTurnTrace {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let traces = rt
                .list_agent_traces(ws_id, agent_id, Some(room_id), 1)
                .unwrap();
            if let Some(t) = traces
                .into_iter()
                .next()
                .filter(|t| t.status != "running" && prev_id != Some(t.id.as_str()))
            {
                return t;
            }
            assert!(Instant::now() < deadline, "stub CLI turn timed out");
            sleep(Duration::from_millis(30)).await;
        }
    }

    #[tokio::test]
    async fn claude_resumes_with_delta_and_falls_back_on_missing_session() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("claude.jsonl");
        let fail_flag = tmp.path().join("fail_resume");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, os, sys
argv = sys.argv[1:]
line = sys.stdin.readline()
req = json.loads(line) if line.strip() else {{}}
prompt = req.get("message", {{}}).get("content", "")
resume = None
if "--resume" in argv:
    resume = argv[argv.index("--resume") + 1]
with open({log:?}, "a") as f:
    f.write(json.dumps({{"argv": argv, "resume": resume, "prompt": prompt}}) + "\n")
if resume == "claude-s1" and os.path.exists({fail_flag:?}):
    print(json.dumps({{
        "type": "result", "is_error": True, "num_turns": 0, "session_id": resume,
        "startup_failure_reason": "resume_target_not_found",
        "errors": ["No conversation found with session ID: " + resume]
    }}), flush=True)
    sys.exit(1)
sid = resume if resume else ("claude-s2" if os.path.exists({fail_flag:?}) else "claude-s1")
call_ctx = 20000 if resume else 15000
print(json.dumps({{"type": "system", "subtype": "init", "session_id": sid}}), flush=True)
print(json.dumps({{
    "type": "assistant", "session_id": sid,
    "message": {{
        "content": [{{"type": "text", "text": "reply-" + sid}}],
        "usage": {{"input_tokens": call_ctx, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}}
    }}
}}), flush=True)
print(json.dumps({{
    "type": "result", "is_error": False, "session_id": sid, "result": "reply-" + sid,
    "usage": {{"input_tokens": 45000, "output_tokens": 50, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}},
    "modelUsage": {{"stub-model": {{"contextWindow": 100000}}}}
}}), flush=True)
"#
        );
        let bin = write_stub(tmp.path(), "fake-claude", &script);
        let (rt, ws_id, root, agent) = setup_agent(tmp.path(), ProviderKind::ClaudeCli, &bin);
        let db = WorkspaceDb::open(&root.join(".airoom/chat.db"), &[], 4, "zh").unwrap();

        // Turn 1: fresh session.
        rt.send_message(&ws_id, &agent.dm_room_id, "第一条", None).await.unwrap();
        let t1 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, None).await;
        assert_eq!(t1.status, "completed");
        let s1 = db.agent_session(&agent.id, &agent.dm_room_id).unwrap().unwrap();
        assert_eq!(s1.session_id, "claude-s1");
        assert_eq!(s1.turns, 1);
        // Must store per-call assistant context (15000), not multi-call result sum (45000).
        assert_eq!(s1.context_tokens, 15_000);
        assert_eq!(s1.context_window, 100_000);

        // Turn 2: resumed with delta only.
        rt.send_message(&ws_id, &agent.dm_room_id, "第二条", None).await.unwrap();
        let t2 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, Some(&t1.id)).await;
        assert_eq!(t2.status, "completed");
        assert_eq!(t2.context_messages.len(), 1);
        let calls = read_jsonl(&log);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1]["resume"], "claude-s1");
        let p2 = calls[1]["prompt"].as_str().unwrap();
        assert!(p2.contains("第二条") && !p2.contains("[系统角色与上下文]") && !p2.contains("第一条") && !p2.contains("reply-claude-s1"), "{p2}");
        let s2 = db.agent_session(&agent.id, &agent.dm_room_id).unwrap().unwrap();
        assert_eq!(s2.turns, 2);
        assert_eq!(s2.context_tokens, 20_000);

        // Turn 3: missing session triggers automatic episode flush + fresh retry.
        std::fs::write(&fail_flag, "1").unwrap();
        rt.send_message(&ws_id, &agent.dm_room_id, "第三条", None).await.unwrap();
        let t3 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, Some(&t2.id)).await;
        assert_eq!(t3.status, "completed", "{:?}", t3.steps);
        let calls = read_jsonl(&log);
        assert_eq!(calls.len(), 4, "expected failed resume + fresh retry");
        assert_eq!(calls[2]["resume"], "claude-s1");
        assert!(calls[3]["resume"].is_null());
        let p3_retry = calls[3]["prompt"].as_str().unwrap();
        assert!(p3_retry.contains("[系统角色与上下文]") && p3_retry.contains("[本会话最近一段经历 · episodes/"), "{p3_retry}");
        let s3 = db.agent_session(&agent.id, &agent.dm_room_id).unwrap().unwrap();
        assert_eq!(s3.session_id, "claude-s2");
        assert_eq!(s3.turns, 1);
    }

    #[tokio::test]
    async fn codex_resumes_persisted_thread_without_usage_double_count_and_falls_back() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("codex.jsonl");
        let fail_flag = tmp.path().join("fail_codex");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, os, sys
def send(obj):
    print(json.dumps(obj), flush=True)
thread_id = None
resumed = False
for raw in sys.stdin:
    if not raw.strip(): continue
    msg = json.loads(raw)
    m = msg.get("method")
    mid = msg.get("id")
    params = msg.get("params", {{}})
    if m == "initialize":
        send({{"jsonrpc":"2.0","id":mid,"result":{{"userAgent":"stub"}}}})
    elif m == "thread/start":
        thread_id = "thr-2" if os.path.exists({fail_flag:?}) else "thr-1"
        with open({log:?}, "a") as f:
            f.write(json.dumps({{"method": m, "params": params}}) + "\n")
        send({{"jsonrpc":"2.0","id":mid,"result":{{"thread":{{"id":thread_id}}}}}})
    elif m == "thread/resume":
        resumed = True
        with open({log:?}, "a") as f:
            f.write(json.dumps({{"method": m, "params": params}}) + "\n")
        if os.path.exists({fail_flag:?}):
            send({{"jsonrpc":"2.0","id":mid,"error":{{"code":-32600,"message":"no rollout found for thread id " + params.get("threadId","")}}}})
            continue
        thread_id = params["threadId"]
        send({{"jsonrpc":"2.0","id":mid,"result":{{"thread":{{"id":thread_id}}}}}})
        # Mimic Codex emitting previous turn's cumulative usage right after resume.
        send({{"jsonrpc":"2.0","method":"thread/tokenUsage/updated","params":{{
            "threadId": thread_id, "turnId": "turn-prev",
            "tokenUsage": {{
                "total": {{"inputTokens": 12000, "outputTokens": 100, "cachedInputTokens": 8000}},
                "last": {{"inputTokens": 12000, "outputTokens": 100, "cachedInputTokens": 8000}},
                "modelContextWindow": 100000
            }}
        }}}})
    elif m == "turn/start":
        with open({log:?}, "a") as f:
            f.write(json.dumps({{"method": m, "input": params.get("input", [])}}) + "\n")
        turn_id = "turn-2" if resumed else "turn-1"
        send({{"jsonrpc":"2.0","id":mid,"result":{{"turn":{{"id":turn_id}}}}}})
        send({{"jsonrpc":"2.0","method":"item/agentMessage/delta","params":{{"delta":"codex-" + thread_id}}}})
        if resumed:
            tu = {{
                "total": {{"inputTokens": 27000, "outputTokens": 250, "cachedInputTokens": 20000}},
                "last": {{"inputTokens": 15000, "outputTokens": 150, "cachedInputTokens": 12000}},
                "modelContextWindow": 100000
            }}
        else:
            tu = {{
                "total": {{"inputTokens": 12000, "outputTokens": 100, "cachedInputTokens": 8000}},
                "last": {{"inputTokens": 12000, "outputTokens": 100, "cachedInputTokens": 8000}},
                "modelContextWindow": 100000
            }}
        send({{"jsonrpc":"2.0","method":"thread/tokenUsage/updated","params":{{"threadId":thread_id,"turnId":turn_id,"tokenUsage":tu}}}})
        send({{"jsonrpc":"2.0","method":"turn/completed","params":{{"turn":{{"id":turn_id,"status":"completed"}}}}}})
        break
"#
        );
        let bin = write_stub(tmp.path(), "fake-codex", &script);
        let (rt, ws_id, root, agent) = setup_agent(tmp.path(), ProviderKind::CodexCli, &bin);
        let db = WorkspaceDb::open(&root.join(".airoom/chat.db"), &[], 4, "zh").unwrap();

        rt.send_message(&ws_id, &agent.dm_room_id, "codex first", None).await.unwrap();
        let t1 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, None).await;
        assert_eq!(t1.status, "completed");
        let calls = read_jsonl(&log);
        assert_eq!(calls[0]["method"], "thread/start");
        assert_eq!(calls[0]["params"]["ephemeral"], false);

        rt.send_message(&ws_id, &agent.dm_room_id, "codex second", None).await.unwrap();
        let t2 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, Some(&t1.id)).await;
        assert_eq!(t2.status, "completed");
        // Delta usage subtracted baseline (27000 - 12000 = 15000, 250 - 100 = 150, 20000 - 8000 = 12000).
        assert_eq!(t2.usage.input_tokens, 15_000);
        assert_eq!(t2.usage.output_tokens, 150);
        assert_eq!(t2.usage.cached_input_tokens, 12_000);
        assert_eq!(t2.usage.last_context_tokens, Some(15_000));
        let calls = read_jsonl(&log);
        assert_eq!(calls[2]["method"], "thread/resume");
        assert_eq!(calls[2]["params"]["threadId"], "thr-1");
        assert_eq!(calls[2]["params"]["excludeTurns"], true);
        let p2 = calls[3]["input"][0]["text"].as_str().unwrap();
        assert!(p2.contains("codex second") && !p2.contains("codex first"), "{p2}");

        // Fallback when rollout is missing.
        std::fs::write(&fail_flag, "1").unwrap();
        rt.send_message(&ws_id, &agent.dm_room_id, "codex third", None).await.unwrap();
        let t3 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, Some(&t2.id)).await;
        assert_eq!(t3.status, "completed");
        let s3 = db.agent_session(&agent.id, &agent.dm_room_id).unwrap().unwrap();
        assert_eq!(s3.session_id, "thr-2");
        assert_eq!(s3.turns, 1);
    }

    #[tokio::test]
    async fn agy_resumes_skips_replayed_updates_and_rotates_on_80pct_idle_and_config() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("agy.jsonl");
        let counter = tmp.path().join("agy_count");
        let script = format!(
            r#"#!/usr/bin/env python3
import json, os, sys
def send(obj):
    print(json.dumps(obj), flush=True)
n = int(open({counter:?}).read()) + 1 if os.path.exists({counter:?}) else 1
open({counter:?}, "w").write(str(n))
sid = None
loaded = False
for raw in sys.stdin:
    if not raw.strip(): continue
    msg = json.loads(raw)
    m = msg.get("method")
    mid = msg.get("id")
    params = msg.get("params", {{}})
    if m == "initialize":
        send({{"jsonrpc":"2.0","id":mid,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":True}}}}}})
    elif m == "session/new":
        sid = f"agy-{{n}}"
        with open({log:?}, "a") as f:
            f.write(json.dumps({{"method": m, "sid": sid}}) + "\n")
        send({{"jsonrpc":"2.0","id":mid,"result":{{"sessionId": sid}}}})
    elif m == "session/load":
        loaded = True
        sid = params["sessionId"]
        with open({log:?}, "a") as f:
            f.write(json.dumps({{"method": m, "sid": sid}}) + "\n")
        # Replay an old assistant chunk before returning the load response.
        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"OLD-REPLAYED-TEXT"}}}}}}}})
        send({{"jsonrpc":"2.0","id":mid,"result":{{"sessionId": sid}}}})
    elif m in ("session/set_model", "session/set_config_option"):
        send({{"jsonrpc":"2.0","id":mid,"result":{{}}}})
    elif m == "session/prompt":
        text = params["prompt"][0]["text"]
        with open({log:?}, "a") as f:
            f.write(json.dumps({{"method": m, "sid": sid, "loaded": loaded, "text": text}}) + "\n")
        used = 82000 if loaded else 12000
        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":f"TURN{{n}}-OK"}}}}}}}})
        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":sid,"update":{{"sessionUpdate":"usage_update","used":used,"size":100000,"_meta":{{"antigravity":{{"turnUsage":{{"inputTokens":2000,"cachedReadTokens":10000,"outputTokens":50}}}}}}}}}}}})
        send({{"jsonrpc":"2.0","id":mid,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":2000,"cachedReadTokens":10000,"outputTokens":50}}}}}})
        break
"#
        );
        let bin = write_stub(tmp.path(), "fake-agy", &script);
        let (rt, ws_id, root, agent) = setup_agent(tmp.path(), ProviderKind::AgyCli, &bin);
        let db = WorkspaceDb::open(&root.join(".airoom/chat.db"), &[], 4, "zh").unwrap();

        // Turn 1: fresh session -> used 12000 / 100000.
        rt.send_message(&ws_id, &agent.dm_room_id, "agy first", None).await.unwrap();
        let t1 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, None).await;
        assert_eq!(t1.status, "completed");
        assert_eq!(t1.usage.input_tokens, 12_000);
        assert_eq!(t1.usage.cached_input_tokens, 10_000);
        assert_eq!(t1.usage.last_context_tokens, Some(12_000));
        assert_eq!(t1.usage.context_window, 100_000);

        // Turn 2: session/load replays old chunk (must be ignored), ends at 82% (>= 80%).
        rt.send_message(&ws_id, &agent.dm_room_id, "agy second", None).await.unwrap();
        let t2 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, Some(&t1.id)).await;
        assert_eq!(t2.status, "completed");
        let msgs = rt.list_messages(&ws_id, &agent.dm_room_id, 4).unwrap();
        let r2 = msgs.iter().rev().find(|m| m.sender_id.as_deref() == Some(agent.id.as_str())).unwrap();
        assert_eq!(r2.content, "TURN2-OK");
        let s2 = db.agent_session(&agent.id, &agent.dm_room_id).unwrap().unwrap();
        assert_eq!(s2.context_tokens, 82_000);

        // Turn 3: auto-rotates at >= 80%, flushes segment episode, injects it into fresh prompt.
        rt.send_message(&ws_id, &agent.dm_room_id, "agy third", None).await.unwrap();
        let t3 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, Some(&t2.id)).await;
        assert_eq!(t3.status, "completed");
        assert!(t3.steps.iter().any(|s| s.kind == "session" && s.detail.contains("82% >= 80%")), "{:?}", t3.steps);
        let calls = read_jsonl(&log);
        let t3_load = &calls[4];
        let t3_prompt = &calls[5];
        assert_eq!(t3_load["method"], "session/new");
        assert!(t3_prompt["text"].as_str().unwrap().contains("[本会话最近一段经历 · episodes/"));

        // Turn 4: backdate last_used_at by 7h -> rotates on >= 6h idle.
        let mut s3 = db.agent_session(&agent.id, &agent.dm_room_id).unwrap().unwrap();
        s3.last_used_at = (chrono::Utc::now() - chrono::Duration::hours(7)).to_rfc3339();
        db.save_agent_session(&s3).unwrap();
        rt.send_message(&ws_id, &agent.dm_room_id, "agy fourth", None).await.unwrap();
        let t4 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, Some(&t3.id)).await;
        assert!(t4.steps.iter().any(|s| s.kind == "session" && s.detail.contains("idle 7h")), "{:?}", t4.steps);

        // Turn 5: edit agent system prompt -> rotates on config fingerprint change.
        rt.upsert_agent(
            &ws_id,
            UpsertAgentInput {
                id: Some(agent.id.clone()),
                group_id: agent.group_id.clone(),
                name: agent.name.clone(),
                role: agent.role.clone(),
                avatar: agent.avatar.clone(),
                color: agent.color.clone(),
                system_prompt: "You are Bot v2.".into(),
                skill_ids: vec![],
                provider_id: "stub".into(),
                model: "stub-model".into(),
                extra_cli_args: String::new(),
                reasoning_effort: String::new(),
                can_use_fs: true,
                can_use_shell: false,
                can_use_serial: false,
                require_approval_for_write: true,
            },
        )
        .unwrap();
        rt.send_message(&ws_id, &agent.dm_room_id, "agy fifth", None).await.unwrap();
        let t5 = wait_next_trace(&rt, &ws_id, &agent.id, &agent.dm_room_id, Some(&t4.id)).await;
        assert!(t5.steps.iter().any(|s| s.kind == "session" && s.detail.contains("configuration changed")), "{:?}", t5.steps);

        // Deleting agent removes its session row.
        assert!(db.agent_session(&agent.id, &agent.dm_room_id).unwrap().is_some());
        rt.delete_agent(&ws_id, &agent.id).unwrap();
        assert!(db.agent_session(&agent.id, &agent.dm_room_id).unwrap().is_none());
    }
}

mod memory_panel_api {
    use airoom_core::api::{dispatch, ApiContext, ApiRequest, Origin};
    use airoom_core::config::ConfigStore;
    use airoom_core::db::sessions::AgentSession;
    use airoom_core::db::WorkspaceDb;
    use airoom_core::memory::{MemoryService, MemoryStore};
    use airoom_core::models::{GlobalConfig, Message, SenderKind};
    use airoom_core::runtime::AppRuntime;
    use chrono::Utc;
    use serde_json::{json, Value};
    use std::sync::Arc;

    async fn call(
        rt: &Arc<AppRuntime>,
        method: &str,
        target: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let ctx = ApiContext {
            runtime: Arc::clone(rt),
            startup_workspace_id: None,
            remote_access: None,
            origin: Origin::Local,
        };
        let raw = body.map(|v| v.to_string()).unwrap_or_default();
        let res = dispatch(&ctx, ApiRequest::from_target(method, target, raw.as_bytes())).await;
        (res.status, res.body)
    }

    #[tokio::test]
    async fn memory_http_crud_consolidation_and_session_reset_work_end_to_end() {
        let global = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let store_cfg = ConfigStore::with_global_dir(global.path().to_path_buf()).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store_cfg).unwrap());
        let snap = rt.open_workspace(project.path()).unwrap();
        let agent = &snap.agents[0];
        let base = format!(
            "/api/workspaces/{}/agents/{}/memory",
            snap.workspace.id, agent.id
        );

        // 1. Create a note via POST /notes and verify GET /memory & GET /memory/file.
        let (st, created) = call(
            &rt,
            "POST",
            &format!("{base}/notes"),
            Some(json!({
                "title": "串口重连策略",
                "content": "确定使用 30 秒上限的指数退避（来源 #aa11bb22）。",
                "kind": "decision",
                "source_message_ids": ["#aa11bb22"]
            })),
        )
        .await;
        assert_eq!(st, 200, "{created}");
        let note_path = created["path"].as_str().unwrap().to_string();
        assert!(note_path.starts_with("notes/"));

        let (st, ov) = call(&rt, "GET", &base, None).await;
        assert_eq!(st, 200, "{ov}");
        assert!(ov["index_chars"].as_u64().unwrap() > 0);
        assert_eq!(ov["index_budget"].as_u64(), Some(4000));
        assert!(ov["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == note_path && e["category"] == "note"));

        // 2. Edit via PUT /memory/file and reject path traversal.
        let (st, _) = call(
            &rt,
            "PUT",
            &format!("{base}/file"),
            Some(json!({ "path": "../escape.md", "content": "nope" })),
        )
        .await;
        assert_eq!(st, 400);

        let (st, _) = call(
            &rt,
            "PUT",
            &format!("{base}/file"),
            Some(json!({
                "path": &note_path,
                "content": "---\nname: 串口重连策略 v2\ntype: decision\n---\n\n改为 45 秒上限。\n"
            })),
        )
        .await;
        assert_eq!(st, 200);
        let (st, read_back) = call(
            &rt,
            "GET",
            &format!("{base}/file?path={note_path}"),
            None,
        )
        .await;
        assert_eq!(st, 200);
        assert!(read_back["content"].as_str().unwrap().contains("45 秒上限"));

        // 3. Seed an episode + active CLI session, then consolidate and reset session.
        let mem_store = MemoryStore::for_workspace(project.path());
        let ep_path = mem_store
            .write_episode(
                &agent.id,
                &agent.dm_room_id,
                "私聊",
                "2027-01-01T10:00:00Z",
                "---\nroom: 私聊\nroom_id: dm\nmessages: 2\n---\n\n- 01-01 10:00 Human Supervisor #cc33dd44：确定开启空闲记忆整理\n",
            )
            .unwrap();
        let db = WorkspaceDb::open(
            &project.path().join(".airoom/chat.db"),
            &GlobalConfig::default().agent_templates,
            4,
            "zh",
        )
        .unwrap();
        for (idx, txt) in ["第一条消息", "第二条决定：日志默认保留 7 天"].iter().enumerate() {
            db.insert_message(&Message {
                id: format!("msg-reset-{idx}"),
                room_id: agent.dm_room_id.clone(),
                sender_kind: SenderKind::User,
                sender_id: None,
                sender_name: "You".into(),
                content: (*txt).into(),
                tool_calls: vec![],
                attachments: vec![],
                reply_to_id: None,
                created_at: format!("2027-01-02T01:0{idx}:00Z"),
            })
            .unwrap();
        }
        db.save_agent_session(&AgentSession {
            agent_id: agent.id.clone(),
            room_id: agent.dm_room_id.clone(),
            provider_kind: "claude_cli".into(),
            session_id: "sid-abc".into(),
            fingerprint: "fp-1".into(),
            last_message_id: Some("msg-reset-1".into()),
            last_reply_id: None,
            context_tokens: 40_000,
            context_window: 200_000,
            started_at: Utc::now().to_rfc3339(),
            last_used_at: Utc::now().to_rfc3339(),
            turns: 3,
        })
        .unwrap();

        let (st, ov2) = call(&rt, "GET", &base, None).await;
        assert_eq!(st, 200);
        assert!(ov2["pending_episodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == &ep_path));
        assert_eq!(ov2["sessions"].as_array().unwrap().len(), 1);

        // Run rule consolidation via HTTP.
        let (st, rep) = call(
            &rt,
            "POST",
            &format!("{base}/consolidate"),
            Some(json!({ "mode": "rule" })),
        )
        .await;
        assert_eq!(st, 200, "{rep}");
        assert_eq!(rep["ran"], true);
        assert_eq!(rep["mode"], "rule");
        assert_eq!(rep["episodes_processed"].as_array().unwrap().len(), 1);

        // Second consolidation is idempotent.
        let (st, rep2) = call(&rt, "POST", &format!("{base}/consolidate"), None).await;
        assert_eq!(st, 200);
        assert_eq!(rep2["ran"], false);

        // Reset session flushes a segment episode and removes the cached session row.
        let (st, reset) = call(
            &rt,
            "DELETE",
            &format!("{base}/sessions?room_id={}", agent.dm_room_id),
            None,
        )
        .await;
        assert_eq!(st, 200, "{reset}");
        assert_eq!(reset["cleared"], 1);
        assert_eq!(reset["flushed_episodes"].as_array().unwrap().len(), 1);
        assert!(db.list_agent_sessions(&agent.id).unwrap().is_empty());

        // Delete the manually created note and confirm removal from MEMORY.md.
        let (st, _) = call(
            &rt,
            "DELETE",
            &format!("{base}/file?path={note_path}"),
            None,
        )
        .await;
        assert_eq!(st, 200);
        let (st, _) = call(
            &rt,
            "GET",
            &format!("{base}/file?path={note_path}"),
            None,
        )
        .await;
        assert_eq!(st, 404);

        // Verify agent tools: supersedes + memory_forget (and episode deletion refused).
        let svc = MemoryService::new(db.clone(), mem_store.clone(), agent.clone());
        let r1 = svc
            .call(
                "memory_remember",
                &json!({"title": "旧方案", "content": "用轮询", "kind": "decision"}),
            )
            .unwrap();
        let old_note = r1
            .strip_prefix("已记住：")
            .unwrap()
            .split('（')
            .next()
            .unwrap()
            .to_string();
        let _ = svc
            .call(
                "memory_remember",
                &json!({
                    "title": "新方案",
                    "content": "改用事件驱动",
                    "kind": "decision",
                    "supersedes": old_note
                }),
            )
            .unwrap();
        assert!(mem_store
            .read(&agent.id, &old_note)
            .unwrap()
            .contains("superseded_by:"));
        assert!(svc
            .call("memory_forget", &json!({"path": ep_path}))
            .is_err());
        svc.call("memory_forget", &json!({"path": old_note}))
            .unwrap();
        assert!(mem_store.read(&agent.id, &old_note).is_err());
    }
}

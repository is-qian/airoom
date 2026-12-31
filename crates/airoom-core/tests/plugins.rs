mod support;
use serde_json::json;
use std::fs;
#[tokio::test]
#[ignore = "requires AIROOM_TEST_PLUGIN_DIR with signed extensions"]
async fn agent_permission_and_invalid_room() {
    use airoom_core::{config::ConfigStore, runtime::AppRuntime, tools};
    let config = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let rt =
        AppRuntime::with_config_store(ConfigStore::with_global_dir(config.path().into()).unwrap())
            .unwrap();
    let snap = rt.open_workspace(ws.path()).unwrap();
    let id = &snap.workspace.id;
    let mut agent = snap.agents[0].clone();
    support::install(&rt, "hardware");
    let manager = rt.plugins();
    let args = json!({"action":"inspect","path":"test.kicad_sch"});
    fs::write(ws.path().join("test.kicad_sch"), "(kicad_sch)").unwrap();
    assert!(rt
        .hardware_query(id, Some("removed"), args.clone())
        .await
        .is_err());
    for allowed in [true, false] {
        agent.can_use_fs = allowed;
        assert_eq!(
            tools::tool_definitions_for_agent(&agent, manager)
                .iter()
                .any(|t| t["function"]["name"] == "hardware_query"),
            allowed
        );
        assert_eq!(
            tools::execute_tool(id, ws.path(), &agent, manager, "hardware_query", &args)
                .await
                .is_ok(),
            allowed
        );
    }
}

#[tokio::test]
#[ignore = "requires AIROOM_TEST_PLUGIN_DIR with signed extensions"]
async fn independent_install_disable_restart_and_uninstall() {
    use airoom_core::{config::ConfigStore, runtime::AppRuntime};
    let temp = tempfile::tempdir().unwrap();
    let ws = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(temp.path().into()).unwrap();
    let rt = AppRuntime::with_config_store(store.clone()).unwrap();
    let snap = rt.open_workspace(ws.path()).unwrap();
    let id = &snap.workspace.id;
    let plugins = rt.plugins();
    assert!(plugins
        .list()
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["installed"] == false));
    assert!(plugins.manage("../serial", "install").is_err());
    assert!(rt.list_serial_ports().is_err());
    assert!(rt.start_terminal(id, 80, 24).is_err());
    assert!(rt
        .hardware_query(id, None, json!({"action":"discover"}))
        .await
        .is_err());
    let source = support::stage(&rt, "hardware");
    fs::write(source.join("panel.js"), "tamper").unwrap();
    assert!(plugins.manage("hardware", "install").is_err());
    assert!(!plugins.enabled("hardware"));
    support::install(&rt, "terminal");
    support::install(&rt, "serial");
    assert!(rt.start_terminal(id, 80, 24).unwrap().running);
    plugins.manage("serial", "disable").unwrap();
    assert!(rt.list_serial_ports().is_err());
    assert!(rt.get_terminal_status(id).unwrap().running);
    plugins.manage("terminal", "disable").unwrap();
    assert!(rt.write_terminal(id, "echo").is_err());
    plugins.manage("terminal", "enable").unwrap();
    assert!(!rt.get_terminal_status(id).unwrap().running);
    let next = AppRuntime::with_config_store(store).unwrap();
    assert!(!next.plugins().enabled("serial"));
    assert!(next.plugins().enabled("terminal"));
    plugins.manage("terminal", "uninstall").unwrap();
    assert!(next.get_terminal_status(id).is_err());
    assert_eq!(
        rt.get_workspace_snapshot(id).unwrap().agents.len(),
        snap.agents.len()
    );
}

#[tokio::test]
async fn empty_host_rejects_invalid_and_unsigned_packages() {
    use airoom_core::{config::ConfigStore, runtime::AppRuntime};
    let temp = tempfile::tempdir().unwrap();
    let rt =
        AppRuntime::with_config_store(ConfigStore::with_global_dir(temp.path().into()).unwrap())
            .unwrap();
    let host = rt.plugins();
    assert!(host
        .list()
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["installed"] == false));
    let dir = temp.path().join("plugin-catalog/untrusted");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("plugin.json"),
        r#"{"id":"untrusted","api":1,"version":"1.0.0","platform":"linux-x86_64"}"#,
    )
    .unwrap();
    assert!(host.manage("untrusted", "install").is_err());
    assert!(host.manage("../outside", "install").is_err());
    assert!(host
        .dispatch("terminal".into(), "install".into(), Some("YWJj".into()))
        .await
        .is_err());
    assert!(host
        .dispatch("hardware".into(), "query".into(), Some("{}".into()))
        .await
        .is_err());
    assert!(!temp.path().join("plugins/terminal").exists());
}

#[tokio::test]
#[ignore = "requires two versions of a signed serial archive in AIROOM_TEST_UPGRADE_DIR"]
async fn offline_upgrade_is_atomic_preserves_disabled_state_and_rejects_downgrades() {
    use airoom_core::{config::ConfigStore, media::encode_base64, runtime::AppRuntime};
    let versions = std::path::PathBuf::from(std::env::var_os("AIROOM_TEST_UPGRADE_DIR").unwrap());
    let temp = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(temp.path().into()).unwrap();
    let rt = AppRuntime::with_config_store(store).unwrap();
    let host = rt.plugins();
    let import = |action: &str, data: &[u8]| {
        host.dispatch("serial".into(), action.into(), Some(encode_base64(data)))
    };
    let old = fs::read(versions.join("old.tar.gz")).unwrap();
    let next = fs::read(versions.join("new.tar.gz")).unwrap();
    import("install", &old).await.unwrap();
    assert!(rt.serial_monitor_supported());
    host.manage("serial", "disable").unwrap();
    assert!(!rt.serial_monitor_supported());
    let path = temp.path().join("plugins/serial/generation");
    let first = fs::read(&path).unwrap();
    assert!(import("upgrade", &next[..next.len() / 2]).await.is_err());
    assert_eq!(fs::read(&path).unwrap(), first);
    import("upgrade", &next).await.unwrap();
    let second = fs::read(&path).unwrap();
    assert_ne!(first, second);
    assert!(!host.enabled("serial"));
    host.manage("serial", "enable").unwrap();
    assert!(rt.serial_monitor_supported());
    let enabled = fs::read(&path).unwrap();
    for invalid in [&old, &next] {
        assert!(import("upgrade", invalid).await.is_err());
        assert_eq!(fs::read(&path).unwrap(), enabled);
        assert!(host.enabled("serial"));
    }
}

#[cfg(unix)]
async fn install_meter(
    rt: &airoom_core::runtime::AppRuntime,
    caps: serde_json::Value,
) -> serde_json::Value {
    use airoom_core::media::encode_base64;
    use sha2::{Digest, Sha256};

    let python = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("python3"))
        .find(|p| p.is_file())
        .unwrap();
    let script = r#"
import sys, json
active = set()
for line in sys.stdin:
    msg = json.loads(line)
    method = msg['method']
    if method == 'hello':
        result = dict(api=1, id='meter')
    else:
        params = msg['params']
        ws = params['workspace']
        if method == 'measure':
            active.add(ws)
            for name, target in [('unknown', ws), ('reading', 'unused')] + [('reading', w) for w in active]:
                event = dict(workspace=target, name=name, data=params['sample'])
                print(json.dumps(dict(jsonrpc='2.0',method='workspace_event',params=event)))
        elif method in ('release','close'):
            active.discard(ws)
        elif method == 'exit':
            break
        result = sorted(active)
    print(json.dumps(dict(jsonrpc='2.0',id=msg['id'],result=result)),flush=True)
"#;
    let program = format!("#!{}\n{script}", python.display());
    let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    let mut meta = json!({
        "id":"meter","version":"1.0.0","api":1,"panelApi":2,"packageAssets":[],
        "platform":format!("{}-{}",std::env::consts::OS,std::env::consts::ARCH),"sha256":{},
        "host": caps
    });
    let mut append = |file: &str, bytes: &[u8]| {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o700);
        header.set_cksum();
        archive
            .append_data(&mut header, format!("meter/{file}"), bytes)
            .unwrap();
    };
    for (name, data) in [
        ("airoom-plugin-meter", program.as_bytes()),
        ("panel.js", b"export function Panel() {}" as &[u8]),
    ] {
        meta["sha256"][name] = json!(format!("{:x}", Sha256::digest(data)));
        append(name, data);
    }
    append("plugin.json", meta.to_string().as_bytes());
    let bytes = encode_base64(&archive.into_inner().unwrap().finish().unwrap());
    let host = rt.plugins();
    let offer = host
        .dispatch("meter".into(), "inspect".into(), Some(bytes.clone()))
        .await
        .unwrap();
    host.dispatch(
        "meter".into(),
        "confirm-install".into(),
        Some(json!({"offer":offer,"archive":bytes}).to_string()),
    )
    .await
    .unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn independent_workspace_panel_uses_the_shared_transport_and_releases_resources() {
    use airoom_core::{config::ConfigStore, models::RuntimeEvent, runtime::AppRuntime, web};
    use serde_json::Value;
    use std::{net::Ipv4Addr, sync::Arc, time::Duration};

    let config = tempfile::tempdir().unwrap();
    let rt = Arc::new(
        AppRuntime::with_config_store(ConfigStore::with_global_dir(config.path().into()).unwrap())
            .unwrap(),
    );
    let host = rt.plugins();
    let installed = install_meter(
        &rt,
        json!({"scope":"workspace","events":["reading"],"release":"release",
            "exclusive":{"acquire":"measure","key":"sample","release":"close"},
            "methods":{"measure":["sample"],"close":[],"status":[],"exit":[]}}),
    )
    .await;
    let generation = &installed[0]["generation"];
    assert_eq!(installed[0]["panelProtocol"], 1);
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let first = rt.open_workspace(a.path()).unwrap().workspace.id;
    let second = rt.open_workspace(b.path()).unwrap().workspace.id;
    let mut rx = rt.subscribe();
    let request = |ws: &str, method: &str, args: Value| {
        json!({
            "workspaceId":ws,"generation":generation,"method":method,"args":args
        })
    };
    let local =
        |value: Value| rt.panel_request("meter", serde_json::from_value(value).unwrap(), true);
    let server = web::start_web_server(
        rt.clone(),
        &format!("{}:0", Ipv4Addr::LOCALHOST),
        String::new(),
        None,
        Arc::new(|_| None),
    )
    .await
    .unwrap();
    let client = reqwest::Client::new();
    let remote = |value: Value| {
        client
            .post(format!(
                "{}/api/plugins/meter/request",
                server.status.urls[0]
            ))
            .bearer_auth(&server.status.token)
            .json(&value)
            .send()
    };
    let check = request(&first, "measure", json!(["device"]));
    assert_eq!(
        remote(check.clone())
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!([first])
    );
    let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(event,RuntimeEvent::WorkspacePluginEvent{plugin_id,workspace_id,name,data,generation:g}
        if plugin_id=="meter" && workspace_id==first && name=="reading" && data=="device" && *generation==g)
    );
    assert!(rx.try_recv().is_err());
    assert_eq!(
        local(request(&second, "status", json!([]))).await.unwrap(),
        json!([first])
    );
    for bad in [
        request(&first, "release", json!([])),
        request(&first, "query", json!([{}])),
        request("missing", "status", json!([])),
        request(&first, "status", json!([1])),
    ] {
        assert!(local(bad).await.is_err());
    }
    assert!(local(request(&second, "measure", json!(["device"])))
        .await
        .is_err());
    rt.remove_workspace(&first).unwrap();
    assert_eq!(
        local(request(&second, "status", json!([]))).await.unwrap(),
        json!([])
    );
    assert_eq!(
        local(request(&second, "measure", json!(["device"])))
            .await
            .unwrap(),
        json!([second])
    );
    assert!(local(request(&second, "exit", json!([]))).await.is_err());
    assert_eq!(
        local(request(&second, "status", json!([]))).await.unwrap(),
        json!([])
    );
    host.manage("meter", "disable").unwrap();
    assert!(!remote(check).await.unwrap().status().is_success());
    host.manage("meter", "enable").unwrap();
    assert!(local(request(&second, "status", json!([]))).await.is_err());
    host.manage("meter", "uninstall").unwrap();
    server.stop_and_wait().await;
}

#[cfg(unix)]
#[tokio::test]
async fn runtime_shutdown_terminates_active_plugin_worker() {
    use airoom_core::{config::ConfigStore, media::encode_base64, runtime::AppRuntime};
    use sha2::{Digest, Sha256};

    let config = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let rt = AppRuntime::with_config_store(
        ConfigStore::with_global_dir(config.path().into()).unwrap(),
    )
    .unwrap();
    let ws_id = rt.open_workspace(project.path()).unwrap().workspace.id;

    let python = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("python3"))
        .find(|p| p.is_file())
        .unwrap();
    let script = r#"
import os, sys, json
for line in sys.stdin:
    msg = json.loads(line)
    if msg['method'] == 'hello':
        res = dict(api=1, id='pidprobe')
    elif msg['method'] == 'pid':
        res = os.getpid()
    else:
        res = None
    print(json.dumps(dict(jsonrpc='2.0', id=msg['id'], result=res)), flush=True)
"#;
    let program = format!("#!{}\n{script}", python.display());
    let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    let mut meta = json!({
        "id": "pidprobe",
        "version": "1.0.0",
        "api": 1,
        "panelApi": 2,
        "packageAssets": [],
        "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        "sha256": {},
        "host": { "scope": "workspace", "methods": { "pid": [] } }
    });
    let mut append = |file: &str, bytes: &[u8]| {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o700);
        header.set_cksum();
        archive
            .append_data(&mut header, format!("pidprobe/{file}"), bytes)
            .unwrap();
    };
    for (name, data) in [
        ("airoom-plugin-pidprobe", program.as_bytes()),
        ("panel.js", b"export function Panel() {}" as &[u8]),
    ] {
        meta["sha256"][name] = json!(format!("{:x}", Sha256::digest(data)));
        append(name, data);
    }
    append("plugin.json", meta.to_string().as_bytes());
    let bytes = encode_base64(&archive.into_inner().unwrap().finish().unwrap());
    let host = rt.plugins();
    let offer = host
        .dispatch("pidprobe".into(), "inspect".into(), Some(bytes.clone()))
        .await
        .unwrap();
    let installed = host
        .dispatch(
            "pidprobe".into(),
            "confirm-install".into(),
            Some(json!({ "offer": offer, "archive": bytes }).to_string()),
        )
        .await
        .unwrap();
    let generation = installed[0]["generation"].as_str().unwrap().to_string();

    let pid_val = rt
        .panel_request(
            "pidprobe",
            serde_json::from_value(json!({
                "workspaceId": ws_id,
                "generation": generation,
                "method": "pid",
                "args": []
            }))
            .unwrap(),
            true,
        )
        .await
        .unwrap();
    let child_pid = pid_val.as_i64().unwrap() as i32;
    assert!(child_pid > 1);
    assert_eq!(unsafe { libc::kill(child_pid, 0) }, 0);

    rt.shutdown_graceful().await;

    // Worker child must have exited cleanly and no longer exist.
    assert_eq!(unsafe { libc::kill(child_pid, 0) }, -1);
    assert!(rt
        .panel_request(
            "pidprobe",
            serde_json::from_value(json!({
                "workspaceId": ws_id,
                "generation": generation,
                "method": "pid",
                "args": []
            }))
            .unwrap(),
            true,
        )
        .await
        .is_err());
}

#[tokio::test]
#[ignore = "requires signed terminal, serial and hardware packages"]
async fn signed_panels_use_scoped_methods_without_raw_rpc_access() {
    use airoom_core::{config::ConfigStore, runtime::AppRuntime};
    use serde_json::Value;
    let config = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let rt =
        AppRuntime::with_config_store(ConfigStore::with_global_dir(config.path().into()).unwrap())
            .unwrap();
    let ws = rt.open_workspace(project.path()).unwrap().workspace.id;
    for id in ["terminal", "serial", "hardware"] {
        support::install(&rt, id);
        let items = rt.plugins().list();
        let generation = &items
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()["generation"];
        let call = |method: &str, args: Value, room: Option<&str>| {
            rt.panel_request(id,serde_json::from_value(json!({
            "workspaceId":ws,"roomId":room,"generation":generation,"method":method,"args":args
        })).unwrap(),false)
        };
        assert!(call("query", json!([{}]), None).await.is_err());
        assert!(call("agent", json!([{}]), None).await.is_err());
        match id {
            "terminal" => {
                assert!(call("start", json!([80, 24]), Some("removed"))
                    .await
                    .is_err());
                assert_eq!(
                    call("start", json!([80, 24]), None).await.unwrap()["running"],
                    true
                );
                assert_eq!(
                    call("close", json!([]), None).await.unwrap()["running"],
                    false
                );
            }
            "serial" => {
                assert!(call("ports", json!([]), None).await.unwrap()["serialPorts"].is_array());
                assert!(call("status", json!([]), None).await.unwrap().is_null());
            }
            _ => {
                assert!(call("project", json!([{"action":"discover"}]), None)
                    .await
                    .unwrap()["projects"]
                    .is_array());
                assert!(call("project", json!([{"action":"bmad_publish"}]), None)
                    .await
                    .is_err());
            }
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn local_only_panel_drops_removed_workspace_events_without_a_cleanup_method() {
    use airoom_core::{config::ConfigStore, models::RuntimeEvent, runtime::AppRuntime};
    let config = tempfile::tempdir().unwrap();
    let rt =
        AppRuntime::with_config_store(ConfigStore::with_global_dir(config.path().into()).unwrap())
            .unwrap();
    let installed = install_meter(&rt, json!({
        "scope":"workspace","localOnly":true,"events":["reading"],"methods":{"measure":["sample"]}
    })).await;
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let first = rt.open_workspace(a.path()).unwrap().workspace.id;
    let second = rt.open_workspace(b.path()).unwrap().workspace.id;
    let call = |ws: &str, local| {
        rt.panel_request("meter", serde_json::from_value(json!({
        "workspaceId":ws, "generation":installed[0]["generation"],"method":"measure","args":["x"]
    })).unwrap(), local)
    };
    assert!(call(&first, false).await.is_err());
    call(&first, true).await.unwrap();
    rt.remove_workspace(&first).unwrap();
    let mut rx = rt.subscribe();
    call(&second, true).await.unwrap();
    assert!(
        matches!(rx.try_recv().unwrap(), RuntimeEvent::WorkspacePluginEvent{workspace_id,..} if workspace_id==second)
    );
    assert!(rx.try_recv().is_err());
}

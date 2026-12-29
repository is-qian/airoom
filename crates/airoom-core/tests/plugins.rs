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

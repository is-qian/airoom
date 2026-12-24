use std::fs;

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

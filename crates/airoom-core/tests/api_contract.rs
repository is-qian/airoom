//! One API, three transports: the in-process dispatch used by the desktop
//! window must answer exactly like the HTTP server, and host-only routes must
//! depend on where a request comes from.

use airoom_core::api::{dispatch, ApiContext, ApiRequest, Origin, RemoteAccess, MAX_BODY_BYTES};
use airoom_core::config::ConfigStore;
use airoom_core::runtime::AppRuntime;
use airoom_core::web::start_web_server;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

struct Host {
    _global: TempDir,
    project: TempDir,
    runtime: Arc<AppRuntime>,
    remote: Arc<RemoteAccess>,
}

fn host() -> Host {
    let global = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let store = ConfigStore::with_global_dir(global.path().to_path_buf()).unwrap();
    let runtime = Arc::new(AppRuntime::with_config_store(store).unwrap());
    let remote = RemoteAccess::new(Arc::clone(&runtime), None, Arc::new(|_| None));
    Host { _global: global, project, runtime, remote }
}

impl Host {
    fn ctx(&self, origin: Origin) -> ApiContext {
        ApiContext {
            runtime: Arc::clone(&self.runtime),
            startup_workspace_id: None,
            remote_access: Some(Arc::clone(&self.remote)),
            origin,
        }
    }

    async fn call(&self, origin: Origin, method: &str, target: &str, body: Option<Value>) -> (u16, Value) {
        let body = body.map(|v| v.to_string()).unwrap_or_default();
        let res = dispatch(&self.ctx(origin), ApiRequest::from_target(method, target, body.as_bytes())).await;
        (res.status, res.body)
    }
}

async fn raw_http(addr: &str, head: String, body: &[u8]) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let text = String::from_utf8(response).unwrap();
    let status = text[9..12].parse().unwrap();
    let body = text.split_once("\r\n\r\n").unwrap().1;
    (status, serde_json::from_str(body).unwrap())
}

async fn http(addr: &str, token: &str, method: &str, target: &str, body: Option<Value>) -> (u16, Value) {
    let body = body.map(|v| v.to_string()).unwrap_or_default();
    let head = format!(
        "{method} {target} HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    raw_http(addr, head, body.as_bytes()).await
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn in_process_and_http_give_identical_answers() {
    let host = host();
    let server = start_web_server(Arc::clone(&host.runtime), "127.0.0.1:0", "secret".into(), None, Arc::new(|_| None))
        .await
        .unwrap();
    let addr = server.status.bind_addr.clone();
    let path = host.project.path().to_string_lossy().to_string();
    let (status, opened) = host.call(Origin::Remote, "POST", "/api/workspaces/open", Some(json!({ "path": path }))).await;
    assert_eq!(status, 200);
    let ws = opened["workspace"]["id"].as_str().unwrap().to_string();

    let cases: Vec<(&str, String, Option<Value>, u16, &str)> = vec![
        ("GET", "/api/workspaces".into(), None, 200, ""),
        ("GET", format!("/api/workspaces/{ws}/rooms"), None, 200, ""),
        ("GET", format!("/api/workspaces/{ws}/project?path="), None, 200, ""),
        ("GET", "/api/auth/verify".into(), None, 200, ""),
        ("GET", "/api/nope".into(), None, 404, "not_found"),
        ("GET", format!("/api/workspaces/{ws}/usage?since=x"), None, 400, "invalid_input"),
        ("POST", "/api/workspaces/open".into(), Some(json!({ "wrong": 1 })), 400, "invalid_input"),
        ("POST", format!("/api/workspaces/{ws}/project/import"), Some(json!({ "target_dir": "", "source_paths": [] })), 403, "permission"),
    ];
    for (method, target, body, status, error) in cases {
        let direct = host.call(Origin::Remote, method, &target, body.clone()).await;
        let wire = http(&addr, "secret", method, &target, body).await;
        assert_eq!(direct, wire, "{method} {target}");
        assert_eq!(direct.0, status, "{method} {target}: {}", direct.1);
        assert_eq!(code(&direct.1), error, "{method} {target}");
        if !error.is_empty() {
            assert!(direct.1["error"].as_str().is_some_and(|e| !e.is_empty()));
        }
    }

    assert_eq!(http(&addr, "wrong", "GET", "/api/workspaces", None).await, (401, json!({ "error": "Unauthorized", "code": "unauthorized" })));
    server.stop_and_wait().await;
}

#[tokio::test]
async fn host_only_routes_follow_the_caller() {
    let host = host();
    let path = host.project.path().to_string_lossy().to_string();
    let ws = host.call(Origin::Local, "POST", "/api/workspaces/open", Some(json!({ "path": path }))).await.1["workspace"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let source = tempfile::tempdir().unwrap();
    let file = source.path().join("notes.txt");
    std::fs::write(&file, "hi").unwrap();
    let import = json!({ "target_dir": "", "source_paths": [file] });
    let import_path = format!("/api/workspaces/{ws}/project/import");

    for origin in [Origin::Ssh, Origin::Remote] {
        for (method, target, body) in [
            ("POST", import_path.as_str(), Some(import.clone())),
            ("GET", "/api/remote-access", None),
            ("POST", "/api/remote-access", Some(json!({ "enabled": true }))),
        ] {
            let (status, body) = host.call(origin, method, target, body).await;
            assert_eq!((status, code(&body)), (403, "permission"), "{origin:?} {method} {target}");
        }
    }
    assert!(!host.project.path().join("notes.txt").exists());

    let (status, saved) = host.call(Origin::Local, "POST", &import_path, Some(import)).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(std::fs::read_to_string(host.project.path().join("notes.txt")).unwrap(), "hi");

    let (status, body) = host.call(Origin::Ssh, "GET", "/api/update/info", None).await;
    assert_eq!((status, code(&body)), (403, "permission"));
    assert_eq!(host.call(Origin::Remote, "GET", "/api/update/info", None).await.0, 200);
    assert_eq!(host.call(Origin::Ssh, "GET", "/api/ssh/info", None).await.1["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(host.call(Origin::Remote, "GET", "/api/ssh/info", None).await.0, 404);
}

#[tokio::test]
async fn capabilities_describe_the_caller() {
    let host = host();
    for (origin, name, update, local) in [
        (Origin::Local, "local", true, true),
        (Origin::Ssh, "ssh", false, false),
        (Origin::Remote, "remote", true, false),
    ] {
        let (status, caps) = host.call(origin, "GET", "/api/capabilities", None).await;
        assert_eq!(status, 200);
        assert_eq!(caps["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(caps["origin"], name);
        assert_eq!(caps["features"]["selfUpdate"], update);
        assert_eq!(caps["features"]["remoteAccessAdmin"], local);
        assert_eq!(caps["features"]["importHostPaths"], local);
        assert!(caps["tools"].is_array());
    }
}

#[tokio::test]
async fn oversized_bodies_are_rejected_on_every_transport() {
    let host = host();
    let big = vec![b' '; MAX_BODY_BYTES + 1];
    let res = dispatch(&host.ctx(Origin::Local), ApiRequest::from_target("POST", "/api/config", &big)).await;
    assert_eq!((res.status, code(&res.body)), (413, "payload_too_large"));

    let server = start_web_server(Arc::clone(&host.runtime), "127.0.0.1:0", "t".into(), None, Arc::new(|_| None))
        .await
        .unwrap();
    let head = format!(
        "POST /api/config HTTP/1.1\r\nAuthorization: Bearer t\r\nContent-Length: {}\r\n\r\n",
        MAX_BODY_BYTES + 1
    );
    let (status, body) = raw_http(&server.status.bind_addr, head, b"").await;
    assert_eq!((status, code(&body)), (413, "payload_too_large"));
    server.stop_and_wait().await;
}

#[tokio::test]
async fn local_window_manages_remote_access() {
    let host = host();
    let (status, st) = host.call(Origin::Local, "GET", "/api/remote-access", None).await;
    assert_eq!((status, &st["running"]), (200, &json!(false)));

    let (status, st) = host
        .call(Origin::Local, "POST", "/api/remote-access", Some(json!({ "enabled": true, "bind_addr": "127.0.0.1:0", "token": "abc" })))
        .await;
    assert_eq!(status, 200, "{st}");
    assert_eq!((&st["running"], &st["token"]), (&json!(true), &json!("abc")));
    let addr = st["bind_addr"].as_str().unwrap().to_string();

    // A browser on that server can use the API but cannot manage the server.
    assert_eq!(http(&addr, "abc", "GET", "/api/workspaces", None).await.0, 200);
    let (status, body) = http(&addr, "abc", "GET", "/api/remote-access", None).await;
    assert_eq!((status, code(&body)), (403, "permission"));
    assert!(host.runtime.get_global_config().unwrap().remote_access.enabled);

    let (_, st) = host.call(Origin::Local, "POST", "/api/remote-access", Some(json!({ "enabled": false }))).await;
    assert_eq!(st["running"], false);
    assert!(TcpStream::connect(&addr).await.is_err());
}

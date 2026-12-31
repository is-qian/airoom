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

#[tokio::test]
async fn local_helper_routes_reject_non_local_callers_and_traversal() {
    let host = host();
    let path = host.project.path().to_string_lossy().to_string();
    std::fs::write(host.project.path().join("readme.md"), "ok").unwrap();
    let ws = host
        .call(Origin::Local, "POST", "/api/workspaces/open", Some(json!({ "path": path })))
        .await
        .1["workspace"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let resolve_url = format!("/api/workspaces/{ws}/project/resolve");

    for origin in [Origin::Ssh, Origin::Remote] {
        let (status, body) = host
            .call(origin, "POST", &resolve_url, Some(json!({ "path": "readme.md" })))
            .await;
        assert_eq!((status, code(&body)), (403, "permission"), "{origin:?} resolve");
        let (status, body) = host
            .call(origin, "GET", "/api/plugins/hardware/picker-types?generation=1", None)
            .await;
        assert_eq!((status, code(&body)), (403, "permission"), "{origin:?} picker-types");
    }

    let (status, resolved) = host
        .call(Origin::Local, "POST", &resolve_url, Some(json!({ "path": "readme.md" })))
        .await;
    assert_eq!(status, 200, "{resolved}");
    assert_eq!(
        resolved["path"].as_str().unwrap(),
        std::fs::canonicalize(host.project.path().join("readme.md"))
            .unwrap()
            .to_string_lossy()
    );

    let (status, bad) = host
        .call(Origin::Local, "POST", &resolve_url, Some(json!({ "path": "../escape" })))
        .await;
    assert_ne!(status, 200, "{bad}");

    // Local origin reaches plugin validation instead of failing origin check.
    let (status, body) = host
        .call(Origin::Local, "GET", "/api/plugins/hardware/picker-types?generation=1", None)
        .await;
    assert_ne!(status, 403, "{body}");
}

#[cfg(unix)]
#[tokio::test]
async fn daemon_host_serves_local_ssh_and_remote_from_one_runtime() {
    use airoom_core::web::daemon::{try_acquire_daemon_lock, DaemonHost, LockAttempt};
    use tokio::net::UnixStream;

    async fn unix_http(socket: &std::path::Path, method: &str, target: &str, body: Option<Value>) -> (u16, Value) {
        let mut stream = UnixStream::connect(socket).await.unwrap();
        let body = body.map(|v| v.to_string()).unwrap_or_default();
        let head = format!(
            "{method} {target} HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(body.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        let text = String::from_utf8(response).unwrap();
        let status = text[9..12].parse().unwrap();
        let body = text.split_once("\r\n\r\n").unwrap().1;
        (status, serde_json::from_str(body).unwrap())
    }

    let host = host();
    let global_dir = host.runtime.global_dir().to_path_buf();
    let lock = match try_acquire_daemon_lock(&global_dir, "airoom-server", "serve").unwrap() {
        LockAttempt::Acquired(lock) => lock,
        LockAttempt::Held(_) => panic!("lock should be free in tempdir"),
    };

    // A second lock attempt sees the active holder metadata.
    match try_acquire_daemon_lock(&global_dir, "airoom", "desktop").unwrap() {
        LockAttempt::Held(Some(info)) => {
            assert_eq!(info.pid, std::process::id());
            assert_eq!(info.binary, "airoom-server");
            assert_eq!(info.mode, "serve");
        }
        _ => panic!("expected lock to be held with holder info"),
    }

    let tcp_status = host.remote.start_on("127.0.0.1:0", "secret".into()).await.unwrap();
    let daemon = DaemonHost::start(
        lock,
        Arc::clone(&host.runtime),
        None,
        Some(Arc::clone(&host.remote)),
        None,
    )
    .unwrap();
    let local_sock = daemon.local_socket_path().to_path_buf();
    let ssh_sock = daemon.ssh_socket_path().unwrap().to_path_buf();

    // Capabilities reflect each transport's origin on the exact same runtime.
    let (s, caps_local) = unix_http(&local_sock, "GET", "/api/capabilities", None).await;
    assert_eq!((s, caps_local["origin"].as_str(), caps_local["features"]["remoteAccessAdmin"].as_bool()), (200, Some("local"), Some(true)));
    let (s, caps_ssh) = unix_http(&ssh_sock, "GET", "/api/capabilities", None).await;
    assert_eq!((s, caps_ssh["origin"].as_str(), caps_ssh["features"]["remoteAccessAdmin"].as_bool()), (200, Some("ssh"), Some(false)));
    let (s, caps_tcp) = http(&tcp_status.bind_addr, "secret", "GET", "/api/capabilities", None).await;
    assert_eq!((s, caps_tcp["origin"].as_str(), caps_tcp["features"]["remoteAccessAdmin"].as_bool()), (200, Some("remote"), Some(false)));

    // Local daemon socket can inspect and disable the single TCP listener while staying online.
    let (s, st) = unix_http(&local_sock, "GET", "/api/remote-access", None).await;
    assert_eq!((s, st["running"].as_bool(), st["bind_addr"].as_str()), (200, Some(true), Some(tcp_status.bind_addr.as_str())));
    let (s, _) = unix_http(&ssh_sock, "GET", "/api/remote-access", None).await;
    assert_eq!(s, 403);
    let (s, _) = http(&tcp_status.bind_addr, "secret", "GET", "/api/remote-access", None).await;
    assert_eq!(s, 403);

    let (s, st) = unix_http(&local_sock, "POST", "/api/remote-access", Some(json!({ "enabled": false }))).await;
    assert_eq!((s, st["running"].as_bool()), (200, Some(false)));
    assert!(TcpStream::connect(&tcp_status.bind_addr).await.is_err());
    // Local & SSH sockets remain healthy after TCP is disabled.
    assert_eq!(unix_http(&local_sock, "GET", "/api/workspaces", None).await.0, 200);
    assert_eq!(unix_http(&ssh_sock, "GET", "/api/workspaces", None).await.0, 200);

    // Clean release removes sockets and unlocks daemon.lock immediately.
    daemon.stop_and_release().await;
    assert!(!local_sock.exists());
    assert!(!ssh_sock.exists());
    assert!(matches!(
        try_acquire_daemon_lock(&global_dir, "airoom", "desktop").unwrap(),
        LockAttempt::Acquired(_)
    ));
}

#[tokio::test]
async fn daemon_shutdown_requires_local_origin_and_invokes_handler() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    let host = host();
    let called = Arc::new(AtomicBool::new(false));
    let notify = Arc::new(Notify::new());
    {
        let called = Arc::clone(&called);
        let notify = Arc::clone(&notify);
        host.runtime.set_shutdown_handler(Arc::new(move || {
            called.store(true, Ordering::SeqCst);
            notify.notify_one();
        }));
    }

    for origin in [Origin::Remote, Origin::Ssh] {
        let (status, body) = host
            .call(origin, "POST", "/api/daemon/shutdown", None)
            .await;
        assert_eq!((status, code(&body)), (403, "permission"), "{origin:?}");
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!called.load(Ordering::SeqCst));

    let (status, body) = host
        .call(Origin::Local, "POST", "/api/daemon/shutdown", None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["shutting_down"], true);
    tokio::time::timeout(std::time::Duration::from_secs(2), notify.notified())
        .await
        .expect("shutdown handler should be invoked");
    assert!(called.load(Ordering::SeqCst));
}

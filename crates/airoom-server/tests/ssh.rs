#![cfg(unix)]

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(home: &Path) -> Server {
    Server(
        Command::new(env!("CARGO_BIN_EXE_airoom-server"))
            .env("HOME", home)
            .current_dir(home)
            .arg("ssh-serve")
            .spawn()
            .unwrap(),
    )
}

fn request(socket: &Path, path: &str, body: Option<Value>) -> Value {
    let (status, value) = request_status(socket, path, body);
    assert_eq!(status, 200, "{path}: {value}");
    value
}

fn request_status(socket: &Path, path: &str, body: Option<Value>) -> (u16, Value) {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let method = if body.is_some() { "POST" } else { "GET" };
    let data = body.map(|v| v.to_string()).unwrap_or_default();
    write!(
        stream,
        "{method} /api/{path} HTTP/1.1\r\nContent-Length: {}\r\n\r\n{data}",
        data.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response[9..12].parse().unwrap();
    (status, serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap())
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn private_service_reuses_one_runtime_and_recovers_after_an_unclean_exit() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".airoom/ssh");
    let socket = dir.join("server.sock");
    let project = home.path().join("project with spaces");
    std::fs::create_dir(&project).unwrap();
    let first = start(home.path());
    wait_until(|| UnixStream::connect(&socket).is_ok());
    for path in [&dir, &socket] {
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    assert_eq!(
        request(&socket, "ssh/info", None)["version"],
        env!("CARGO_PKG_VERSION")
    );
    let caps = request(&socket, "capabilities", None);
    assert_eq!(caps["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(caps["origin"], "ssh");
    assert_eq!(caps["binary"], "airoom-server");
    // The SSH service is the desktop's: no self update, no host-only routes.
    for (path, body) in [
        ("update/info", None),
        ("remote-access", None),
        ("workspaces/x/project/import", Some(json!({"target_dir": "", "source_paths": []}))),
    ] {
        let (status, body) = request_status(&socket, path, body);
        assert_eq!((status, body["code"].as_str()), (403, Some("permission")), "{path}");
    }
    assert_eq!(request(&socket, "workspaces", None), json!([]));
    let opened = request(&socket, "workspaces/open", Some(json!({"path": project})));
    assert_eq!(opened["workspace"]["name"], "project with spaces");
    let mut duplicate = start(home.path());
    wait_until(|| duplicate.0.try_wait().unwrap().is_some());
    assert!(duplicate.0.wait().unwrap().success());
    assert_eq!(
        request(&socket, "workspaces", None)[0]["id"],
        opened["workspace"]["id"]
    );
    drop(first);
    let _restarted = start(home.path());
    wait_until(|| UnixStream::connect(&socket).is_ok());
    assert_eq!(
        request(&socket, "workspaces", None)[0]["id"],
        opened["workspace"]["id"]
    );
}

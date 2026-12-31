#![cfg(unix)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_serve(home: &Path, token: &str) -> Server {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_airoom-server"));
    for var in airoom_core::web::SYSTEMD_SERVICE_ENV_VARS {
        cmd.env_remove(var);
    }
    Server(
        cmd.env("HOME", home)
            .current_dir(home)
            .args(["--listen", "127.0.0.1:0", "--token", token])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    )
}

fn unix_request(socket: &Path, method: &str, target: &str, body: Option<Value>) -> (u16, Value) {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let data = body.map(|v| v.to_string()).unwrap_or_default();
    write!(
        stream,
        "{method} {target} HTTP/1.1\r\nContent-Length: {}\r\n\r\n{data}",
        data.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response[9..12].parse().unwrap();
    (
        status,
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap(),
    )
}

fn tcp_request(
    addr: &str,
    token: &str,
    method: &str,
    target: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let data = body.map(|v| v.to_string()).unwrap_or_default();
    write!(
        stream,
        "{method} {target} HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{data}",
        data.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response[9..12].parse().unwrap();
    (
        status,
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap(),
    )
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn open_sse_unix(socket: &Path) -> BufReader<UnixStream> {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(stream, "GET /api/events HTTP/1.1\r\n\r\n").unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "SSE closed before connected comment");
        if line.trim() == ": connected" {
            return reader;
        }
    }
}

fn open_sse_tcp(addr: &str, token: &str) -> BufReader<TcpStream> {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "GET /api/events HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n"
    )
    .unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "TCP SSE closed before connected comment");
        if line.trim() == ": connected" {
            return reader;
        }
    }
}

fn next_sse_event(reader: &mut impl BufRead) -> Value {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "SSE closed before event arrived");
        if let Some(payload) = line.strip_prefix("data: ") {
            return serde_json::from_str(payload).unwrap();
        }
    }
}

#[test]
fn single_daemon_unifies_serve_local_and_ssh_and_blocks_duplicate_servers() {
    let home = tempfile::tempdir().unwrap();
    let run_dir = home.path().join(".airoom/run");
    let daemon_sock = run_dir.join("daemon.sock");
    let ssh_dir = home.path().join(".airoom/ssh");
    let ssh_sock = ssh_dir.join("server.sock");
    let project = home.path().join("shared-project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("hello.txt"), "world").unwrap();

    let mut primary = spawn_serve(home.path(), "tok-unified");
    wait_until(|| UnixStream::connect(&daemon_sock).is_ok() && UnixStream::connect(&ssh_sock).is_ok());

    // Strict private permissions on both socket directories and sockets.
    for path in [&run_dir, &daemon_sock, &ssh_dir, &ssh_sock] {
        assert_eq!(
            path.metadata().unwrap().permissions().mode() & 0o077,
            0,
            "{}",
            path.display()
        );
    }

    // Local daemon socket reports the active TCP remote access server.
    let (status, remote) = unix_request(&daemon_sock, "GET", "/api/remote-access", None);
    assert_eq!(status, 200, "{remote}");
    assert_eq!(remote["running"], true);
    assert_eq!(remote["token"], "tok-unified");
    let tcp_addr = remote["bind_addr"].as_str().unwrap().to_string();

    // Capabilities & origin isolation across all 3 transports on the same process.
    let (s, caps_local) = unix_request(&daemon_sock, "GET", "/api/capabilities", None);
    assert_eq!((s, caps_local["origin"].as_str(), caps_local["features"]["remoteAccessAdmin"].as_bool()), (200, Some("local"), Some(true)));
    let (s, caps_ssh) = unix_request(&ssh_sock, "GET", "/api/capabilities", None);
    assert_eq!((s, caps_ssh["origin"].as_str(), caps_ssh["features"]["remoteAccessAdmin"].as_bool()), (200, Some("ssh"), Some(false)));
    let (s, caps_tcp) = tcp_request(&tcp_addr, "tok-unified", "GET", "/api/capabilities", None);
    assert_eq!((s, caps_tcp["origin"].as_str(), caps_tcp["features"]["remoteAccessAdmin"].as_bool()), (200, Some("remote"), Some(false)));

    // `ssh-serve` reuses the already running daemon and exits cleanly with 0.
    let ssh_dup = Command::new(env!("CARGO_BIN_EXE_airoom-server"))
        .env("HOME", home.path())
        .current_dir(home.path())
        .arg("ssh-serve")
        .output()
        .unwrap();
    assert!(
        ssh_dup.status.success(),
        "ssh-serve should reuse running daemon: {}",
        String::from_utf8_lossy(&ssh_dup.stderr)
    );

    // A second `airoom-server` (serve) refuses to start a duplicate runtime.
    let serve_dup = Command::new(env!("CARGO_BIN_EXE_airoom-server"))
        .env("HOME", home.path())
        .current_dir(home.path())
        .args(["--listen", "127.0.0.1:0"])
        .output()
        .unwrap();
    assert!(!serve_dup.status.success());
    let err_text = String::from_utf8_lossy(&serve_dup.stderr);
    assert!(err_text.contains("already running"), "unexpected stderr: {err_text}");

    // Subscribe to live SSE on BOTH local daemon.sock and browser TCP, then mutate via ssh_sock.
    let mut local_sse = open_sse_unix(&daemon_sock);
    let mut tcp_sse = open_sse_tcp(&tcp_addr, "tok-unified");

    let (status, opened) = unix_request(
        &ssh_sock,
        "POST",
        "/api/workspaces/open",
        Some(json!({ "path": project })),
    );
    assert_eq!(status, 200, "{opened}");
    let ws_id = opened["workspace"]["id"].as_str().unwrap().to_string();

    let ev_local = next_sse_event(&mut local_sse);
    let ev_tcp = next_sse_event(&mut tcp_sse);
    assert_eq!(ev_local["type"], "workspace_opened");
    assert_eq!(ev_local["workspace"]["id"], ws_id);
    assert_eq!(ev_tcp["type"], "workspace_opened");
    assert_eq!(ev_tcp["workspace"]["id"], ws_id);

    // Local helper route works on daemon.sock and is denied on SSH and TCP.
    let resolve_target = format!("/api/workspaces/{ws_id}/project/resolve");
    let (s, resolved) = unix_request(
        &daemon_sock,
        "POST",
        &resolve_target,
        Some(json!({ "path": "hello.txt" })),
    );
    assert_eq!(s, 200, "{resolved}");
    assert_eq!(
        resolved["path"].as_str().unwrap(),
        std::fs::canonicalize(project.join("hello.txt"))
            .unwrap()
            .to_string_lossy()
    );
    assert_eq!(
        unix_request(&ssh_sock, "POST", &resolve_target, Some(json!({ "path": "hello.txt" }))).0,
        403
    );
    assert_eq!(
        tcp_request(&tcp_addr, "tok-unified", "POST", &resolve_target, Some(json!({ "path": "hello.txt" }))).0,
        403
    );

    // Clean shutdown on SIGTERM removes both sockets and allows immediate restart.
    drop(local_sse);
    drop(tcp_sse);
    let pid = primary.0.id();
    let kill_status = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .unwrap();
    assert!(kill_status.success());
    wait_until(|| primary.0.try_wait().unwrap().is_some());
    assert!(!daemon_sock.exists());
    assert!(!ssh_sock.exists());

    let _restarted = spawn_serve(home.path(), "tok-unified");
    wait_until(|| UnixStream::connect(&daemon_sock).is_ok() && UnixStream::connect(&ssh_sock).is_ok());
    let (s, list) = unix_request(&daemon_sock, "GET", "/api/workspaces", None);
    assert_eq!(s, 200);
    assert!(list
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["id"].as_str() == Some(ws_id.as_str())));
}

#[test]
fn daemon_shutdown_api_exits_cleanly_with_zero_and_notifies_systemd() {
    use airoom_core::web::daemon::{inspect_daemon_lock, DaemonLockStatus};
    use std::os::unix::net::UnixDatagram;

    let home = tempfile::tempdir().unwrap();
    let global_dir = home.path().join(".airoom");
    let daemon_sock = global_dir.join("run/daemon.sock");
    let ssh_sock = global_dir.join("ssh/server.sock");
    let notify_sock_path = home.path().join("notify.sock");
    let notify_sock = UnixDatagram::bind(&notify_sock_path).unwrap();
    notify_sock
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();

    // Launch with DISPLAY and WAYLAND_DISPLAY stripped to simulate a headless
    // or pre-login system, and attach a mock NOTIFY_SOCKET.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_airoom-server"));
    for var in airoom_core::web::SYSTEMD_SERVICE_ENV_VARS {
        cmd.env_remove(var);
    }
    let mut server = Server(
        cmd.env("HOME", home.path())
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("NOTIFY_SOCKET", &notify_sock_path)
            .current_dir(home.path())
            .args(["--listen", "127.0.0.1:0", "--token", "tok-stop"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );

    #[cfg(target_os = "linux")]
    {
        let mut buf = [0u8; 128];
        let n = notify_sock.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"READY=1");
    }

    wait_until(|| UnixStream::connect(&daemon_sock).is_ok() && UnixStream::connect(&ssh_sock).is_ok());

    let (status, remote) = unix_request(&daemon_sock, "GET", "/api/remote-access", None);
    assert_eq!(status, 200);
    let tcp_addr = remote["bind_addr"].as_str().unwrap().to_string();

    // Remote and SSH callers are denied daemon shutdown.
    assert_eq!(
        tcp_request(&tcp_addr, "tok-stop", "POST", "/api/daemon/shutdown", None).0,
        403
    );
    assert_eq!(
        unix_request(&ssh_sock, "POST", "/api/daemon/shutdown", None).0,
        403
    );

    // Local daemon socket triggers graceful shutdown with exit code 0.
    let (status, body) = unix_request(&daemon_sock, "POST", "/api/daemon/shutdown", None);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["shutting_down"], true);

    #[cfg(target_os = "linux")]
    {
        let mut buf = [0u8; 128];
        let n = notify_sock.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"STOPPING=1");
    }

    let deadline = Instant::now() + Duration::from_secs(8);
    let exit_status = loop {
        if let Some(st) = server.0.try_wait().unwrap() {
            break st;
        }
        assert!(Instant::now() < deadline, "airoom-server did not exit in time");
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(
        exit_status.success(),
        "graceful shutdown must exit 0 so Restart=on-failure does not respawn it: {exit_status}"
    );
    assert!(!daemon_sock.exists());
    assert!(!ssh_sock.exists());
    assert!(matches!(
        inspect_daemon_lock(&global_dir).unwrap(),
        DaemonLockStatus::Free
    ));
}

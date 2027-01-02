//! The memory MCP bridge pipes a CLI's stdio to airoom's private Unix socket.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};
use std::time::Duration;

#[test]
fn bridge_relays_lines_both_ways_and_exits_when_stdin_closes() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("memory");
    let listener = UnixListener::bind(&socket).unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut writer = stream;
        writer
            .write_all(format!("{{\"echo\":{}}}\n", line.trim()).as_bytes())
            .unwrap();
        // EOF from the bridge once its stdin is closed.
        let mut rest = String::new();
        assert_eq!(reader.read_line(&mut rest).unwrap(), 0);
    });

    let mut child = Command::new(env!("CARGO_BIN_EXE_airoom-server"))
        .arg("--airoom-mcp-bridge")
        .arg(&socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"{\"id\":1}\n").unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut reply = String::new();
    out.read_line(&mut reply).unwrap();
    assert_eq!(reply.trim(), "{\"echo\":{\"id\":1}}");
    drop(stdin);
    server.join().unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn bridge_fails_cleanly_without_a_server() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_airoom-server"))
        .arg("--airoom-mcp-bridge")
        .arg(dir.path().join("missing"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
}

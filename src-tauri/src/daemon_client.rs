//! Thin Unix-socket client for attaching the desktop shell to an already
//! running local `airoom` / `airoom-server` daemon (`~/.airoom/run/daemon.sock`).

use airoom_core::api::{ApiResponse, MAX_BODY_BYTES};
use airoom_core::web::daemon::{
    daemon_socket_path, inspect_daemon_lock, DaemonLockStatus,
};
#[cfg(target_os = "linux")]
use airoom_core::web::daemon::{detect_current_systemd_unit, is_valid_airoom_systemd_unit};
use anyhow::{ensure, Context, Result};
use reqwest::{Client, Method};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use tokio_util::sync::CancellationToken;

const MAX_SSE_LINE_BYTES: usize = 96 * 1024 * 1024;

pub(crate) struct DaemonClient {
    /// Used for regular API calls (no short read timeout because updates,
    /// plugin installs, and model queries can run for minutes).
    rpc: Client,
    /// Used for SSE `/api/events` (daemon sends keepalive comments every 15s).
    sse: Client,
}

impl DaemonClient {
    pub(crate) fn new(socket: PathBuf) -> Result<Self> {
        let rpc = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .unix_socket(socket.clone())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .context("Cannot build daemon RPC client")?;
        let sse = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .unix_socket(socket)
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(Duration::from_secs(45))
            .build()
            .context("Cannot build daemon SSE client")?;
        Ok(Self { rpc, sse })
    }

    /// Verify that the local daemon socket is alive and serving `Origin::Local`.
    pub(crate) async fn probe_capabilities(&self) -> Result<Value> {
        let response = self
            .rpc
            .get("http://localhost/api/capabilities")
            .timeout(Duration::from_secs(3))
            .send()
            .await?;
        ensure!(
            response.status().is_success(),
            "Daemon capabilities check returned HTTP {}",
            response.status()
        );
        let caps: Value = response.json().await?;
        ensure!(
            caps["origin"] == "local",
            "Daemon socket did not report local origin"
        );
        Ok(caps)
    }

    pub(crate) async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<String>,
    ) -> Result<ApiResponse, String> {
        if body.as_ref().is_some_and(|b| b.len() > MAX_BODY_BYTES) {
            return Ok(ApiResponse::payload_too_large());
        }
        let parsed_method: Method = method
            .parse()
            .map_err(|e| format!("Invalid HTTP method '{method}': {e}"))?;
        let mut req = self.rpc.request(parsed_method, format!("http://localhost{path}"));
        if let Some(body) = body {
            if !body.is_empty() {
                req = req.header("Content-Type", "application/json").body(body);
            }
        }
        let response = req
            .send()
            .await
            .map_err(|e| format!("Backend daemon unavailable: {e}"))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| format!("Failed reading daemon response: {e}"))?;
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text)
                .unwrap_or_else(|_| json!({ "error": text, "code": "internal" }))
        };
        Ok(ApiResponse { status, body })
    }

    pub(crate) async fn stream_events(
        &self,
        channel: Channel<Value>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        let mut response = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Ok(()),
            res = self.sse.get("http://localhost/api/events").send() => {
                res.map_err(|e| format!("Daemon event stream unavailable: {e}"))?
            }
        };
        if !response.status().is_success() {
            return Err(format!(
                "Daemon event stream returned HTTP {}",
                response.status()
            ));
        }
        channel
            .send(json!({ "connected": true }))
            .map_err(|e| e.to_string())?;
        let mut pending = Vec::new();
        loop {
            let chunk = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(()),
                res = response.chunk() => res.map_err(|e| format!("Daemon event stream interrupted: {e}"))?,
            };
            let Some(bytes) = chunk else {
                return Err("Daemon event stream closed".into());
            };
            for part in bytes.split_inclusive(|b| *b == b'\n') {
                pending.extend_from_slice(part);
                if pending.len() > MAX_SSE_LINE_BYTES {
                    return Err("Oversized daemon event".into());
                }
                if pending.ends_with(b"\n") {
                    if let Some(data) = pending.strip_prefix(b"data: ") {
                        let event: Value = serde_json::from_slice(data)
                            .map_err(|e| format!("Invalid daemon event payload: {e}"))?;
                        channel
                            .send(json!({ "event": event }))
                            .map_err(|e| e.to_string())?;
                    }
                    pending.clear();
                }
            }
        }
    }

    pub(crate) async fn open_workspace(&self, dir: &Path) -> Result<String, String> {
        let body = json!({ "path": dir.to_string_lossy() }).to_string();
        let res = self
            .request("POST", "/api/workspaces/open", Some(body))
            .await?;
        if !res.is_success() {
            return Err(extract_error(&res));
        }
        res.body["workspace"]["id"]
            .as_str()
            .map(ToOwned::to_owned)
            .ok_or_else(|| "Missing workspace id in daemon response".into())
    }

    pub(crate) async fn resolve_project_path(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        path: &str,
    ) -> Result<PathBuf, String> {
        let target = format!(
            "/api/workspaces/{}/project/resolve",
            encode_segment(workspace_id)
        );
        let body = json!({ "room_id": room_id, "path": path }).to_string();
        let reply = self.request("POST", &target, Some(body)).await?;
        if !reply.is_success() {
            return Err(extract_error(&reply));
        }
        reply.body["path"]
            .as_str()
            .map(PathBuf::from)
            .ok_or_else(|| "Missing resolved path in daemon response".into())
    }

    pub(crate) async fn plugin_picker_types(
        &self,
        id: &str,
        generation: &str,
    ) -> Result<Vec<String>, String> {
        let target = format!(
            "/api/plugins/{}/picker-types?generation={}",
            encode_segment(id),
            encode_segment(generation)
        );
        let reply = self.request("GET", &target, None).await?;
        if !reply.is_success() {
            return Err(extract_error(&reply));
        }
        let exts = reply.body["extensions"]
            .as_array()
            .ok_or_else(|| "Missing picker extensions in daemon response".to_string())?
            .iter()
            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
            .collect::<Vec<_>>();
        Ok(exts)
    }

    pub(crate) async fn request_shutdown(&self) -> Result<(), String> {
        let response = self
            .rpc
            .post("http://localhost/api/daemon/shutdown")
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .map_err(|e| format!("Failed to request daemon shutdown: {e}"))?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(format!(
                "Daemon shutdown request returned HTTP {}",
                response.status()
            ))
        }
    }
}

/// Probe and attach to an already-running local daemon without ever attempting
/// to acquire `daemon.lock`.
pub(crate) async fn attach_existing_daemon(
    global_dir: &Path,
    timeout: Duration,
) -> Result<Arc<DaemonClient>, String> {
    let socket = daemon_socket_path(global_dir);
    let client = Arc::new(
        DaemonClient::new(socket)
            .map_err(|e| format!("Failed to create daemon client: {e}"))?,
    );
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(caps) = client.probe_capabilities().await {
            let daemon_ver = caps["version"].as_str().unwrap_or("");
            if daemon_ver != env!("CARGO_PKG_VERSION") {
                eprintln!(
                    "airoom: attached to backend daemon version '{daemon_ver}' (desktop version '{}')",
                    env!("CARGO_PKG_VERSION")
                );
            }
            return Ok(client);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "No responding local airoom daemon at '{}'",
                daemon_socket_path(global_dir).display()
            ));
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
}

/// Shut down an attached backend daemon cleanly.
///
/// On Linux, when the daemon is managed by a user `airoom*.service` systemd
/// unit, stops that unit via `systemctl --user stop` so systemd never restarts
/// it and tears down the full cgroup. Falls back to `POST /api/daemon/shutdown`
/// and waits briefly for `daemon.lock` to clear.
pub(crate) async fn shutdown_attached_daemon(client: &DaemonClient, global_dir: &Path) {
    let status = match inspect_daemon_lock(global_dir) {
        Ok(DaemonLockStatus::Free) => return,
        Ok(status) => status,
        Err(_) => DaemonLockStatus::Held(None),
    };

    #[cfg(target_os = "linux")]
    if let DaemonLockStatus::Held(Some(info)) = &status {
        if let Some(unit) = info
            .systemd_unit
            .as_deref()
            .filter(|u| is_valid_airoom_systemd_unit(u))
        {
            // Verify the lock holder PID is actually the live MainPID of that
            // systemd unit before calling `systemctl stop`. This prevents an
            // isolated or test daemon running inside the unit's cgroup from
            // ever stopping the real production service.
            if systemd_unit_matches_pid(unit, info.pid).await {
                // When the desktop shell itself runs under a systemd unit (e.g.
                // airoom-tray.service with PartOf= + After=airoom-server.service),
                // use --no-block so stopping the server unit does not deadlock
                // waiting for this tray process to exit first.
                let no_block = detect_current_systemd_unit().is_some();
                if stop_systemd_unit(unit, no_block).await {
                    if !no_block {
                        wait_daemon_lock_free(global_dir, Duration::from_secs(3)).await;
                    }
                    return;
                }
            }
        }
    }

    let _ = status;
    let _ = client.request_shutdown().await;
    wait_daemon_lock_free(global_dir, Duration::from_secs(5)).await;
}

async fn wait_daemon_lock_free(global_dir: &Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        if matches!(inspect_daemon_lock(global_dir), Ok(DaemonLockStatus::Free)) {
            return;
        }
        if Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[cfg(target_os = "linux")]
async fn systemd_unit_matches_pid(unit: &str, expected_pid: u32) -> bool {
    if expected_pid == 0 {
        return false;
    }
    let mut cmd = tokio::process::Command::new("systemctl");
    cmd.args(["--user", "show", "-p", "MainPID", "--value", "--", unit]);
    let output = match tokio::time::timeout(Duration::from_secs(3), cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => out,
        _ => return false,
    };
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u32>()
        .ok()
        == Some(expected_pid)
}

#[cfg(target_os = "linux")]
async fn stop_systemd_unit(unit: &str, no_block: bool) -> bool {
    let mut cmd = tokio::process::Command::new("systemctl");
    cmd.args(["--user", "stop"]);
    if no_block {
        cmd.arg("--no-block");
    }
    cmd.args(["--", unit]);
    let timeout = if no_block {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(15)
    };
    matches!(
        tokio::time::timeout(timeout, cmd.status()).await,
        Ok(Ok(st)) if st.success()
    )
}

/// Check whether `airoom-server.service` is installed for the current account
/// and runnable (i.e. not masked) in `systemd --user`.
///
/// A `disabled` unit is still runnable when the user manually launches the
/// desktop app: disabling boot auto-start only prevents automatic activation on
/// boot, without switching manual launches to a different port/backend mode.
#[cfg(target_os = "linux")]
pub(crate) async fn is_systemd_server_runnable(global_dir: &Path) -> bool {
    let Some(home) = global_dir.parent() else {
        return false;
    };
    let is_real_home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .is_some_and(|env_home| env_home == home);
    let config_home = crate::autostart::xdg_config_home(home);
    if !crate::autostart::is_systemd_unit_installed(
        &config_home,
        crate::autostart::SERVER_UNIT,
        is_real_home,
    ) {
        return false;
    }
    matches!(
        crate::autostart::query_systemd_unit_state(crate::autostart::SERVER_UNIT)
            .await
            .as_deref(),
        Some(state) if crate::autostart::is_unit_state_runnable(state)
    )
}

#[cfg(target_os = "linux")]
pub(crate) async fn start_systemd_server_service() -> bool {
    let mut cmd = tokio::process::Command::new("systemctl");
    cmd.args(["--user", "start", "airoom-server.service"]);
    matches!(
        tokio::time::timeout(Duration::from_secs(12), cmd.status()).await,
        Ok(Ok(st)) if st.success()
    )
}

fn extract_error(reply: &ApiResponse) -> String {
    reply.body["error"]
        .as_str()
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("HTTP {}", reply.status))
}

fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use airoom_core::api::RemoteAccess;
    use airoom_core::config::ConfigStore;
    use airoom_core::runtime::AppRuntime;
    use airoom_core::web::daemon::{try_acquire_daemon_lock, DaemonHost, LockAttempt};
    use std::sync::Arc;

    #[tokio::test]
    async fn daemon_client_talks_to_daemon_host_and_recovers_across_restart() {
        let global = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("note with spaces.txt"), "hello").unwrap();

        let store = ConfigStore::with_global_dir(global.path().to_path_buf()).unwrap();
        let runtime = Arc::new(AppRuntime::with_config_store(store).unwrap());
        let remote = RemoteAccess::new(Arc::clone(&runtime), None, Arc::new(|_| None));
        let tcp = remote.start_on("127.0.0.1:0", "secret".into()).await.unwrap();

        let LockAttempt::Acquired(lock) =
            try_acquire_daemon_lock(global.path(), "airoom-server", "serve").unwrap()
        else {
            panic!("expected lock");
        };
        let host = DaemonHost::start(
            lock,
            Arc::clone(&runtime),
            None,
            Some(Arc::clone(&remote)),
            None,
        )
        .unwrap();
        let sock = host.local_socket_path().to_path_buf();

        let client = DaemonClient::new(sock.clone()).unwrap();
        let caps = client.probe_capabilities().await.unwrap();
        assert_eq!(caps["origin"], "local");
        assert_eq!(caps["features"]["remoteAccessAdmin"], true);

        let ws_id = client.open_workspace(project.path()).await.unwrap();
        let resolved = client
            .resolve_project_path(&ws_id, None, "note with spaces.txt")
            .await
            .unwrap();
        assert_eq!(
            resolved,
            std::fs::canonicalize(project.path().join("note with spaces.txt")).unwrap()
        );

        let remote_reply = client.request("GET", "/api/remote-access", None).await.unwrap();
        assert_eq!(remote_reply.status, 200);
        assert_eq!(remote_reply.body["bind_addr"], tcp.bind_addr);

        let too_big = client
            .request("POST", "/api/config", Some("x".repeat(MAX_BODY_BYTES + 1)))
            .await
            .unwrap();
        assert_eq!(too_big.status, 413);

        // Simulate daemon restart on the exact same socket path; same client recovers.
        remote.stop().await;
        host.stop_and_release().await;
        assert!(client.request("GET", "/api/workspaces", None).await.is_err());

        let LockAttempt::Acquired(lock2) =
            try_acquire_daemon_lock(global.path(), "airoom-server", "serve").unwrap()
        else {
            panic!("expected lock after release");
        };
        let host2 = DaemonHost::start(
            lock2,
            Arc::clone(&runtime),
            None,
            Some(Arc::clone(&remote)),
            None,
        )
        .unwrap();
        let list = client.request("GET", "/api/workspaces", None).await.unwrap();
        assert_eq!(list.status, 200);
        assert!(list.body.as_array().unwrap().iter().any(|w| w["id"] == ws_id));
        host2.stop_and_release().await;
    }

    #[tokio::test]
    async fn attach_only_never_creates_lock_and_shutdown_handles_live_and_free_daemon() {
        use airoom_core::web::daemon::{daemon_lock_path, inspect_daemon_lock, DaemonLockStatus};

        let global = tempfile::tempdir().unwrap();
        let err = attach_existing_daemon(global.path(), Duration::from_millis(150)).await;
        assert!(err.is_err());
        assert!(!daemon_lock_path(global.path()).exists());

        // Calling shutdown when daemon is already gone returns immediately.
        let dummy = DaemonClient::new(daemon_socket_path(global.path())).unwrap();
        shutdown_attached_daemon(&dummy, global.path()).await;
        assert!(matches!(
            inspect_daemon_lock(global.path()).unwrap(),
            DaemonLockStatus::Free
        ));

        // Calling shutdown against a live DaemonHost invokes its shutdown handler
        // and waits until daemon.lock is released.
        let store = ConfigStore::with_global_dir(global.path().to_path_buf()).unwrap();
        let runtime = Arc::new(AppRuntime::with_config_store(store).unwrap());
        let LockAttempt::Acquired(lock) =
            try_acquire_daemon_lock(global.path(), "airoom-server", "serve").unwrap()
        else {
            panic!("expected lock");
        };
        let host = Arc::new(
            DaemonHost::start(lock, Arc::clone(&runtime), None, None, None).unwrap(),
        );
        let notify = Arc::new(tokio::sync::Notify::new());
        {
            let notify = Arc::clone(&notify);
            runtime.set_shutdown_handler(Arc::new(move || {
                notify.notify_one();
            }));
        }
        let host_bg = Arc::clone(&host);
        let rt_bg = Arc::clone(&runtime);
        let stopper = tokio::spawn(async move {
            notify.notified().await;
            host_bg.stop_accepting().await;
            rt_bg.shutdown_graceful().await;
            host_bg.stop_and_release().await;
        });

        let client = attach_existing_daemon(global.path(), Duration::from_secs(2))
            .await
            .unwrap();

        // Even if the lock file records a valid systemd unit name (e.g. when a
        // child/test process ran inside airoom-server.service's cgroup), shutdown
        // must verify MainPID matches info.pid and fall back to HTTP shutdown
        // instead of stopping the real user service.
        #[cfg(target_os = "linux")]
        {
            let spoofed = serde_json::json!({
                "pid": std::process::id(),
                "binary": "airoom-server",
                "version": env!("CARGO_PKG_VERSION"),
                "mode": "serve",
                "systemd_unit": "airoom-server.service",
            });
            std::fs::write(
                daemon_lock_path(global.path()),
                serde_json::to_vec(&spoofed).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                inspect_daemon_lock(global.path()).unwrap(),
                DaemonLockStatus::Held(Some(info))
                    if info.systemd_unit.as_deref() == Some("airoom-server.service")
                        && info.pid == std::process::id()
            ));
        }

        shutdown_attached_daemon(&client, global.path()).await;
        stopper.await.unwrap();
        assert!(matches!(
            inspect_daemon_lock(global.path()).unwrap(),
            DaemonLockStatus::Free
        ));
    }
}

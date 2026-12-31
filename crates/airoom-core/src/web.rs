use crate::api::{
    dispatch, parse_json_body, ApiContext, ApiRequest, ApiResponse, Origin, RemoteAccess,
    MAX_BODY_BYTES,
};
use crate::config::ConfigStore;
use crate::error::{AiRoomError, Result};
use crate::models::RemoteServerStatus;
use crate::runtime::AppRuntime;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::time::{interval, Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub type AssetLookup = Arc<dyn Fn(&str) -> Option<(String, Vec<u8>)> + Send + Sync>;

/// Environment variables scoped to a systemd service's own main process.
/// Strip these when spawning agents, plugins, or shell tools so child processes
/// do not impersonate the parent `airoom-server.service` unit.
pub const SYSTEMD_SERVICE_ENV_VARS: &[&str] = &[
    "NOTIFY_SOCKET",
    "INVOCATION_ID",
    "SYSTEMD_EXEC_PID",
    "WATCHDOG_PID",
    "WATCHDOG_USEC",
];

const MAX_HEADER_BYTES: usize = 64 * 1024;

pub fn generate_remote_token() -> String {
    Uuid::new_v4().simple().to_string()
}

#[derive(Clone)]
pub struct WebServerHandle {
    cancel: CancellationToken,
    accept_task: Arc<tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>>,
    pub status: RemoteServerStatus,
}

impl WebServerHandle {
    pub fn stop(&self) {
        self.cancel.cancel();
    }

    pub async fn stop_and_wait(&self) {
        self.cancel.cancel();
        if let Some(handle) = self.accept_task.lock().await.take() {
            let _ = handle.await;
        }
    }
}

pub async fn start_web_server(
    runtime: Arc<AppRuntime>,
    bind_addr: &str,
    token: String,
    startup_workspace_id: Option<String>,
    assets: AssetLookup,
) -> Result<WebServerHandle> {
    let resolved_token = if token.trim().is_empty() {
        generate_remote_token()
    } else {
        token.trim().to_string()
    };

    let listener = TcpListener::bind(bind_addr).await.map_err(|e| {
        AiRoomError::Other(format!("Failed to bind remote server on {bind_addr}: {e}"))
    })?;
    let local_addr = listener.local_addr()?;
    let urls = build_access_urls(local_addr);
    let cancel = CancellationToken::new();

    let status = RemoteServerStatus {
        running: true,
        enabled: true,
        bind_addr: local_addr.to_string(),
        token: resolved_token.clone(),
        urls,
    };

    let loop_cancel = cancel.clone();
    let task = tokio::spawn(async move {
        loop {
            let accept_res = tokio::select! {
                _ = loop_cancel.cancelled() => break,
                res = listener.accept() => res,
            };
            let Ok((stream, _peer)) = accept_res else {
                continue;
            };
            let rt = Arc::clone(&runtime);
            let tok = resolved_token.clone();
            let startup_ws = startup_workspace_id.clone();
            let assets_ref = Arc::clone(&assets);
            let conn_cancel = loop_cancel.clone();
            tokio::spawn(async move {
                let _ = handle_connection(
                    stream,
                    rt,
                    ConnectionAuth::RemoteToken(&tok),
                    startup_ws,
                    None,
                    assets_ref,
                    conn_cancel,
                )
                .await;
            });
        }
    });

    Ok(WebServerHandle {
        cancel,
        accept_task: Arc::new(tokio::sync::Mutex::new(Some(task))),
        status,
    })
}

#[cfg(unix)]
pub mod daemon;

#[cfg(unix)]
mod ssh;

#[cfg(unix)]
pub use ssh::run_ssh_server;

pub(crate) enum ConnectionAuth<'a> {
    RemoteToken(&'a str),
    #[cfg(unix)]
    SshSocket,
    #[cfg(unix)]
    LocalSocket,
}

pub fn run_headless_serve(
    path: Option<PathBuf>,
    listen: &str,
    token: Option<String>,
    assets: AssetLookup,
    binary_kind: &str,
) -> Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    #[cfg(unix)]
    let daemon_lock = {
        let global_dir = ConfigStore::default_global_dir()?;
        match daemon::try_acquire_daemon_lock(&global_dir, binary_kind, "serve")? {
            daemon::LockAttempt::Acquired(lock) => lock,
            daemon::LockAttempt::Held(info) => {
                return Err(AiRoomError::Other(format!(
                    "Another airoom backend is already running ({}). Stop it before starting a second server.",
                    daemon::format_holder(info.as_ref(), &global_dir)
                )));
            }
        }
    };

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let initial_dir = match path {
        Some(p) if p.is_absolute() => p,
        Some(p) => cwd.join(p),
        None => cwd,
    };

    let runtime = Arc::new(AppRuntime::new()?.with_binary_kind(binary_kind));
    let restart_flag = Arc::new(AtomicBool::new(false));
    let shutdown_notify = Arc::new(Notify::new());
    {
        let flag = Arc::clone(&restart_flag);
        let notify = Arc::clone(&shutdown_notify);
        runtime.set_restart_handler(Arc::new(move || {
            flag.store(true, Ordering::SeqCst);
            notify.notify_one();
        }));
    }
    {
        let notify = Arc::clone(&shutdown_notify);
        runtime.set_shutdown_handler(Arc::new(move || {
            notify.notify_one();
        }));
    }

    let startup_workspace_id = runtime
        .open_workspace(&initial_dir)
        .ok()
        .map(|snap| snap.workspace.id);

    let mut cfg = runtime.get_global_config()?;
    let resolved_token = token
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            if cfg.remote_access.token.trim().is_empty() {
                None
            } else {
                Some(cfg.remote_access.token.clone())
            }
        })
        .unwrap_or_else(generate_remote_token);
    if cfg.remote_access.token != resolved_token {
        cfg.remote_access.token = resolved_token.clone();
        let _ = runtime.save_global_config(cfg);
    }

    let remote = RemoteAccess::new(
        Arc::clone(&runtime),
        startup_workspace_id.clone(),
        Arc::clone(&assets),
    );

    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async move {
        let status = remote.start_on(listen, resolved_token).await?;
        runtime.start_connectors();

        #[cfg(unix)]
        let daemon_host = daemon::DaemonHost::start(
            daemon_lock,
            Arc::clone(&runtime),
            startup_workspace_id,
            Some(Arc::clone(&remote)),
            None,
        )?;

        println!("airoom remote web server listening on {}", status.bind_addr);
        for url in &status.urls {
            println!("  URL:   {url}");
        }
        println!("  Token: {}", status.token);
        #[cfg(unix)]
        println!("  Daemon: {}", daemon_host.local_socket_path().display());
        println!("Press Ctrl+C to stop.");
        #[cfg(unix)]
        daemon::notify_systemd("READY=1");

        tokio::select! {
            _ = wait_for_shutdown_signal() => {}
            _ = shutdown_notify.notified() => {}
        }
        #[cfg(unix)]
        daemon::notify_systemd("STOPPING=1");
        remote.stop().await;
        #[cfg(unix)]
        daemon_host.stop_accepting().await;
        runtime.shutdown_graceful().await;
        #[cfg(unix)]
        daemon_host.stop_and_release().await;
        Ok::<(), AiRoomError>(())
    })?;
    drop(rt);

    if restart_flag.load(Ordering::SeqCst) {
        reexec_current_binary()?;
    }
    Ok(())
}

fn reexec_current_binary() -> Result<()> {
    let exe = std::env::current_exe()?;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(&exe).args(&args).exec();
        Err(AiRoomError::Other(format!(
            "Failed to restart '{}': {err}",
            exe.display()
        )))
    }
    #[cfg(not(unix))]
    {
        std::process::Command::new(&exe).args(&args).spawn()?;
        std::process::exit(0);
    }
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        match sigterm {
            Some(ref mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            None => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn build_access_urls(addr: SocketAddr) -> Vec<String> {
    let port = addr.port();
    let mut urls = Vec::new();
    match addr.ip() {
        IpAddr::V4(v4) if v4.is_unspecified() => {
            urls.push(format!("http://127.0.0.1:{port}"));
            for lan_ip in detect_all_lan_ips() {
                if !lan_ip.is_loopback() {
                    let url = format!("http://{lan_ip}:{port}");
                    if !urls.contains(&url) {
                        urls.push(url);
                    }
                }
            }
        }
        IpAddr::V6(v6) if v6.is_unspecified() => {
            urls.push(format!("http://127.0.0.1:{port}"));
            for lan_ip in detect_all_lan_ips() {
                if !lan_ip.is_loopback() {
                    let url = format!("http://{lan_ip}:{port}");
                    if !urls.contains(&url) {
                        urls.push(url);
                    }
                }
            }
        }
        ip => {
            urls.push(format!("http://{ip}:{port}"));
        }
    }
    urls
}

fn detect_all_lan_ips() -> Vec<IpAddr> {
    let mut ips = Vec::new();
    #[cfg(target_os = "linux")]
    if let Ok(out) = std::process::Command::new("ip")
        .args(["-4", "-o", "addr", "show", "up", "scope", "global"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                // Format: "2: eno1    inet 192.168.130.224/24 brd ..."
                let mut tokens = line.split_whitespace();
                while let Some(tok) = tokens.next() {
                    if tok == "inet" {
                        if let Some(cidr) = tokens.next() {
                            if let Some((ip_str, _)) = cidr.split_once('/') {
                                if let Ok(ip) = ip_str.parse::<IpAddr>() {
                                    if !ips.contains(&ip) {
                                        ips.push(ip);
                                    }
                                }
                            }
                        }
                        break;
                    }
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("ifconfig").output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("inet ") {
                    if let Some(ip_str) = rest.split_whitespace().next() {
                        if let Ok(ip) = ip_str.parse::<IpAddr>() {
                            if !ip.is_loopback() && !ips.contains(&ip) {
                                ips.push(ip);
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(primary) = detect_primary_lan_ip() {
        if !ips.contains(&primary) {
            ips.push(primary);
        }
    }
    ips
}

fn detect_primary_lan_ip() -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    Some(sock.local_addr().ok()?.ip())
}

struct ParsedRequest {
    method: String,
    raw_target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
    /// The declared body exceeded `MAX_BODY_BYTES` and was not read.
    too_large: bool,
}

async fn read_http_request(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> Result<Option<ParsedRequest>> {
    let mut reader = BufReader::new(stream);
    let mut req_line = String::new();
    let n = reader.read_line(&mut req_line).await?;
    if n == 0 {
        return Ok(None);
    }
    let req_line = req_line.trim_end_matches(&['\r', '\n'][..]);
    let mut parts = req_line.split_whitespace();
    let Some(method) = parts.next() else {
        return Ok(None);
    };
    let Some(raw_target) = parts.next() else {
        return Ok(None);
    };
    let method = method.to_ascii_uppercase();
    let raw_target = raw_target.to_string();

    let mut headers = HashMap::new();
    let mut header_bytes = n;
    loop {
        let mut line = String::new();
        let len = reader.read_line(&mut line).await?;
        if len == 0 {
            break;
        }
        header_bytes += len;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(AiRoomError::InvalidInput("HTTP headers too large".into()));
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let too_large = content_len > MAX_BODY_BYTES;
    let mut body = Vec::new();
    if content_len > 0 && !too_large {
        body.resize(content_len, 0);
        reader.read_exact(&mut body).await?;
    }

    Ok(Some(ParsedRequest {
        method,
        raw_target,
        headers,
        body,
        too_large,
    }))
}

pub(crate) async fn handle_connection(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    runtime: Arc<AppRuntime>,
    auth: ConnectionAuth<'_>,
    startup_workspace_id: Option<String>,
    remote_access: Option<Arc<RemoteAccess>>,
    assets: AssetLookup,
    cancel: CancellationToken,
) -> Result<()> {
    let Some(req) = read_http_request(&mut stream).await? else {
        return Ok(());
    };

    if req.method == "OPTIONS" {
        return write_response(
            &mut stream,
            204,
            "No Content",
            "text/plain",
            b"",
            &[],
        )
        .await;
    }

    let raw_path = req
        .raw_target
        .split_once('?')
        .map_or(req.raw_target.as_str(), |(path, _)| path);

    if req.method == "GET" && raw_path == "/api/health" {
        let requires_auth = matches!(auth, ConnectionAuth::RemoteToken(_));
        return write_json(&mut stream, 200, &json!({ "ok": true, "requires_auth": requires_auth })).await;
    }

    if !raw_path.starts_with("/api/") {
        if req.method != "GET" && req.method != "HEAD" {
            return write_json(&mut stream, 405, &json!({ "error": "Method not allowed" })).await;
        }
        let lookup_path = if raw_path == "/" {
            "index.html"
        } else {
            raw_path.trim_start_matches('/')
        };
        if let Some((mime, bytes)) = assets(lookup_path).or_else(|| {
            if !lookup_path.contains('.') {
                assets("index.html")
            } else {
                None
            }
        }) {
            return write_response(
                &mut stream,
                200,
                "OK",
                &mime,
                if req.method == "HEAD" { &[] } else { &bytes },
                &[("Cache-Control", "no-cache")],
            )
            .await;
        }
        return write_json(&mut stream, 404, &json!({ "error": "Asset not found" })).await;
    }

    if req.too_large {
        return write_api(&mut stream, ApiResponse::payload_too_large()).await;
    }

    if req.method == "POST" && raw_path == "/api/connectors/feishu/webhook" {
        let response = match parse_json_body::<Value>(&req.body) {
            Ok(payload) => match runtime.handle_feishu_webhook(payload).await {
                Ok(val) => ApiResponse::ok(val),
                Err(err) => err.into(),
            },
            Err(err) => err.into(),
        };
        return write_api(&mut stream, response).await;
    }

    let (origin, ctx_remote) = match auth {
        ConnectionAuth::RemoteToken(token) => {
            if !is_authorized(&req.headers, token) {
                return write_api(&mut stream, ApiResponse::unauthorized()).await;
            }
            (Origin::Remote, None)
        }
        #[cfg(unix)]
        ConnectionAuth::SshSocket => (Origin::Ssh, None),
        #[cfg(unix)]
        ConnectionAuth::LocalSocket => (Origin::Local, remote_access),
    };

    if req.method == "GET" && raw_path == "/api/events" {
        return stream_sse_events(stream, runtime, cancel).await;
    }

    let ctx = ApiContext {
        runtime,
        startup_workspace_id,
        remote_access: ctx_remote,
        origin,
    };
    let response = dispatch(
        &ctx,
        ApiRequest::from_target(&req.method, &req.raw_target, &req.body),
    )
    .await;
    write_api(&mut stream, response).await
}

async fn write_api(
    stream: &mut (impl tokio::io::AsyncWrite + Unpin),
    response: ApiResponse,
) -> Result<()> {
    write_json(stream, response.status, &response.body).await
}

async fn stream_sse_events(
    mut stream: impl tokio::io::AsyncWrite + Unpin,
    runtime: Arc<AppRuntime>,
    cancel: CancellationToken,
) -> Result<()> {
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\n\r\n: connected\n\n";
    stream.write_all(header.as_bytes()).await?;
    stream.flush().await?;

    let mut rx = runtime.subscribe();
    let mut ping = interval(Duration::from_secs(15));
    ping.tick().await;

    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = ping.tick() => {
                if stream.write_all(b": keepalive\n\n").await.is_err() {
                    break;
                }
                let _ = stream.flush().await;
            }
            ev_res = rx.recv() => {
                match ev_res {
                    Ok(ev) => {
                        if let Ok(payload) = serde_json::to_string(&ev) {
                            let frame = format!("data: {payload}\n\n");
                            if stream.write_all(frame.as_bytes()).await.is_err() {
                                break;
                            }
                            let _ = stream.flush().await;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
    Ok(())
}

fn is_authorized(headers: &HashMap<String, String>, expected_token: &str) -> bool {
    if expected_token.is_empty() {
        return false;
    }
    if let Some(auth) = headers.get("authorization") {
        if let Some(bearer) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")) {
            return constant_time_eq(bearer.trim().as_bytes(), expected_token.as_bytes());
        }
    }
    if let Some(custom) = headers.get("x-airoom-token") {
        return constant_time_eq(custom.trim().as_bytes(), expected_token.as_bytes());
    }
    false
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn write_json(stream: &mut (impl tokio::io::AsyncWrite + Unpin), status: u16, value: &Value) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Internal Server Error",
    };
    write_response(
        stream,
        status,
        reason,
        "application/json; charset=utf-8",
        &body,
        &[("Cache-Control", "no-store")],
    )
    .await
}

async fn write_response(
    stream: &mut (impl tokio::io::AsyncWrite + Unpin),
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Authorization, Content-Type, X-Airoom-Token\r\nAccess-Control-Allow-Methods: GET, POST, PUT, DELETE, OPTIONS\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    if !body.is_empty() {
        stream.write_all(body).await?;
    }
    stream.flush().await?;
    Ok(())
}

use crate::error::{AiRoomError, Result};
use crate::models::{
    CreateRoomInput, FeishuConfig, GlobalConfig, RemoteServerStatus, Room, SendImageInput,
    UploadProjectFileInput, UpsertAgentInput,
};
use crate::runtime::AppRuntime;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::time::{interval, Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub type AssetLookup = Arc<dyn Fn(&str) -> Option<(String, Vec<u8>)> + Send + Sync>;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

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
                let _ = handle_connection(stream, rt, Some(&tok), startup_ws, assets_ref, conn_cancel).await;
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
mod ssh;

#[cfg(unix)]
pub use ssh::run_ssh_server;

pub fn run_headless_serve(
    path: Option<PathBuf>,
    listen: &str,
    token: Option<String>,
    assets: AssetLookup,
    binary_kind: &str,
) -> Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let initial_dir = match path {
        Some(p) if p.is_absolute() => p,
        Some(p) => cwd.join(p),
        None => cwd,
    };

    let runtime = Arc::new(AppRuntime::new()?.with_binary_kind(binary_kind));
    let restart_flag = Arc::new(AtomicBool::new(false));
    let restart_notify = Arc::new(Notify::new());
    {
        let flag = Arc::clone(&restart_flag);
        let notify = Arc::clone(&restart_notify);
        runtime.set_restart_handler(Arc::new(move || {
            flag.store(true, Ordering::SeqCst);
            notify.notify_waiters();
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

    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async move {
        runtime.start_connectors();
        let handle = start_web_server(
            runtime,
            listen,
            resolved_token,
            startup_workspace_id,
            assets,
        )
        .await?;

        println!("airoom remote web server listening on {}", handle.status.bind_addr);
        for url in &handle.status.urls {
            println!("  URL:   {url}");
        }
        println!("  Token: {}", handle.status.token);
        println!("Press Ctrl+C to stop.");

        tokio::select! {
            _ = wait_for_shutdown_signal() => {}
            _ = restart_notify.notified() => {}
        }
        handle.stop_and_wait().await;
        Ok::<(), AiRoomError>(())
    })?;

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
    if content_len > MAX_BODY_BYTES {
        return Err(AiRoomError::InvalidInput("Request body too large".into()));
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body).await?;
    }

    Ok(Some(ParsedRequest {
        method,
        raw_target,
        headers,
        body,
    }))
}

async fn handle_connection(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    runtime: Arc<AppRuntime>,
    token: Option<&str>,
    startup_workspace_id: Option<String>,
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

    let (raw_path, query_str) = req
        .raw_target
        .split_once('?')
        .unwrap_or((req.raw_target.as_str(), ""));
    let query = parse_query(query_str);

    #[cfg(unix)]
    if token.is_none() {
        if req.method == "GET" && raw_path == "/api/ssh/info" {
            return write_json(&mut stream, 200, &ssh::server_info()).await;
        }
        if raw_path.starts_with("/api/update/") {
            return write_json(&mut stream, 403, &json!({ "error": "SSH server is managed by the desktop app" })).await;
        }
    }
    if req.method == "GET" && raw_path == "/api/health" {
        return write_json(&mut stream, 200, &json!({ "ok": true, "requires_auth": true })).await;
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

    if req.method == "POST" && raw_path == "/api/connectors/feishu/webhook" {
        let payload: Value = match parse_json_body(&req.body) {
            Ok(v) => v,
            Err(err) => {
                return write_json(&mut stream, 400, &json!({ "error": err.to_string() })).await;
            }
        };
        return match runtime.handle_feishu_webhook(payload).await {
            Ok(val) => write_json(&mut stream, 200, &val).await,
            Err(AiRoomError::Permission(msg)) => {
                write_json(&mut stream, 403, &json!({ "error": msg })).await
            }
            Err(AiRoomError::InvalidInput(msg)) => {
                write_json(&mut stream, 400, &json!({ "error": msg })).await
            }
            Err(err) => write_json(&mut stream, 500, &json!({ "error": err.to_string() })).await,
        };
    }

    if token.is_some_and(|token| !is_authorized(&req.headers, token)) {
        return write_json(&mut stream, 401, &json!({ "error": "Unauthorized" })).await;
    }

    if req.method == "GET" && raw_path == "/api/events" {
        return stream_sse_events(stream, runtime, cancel).await;
    }

    match dispatch_api(
        &req.method,
        raw_path,
        &query,
        &req.body,
        &runtime,
        startup_workspace_id,
    )
    .await
    {
        Ok((status, val)) => write_json(&mut stream, status, &val).await,
        Err(AiRoomError::NotFound(msg)) => write_json(&mut stream, 404, &json!({ "error": msg })).await,
        Err(AiRoomError::InvalidInput(msg)) => write_json(&mut stream, 400, &json!({ "error": msg })).await,
        Err(err) => write_json(&mut stream, 500, &json!({ "error": err.to_string() })).await,
    }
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

async fn dispatch_api(
    method: &str,
    path: &str,
    query: &HashMap<String, String>,
    body: &[u8],
    runtime: &Arc<AppRuntime>,
    startup_workspace_id: Option<String>,
) -> Result<(u16, Value)> {
    let segs: Vec<String> = path
        .trim_start_matches('/')
        .split('/')
        .map(percent_decode)
        .collect();

    match (method, segs.as_slice()) {
        ("GET",[a,b]) if a=="api" && b=="plugins" => Ok((200,runtime.plugins().list())),
        ("POST",[a,b,id,action]) if a=="api" && b=="plugins" => {
            if action == "request" {
                let request = parse_json_body(body)?;
                return Ok((200, runtime.panel_request(id, request, false).await?));
            }
            let (host,id,action)=(runtime.plugins().clone(),id.clone(),action.clone());
            let package=if body.is_empty(){None} else {Some(parse_json_body::<String>(body)?)};
            let value=host.dispatch(id, action, package).await?;
            Ok((200,value))
        }
        ("GET", [a, b, c]) if a == "api" && b == "auth" && c == "verify" => {
            Ok((200, json!({ "ok": true })))
        }
        ("GET", [a, b]) if a == "api" && b == "active_work" => {
            Ok((200, serde_json::to_value(runtime.active_work()?)?))
        }
        ("GET", [a, b]) if a == "api" && b == "active_bmad_updates" => {
            Ok((200, serde_json::to_value(runtime.active_bmad_updates()?)?))
        }
        ("GET", [a, b]) if a == "api" && b == "workspaces" => {
            let list = runtime.list_workspaces()?;
            Ok((200, serde_json::to_value(list)?))
        }
        ("GET", [a, b]) if a == "api" && b == "startup_workspace_id" => {
            Ok((200, serde_json::to_value(startup_workspace_id)?))
        }
        ("POST", [a, b, c]) if a == "api" && b == "workspaces" && c == "open" => {
            #[derive(Deserialize)]
            struct Body {
                path: String,
            }
            let req: Body = parse_json_body(body)?;
            let snap = runtime.open_workspace(Path::new(&req.path))?;
            Ok((200, serde_json::to_value(snap)?))
        }
        ("POST", [a, b, c]) if a == "api" && b == "workspaces" && c == "reorder" => {
            #[derive(Deserialize)]
            struct Body {
                ordered_ids: Vec<String>,
            }
            let req: Body = parse_json_body(body)?;
            let list = runtime.reorder_workspaces(req.ordered_ids)?;
            Ok((200, serde_json::to_value(list)?))
        }
        ("GET", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "snapshot" => {
            let snap = runtime.get_workspace_snapshot(ws_id)?;
            Ok((200, serde_json::to_value(snap)?))
        }
        ("GET", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "activity" => {
            let activity = runtime.get_workspace_activity(ws_id)?;
            Ok((200, serde_json::to_value(activity)?))
        }
        ("POST", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "hardware" => {
            #[derive(Deserialize)]
            struct Body {
                room_id: Option<String>,
                request: Value,
            }
            let req: Body = parse_json_body(body)?;
            let result = runtime.hardware_query(ws_id, req.room_id.as_deref(), req.request).await?;
            Ok((200, result))
        }
        ("GET", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "project" => {
            let room_id = query.get("room_id").filter(|s| !s.is_empty()).map(String::as_str);
            let listing = runtime.list_project_directory_in_room(
                ws_id,
                room_id,
                query.get("path").map(String::as_str),
            )?;
            Ok((200, serde_json::to_value(listing)?))
        }
        ("GET", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "project" && e == "file" =>
        {
            let room_id = query.get("room_id").filter(|s| !s.is_empty()).map(String::as_str);
            let preview = runtime.read_project_file_in_room(
                ws_id,
                room_id,
                query.get("path").map(String::as_str).unwrap_or(""),
            )?;
            Ok((200, serde_json::to_value(preview)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "project" && e == "upload" =>
        {
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                room_id: Option<String>,
                target_dir: String,
                files: Vec<UploadProjectFileInput>,
            }
            let req: Body = parse_json_body(body)?;
            let saved = runtime.save_uploaded_project_files_in_room(
                ws_id,
                req.room_id.as_deref(),
                &req.target_dir,
                req.files,
            )?;
            Ok((200, serde_json::to_value(saved)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "project" && e == "entry" =>
        {
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                room_id: Option<String>,
                parent_dir: String,
                name: String,
                is_dir: bool,
            }
            let req: Body = parse_json_body(body)?;
            let entry = runtime.create_project_entry_in_room(
                ws_id,
                req.room_id.as_deref(),
                &req.parent_dir,
                &req.name,
                req.is_dir,
            )?;
            Ok((200, serde_json::to_value(entry)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "project" && e == "rename" =>
        {
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                room_id: Option<String>,
                path: String,
                new_name: String,
            }
            let req: Body = parse_json_body(body)?;
            let entry = runtime.rename_project_entry_in_room(
                ws_id,
                req.room_id.as_deref(),
                &req.path,
                &req.new_name,
            )?;
            Ok((200, serde_json::to_value(entry)?))
        }
        ("DELETE", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "project" && e == "entry" =>
        {
            let room_id = query.get("room_id").filter(|s| !s.is_empty()).map(String::as_str);
            let path = query.get("path").map(String::as_str).unwrap_or("");
            runtime.delete_project_entry_in_room(ws_id, room_id, path)?;
            Ok((200, json!({ "ok": true })))
        }
        ("DELETE", [a, b, ws_id]) if a == "api" && b == "workspaces" => {
            runtime.remove_workspace(ws_id)?;
            Ok((200, json!({ "ok": true })))
        }
        ("POST", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "color" => {
            #[derive(Deserialize)]
            struct Body {
                color: String,
            }
            let req: Body = parse_json_body(body)?;
            let ws = runtime.set_workspace_color(ws_id, req.color)?;
            Ok((200, serde_json::to_value(ws)?))
        }
        ("GET", [a, b]) if a == "api" && b == "agent-templates" => {
            let language = query.get("language").map(String::as_str).unwrap_or("en");
            let templates = runtime.agent_templates(language)?;
            Ok((200, serde_json::to_value(templates)?))
        }
        ("GET", [a, b, provider_id, d]) if a == "api" && b == "providers" && d == "quota" => {
            let quota = runtime.account_quota(provider_id).await?;
            Ok((200, serde_json::to_value(quota)?))
        }
        ("GET", [a, b, provider_id, d]) if a == "api" && b == "providers" && d == "models" => {
            let models = runtime.list_provider_models(provider_id).await?;
            Ok((200, serde_json::to_value(models)?))
        }
        ("POST", [a, b]) if a == "api" && b == "skills" => {
            let result = runtime.manage_skills(parse_json_body(body)?).await?;
            Ok((200, serde_json::to_value(result)?))
        }
        ("GET", [a, b]) if a == "api" && b == "config" => {
            let cfg = runtime.get_global_config()?;
            Ok((200, serde_json::to_value(cfg)?))
        }
        ("POST", [a, b]) if a == "api" && b == "config" => {
            let cfg: GlobalConfig = parse_json_body(body)?;
            runtime.save_global_config(cfg)?;
            Ok((200, json!({ "ok": true })))
        }
        ("GET", [a, b, ws_id, d, room_id, f])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "bmad" =>
        {
            if let Some(id) = query.get("archived") {
                return Ok((200, serde_json::to_value(runtime.bmad_archived_task(ws_id, room_id, id)?)?));
            }
            if let Some(before) = query.get("before") {
                return Ok((200, serde_json::to_value(runtime.bmad_history(ws_id, room_id, before)?)?));
            }
            Ok((200, serde_json::to_value(runtime.bmad_tasks(ws_id, room_id)?)?))
        }
        ("POST", [a, b, ws_id, d, room_id, f])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "bmad" =>
        {
            runtime.bmad_command(ws_id, room_id, parse_json_body(body)?)?;
            Ok((200, json!({ "ok": true })))
        }
        ("GET", [a, b, ws_id, d, room_id, f])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "messages" =>
        {
            let limit = query
                .get("limit")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(100);
            let anchor = query.get("anchor").map(String::as_str);
            let msgs = runtime.list_messages_with_anchor(ws_id, room_id, limit, anchor)?;
            Ok((200, serde_json::to_value(msgs)?))
        }
        ("GET", [a, b, ws_id, d, room_id, f])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "input-history" =>
        {
            let before = query.get("before").map(String::as_str).unwrap_or("");
            let history = runtime.list_input_history(ws_id, room_id, before)?;
            Ok((200, serde_json::to_value(history)?))
        }
        ("GET", [a, b, ws_id, d, room_id, f])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "search" =>
        {
            let q = query.get("query").map(String::as_str).unwrap_or("");
            let before = query.get("before").map(String::as_str);
            let limit = query.get("limit").and_then(|s| s.parse().ok()).unwrap_or(30);
            let hits = runtime.search_room_messages(ws_id, room_id, q, before, limit)?;
            Ok((200, serde_json::to_value(hits)?))
        }
        ("POST", [a, b, ws_id, d, room_id, f])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "messages" =>
        {
            #[derive(Deserialize)]
            struct Body {
                content: String,
                #[serde(default)]
                reply_to_id: Option<String>,
                #[serde(default)]
                images: Vec<SendImageInput>,
            }
            let req: Body = parse_json_body(body)?;
            let msg = runtime
                .send_message_with_images(ws_id, room_id, &req.content, req.images, req.reply_to_id)
                .await?;
            Ok((200, serde_json::to_value(msg)?))
        }
        ("POST", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "agents" => {
            let input: UpsertAgentInput = parse_json_body(body)?;
            let agent = runtime.upsert_agent(ws_id, input)?;
            Ok((200, serde_json::to_value(agent)?))
        }
        ("POST", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "agent-groups" => {
            #[derive(Deserialize)]
            struct Body {
                name: String,
            }
            let req: Body = parse_json_body(body)?;
            let group = runtime.create_agent_group(ws_id, &req.name)?;
            Ok((200, serde_json::to_value(group)?))
        }
        ("PUT", [a, b, ws_id, d, group_id])
            if a == "api" && b == "workspaces" && d == "agent-groups" =>
        {
            #[derive(Deserialize)]
            struct Body {
                name: String,
            }
            let req: Body = parse_json_body(body)?;
            let group = runtime.rename_agent_group(ws_id, group_id, &req.name)?;
            Ok((200, serde_json::to_value(group)?))
        }
        ("DELETE", [a, b, ws_id, d, group_id])
            if a == "api" && b == "workspaces" && d == "agent-groups" =>
        {
            runtime.delete_agent_group(ws_id, group_id)?;
            Ok((200, json!({ "ok": true })))
        }
        ("POST", [a, b, ws_id, d, agent_id, f])
            if a == "api" && b == "workspaces" && d == "agents" && f == "group" =>
        {
            #[derive(Deserialize)]
            struct Body {
                group_id: Option<String>,
                before_id: Option<String>,
            }
            let req: Body = parse_json_body(body)?;
            let agent = runtime.assign_agent_to_group(
                ws_id,
                agent_id,
                req.group_id.as_deref(),
                req.before_id.as_deref(),
            )?;
            Ok((200, serde_json::to_value(agent)?))
        }
        ("DELETE", [a, b, ws_id, d, agent_id])
            if a == "api" && b == "workspaces" && d == "agents" =>
        {
            runtime.delete_agent(ws_id, agent_id)?;
            Ok((200, json!({ "ok": true })))
        }
        ("POST", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "extension-records" => {
            let result = runtime.extension_records(ws_id, parse_json_body(body)?)?;
            Ok((200, serde_json::to_value(result)?))
        }
        ("GET", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "usage" && e == "24h" =>
        {
            Ok((200, serde_json::to_value(runtime.api_usage_24h(ws_id)?)?))
        }
        ("GET", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "usage" => {
            let since = query.get("since").map(|s| s.parse::<i64>()).transpose()
                .map_err(|_| AiRoomError::InvalidInput("Invalid usage timestamp".into()))?
                .unwrap_or(0);
            Ok((200, serde_json::to_value(runtime.api_usage(ws_id, since)?)?))
        }
        ("GET", [a, b, ws_id, d, agent_id, f])
            if a == "api" && b == "workspaces" && d == "agents" && f == "traces" =>
        {
            let room_id = query.get("room_id").filter(|s| !s.is_empty()).map(String::as_str);
            let limit = query
                .get("limit")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(20);
            let traces = runtime.list_agent_traces(ws_id, agent_id, room_id, limit)?;
            Ok((200, serde_json::to_value(traces)?))
        }
        ("POST", [a, b, ws_id, d, agent_id, f, trace_id, g])
            if a == "api"
                && b == "workspaces"
                && d == "agents"
                && f == "traces"
                && g == "cancel" =>
        {
            let _ = agent_id;
            let canceled = runtime.cancel_agent_trace(ws_id, trace_id)?;
            Ok((200, json!({ "canceled": canceled })))
        }
        ("DELETE", [a, b, ws_id, d, agent_id, f])
            if a == "api" && b == "workspaces" && d == "agents" && f == "traces" =>
        {
            let trace_id = query
                .get("trace_id")
                .filter(|s| !s.is_empty())
                .map(String::as_str);
            let deleted = runtime.clear_agent_traces(ws_id, agent_id, trace_id)?;
            Ok((200, json!({ "deleted": deleted })))
        }
        ("GET", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "rooms" => {
            Ok((200, serde_json::to_value(runtime.list_rooms(ws_id)?)?))
        }
        ("POST", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "rooms" => {
            let input: CreateRoomInput = parse_json_body(body)?;
            let room = runtime.create_room(ws_id, input)?;
            Ok((200, serde_json::to_value(room)?))
        }
        ("PUT", [a, b, ws_id, d]) if a == "api" && b == "workspaces" && d == "rooms" => {
            let room: Room = parse_json_body(body)?;
            let updated = runtime.update_room(ws_id, room)?;
            Ok((200, serde_json::to_value(updated)?))
        }
        ("DELETE", [a, b, ws_id, d, room_id])
            if a == "api" && b == "workspaces" && d == "rooms" =>
        {
            runtime.delete_room(ws_id, room_id)?;
            Ok((200, json!({ "ok": true })))
        }
        ("POST", [a, b, ws_id, d, room_id, f])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "paused" =>
        {
            #[derive(Deserialize)]
            struct Body {
                paused: bool,
            }
            let req: Body = parse_json_body(body)?;
            let room = runtime.set_room_paused(ws_id, room_id, req.paused)?;
            Ok((200, serde_json::to_value(room)?))
        }
        ("POST", [a, b, ws_id, d, room_id, f])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "cancel" =>
        {
            let canceled = runtime.cancel_room(ws_id, room_id)?;
            Ok((200, json!({ "canceled": canceled })))
        }
        ("POST", [a, b, ws_id, d, room_id, f, g])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "worktree" && g == "bind" =>
        {
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                branch_name: Option<String>,
            }
            let req: Body = if body.is_empty() {
                Body { branch_name: None }
            } else {
                parse_json_body(body)?
            };
            let room = runtime.bind_room_worktree(ws_id, room_id, req.branch_name)?;
            Ok((200, serde_json::to_value(room)?))
        }
        ("POST", [a, b, ws_id, d, room_id, f, g])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "worktree" && g == "unbind" =>
        {
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                remove_files: bool,
                #[serde(default)]
                force: bool,
            }
            let req: Body = parse_json_body(body)?;
            let room = runtime.unbind_room_worktree(ws_id, room_id, req.remove_files, req.force)?;
            Ok((200, serde_json::to_value(room)?))
        }
        ("POST", [a, b, ws_id, d, room_id, f, g])
            if a == "api" && b == "workspaces" && d == "rooms" && f == "worktree" && g == "merge" =>
        {
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                commit_message: Option<String>,
            }
            let req: Body = if body.is_empty() {
                Body { commit_message: None }
            } else {
                parse_json_body(body)?
            };
            let res = runtime.merge_room_worktree(ws_id, room_id, req.commit_message)?;
            Ok((200, serde_json::to_value(res)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "git" && e == "action" =>
        {
            #[derive(Deserialize)]
            struct Body {
                room_id: Option<String>,
                repo: String,
                request: crate::git::panel::GitAction,
            }
            let req: Body = parse_json_body(body)?;
            let result = runtime
                .git_action(ws_id, req.room_id.as_deref(), req.repo, req.request)
                .await?;
            Ok((200, serde_json::to_value(result)?))
        }
        ("GET", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "git" && e == "status" =>
        {
            let room_id = query.get("room_id").filter(|s| !s.is_empty()).map(String::as_str);
            let st = runtime.get_git_status(ws_id, room_id)?;
            Ok((200, serde_json::to_value(st)?))
        }
        ("GET", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "git" && e == "diff" =>
        {
            let room_id = query.get("room_id").filter(|s| !s.is_empty()).map(String::as_str);
            let path = query.get("path").map(String::as_str).unwrap_or("");
            let diff = runtime.get_git_diff(ws_id, room_id, path)?;
            Ok((200, serde_json::to_value(diff)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "git" && e == "commit" =>
        {
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                room_id: Option<String>,
                message: String,
            }
            let req: Body = parse_json_body(body)?;
            let out = runtime.commit_room_changes(ws_id, req.room_id.as_deref(), &req.message)?;
            Ok((200, json!({ "output": out })))
        }
        ("POST", [a, b, ws_id, d, approval_id])
            if a == "api" && b == "workspaces" && d == "interactions" =>
        {
            #[derive(Deserialize)]
            struct Body {
                approved: bool,
                #[serde(default)]
                selected_option: Option<String>,
            }
            let req: Body = parse_json_body(body)?;
            runtime.resolve_interaction(ws_id, approval_id, req.approved, req.selected_option)?;
            Ok((200, json!({ "ok": true })))
        }
        ("GET", [a, b]) if a == "api" && b == "search" => {
            let ws_id = query
                .get("workspace_id")
                .filter(|s| !s.is_empty())
                .map(String::as_str);
            let q = query.get("query").map(String::as_str).unwrap_or("");
            let limit = query
                .get("limit")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(30);
            let hits = runtime.search_messages(ws_id, q, limit)?;
            Ok((200, serde_json::to_value(hits)?))
        }
        ("GET", [a, b, c]) if a == "api" && b == "serial" && c == "ports" => {
            let ports = runtime.list_serial_ports()?;
            Ok((200, serde_json::to_value(ports)?))
        }
        ("GET", [a, b, c]) if a == "api" && b == "serial" && c == "monitor_supported" => {
            Ok((200, json!(runtime.serial_monitor_supported())))
        }
        ("POST", [a, b, ws_id, d, e, f])
            if a == "api" && b == "workspaces" && d == "serial" && e == "monitor" && f == "stop" =>
        {
            #[derive(Deserialize)]
            struct Body {
                session_id: String,
            }
            let req: Body = parse_json_body(body)?;
            runtime.stop_serial_monitor(ws_id, &req.session_id).await?;
            Ok((200, json!({ "ok": true })))
        }
        ("POST", [a, b, ws_id, d, e, f])
            if a == "api" && b == "workspaces" && d == "serial" && e == "monitor" && f == "start" =>
        {
            #[derive(Deserialize)]
            struct Body {
                port_name: String,
                baud_rate: u32,
            }
            let req: Body = parse_json_body(body)?;
            let st = runtime
                .start_serial_monitor(ws_id, &req.port_name, req.baud_rate)
                .await?;
            Ok((200, serde_json::to_value(st)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "serial" && e == "open" =>
        {
            #[derive(Deserialize)]
            struct Body {
                port_name: String,
                baud_rate: u32,
            }
            let req: Body = parse_json_body(body)?;
            let st = runtime
                .open_serial_port(ws_id, &req.port_name, req.baud_rate)
                .await?;
            Ok((200, serde_json::to_value(st)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "serial" && e == "close" =>
        {
            runtime.close_serial_port(ws_id).await?;
            Ok((200, json!({ "ok": true })))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "serial" && e == "write" =>
        {
            #[derive(Deserialize)]
            struct Body {
                data: String,
                hex_mode: bool,
                append_newline: bool,
            }
            let req: Body = parse_json_body(body)?;
            let n = runtime
                .write_serial_port(ws_id, &req.data, req.hex_mode, req.append_newline)
                .await?;
            Ok((200, serde_json::to_value(n)?))
        }
        ("GET", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "terminal" && e == "status" =>
        {
            let room_id = query.get("room_id").filter(|s| !s.is_empty()).map(String::as_str);
            let st = runtime.get_terminal_status_in_room(ws_id, room_id)?;
            Ok((200, serde_json::to_value(st)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "terminal" && e == "start" =>
        {
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                room_id: Option<String>,
                cols: Option<u16>,
                rows: Option<u16>,
            }
            let req: Body = parse_json_body(body)?;
            let st = runtime.start_terminal_in_room(
                ws_id,
                req.room_id.as_deref(),
                req.cols.unwrap_or(80),
                req.rows.unwrap_or(24),
            )?;
            Ok((200, serde_json::to_value(st)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "terminal" && e == "write" =>
        {
            #[derive(Deserialize)]
            struct Body {
                data: String,
            }
            let req: Body = parse_json_body(body)?;
            runtime.write_terminal(ws_id, &req.data)?;
            Ok((200, json!({ "ok": true })))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "terminal" && e == "resize" =>
        {
            #[derive(Deserialize)]
            struct Body {
                cols: u16,
                rows: u16,
            }
            let req: Body = parse_json_body(body)?;
            runtime.resize_terminal(ws_id, req.cols, req.rows)?;
            Ok((200, json!({ "ok": true })))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "terminal" && e == "close" =>
        {
            let room_id = query.get("room_id").filter(|s| !s.is_empty()).map(String::as_str);
            let st = runtime.close_terminal_in_room(ws_id, room_id)?;
            Ok((200, serde_json::to_value(st)?))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "serial" && e == "control_lines" =>
        {
            #[derive(Deserialize)]
            struct Body {
                dtr: Option<bool>,
                rts: Option<bool>,
            }
            let req: Body = parse_json_body(body)?;
            runtime
                .set_serial_control_lines(ws_id, req.dtr, req.rts)
                .await?;
            Ok((200, json!({ "ok": true })))
        }
        ("GET", [a, b, c]) if a == "api" && b == "update" && c == "info" => {
            let info = runtime.get_update_info()?;
            Ok((200, serde_json::to_value(info)?))
        }
        ("GET", [a, b, c, d])
            if a == "api" && b == "connectors" && c == "feishu" && d == "status" =>
        {
            let st = runtime.get_feishu_status();
            Ok((200, serde_json::to_value(st)?))
        }
        ("GET", [a, b, c, d])
            if a == "api" && b == "connectors" && c == "feishu" && d == "statuses" =>
        {
            Ok((200, serde_json::to_value(runtime.get_feishu_statuses())?))
        }
        ("POST", [a, b, c, d])
            if a == "api" && b == "connectors" && c == "feishu" && d == "test" =>
        {
            let cfg: FeishuConfig = parse_json_body(body)?;
            let st = runtime.test_feishu_connection(cfg).await?;
            Ok((200, serde_json::to_value(st)?))
        }
        ("POST", [a, b, c]) if a == "api" && b == "update" && c == "check" => {
            #[derive(Deserialize, Default)]
            struct Body {
                repository: Option<String>,
                mirror_prefix: Option<String>,
                include_prereleases: Option<bool>,
            }
            let req: Body = if body.is_empty() {
                Body::default()
            } else {
                parse_json_body(body)?
            };
            let res = runtime
                .check_for_updates(req.repository, req.mirror_prefix, req.include_prereleases)
                .await?;
            Ok((200, serde_json::to_value(res)?))
        }
        ("POST", [a, b, c]) if a == "api" && b == "update" && c == "apply" => {
            #[derive(Deserialize, Default)]
            struct Body {
                repository: Option<String>,
                mirror_prefix: Option<String>,
                include_prereleases: Option<bool>,
            }
            let req: Body = if body.is_empty() {
                Body::default()
            } else {
                parse_json_body(body)?
            };
            let res = runtime
                .apply_update(req.repository, req.mirror_prefix, req.include_prereleases)
                .await?;
            Ok((200, serde_json::to_value(res)?))
        }
        ("POST", [a, b, c]) if a == "api" && b == "update" && c == "restart" => {
            let rt_clone = Arc::clone(runtime);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(180)).await;
                let _ = rt_clone.request_restart();
            });
            Ok((200, json!({ "restarting": true })))
        }
        ("GET", [a, b, c]) if a == "api" && b == "fs" && c == "list" => {
            let target = query
                .get("path")
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("/"));
            if !target.is_dir() {
                return Err(AiRoomError::InvalidInput(format!(
                    "Not a directory: {}",
                    target.display()
                )));
            }
            let canonical = std::fs::canonicalize(&target).unwrap_or(target);
            let parent = canonical.parent().map(|p| p.to_string_lossy().to_string());
            let mut dirs_out = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&canonical) {
                for entry in entries.flatten() {
                    if let Ok(ft) = entry.file_type() {
                        if ft.is_dir() {
                            let name = entry.file_name().to_string_lossy().to_string();
                            if !name.starts_with('.') || query.get("hidden").is_some_and(|v| v == "1") {
                                dirs_out.push(name);
                            }
                        }
                    }
                }
            }
            dirs_out.sort_by_key(|a| a.to_lowercase());
            Ok((
                200,
                json!({
                    "path": canonical.to_string_lossy(),
                    "parent": parent,
                    "dirs": dirs_out
                }),
            ))
        }
        _ => Err(AiRoomError::NotFound(format!("Unknown endpoint {method} {path}"))),
    }
}

fn parse_json_body<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T> {
    serde_json::from_slice(body)
        .map_err(|e| AiRoomError::InvalidInput(format!("Invalid JSON body: {e}")))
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

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if q.is_empty() {
        return map;
    }
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

async fn write_json(stream: &mut (impl tokio::io::AsyncWrite + Unpin), status: u16, value: &Value) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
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

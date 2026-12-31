mod askpass;
mod transport;

use anyhow::{ensure, Context, Result};
pub use askpass::run_askpass_if_requested;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::{
    ipc::Channel, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tokio_util::sync::CancellationToken;
use transport::{Target, Tunnel};
use zeroize::Zeroizing;

struct Session {
    target: Target,
    password: Option<Zeroizing<String>>,
    tunnel: tokio::sync::Mutex<Option<Tunnel>>,
    closed: CancellationToken,
    subscription: Mutex<CancellationToken>,
}

#[derive(Default)]
pub struct Sessions {
    windows: Mutex<HashMap<String, Arc<Session>>>,
    pending: Mutex<Option<CancellationToken>>,
}

impl Sessions {
    fn get(&self, window: &WebviewWindow) -> Result<Arc<Session>, String> {
        self.windows
            .lock()
            .unwrap()
            .get(window.label())
            .cloned()
            .ok_or("No SSH session".into())
    }

    fn remove(&self, label: &str) {
        if let Some(session) = self.windows.lock().unwrap().remove(label) {
            session.closed.cancel();
        }
    }

    pub fn close_all(&self) {
        if let Some(pending) = self.pending.lock().unwrap().take() {
            pending.cancel();
        }
        let sessions: Vec<_> = self
            .windows
            .lock()
            .unwrap()
            .drain()
            .map(|(_, s)| s)
            .collect();
        for session in sessions {
            session.closed.cancel();
        }
    }
}

#[tauri::command]
pub fn ssh_aliases(window: WebviewWindow) -> Vec<String> {
    if window.label() != "main" {
        return Vec::new();
    }
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let config = std::fs::read_to_string(std::path::Path::new(&home).join(".ssh/config"))
        .unwrap_or_default();
    let mut aliases = std::collections::BTreeSet::new();
    for line in config.lines() {
        let mut words = line.split('#').next().unwrap_or("").split_whitespace();
        if words.next().is_some_and(|s| s.eq_ignore_ascii_case("host")) {
            for alias in words.filter(|s| !s.contains(['*', '?', '!', '='])) {
                aliases.insert(alias.to_string());
            }
        }
    }
    aliases.into_iter().collect()
}

#[tauri::command]
pub fn ssh_cancel(window: WebviewWindow, sessions: State<'_, Sessions>) {
    if window.label() == "main" {
        if let Some(pending) = sessions.pending.lock().unwrap().as_ref() {
            pending.cancel();
        }
    }
}

#[tauri::command]
pub async fn ssh_open(
    window: WebviewWindow,
    target: Target,
    password: Option<String>,
    sessions: State<'_, Sessions>,
) -> Result<(), String> {
    let password = password.map(Zeroizing::new);
    if window.label() != "main" {
        return Err("Open SSH connections from the local window".into());
    }
    target.validate().map_err(|e| e.to_string())?;
    let label = target.label();
    let app = window.app_handle().clone();
    if let Some(existing) = app.get_webview_window(&label) {
        let _ = existing.unminimize();
        return existing.set_focus().map_err(|e| e.to_string());
    }
    let cancel = CancellationToken::new();
    {
        let mut pending = sessions.pending.lock().unwrap();
        if pending.is_some() {
            return Err("SSH connection in progress".into());
        }
        *pending = Some(cancel.clone());
    }
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("SSH connection cancelled".into()),
        result = Tunnel::connect(&target, password.as_ref().map(|p| p.as_str())) => result.map_err(|e| format!("{e:#}")),
    };
    sessions.pending.lock().unwrap().take();
    let tunnel = result?;
    let title = format!("airoom · SSH · {}", target.host);
    {
        let mut sessions = sessions.windows.lock().unwrap();
        if sessions.contains_key(&label) {
            return Err("SSH connection already open".into());
        }
        sessions.insert(
            label.clone(),
            Arc::new(Session {
                target,
                password,
                tunnel: tokio::sync::Mutex::new(Some(tunnel)),
                closed: CancellationToken::new(),
                subscription: Mutex::new(CancellationToken::new()),
            }),
        );
    }
    let remote = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("index.html".into()))
        .title(title)
        .inner_size(1360., 860.)
        .min_inner_size(960., 640.)
        .disable_drag_drop_handler()
        .build()
        .map_err(|err| {
            sessions.remove(&label);
            err.to_string()
        })?;
    remote.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            app.state::<Sessions>().remove(&label);
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn ssh_request(
    window: WebviewWindow,
    sessions: State<'_, Sessions>,
    path: String,
    method: String,
    body: Option<String>,
) -> Result<Value, String> {
    let session = sessions.get(&window)?;
    let request = async {
        ensure!(
            path.starts_with("/api/") && !path.starts_with("/api/events"),
            "Invalid API path"
        );
        let client = session
            .tunnel
            .try_lock()
            .context("SSH reconnecting")?
            .as_ref()
            .context("SSH disconnected")?
            .client
            .clone();
        let mut req = client.request(method.parse()?, format!("http://localhost{path}"));
        if let Some(body) = body {
            req = req.header("Content-Type", "application/json").body(body);
        }
        let response = req.send().await?;
        let status = response.status().as_u16();
        let text = response.text().await?;
        // Same `{status, body}` shape as `api_request`, so every transport
        // reports API errors the same way.
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text)
                .unwrap_or_else(|_| json!({ "error": text, "code": "internal" }))
        };
        Ok::<_, anyhow::Error>(json!({ "status": status, "body": body }))
    };
    tokio::select! {
        _ = session.closed.cancelled() => Err("SSH window closed".into()),
        result = request => result.map_err(|e| format!("{e:#}")),
    }
}

async fn stream(session: &Session, channel: Channel<Value>) -> Result<()> {
    let mut guard = session.tunnel.lock().await;
    if guard.is_none() {
        *guard = Some(
            Tunnel::connect(
                &session.target,
                session.password.as_ref().map(|p| p.as_str()),
            )
            .await?,
        );
    }
    let tunnel = guard.as_ref().unwrap();
    let mut response = tunnel.events().await?;
    let connected = json!({"target": session.target, "info": tunnel.info});
    drop(guard);
    channel.send(connected)?;
    let mut pending = Vec::new();
    while let Some(bytes) = response.chunk().await? {
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            pending.extend_from_slice(part);
            ensure!(pending.len() <= 96 * 1024 * 1024, "Oversized SSH event");
            if pending.ends_with(b"\n") {
                if let Some(data) = pending.strip_prefix(b"data: ") {
                    let event: Value = serde_json::from_slice(data)?;
                    channel.send(json!({"event": event}))?;
                }
                pending.clear();
            }
        }
    }
    anyhow::bail!("SSH event stream closed")
}

#[tauri::command]
pub async fn ssh_events(
    window: WebviewWindow,
    sessions: State<'_, Sessions>,
    channel: Channel<Value>,
) -> Result<(), String> {
    let session = sessions.get(&window)?;
    let current = session.closed.child_token();
    {
        let mut previous = session.subscription.lock().unwrap();
        previous.cancel();
        *previous = current.clone();
    }
    tokio::select! {
        biased;
        _ = current.cancelled() => Ok(()),
        result = stream(&session, channel) => {
            session.tunnel.lock().await.take();
            result.map_err(|e| format!("{e:#}"))
        }
    }
}

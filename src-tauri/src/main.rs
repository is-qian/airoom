#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use airoom_core::api::{
    dispatch, ApiContext, ApiRequest, ApiResponse, Origin, RemoteAccess, MAX_BODY_BYTES,
};
use airoom_core::cli::ServeArgs;
use airoom_core::config::ConfigStore;
use airoom_core::runtime::AppRuntime;
use airoom_core::web::AssetLookup;
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent};
use tokio_util::sync::CancellationToken;

mod autostart;
#[cfg(unix)]
mod daemon_client;
mod desktop_notify;
mod file_manager;
mod hardware_file;
#[cfg(unix)]
mod ssh;
mod window_state;

include!(concat!(env!("OUT_DIR"), "/embedded_ui.rs"));

#[derive(Parser, Debug)]
#[command(
    name = "airoom",
    about = "Local & remote multi-AI collaboration and serial workbench",
    args_conflicts_with_subcommands = true
)]
struct CliArgs {
    #[command(subcommand)]
    command: Option<CliSubcommand>,
    /// Start hidden in the system tray without showing the main window
    #[arg(long)]
    tray: bool,
    /// Attach only to an existing local daemon; fail instead of starting an embedded backend
    #[arg(long)]
    attach_only: bool,
    /// Project directory to open (defaults to current working directory)
    path: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
enum CliSubcommand {
    /// Start headless HTTP + SSE server for browser remote access
    Serve(ServeArgs),
}

struct EmbeddedBackend {
    runtime: Arc<AppRuntime>,
    remote: Arc<RemoteAccess>,
    #[cfg(unix)]
    daemon_host: Arc<airoom_core::web::daemon::DaemonHost>,
}

enum Backend {
    Embedded(EmbeddedBackend),
    #[cfg(unix)]
    Daemon(Arc<daemon_client::DaemonClient>),
}

pub(crate) struct DesktopState {
    backend: Backend,
    global_dir: PathBuf,
    startup_workspace_id: Option<String>,
    /// Cancels the previous event subscription when the main window reloads.
    events: Mutex<CancellationToken>,
    /// True once full quit, restart, or process termination has started.
    quitting: Arc<AtomicBool>,
    /// True when started hidden (`--tray`) with a saved maximized window state.
    pending_maximize: Arc<AtomicBool>,
}

impl DesktopState {
    fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    fn begin_quit(&self) -> bool {
        !self.quitting.swap(true, Ordering::SeqCst)
    }

    fn cancel_events(&self) {
        if let Ok(guard) = self.events.lock() {
            guard.cancel();
        }
    }

    fn is_daemon(&self) -> bool {
        #[cfg(unix)]
        {
            matches!(self.backend, Backend::Daemon(_))
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    fn embedded_context(&self, emb: &EmbeddedBackend) -> ApiContext {
        ApiContext {
            runtime: Arc::clone(&emb.runtime),
            startup_workspace_id: self.startup_workspace_id.clone(),
            remote_access: Some(Arc::clone(&emb.remote)),
            origin: Origin::Local,
        }
    }

    pub(crate) async fn api_request(
        &self,
        method: &str,
        path: &str,
        body: Option<String>,
    ) -> Result<ApiResponse, String> {
        if body.as_ref().is_some_and(|b| b.len() > MAX_BODY_BYTES) {
            return Ok(ApiResponse::payload_too_large());
        }
        let raw_path = path.split_once('?').map_or(path, |(p, _)| p);
        if method == "GET" && raw_path == "/api/startup_workspace_id" {
            if let Some(id) = &self.startup_workspace_id {
                return Ok(ApiResponse::ok(serde_json::json!(id)));
            }
        }
        match &self.backend {
            Backend::Embedded(emb) => {
                let body = body.unwrap_or_default();
                let ctx = self.embedded_context(emb);
                Ok(dispatch(&ctx, ApiRequest::from_target(method, path, body.as_bytes())).await)
            }
            #[cfg(unix)]
            Backend::Daemon(client) => client.request(method, path, body).await,
        }
    }

    pub(crate) async fn stream_events(
        &self,
        channel: Channel<serde_json::Value>,
    ) -> Result<(), String> {
        let current = CancellationToken::new();
        {
            let mut previous = self.events.lock().unwrap();
            previous.cancel();
            *previous = current.clone();
        }
        match &self.backend {
            Backend::Embedded(emb) => {
                use tokio::sync::broadcast::error::RecvError;
                let mut rx = emb.runtime.subscribe();
                channel
                    .send(serde_json::json!({ "connected": true }))
                    .map_err(|e| e.to_string())?;
                loop {
                    let ev = tokio::select! {
                        _ = current.cancelled() => return Ok(()),
                        ev = rx.recv() => ev,
                    };
                    match ev {
                        Ok(ev) => channel
                            .send(serde_json::json!({ "event": ev }))
                            .map_err(|e| e.to_string())?,
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => return Err("Runtime stopped".into()),
                    }
                }
            }
            #[cfg(unix)]
            Backend::Daemon(client) => client.stream_events(channel, current).await,
        }
    }

    pub(crate) async fn open_workspace(&self, dir: &Path) -> Result<String, String> {
        match &self.backend {
            Backend::Embedded(emb) => emb
                .runtime
                .open_workspace(dir)
                .map(|snap| snap.workspace.id)
                .map_err(|e| e.to_string()),
            #[cfg(unix)]
            Backend::Daemon(client) => client.open_workspace(dir).await,
        }
    }

    pub(crate) async fn resolve_project_entry_path(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        path: &str,
    ) -> Result<PathBuf, String> {
        match &self.backend {
            Backend::Embedded(emb) => emb
                .runtime
                .project_entry_path_in_room(workspace_id, room_id, path)
                .map_err(|e| e.to_string()),
            #[cfg(unix)]
            Backend::Daemon(client) => {
                client
                    .resolve_project_path(workspace_id, room_id, path)
                    .await
            }
        }
    }

    pub(crate) async fn plugin_picker_types(
        &self,
        id: &str,
        generation: &str,
    ) -> Result<Vec<String>, String> {
        match &self.backend {
            Backend::Embedded(emb) => emb
                .runtime
                .plugins()
                .picker_types(id, generation)
                .map_err(|e| e.to_string()),
            #[cfg(unix)]
            Backend::Daemon(client) => client.plugin_picker_types(id, generation).await,
        }
    }

    async fn shutdown_all(&self) {
        match &self.backend {
            Backend::Embedded(emb) => {
                emb.remote.stop().await;
                #[cfg(unix)]
                emb.daemon_host.stop_accepting().await;
                emb.runtime.shutdown_graceful().await;
                #[cfg(unix)]
                emb.daemon_host.stop_and_release().await;
            }
            #[cfg(unix)]
            Backend::Daemon(client) => {
                daemon_client::shutdown_attached_daemon(client, &self.global_dir).await;
            }
        }
    }

    fn release_embedded_sync(&self) {
        if let Backend::Embedded(emb) = &self.backend {
            emb.runtime.shutdown();
            #[cfg(unix)]
            emb.daemon_host.release_sync();
        }
    }
}

/// Host operations are only for the local window. SSH windows load the same
/// UI but must not reach this machine's runtime.
fn require_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Only the local window can use this command".into())
    }
}

fn embedded_asset_lookup() -> AssetLookup {
    Arc::new(|path: &str| lookup_embedded_ui(path))
}

fn resolve_target_dir(arg: Option<&str>, base_cwd: &Path) -> PathBuf {
    match arg {
        Some(raw) if !raw.trim().is_empty() && !raw.starts_with('-') => {
            let p = Path::new(raw);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                base_cwd.join(p)
            }
        }
        _ => base_cwd.to_path_buf(),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum SecondInstanceAction {
    Ignore,
    FocusOnly,
    OpenAndFocus(PathBuf),
}

fn parse_second_instance_action(argv: &[String], second_cwd: &Path) -> SecondInstanceAction {
    if argv.iter().skip(1).any(|arg| arg == "--tray") {
        return SecondInstanceAction::Ignore;
    }
    let positional = argv
        .iter()
        .skip(1)
        .find(|arg| !arg.trim().is_empty() && !arg.starts_with('-'))
        .map(String::as_str);
    match positional {
        Some(raw) => SecondInstanceAction::OpenAndFocus(resolve_target_dir(Some(raw), second_cwd)),
        None => SecondInstanceAction::FocusOnly,
    }
}

fn focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let should_maximize = app
            .try_state::<DesktopState>()
            .is_some_and(|s| s.pending_maximize.swap(false, Ordering::SeqCst));
        let _ = win.unminimize();
        let _ = win.show();
        if should_maximize {
            let _ = win.maximize();
        }
        let _ = win.set_focus();
    }
}

fn begin_full_quit(app: AppHandle) {
    let Some(state) = app.try_state::<DesktopState>() else {
        app.exit(0);
        return;
    };
    if !state.begin_quit() {
        return;
    }
    state.cancel_events();
    for win in app.webview_windows().values() {
        let _ = win.hide();
    }
    #[cfg(unix)]
    if let Some(ssh) = app.try_state::<ssh::Sessions>() {
        ssh.close_all();
    }
    let app_for_task = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(state) = app_for_task.try_state::<DesktopState>() {
            state.shutdown_all().await;
        }
        app_for_task.exit(0);
    });
}

#[cfg(unix)]
fn begin_shell_only_exit(app: AppHandle) {
    let Some(state) = app.try_state::<DesktopState>() else {
        app.exit(0);
        return;
    };
    let is_daemon = state.is_daemon();
    let first = state.begin_quit();
    state.cancel_events();
    for win in app.webview_windows().values() {
        let _ = win.hide();
    }
    if let Some(ssh) = app.try_state::<ssh::Sessions>() {
        ssh.close_all();
    }
    if is_daemon {
        // Attached shell exit (e.g. graphical session logout or PartOf stop):
        // do NOT stop the background daemon service.
        app.exit(0);
        return;
    }
    if !first {
        return;
    }
    let app_for_task = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(state) = app_for_task.try_state::<DesktopState>() {
            state.shutdown_all().await;
        }
        app_for_task.exit(0);
    });
}

#[cfg(unix)]
fn spawn_signal_exit_listener(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        let mut sigint = signal(SignalKind::interrupt()).ok();
        match (sigterm.as_mut(), sigint.as_mut()) {
            (Some(term), Some(int)) => {
                tokio::select! {
                    _ = term.recv() => {}
                    _ = int.recv() => {}
                }
            }
            (Some(term), None) => {
                let _ = term.recv().await;
            }
            (None, Some(int)) => {
                let _ = int.recv().await;
            }
            (None, None) => return,
        }
        begin_shell_only_exit(app);
    });
}

#[cfg(unix)]
fn spawn_attached_daemon_watchdog(app: AppHandle, global_dir: PathBuf) {
    use airoom_core::web::daemon::{inspect_daemon_lock, DaemonLockStatus};
    use std::time::{Duration, Instant};

    tauri::async_runtime::spawn(async move {
        let mut gone_since: Option<Instant> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Some(state) = app.try_state::<DesktopState>() else {
                break;
            };
            if state.is_quitting() {
                break;
            }
            let visible = app
                .get_webview_window("main")
                .is_some_and(|w| w.is_visible().unwrap_or(false));
            if visible {
                gone_since = None;
                continue;
            }
            match inspect_daemon_lock(&global_dir) {
                Ok(DaemonLockStatus::Free) => {
                    let started = *gone_since.get_or_insert_with(Instant::now);
                    if started.elapsed() >= Duration::from_secs(5) {
                        begin_shell_only_exit(app);
                        break;
                    }
                }
                _ => {
                    gone_since = None;
                }
            }
        }
    });
}

#[cfg(target_os = "linux")]
fn ensure_linux_desktop_icon() {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    let hicolor = home.join(".local/share/icons/hicolor");
    let icon_sizes: [(&str, &str, &[u8]); 4] = [
        ("32x32/apps", "dev.airoom.desktop.png", include_bytes!("../icons/32x32.png")),
        ("128x128/apps", "dev.airoom.desktop.png", include_bytes!("../icons/128x128.png")),
        ("256x256/apps", "dev.airoom.desktop.png", include_bytes!("../icons/128x128@2x.png")),
        ("scalable/apps", "dev.airoom.desktop.svg", include_bytes!("../icons/icon.svg")),
    ];
    for (sub_dir, fname, bytes) in icon_sizes {
        let dir = hicolor.join(sub_dir);
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::write(dir.join(fname), bytes);
        }
    }

    let icon_path = hicolor.join("256x256/apps/dev.airoom.desktop.png");
    let apps_dir = home.join(".local/share/applications");
    let _ = std::fs::create_dir_all(&apps_dir);

    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "airoom".to_string());
    let quoted_exe = exe.replace('"', "\\\"");

    let desktop_entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=airoom\n\
         Comment=Local Multi-AI Collaboration & Serial Workbench\n\
         Exec=\"{quoted_exe}\" %f\n\
         Icon={}\n\
         Terminal=false\n\
         Categories=Development;\n\
         StartupWMClass=dev.airoom.desktop\n",
        icon_path.display()
    );
    let _ = std::fs::write(apps_dir.join("dev.airoom.desktop.desktop"), desktop_entry);

    let _ = std::process::Command::new("gtk-update-icon-cache")
        .args(["-q", "-f", "-t"])
        .arg(&hicolor)
        .status();
    let _ = std::process::Command::new("update-desktop-database")
        .arg("-q")
        .arg(&apps_dir)
        .status();
}

/// The whole backend API for the local window, routed either in-process or
/// through the local daemon Unix socket. Business errors come back as `Ok`
/// with an error status, like HTTP.
#[tauri::command]
async fn api_request(
    window: WebviewWindow,
    state: State<'_, DesktopState>,
    method: String,
    path: String,
    body: Option<String>,
) -> Result<ApiResponse, String> {
    require_main(&window)?;
    if !path.starts_with("/api/") || path.starts_with("/api/events") {
        return Err("Invalid API path".into());
    }
    let method = method.to_ascii_uppercase();
    state.api_request(&method, &path, body).await
}

/// Runtime events for the local window. Sends `{"connected":true}` first,
/// then `{"event": ...}` for each event, the same framing as `ssh_events`.
#[tauri::command]
async fn api_events(
    window: WebviewWindow,
    state: State<'_, DesktopState>,
    channel: Channel<serde_json::Value>,
) -> Result<(), String> {
    require_main(&window)?;
    state.stream_events(channel).await
}

#[tauri::command]
async fn open_in_file_manager(
    window: WebviewWindow,
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    path: String,
) -> Result<(), String> {
    require_main(&window)?;
    let target = state
        .resolve_project_entry_path(&workspace_id, room_id.as_deref(), &path)
        .await?;
    file_manager::open(&target).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn set_unread_badge(window: WebviewWindow, app: AppHandle, count: u32) -> Result<(), String> {
    require_main(&window)?;
    desktop_notify::apply_unread_badge(&app, count);
    Ok(())
}

#[tauri::command]
fn send_system_notification(window: WebviewWindow, title: String, body: String) -> Result<(), String> {
    require_main(&window)?;
    desktop_notify::spawn_system_notification(title, body);
    Ok(())
}

async fn start_embedded_backend(
    app: &AppHandle,
    #[cfg(unix)] lock: airoom_core::web::daemon::DaemonLock,
    initial_dir: Option<&Path>,
    quitting: Arc<AtomicBool>,
) -> Result<(Backend, Option<String>), String> {
    let runtime = Arc::new(
        AppRuntime::new()
            .map_err(|e| format!("Failed to initialize airoom runtime: {e}"))?
            .with_binary_kind("airoom"),
    );
    let startup_workspace_id = initial_dir
        .and_then(|dir| runtime.open_workspace(dir).ok())
        .map(|snap| snap.workspace.id);
    let remote = RemoteAccess::new(
        Arc::clone(&runtime),
        startup_workspace_id.clone(),
        embedded_asset_lookup(),
    );

    #[cfg(unix)]
    let daemon_host = Arc::new(
        airoom_core::web::daemon::DaemonHost::start(
            lock,
            Arc::clone(&runtime),
            startup_workspace_id.clone(),
            Some(Arc::clone(&remote)),
            None,
        )
        .map_err(|e| format!("Failed to start local daemon socket: {e}"))?,
    );

    {
        let restart_app_handle = app.clone();
        let restart_remote = Arc::clone(&remote);
        let restart_runtime = Arc::clone(&runtime);
        let restart_quitting = Arc::clone(&quitting);
        #[cfg(unix)]
        let restart_daemon = Arc::clone(&daemon_host);
        runtime.set_restart_handler(Arc::new(move || {
            restart_quitting.store(true, Ordering::SeqCst);
            let h = restart_app_handle.clone();
            let remote = Arc::clone(&restart_remote);
            let rt = Arc::clone(&restart_runtime);
            #[cfg(unix)]
            let daemon = Arc::clone(&restart_daemon);
            tauri::async_runtime::spawn(async move {
                remote.stop().await;
                #[cfg(unix)]
                daemon.stop_accepting().await;
                rt.shutdown_graceful().await;
                #[cfg(unix)]
                daemon.stop_and_release().await;
                h.restart();
            });
        }));
    }
    {
        let shutdown_app_handle = app.clone();
        runtime.set_shutdown_handler(Arc::new(move || {
            begin_full_quit(shutdown_app_handle.clone());
        }));
    }

    let rt_bg = Arc::clone(&runtime);
    let remote_bg = Arc::clone(&remote);
    tauri::async_runtime::spawn(async move {
        rt_bg.start_connectors();
        let _ = remote_bg.start_from_config().await;
    });

    Ok((
        Backend::Embedded(EmbeddedBackend {
            runtime,
            remote,
            #[cfg(unix)]
            daemon_host,
        }),
        startup_workspace_id,
    ))
}

#[cfg(unix)]
async fn attach_or_takeover_daemon(
    app: &AppHandle,
    global_dir: &Path,
    info: Option<&airoom_core::web::daemon::DaemonInfo>,
    initial_dir: Option<&Path>,
    quitting: Arc<AtomicBool>,
) -> Result<(Backend, Option<String>), String> {
    use airoom_core::web::daemon::{
        daemon_socket_path, format_holder, try_acquire_daemon_lock, LockAttempt,
    };
    use std::time::{Duration, Instant};

    let socket = daemon_socket_path(global_dir);
    let client = Arc::new(
        daemon_client::DaemonClient::new(socket)
            .map_err(|e| format!("Failed to create daemon client: {e}"))?,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(caps) = client.probe_capabilities().await {
            let daemon_ver = caps["version"].as_str().unwrap_or("");
            if daemon_ver != env!("CARGO_PKG_VERSION") {
                eprintln!(
                    "airoom: attached to backend daemon version '{daemon_ver}' (desktop version '{}')",
                    env!("CARGO_PKG_VERSION")
                );
            }
            let startup_ws = match initial_dir {
                Some(dir) => client.open_workspace(dir).await.ok(),
                None => None,
            };
            return Ok((Backend::Daemon(client), startup_ws));
        }
        if Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
        if let LockAttempt::Acquired(lock) =
            try_acquire_daemon_lock(global_dir, "airoom", "desktop")
                .map_err(|e| format!("Failed to acquire daemon lock: {e}"))?
        {
            return start_embedded_backend(app, lock, initial_dir, quitting).await;
        }
    }
    Err(format!(
        "Another airoom backend is running ({}), but its daemon socket did not respond",
        format_holder(info, global_dir)
    ))
}

#[cfg(unix)]
async fn init_backend(
    app: &AppHandle,
    global_dir: &Path,
    initial_dir: Option<&Path>,
    attach_only: bool,
    quitting: Arc<AtomicBool>,
) -> Result<(Backend, Option<String>), String> {
    use airoom_core::web::daemon::{try_acquire_daemon_lock, LockAttempt};
    use std::time::Duration;

    if attach_only {
        let client = daemon_client::attach_existing_daemon(global_dir, Duration::from_secs(5)).await?;
        let startup_ws = match initial_dir {
            Some(dir) => client.open_workspace(dir).await.ok(),
            None => None,
        };
        return Ok((Backend::Daemon(client), startup_ws));
    }

    match try_acquire_daemon_lock(global_dir, "airoom", "desktop")
        .map_err(|e| format!("Failed to acquire daemon lock: {e}"))?
    {
        LockAttempt::Acquired(lock) => {
            #[cfg(target_os = "linux")]
            if daemon_client::is_systemd_server_runnable(global_dir).await {
                // Release lock before starting the systemd server unit so it
                // can become the single backend owner cleanly.
                drop(lock);
                if daemon_client::start_systemd_server_service().await {
                    if let Ok(client) =
                        daemon_client::attach_existing_daemon(global_dir, Duration::from_secs(8))
                            .await
                    {
                        let startup_ws = match initial_dir {
                            Some(dir) => client.open_workspace(dir).await.ok(),
                            None => None,
                        };
                        return Ok((Backend::Daemon(client), startup_ws));
                    }
                }
                match try_acquire_daemon_lock(global_dir, "airoom", "desktop")
                    .map_err(|e| format!("Failed to acquire daemon lock: {e}"))?
                {
                    LockAttempt::Acquired(lock) => {
                        return start_embedded_backend(app, lock, initial_dir, quitting).await;
                    }
                    LockAttempt::Held(info) => {
                        return attach_or_takeover_daemon(
                            app,
                            global_dir,
                            info.as_ref(),
                            initial_dir,
                            quitting,
                        )
                        .await;
                    }
                }
            }
            start_embedded_backend(app, lock, initial_dir, quitting).await
        }
        LockAttempt::Held(info) => {
            attach_or_takeover_daemon(app, global_dir, info.as_ref(), initial_dir, quitting).await
        }
    }
}

#[cfg(not(unix))]
async fn init_backend(
    app: &AppHandle,
    _global_dir: &Path,
    initial_dir: Option<&Path>,
    attach_only: bool,
    quitting: Arc<AtomicBool>,
) -> Result<(Backend, Option<String>), String> {
    if attach_only {
        return Err("--attach-only is only supported on Unix platforms".into());
    }
    start_embedded_backend(app, initial_dir, quitting).await
}

fn main() {
    airoom_core::memory::bridge::run_mcp_bridge_if_requested();
    #[cfg(unix)]
    ssh::run_askpass_if_requested();
    let args = CliArgs::parse();
    if let Some(CliSubcommand::Serve(serve)) = args.command {
        if let Err(err) = serve.run(embedded_asset_lookup(), "airoom") {
            eprintln!("Failed to start airoom web server: {err}");
            std::process::exit(1);
        }
        return;
    }

    let start_in_tray = args.tray;
    let attach_only = args.attach_only;
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let initial_dir: Option<PathBuf> = match args.path {
        Some(p) if p.is_absolute() => Some(p),
        Some(p) => Some(cwd.join(p)),
        None if start_in_tray => None,
        None => {
            // Avoid registering $HOME as a workspace when launched with no
            // path argument from a desktop application launcher.
            let is_home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .is_some_and(|home| home == cwd);
            if is_home {
                None
            } else {
                Some(cwd)
            }
        }
    };
    let global_dir = ConfigStore::default_global_dir()
        .expect("Failed to determine airoom global directory");
    let _ = std::fs::create_dir_all(&global_dir);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_single_instance::init(move |app, argv, second_cwd| {
            let action = parse_second_instance_action(&argv, Path::new(&second_cwd));
            match action {
                SecondInstanceAction::Ignore => {}
                SecondInstanceAction::FocusOnly => {
                    focus_main_window(app);
                }
                SecondInstanceAction::OpenAndFocus(target_dir) => {
                    let app_handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Some(state) = app_handle.try_state::<DesktopState>() {
                            if let Ok(ws_id) = state.open_workspace(&target_dir).await {
                                let _ = app_handle.emit("airoom://switch-workspace", ws_id);
                            }
                        }
                        focus_main_window(&app_handle);
                    });
                }
            }
        }))
        .setup(move |app| {
            let handle = app.handle().clone();
            let quitting = Arc::new(AtomicBool::new(false));
            let (backend, startup_workspace_id) = tauri::async_runtime::block_on(init_backend(
                &handle,
                &global_dir,
                initial_dir.as_deref(),
                attach_only,
                Arc::clone(&quitting),
            ))
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;

            #[cfg(unix)]
            let is_daemon = matches!(backend, Backend::Daemon(_));

            let pending_maximize = if let Some(win) = app.get_webview_window("main") {
                if let Some(icon) = desktop_notify::render_window_icon(0) {
                    let _ = win.set_icon(icon);
                }
                let win_state_path = global_dir.join("window_state.json");
                let pending =
                    window_state::init_window_persistence(&win, win_state_path, start_in_tray);
                let win_for_close = win.clone();
                let quitting_for_close = Arc::clone(&quitting);
                win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        if !quitting_for_close.load(Ordering::SeqCst) {
                            api.prevent_close();
                            let _ = win_for_close.hide();
                        }
                    }
                });
                pending
            } else {
                Arc::new(AtomicBool::new(false))
            };

            app.manage(DesktopState {
                backend,
                global_dir: global_dir.clone(),
                startup_workspace_id,
                events: Mutex::new(CancellationToken::new()),
                quitting,
                pending_maximize,
            });
            #[cfg(unix)]
            app.manage(ssh::Sessions::default());
            #[cfg(target_os = "linux")]
            ensure_linux_desktop_icon();

            #[cfg(unix)]
            {
                spawn_signal_exit_listener(handle.clone());
                if is_daemon {
                    spawn_attached_daemon_watchdog(handle.clone(), global_dir.clone());
                }
            }

            let autostart_checked = tauri::async_runtime::block_on(autostart::is_enabled());
            if let (
                Ok(show_item),
                Ok(sep_top),
                Ok(autostart_item),
                Ok(sep_bottom),
                Ok(quit_item),
            ) = (
                MenuItem::with_id(app, "show", "打开 airoom / Show Window", true, None::<&str>),
                PredefinedMenuItem::separator(app),
                CheckMenuItem::with_id(
                    app,
                    "autostart",
                    "开机自启 / Start on Boot",
                    true,
                    autostart_checked,
                    None::<&str>,
                ),
                PredefinedMenuItem::separator(app),
                MenuItem::with_id(app, "quit", "退出 / Quit", true, None::<&str>),
            ) {
                if let Ok(tray_menu) = Menu::with_items(
                    app,
                    &[&show_item, &sep_top, &autostart_item, &sep_bottom, &quit_item],
                ) {
                    if let Some(tray_icon) = desktop_notify::render_tray_icon(0) {
                        let autostart_item_for_events = autostart_item.clone();
                        let autostart_lock = Arc::new(tokio::sync::Mutex::new(()));
                        let _ = TrayIconBuilder::with_id("main-tray")
                            .icon(tray_icon)
                            .tooltip("airoom")
                            .menu(&tray_menu)
                            .on_menu_event(move |app, event| match event.id.as_ref() {
                                "show" => focus_main_window(app),
                                "autostart" => {
                                    let item = autostart_item_for_events.clone();
                                    let lock = Arc::clone(&autostart_lock);
                                    tauri::async_runtime::spawn(async move {
                                        let _guard = lock.lock().await;
                                        let desired = match item.is_checked() {
                                            Ok(v) => v,
                                            Err(err) => {
                                                eprintln!(
                                                    "airoom: failed to read autostart menu state: {err}"
                                                );
                                                return;
                                            }
                                        };
                                        let _ = item.set_enabled(false);
                                        let result = autostart::set_enabled(desired).await;
                                        let actual = autostart::is_enabled().await;
                                        let _ = item.set_checked(actual);
                                        let _ = item.set_enabled(true);
                                        if let Err(err) = result {
                                            eprintln!(
                                                "airoom: failed to update autostart ({desired}): {err}"
                                            );
                                            desktop_notify::spawn_system_notification(
                                                "airoom".into(),
                                                format!(
                                                    "更新开机自启设置失败 / Failed to update Start on Boot: {err}"
                                                ),
                                            );
                                        }
                                    });
                                }
                                "quit" => begin_full_quit(app.clone()),
                                _ => {}
                            })
                            .on_tray_icon_event(|tray, event| {
                                if let TrayIconEvent::Click {
                                    button: MouseButton::Left,
                                    button_state: MouseButtonState::Up,
                                    ..
                                } = event
                                {
                                    focus_main_window(tray.app_handle());
                                }
                            })
                            .build(app);
                    }
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(unix)]
            ssh::ssh_aliases,
            #[cfg(unix)]
            ssh::ssh_cancel,
            #[cfg(unix)]
            ssh::ssh_open,
            #[cfg(unix)]
            ssh::ssh_request,
            #[cfg(unix)]
            ssh::ssh_events,
            api_request,
            api_events,
            open_in_file_manager,
            hardware_file::pick_hardware_file,
            hardware_file::pick_plugin_file,
            set_unread_badge,
            send_system_notification,
        ])
        .build(tauri::generate_context!())
        .expect("error while building airoom desktop application");

    app.run(|app_handle, event| match event {
        tauri::RunEvent::ExitRequested { api, code, .. } => {
            let quitting = app_handle
                .try_state::<DesktopState>()
                .is_none_or(|s| s.is_quitting());
            if code.is_none() && !quitting {
                api.prevent_exit();
            }
        }
        tauri::RunEvent::Exit => {
            if let Some(state) = app_handle.try_state::<DesktopState>() {
                state.release_embedded_sync();
            }
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_ignores_tray_flag_and_preserves_explicit_paths() {
        let cwd = Path::new("/home/qian");
        assert_eq!(
            parse_second_instance_action(
                &[
                    "airoom".into(),
                    "--tray".into(),
                    "--attach-only".into()
                ],
                cwd
            ),
            SecondInstanceAction::Ignore
        );
        assert_eq!(
            parse_second_instance_action(&["airoom".into()], cwd),
            SecondInstanceAction::FocusOnly
        );
        assert_eq!(
            parse_second_instance_action(&["airoom".into(), "work/ai".into()], cwd),
            SecondInstanceAction::OpenAndFocus(PathBuf::from("/home/qian/work/ai"))
        );
        assert_eq!(
            parse_second_instance_action(&["airoom".into(), "--attach-only".into(), ".".into()], cwd),
            SecondInstanceAction::OpenAndFocus(PathBuf::from("/home/qian/."))
        );
    }
}

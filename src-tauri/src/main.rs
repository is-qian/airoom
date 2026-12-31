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
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tokio_util::sync::CancellationToken;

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
    startup_workspace_id: Option<String>,
    /// Cancels the previous event subscription when the main window reloads.
    events: Mutex<CancellationToken>,
}

impl DesktopState {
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

    #[cfg(unix)]
    fn release_daemon_sync(&self) {
        if let Backend::Embedded(emb) = &self.backend {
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

fn focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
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
    initial_dir: &Path,
) -> Result<(Backend, Option<String>), String> {
    let runtime = Arc::new(
        AppRuntime::new()
            .map_err(|e| format!("Failed to initialize airoom runtime: {e}"))?
            .with_binary_kind("airoom"),
    );
    let startup_workspace_id = runtime
        .open_workspace(initial_dir)
        .ok()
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
        #[cfg(unix)]
        let restart_daemon = Arc::clone(&daemon_host);
        runtime.set_restart_handler(Arc::new(move || {
            let h = restart_app_handle.clone();
            let remote = Arc::clone(&restart_remote);
            #[cfg(unix)]
            let daemon = Arc::clone(&restart_daemon);
            tauri::async_runtime::spawn(async move {
                remote.stop().await;
                #[cfg(unix)]
                daemon.stop_and_release().await;
                h.restart();
            });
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
async fn init_backend(
    app: &AppHandle,
    global_dir: &Path,
    initial_dir: &Path,
) -> Result<(Backend, Option<String>), String> {
    use airoom_core::web::daemon::{
        daemon_socket_path, format_holder, try_acquire_daemon_lock, LockAttempt,
    };
    use std::time::{Duration, Instant};

    match try_acquire_daemon_lock(global_dir, "airoom", "desktop")
        .map_err(|e| format!("Failed to acquire daemon lock: {e}"))?
    {
        LockAttempt::Acquired(lock) => start_embedded_backend(app, lock, initial_dir).await,
        LockAttempt::Held(info) => {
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
                    let startup_ws = client.open_workspace(initial_dir).await.ok();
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
                    return start_embedded_backend(app, lock, initial_dir).await;
                }
            }
            Err(format!(
                "Another airoom backend is running ({}), but its daemon socket did not respond",
                format_holder(info.as_ref(), global_dir)
            ))
        }
    }
}

#[cfg(not(unix))]
async fn init_backend(
    app: &AppHandle,
    _global_dir: &Path,
    initial_dir: &Path,
) -> Result<(Backend, Option<String>), String> {
    start_embedded_backend(app, initial_dir).await
}

fn main() {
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

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let initial_dir = match args.path {
        Some(p) if p.is_absolute() => p,
        Some(p) => cwd.join(p),
        None => cwd,
    };
    let global_dir = ConfigStore::default_global_dir()
        .expect("Failed to determine airoom global directory");
    let _ = std::fs::create_dir_all(&global_dir);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_single_instance::init(move |app, argv, second_cwd| {
            let arg_path = argv.get(1).map(|s| s.as_str());
            let target_dir = resolve_target_dir(arg_path, Path::new(&second_cwd));
            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app_handle.state::<DesktopState>();
                if let Ok(ws_id) = state.open_workspace(&target_dir).await {
                    let _ = app_handle.emit("airoom://switch-workspace", ws_id);
                }
                focus_main_window(&app_handle);
            });
        }))
        .setup(move |app| {
            let handle = app.handle().clone();
            let (backend, startup_workspace_id) =
                tauri::async_runtime::block_on(init_backend(&handle, &global_dir, &initial_dir))
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;

            app.manage(DesktopState {
                backend,
                startup_workspace_id,
                events: Mutex::new(CancellationToken::new()),
            });
            #[cfg(unix)]
            app.manage(ssh::Sessions::default());
            #[cfg(target_os = "linux")]
            ensure_linux_desktop_icon();

            if let Some(win) = app.get_webview_window("main") {
                if let Some(icon) = desktop_notify::render_window_icon(0) {
                    let _ = win.set_icon(icon);
                }
                let win_state_path = global_dir.join("window_state.json");
                window_state::init_window_persistence(&win, win_state_path);
            }

            if let (Ok(show_item), Ok(quit_item)) = (
                MenuItem::with_id(app, "show", "打开 airoom / Show Window", true, None::<&str>),
                MenuItem::with_id(app, "quit", "退出 / Quit", true, None::<&str>),
            ) {
                if let Ok(tray_menu) = Menu::with_items(app, &[&show_item, &quit_item]) {
                    if let Some(tray_icon) = desktop_notify::render_tray_icon(0) {
                        let _ = TrayIconBuilder::with_id("main-tray")
                            .icon(tray_icon)
                            .tooltip("airoom")
                            .menu(&tray_menu)
                            .on_menu_event(|app, event| match event.id.as_ref() {
                                "show" => focus_main_window(app),
                                "quit" => app.exit(0),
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

    app.run(|_app_handle, event| {
        #[cfg(unix)]
        if matches!(event, tauri::RunEvent::Exit) {
            if let Some(state) = _app_handle.try_state::<DesktopState>() {
                state.release_daemon_sync();
            }
        }
        #[cfg(not(unix))]
        let _ = event;
    });
}

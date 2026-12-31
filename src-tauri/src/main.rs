#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use airoom_core::api::{
    dispatch, ApiContext, ApiRequest, ApiResponse, Origin, RemoteAccess, MAX_BODY_BYTES,
};
use airoom_core::cli::ServeArgs;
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

struct DesktopState {
    runtime: Arc<AppRuntime>,
    startup_workspace_id: Option<String>,
    remote: Arc<RemoteAccess>,
    /// Cancels the previous event subscription when the main window reloads.
    events: Mutex<CancellationToken>,
}

impl DesktopState {
    fn context(&self) -> ApiContext {
        ApiContext {
            runtime: Arc::clone(&self.runtime),
            startup_workspace_id: self.startup_workspace_id.clone(),
            remote_access: Some(Arc::clone(&self.remote)),
            origin: Origin::Local,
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

/// The whole backend API for the local window, routed in process.
/// Business errors come back as `Ok` with an error status, like HTTP.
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
    let body = body.unwrap_or_default();
    if body.len() > MAX_BODY_BYTES {
        return Ok(ApiResponse::payload_too_large());
    }
    let method = method.to_ascii_uppercase();
    let ctx = state.context();
    Ok(dispatch(&ctx, ApiRequest::from_target(&method, &path, body.as_bytes())).await)
}

/// Runtime events for the local window. Sends `{"connected":true}` first,
/// then `{"event": ...}` for each event, the same framing as `ssh_events`.
#[tauri::command]
async fn api_events(
    window: WebviewWindow,
    state: State<'_, DesktopState>,
    channel: Channel<serde_json::Value>,
) -> Result<(), String> {
    use tokio::sync::broadcast::error::RecvError;
    require_main(&window)?;
    let current = CancellationToken::new();
    {
        let mut previous = state.events.lock().unwrap();
        previous.cancel();
        *previous = current.clone();
    }
    let mut rx = state.runtime.subscribe();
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
        .runtime
        .project_entry_path_in_room(&workspace_id, room_id.as_deref(), &path)
        .map_err(|e| e.to_string())?;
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

    let runtime = Arc::new(
        AppRuntime::new()
            .expect("Failed to initialize airoom runtime")
            .with_binary_kind("airoom"),
    );
    let startup_workspace_id = runtime
        .open_workspace(&initial_dir)
        .ok()
        .map(|snap| snap.workspace.id);

    let remote = RemoteAccess::new(
        Arc::clone(&runtime),
        startup_workspace_id.clone(),
        embedded_asset_lookup(),
    );
    let rt_for_window = Arc::clone(&runtime);
    let rt_for_single = Arc::clone(&runtime);
    let rt_for_setup = Arc::clone(&runtime);
    let remote_for_setup = Arc::clone(&remote);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_single_instance::init(move |app, argv, second_cwd| {
            let arg_path = argv.get(1).map(|s| s.as_str());
            let target_dir = resolve_target_dir(arg_path, Path::new(&second_cwd));
            if let Ok(snap) = rt_for_single.open_workspace(&target_dir) {
                let _ = app.emit("airoom://switch-workspace", snap.workspace.id);
            }
            focus_main_window(app);
        }))
        .manage(DesktopState {
            runtime,
            startup_workspace_id,
            remote,
            events: Mutex::new(CancellationToken::new()),
        })
        .setup(move |app| {
            #[cfg(unix)]
            app.manage(ssh::Sessions::default());
            #[cfg(target_os = "linux")]
            ensure_linux_desktop_icon();

            if let Some(win) = app.get_webview_window("main") {
                if let Some(icon) = desktop_notify::render_window_icon(0) {
                    let _ = win.set_icon(icon);
                }
                let win_state_path = rt_for_window.global_dir().join("window_state.json");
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

            {
                let restart_app_handle = app.handle().clone();
                let restart_remote = Arc::clone(&remote_for_setup);
                rt_for_setup.set_restart_handler(Arc::new(move || {
                    let h = restart_app_handle.clone();
                    let remote = Arc::clone(&restart_remote);
                    tauri::async_runtime::spawn(async move {
                        remote.stop().await;
                        h.restart();
                    });
                }));
            }

            tauri::async_runtime::spawn(async move {
                rt_for_setup.start_connectors();
                let _ = remote_for_setup.start_from_config().await;
            });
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
        .run(tauri::generate_context!())
        .expect("error while running airoom desktop application");
}

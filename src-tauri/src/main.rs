#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use airoom_core::models::{
    Agent, AgentTurnTrace, CreateRoomInput, GlobalConfig, Message, Room, SearchHit,
    SendImageInput, SerialPortInfo, SerialSessionStatus, UpsertAgentInput, WorkspaceInfo,
    WorkspaceSnapshot,
};
use airoom_core::runtime::AppRuntime;
use clap::Parser;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Parser, Debug)]
#[command(name = "airoom", about = "本地多 AI 协作与串口监督桌面聊天室")]
struct CliArgs {
    /// 要打开的项目目录（默认当前目录）
    path: Option<PathBuf>,
}

struct DesktopState {
    runtime: Arc<AppRuntime>,
    startup_workspace_id: Option<String>,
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
    let icon_dir = home.join(".local/share/icons/hicolor/256x256/apps");
    let apps_dir = home.join(".local/share/applications");
    let _ = std::fs::create_dir_all(&icon_dir);
    let _ = std::fs::create_dir_all(&apps_dir);

    let icon_path = icon_dir.join("dev.airoom.desktop.png");
    let _ = std::fs::write(&icon_path, include_bytes!("../icons/128x128@2x.png"));

    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "airoom".to_string());

    let desktop_entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=airoom\n\
         Comment=本地多 AI 协作与串口监督聊天室\n\
         Exec={exe} %f\n\
         Icon={}\n\
         Terminal=false\n\
         Categories=Development;\n\
         StartupWMClass=dev.airoom.desktop\n",
        icon_path.display()
    );
    let _ = std::fs::write(apps_dir.join("dev.airoom.desktop.desktop"), desktop_entry);
}

#[tauri::command]
fn get_workspaces(state: State<'_, DesktopState>) -> Result<Vec<WorkspaceInfo>, String> {
    state.runtime.list_workspaces().map_err(|e| e.to_string())
}

#[tauri::command]
fn get_startup_workspace_id(state: State<'_, DesktopState>) -> Option<String> {
    state.startup_workspace_id.clone()
}

#[tauri::command]
fn open_workspace(
    state: State<'_, DesktopState>,
    path: String,
) -> Result<WorkspaceSnapshot, String> {
    state
        .runtime
        .open_workspace(Path::new(&path))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_workspace_snapshot(
    state: State<'_, DesktopState>,
    workspace_id: String,
) -> Result<WorkspaceSnapshot, String> {
    state
        .runtime
        .get_workspace_snapshot(&workspace_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_workspace(state: State<'_, DesktopState>, workspace_id: String) -> Result<(), String> {
    state
        .runtime
        .remove_workspace(&workspace_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_workspace_color(
    state: State<'_, DesktopState>,
    workspace_id: String,
    color: String,
) -> Result<WorkspaceInfo, String> {
    state
        .runtime
        .set_workspace_color(&workspace_id, color)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn reorder_workspaces(
    state: State<'_, DesktopState>,
    ordered_ids: Vec<String>,
) -> Result<Vec<WorkspaceInfo>, String> {
    state
        .runtime
        .reorder_workspaces(ordered_ids)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_global_config(state: State<'_, DesktopState>) -> Result<GlobalConfig, String> {
    state.runtime.get_global_config().map_err(|e| e.to_string())
}

#[tauri::command]
fn save_global_config(
    state: State<'_, DesktopState>,
    config: GlobalConfig,
) -> Result<(), String> {
    state
        .runtime
        .save_global_config(config)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_messages(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    limit: usize,
) -> Result<Vec<Message>, String> {
    state
        .runtime
        .list_messages(&workspace_id, &room_id, limit)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn send_message(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    content: String,
    reply_to_id: Option<String>,
    images: Option<Vec<SendImageInput>>,
) -> Result<Message, String> {
    state
        .runtime
        .send_message_with_images(
            &workspace_id,
            &room_id,
            &content,
            images.unwrap_or_default(),
            reply_to_id,
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn upsert_agent(
    state: State<'_, DesktopState>,
    workspace_id: String,
    input: UpsertAgentInput,
) -> Result<Agent, String> {
    state
        .runtime
        .upsert_agent(&workspace_id, input)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_agent(
    state: State<'_, DesktopState>,
    workspace_id: String,
    agent_id: String,
) -> Result<(), String> {
    state
        .runtime
        .delete_agent(&workspace_id, &agent_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn create_room(
    state: State<'_, DesktopState>,
    workspace_id: String,
    input: CreateRoomInput,
) -> Result<Room, String> {
    state
        .runtime
        .create_room(&workspace_id, input)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn update_room(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room: Room,
) -> Result<Room, String> {
    state
        .runtime
        .update_room(&workspace_id, room)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_room(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
) -> Result<(), String> {
    state
        .runtime
        .delete_room(&workspace_id, &room_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_room_paused(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    paused: bool,
) -> Result<Room, String> {
    state
        .runtime
        .set_room_paused(&workspace_id, &room_id, paused)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn resolve_approval(
    state: State<'_, DesktopState>,
    workspace_id: String,
    approval_id: String,
    approved: bool,
) -> Result<(), String> {
    state
        .runtime
        .resolve_approval(&workspace_id, &approval_id, approved)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn resolve_interaction(
    state: State<'_, DesktopState>,
    workspace_id: String,
    approval_id: String,
    approved: bool,
    selected_option: Option<String>,
) -> Result<(), String> {
    state
        .runtime
        .resolve_interaction(&workspace_id, &approval_id, approved, selected_option)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn search_messages(
    state: State<'_, DesktopState>,
    workspace_id: Option<String>,
    query: String,
    limit: usize,
) -> Result<Vec<SearchHit>, String> {
    state
        .runtime
        .search_messages(workspace_id.as_deref(), &query, limit)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_agent_traces(
    state: State<'_, DesktopState>,
    workspace_id: String,
    agent_id: String,
    room_id: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<AgentTurnTrace>, String> {
    state
        .runtime
        .list_agent_traces(
            &workspace_id,
            &agent_id,
            room_id.as_deref(),
            limit.unwrap_or(20),
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_serial_ports(state: State<'_, DesktopState>) -> Result<Vec<SerialPortInfo>, String> {
    state.runtime.list_serial_ports().map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_serial_port(
    state: State<'_, DesktopState>,
    workspace_id: String,
    port_name: String,
    baud_rate: u32,
) -> Result<SerialSessionStatus, String> {
    state
        .runtime
        .open_serial_port(&workspace_id, &port_name, baud_rate)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn close_serial_port(
    state: State<'_, DesktopState>,
    workspace_id: String,
) -> Result<(), String> {
    state.runtime.close_serial_port(&workspace_id).await;
    Ok(())
}

#[tauri::command]
async fn write_serial_port(
    state: State<'_, DesktopState>,
    workspace_id: String,
    data: String,
    hex_mode: bool,
    append_newline: bool,
) -> Result<usize, String> {
    state
        .runtime
        .write_serial_port(&workspace_id, &data, hex_mode, append_newline)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_serial_control_lines(
    state: State<'_, DesktopState>,
    workspace_id: String,
    dtr: Option<bool>,
    rts: Option<bool>,
) -> Result<(), String> {
    state
        .runtime
        .set_serial_control_lines(&workspace_id, dtr, rts)
        .await
        .map_err(|e| e.to_string())
}

fn main() {
    let args = CliArgs::parse();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let initial_dir = match args.path {
        Some(p) if p.is_absolute() => p,
        Some(p) => cwd.join(p),
        None => cwd,
    };

    let runtime = Arc::new(AppRuntime::new().expect("Failed to initialize airoom runtime"));
    let startup_workspace_id = runtime
        .open_workspace(&initial_dir)
        .ok()
        .map(|snap| snap.workspace.id);

    let rt_for_single = Arc::clone(&runtime);
    let rt_for_events = Arc::clone(&runtime);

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
        })
        .setup(move |app| {
            #[cfg(target_os = "linux")]
            ensure_linux_desktop_icon();

            if let Some(win) = app.get_webview_window("main") {
                if let Ok(icon) = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png")) {
                    let _ = win.set_icon(icon);
                }
            }

            let handle = app.handle().clone();
            let mut rx = rt_for_events.subscribe();
            tauri::async_runtime::spawn(async move {
                while let Ok(ev) = rx.recv().await {
                    let _ = handle.emit("airoom://event", &ev);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_workspaces,
            get_startup_workspace_id,
            open_workspace,
            get_workspace_snapshot,
            remove_workspace,
            set_workspace_color,
            reorder_workspaces,
            get_global_config,
            save_global_config,
            list_messages,
            send_message,
            upsert_agent,
            delete_agent,
            create_room,
            update_room,
            delete_room,
            set_room_paused,
            resolve_approval,
            resolve_interaction,
            search_messages,
            list_agent_traces,
            list_serial_ports,
            open_serial_port,
            close_serial_port,
            write_serial_port,
            set_serial_control_lines,
        ])
        .run(tauri::generate_context!())
        .expect("error while running airoom desktop application");
}

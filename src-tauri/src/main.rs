#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use airoom_core::models::{
    Agent, AgentGroup, AgentTemplate, AgentTurnTrace, AppUpdateInfo, ApplyUpdateResult, CreateRoomInput, FeishuConfig,
    FeishuStatus, GitDiffFile, GitMergeResult, GitStatusResponse, GlobalConfig, Message, ModelOption,
    ProjectDirectory, ProjectEntry, ProjectFilePreview, RemoteServerStatus, Room, SearchHit,
    SendImageInput, SerialPortInfo, SerialSessionStatus, TerminalStatus, UpdateCheckResult,
    UploadProjectFileInput, UpsertAgentInput, WorkspaceActivity, WorkspaceInfo, WorkspaceSnapshot,
};
use airoom_core::runtime::AppRuntime;
use airoom_core::web::{
    generate_remote_token, run_headless_serve, start_web_server, AssetLookup, WebServerHandle,
};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State};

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
    Serve {
        /// Project directory to open (defaults to current working directory)
        path: Option<PathBuf>,
        /// Listen address, e.g. 127.0.0.1:8765 or 0.0.0.0:8765
        #[arg(long, default_value = "127.0.0.1:8765")]
        listen: String,
        /// Optional access token (defaults to saved config token or generated random token)
        #[arg(long)]
        token: Option<String>,
    },
}

struct DesktopState {
    runtime: Arc<AppRuntime>,
    startup_workspace_id: Option<String>,
    remote_server: Arc<tokio::sync::Mutex<Option<WebServerHandle>>>,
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
fn list_rooms(state: State<'_, DesktopState>, workspace_id: String) -> Result<Vec<Room>, String> {
    state
        .runtime
        .list_rooms(&workspace_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn active_work(
    state: State<'_, DesktopState>,
) -> Result<std::collections::HashMap<String, airoom_core::models::ActiveWork>, String> {
    state.runtime.active_work().map_err(|e| e.to_string())
}

#[tauri::command]
fn get_workspace_activity(
    state: State<'_, DesktopState>,
    workspace_id: String,
) -> Result<WorkspaceActivity, String> {
    state
        .runtime
        .get_workspace_activity(&workspace_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_project_directory(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    path: String,
) -> Result<ProjectDirectory, String> {
    state
        .runtime
        .list_project_directory_in_room(&workspace_id, room_id.as_deref(), Some(&path))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_in_file_manager(
    window: tauri::WebviewWindow,
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    path: String,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Only local projects can be opened in the file manager".into());
    }
    let target = state
        .runtime
        .project_entry_path_in_room(&workspace_id, room_id.as_deref(), &path)
        .map_err(|e| e.to_string())?;
    file_manager::open(&target).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn list_plugins(state:State<'_, DesktopState>)->serde_json::Value {
    state.runtime.plugins().list()
}

#[tauri::command]
async fn panel_request(
    window: tauri::WebviewWindow,
    state: State<'_, DesktopState>,
    id: String,
    request: airoom_core::plugins::PanelRequest,
) -> Result<serde_json::Value, String> {
    state.runtime.panel_request(&id, request, window.label() == "main")
        .await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn manage_plugin(window:tauri::WebviewWindow,state:State<'_, DesktopState>, id:String,action:String,package:Option<String>)->Result<serde_json::Value,String>{
    let host=state.runtime.plugins().clone();
    host.dispatch_from(id, action, package, window.label() == "main").await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn hardware_query(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    request: serde_json::Value,
) -> Result<serde_json::Value, String> {
    state.runtime.hardware_query(&workspace_id, room_id.as_deref(), request)
        .await.map_err(|e| e.to_string())
}

#[tauri::command]
fn read_project_file(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    path: String,
) -> Result<ProjectFilePreview, String> {
    state
        .runtime
        .read_project_file_in_room(&workspace_id, room_id.as_deref(), &path)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn import_project_paths(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    target_dir: String,
    source_paths: Vec<String>,
) -> Result<Vec<String>, String> {
    state
        .runtime
        .import_project_paths_in_room(&workspace_id, room_id.as_deref(), &target_dir, source_paths)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn upload_project_files(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    target_dir: String,
    files: Vec<UploadProjectFileInput>,
) -> Result<Vec<String>, String> {
    state
        .runtime
        .save_uploaded_project_files_in_room(&workspace_id, room_id.as_deref(), &target_dir, files)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn create_project_entry(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    parent_dir: String,
    name: String,
    is_dir: bool,
) -> Result<ProjectEntry, String> {
    state
        .runtime
        .create_project_entry_in_room(&workspace_id, room_id.as_deref(), &parent_dir, &name, is_dir)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn rename_project_entry(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    path: String,
    new_name: String,
) -> Result<ProjectEntry, String> {
    state
        .runtime
        .rename_project_entry_in_room(&workspace_id, room_id.as_deref(), &path, &new_name)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_project_entry(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    path: String,
) -> Result<(), String> {
    state
        .runtime
        .delete_project_entry_in_room(&workspace_id, room_id.as_deref(), &path)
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
fn get_agent_templates(
    state: State<'_, DesktopState>,
    language: String,
) -> Result<Vec<AgentTemplate>, String> {
    state.runtime.agent_templates(&language).map_err(|e| e.to_string())
}

#[tauri::command]
async fn manage_skills(
    state: State<'_, DesktopState>,
    request: airoom_core::skills::SkillRequest,
) -> Result<airoom_core::skills::SkillResponse, String> {
    state.runtime.manage_skills(request).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn account_quota(
    state: State<'_, DesktopState>,
    provider_id: String,
) -> Result<airoom_core::account_quota::AccountQuota, String> {
    state.runtime.account_quota(&provider_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_provider_models(
    state: State<'_, DesktopState>,
    provider_id: String,
) -> Result<Vec<ModelOption>, String> {
    state
        .runtime
        .list_provider_models(&provider_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_global_config(state: State<'_, DesktopState>) -> Result<GlobalConfig, String> {
    state.runtime.get_global_config().map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_global_config(
    state: State<'_, DesktopState>,
    config: GlobalConfig,
) -> Result<(), String> {
    state
        .runtime
        .save_global_config(config)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn active_bmad_updates(
    state: State<'_, DesktopState>,
) -> Result<Vec<airoom_core::bmad::TaskUpdate>, String> {
    state.runtime.active_bmad_updates().map_err(|e| e.to_string())
}

#[tauri::command]
fn bmad_tasks(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
) -> Result<Vec<airoom_core::bmad::Task>, String> {
    state.runtime.bmad_tasks(&workspace_id, &room_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn bmad_history(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    before: String,
) -> Result<airoom_core::bmad::HistoryPage, String> {
    state.runtime.bmad_history(&workspace_id, &room_id, &before).map_err(|e| e.to_string())
}

#[tauri::command]
fn bmad_archived_task(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    id: String,
) -> Result<airoom_core::bmad::Task, String> {
    state.runtime.bmad_archived_task(&workspace_id, &room_id, &id).map_err(|e| e.to_string())
}

#[tauri::command]
async fn bmad_command(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    command: airoom_core::bmad::Command,
) -> Result<(), String> {
    state.runtime.bmad_command(&workspace_id, &room_id, command).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_messages(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    limit: usize,
    anchor: Option<String>,
) -> Result<Vec<Message>, String> {
    state
        .runtime
        .list_messages_with_anchor(&workspace_id, &room_id, limit, anchor.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_input_history(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    before: String,
) -> Result<Vec<(String, String)>, String> {
    state
        .runtime
        .list_input_history(&workspace_id, &room_id, &before)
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
fn create_agent_group(
    state: State<'_, DesktopState>,
    workspace_id: String,
    name: String,
) -> Result<AgentGroup, String> {
    state
        .runtime
        .create_agent_group(&workspace_id, &name)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn rename_agent_group(
    state: State<'_, DesktopState>,
    workspace_id: String,
    group_id: String,
    name: String,
) -> Result<AgentGroup, String> {
    state
        .runtime
        .rename_agent_group(&workspace_id, &group_id, &name)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_agent_group(
    state: State<'_, DesktopState>,
    workspace_id: String,
    group_id: String,
) -> Result<(), String> {
    state
        .runtime
        .delete_agent_group(&workspace_id, &group_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn assign_agent_to_group(
    state: State<'_, DesktopState>,
    workspace_id: String,
    agent_id: String,
    group_id: Option<String>,
    before_id: Option<String>,
) -> Result<Agent, String> {
    state
        .runtime
        .assign_agent_to_group(
            &workspace_id,
            &agent_id,
            group_id.as_deref(),
            before_id.as_deref(),
        )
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
async fn cancel_room(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
) -> Result<bool, String> {
    state
        .runtime
        .cancel_room(&workspace_id, &room_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn bind_room_worktree(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    branch_name: Option<String>,
) -> Result<Room, String> {
    state
        .runtime
        .bind_room_worktree(&workspace_id, &room_id, branch_name)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn unbind_room_worktree(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    remove_files: bool,
    force: bool,
) -> Result<Room, String> {
    state
        .runtime
        .unbind_room_worktree(&workspace_id, &room_id, remove_files, force)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn merge_room_worktree(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    commit_message: Option<String>,
) -> Result<GitMergeResult, String> {
    state
        .runtime
        .merge_room_worktree(&workspace_id, &room_id, commit_message)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn git_action(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    repo: String,
    request: airoom_core::git::panel::GitAction,
) -> Result<airoom_core::git::panel::GitResult, String> {
    state
        .runtime
        .git_action(&workspace_id, room_id.as_deref(), repo, request)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn commit_room_changes(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    message: String,
) -> Result<String, String> {
    state
        .runtime
        .commit_room_changes(&workspace_id, room_id.as_deref(), &message)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_git_status(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
) -> Result<GitStatusResponse, String> {
    state
        .runtime
        .get_git_status(&workspace_id, room_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_git_diff(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    path: String,
) -> Result<GitDiffFile, String> {
    state
        .runtime
        .get_git_diff(&workspace_id, room_id.as_deref(), &path)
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
async fn search_room_messages(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: String,
    query: String,
    before: Option<String>,
    limit: usize,
) -> Result<Vec<SearchHit>, String> {
    state
        .runtime
        .search_room_messages(&workspace_id, &room_id, &query, before.as_deref(), limit)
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
fn extension_records(
    state: State<'_, DesktopState>,
    workspace_id: String,
    request: airoom_core::db::records::RecordRequest,
) -> Result<airoom_core::db::records::RecordResponse, String> {
    state.runtime.extension_records(&workspace_id, request).map_err(|e| e.to_string())
}

#[tauri::command]
fn api_usage(
    state: State<'_, DesktopState>,
    workspace_id: String,
    since: i64,
) -> Result<Vec<airoom_core::models::ApiUsageRow>, String> {
    state.runtime.api_usage(&workspace_id, since).map_err(|e| e.to_string())
}

#[tauri::command]
fn api_usage_24h(
    state: State<'_, DesktopState>,
    workspace_id: String,
) -> Result<Vec<airoom_core::models::ApiUsageRow>, String> {
    state.runtime.api_usage_24h(&workspace_id).map_err(|e| e.to_string())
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
fn cancel_agent_trace(
    state: State<'_, DesktopState>,
    workspace_id: String,
    trace_id: String,
) -> Result<bool, String> {
    state
        .runtime
        .cancel_agent_trace(&workspace_id, &trace_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn clear_agent_traces(
    state: State<'_, DesktopState>,
    workspace_id: String,
    agent_id: String,
    trace_id: Option<String>,
) -> Result<usize, String> {
    state
        .runtime
        .clear_agent_traces(&workspace_id, &agent_id, trace_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_serial_ports(state: State<'_, DesktopState>) -> Result<Vec<SerialPortInfo>, String> {
    state.runtime.list_serial_ports().map_err(|e| e.to_string())
}

#[tauri::command]
fn get_terminal_status(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
) -> Result<TerminalStatus, String> {
    state
        .runtime
        .get_terminal_status_in_room(&workspace_id, room_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn start_terminal(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<TerminalStatus, String> {
    state
        .runtime
        .start_terminal_in_room(&workspace_id, room_id.as_deref(), cols, rows)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn write_terminal(
    state: State<'_, DesktopState>,
    workspace_id: String,
    data: String,
) -> Result<(), String> {
    state
        .runtime
        .write_terminal(&workspace_id, &data)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn resize_terminal(
    state: State<'_, DesktopState>,
    workspace_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state
        .runtime
        .resize_terminal(&workspace_id, cols, rows)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn close_terminal(
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
) -> Result<TerminalStatus, String> {
    state
        .runtime
        .close_terminal_in_room(&workspace_id, room_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn serial_monitor_supported(state: State<'_, DesktopState>) -> bool {
    state.runtime.serial_monitor_supported()
}

#[tauri::command]
async fn start_serial_monitor(
    state: State<'_, DesktopState>,
    workspace_id: String,
    port_name: String,
    baud_rate: u32,
) -> Result<SerialSessionStatus, String> {
    state
        .runtime
        .start_serial_monitor(&workspace_id, &port_name, baud_rate)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn stop_serial_monitor(
    state: State<'_, DesktopState>,
    workspace_id: String,
    session_id: String,
) -> Result<(), String> {
    state
        .runtime
        .stop_serial_monitor(&workspace_id, &session_id)
        .await
        .map_err(|e| e.to_string())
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
    state.runtime.close_serial_port(&workspace_id).await.map_err(|e|e.to_string())?;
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

#[tauri::command]
async fn get_remote_status(state: State<'_, DesktopState>) -> Result<RemoteServerStatus, String> {
    let guard = state.remote_server.lock().await;
    if let Some(handle) = guard.as_ref() {
        return Ok(handle.status.clone());
    }
    let cfg = state
        .runtime
        .get_global_config()
        .map_err(|e| e.to_string())?;
    Ok(RemoteServerStatus {
        running: false,
        enabled: cfg.remote_access.enabled,
        bind_addr: cfg.remote_access.bind_addr,
        token: cfg.remote_access.token,
        urls: Vec::new(),
    })
}

#[tauri::command]
async fn configure_remote_access(
    state: State<'_, DesktopState>,
    enabled: bool,
    bind_addr: String,
    token: Option<String>,
    regenerate_token: bool,
) -> Result<RemoteServerStatus, String> {
    let mut cfg = state
        .runtime
        .get_global_config()
        .map_err(|e| e.to_string())?;

    let mut guard = state.remote_server.lock().await;
    let cleaned_bind = if bind_addr.trim().is_empty() {
        "127.0.0.1:8765".to_string()
    } else {
        bind_addr.trim().to_string()
    };

    let resolved_token = if regenerate_token {
        generate_remote_token()
    } else if let Some(t) = token.filter(|s| !s.trim().is_empty()) {
        t.trim().to_string()
    } else if !cfg.remote_access.token.trim().is_empty() {
        cfg.remote_access.token.trim().to_string()
    } else {
        generate_remote_token()
    };

    if enabled {
        if let Some(existing) = guard.as_ref() {
            if existing.status.bind_addr == cleaned_bind && existing.status.token == resolved_token {
                cfg.remote_access.enabled = true;
                cfg.remote_access.bind_addr = cleaned_bind;
                cfg.remote_access.token = resolved_token;
                state
                    .runtime
                    .save_global_config(cfg)
                    .map_err(|e| e.to_string())?;
                return Ok(existing.status.clone());
            }
        }
    }

    if let Some(prev) = guard.take() {
        prev.stop_and_wait().await;
    }

    cfg.remote_access.enabled = enabled;
    cfg.remote_access.bind_addr = cleaned_bind.clone();
    cfg.remote_access.token = resolved_token.clone();
    state
        .runtime
        .save_global_config(cfg)
        .map_err(|e| e.to_string())?;

    if !enabled {
        return Ok(RemoteServerStatus {
            running: false,
            enabled: false,
            bind_addr: cleaned_bind,
            token: resolved_token,
            urls: Vec::new(),
        });
    }

    let handle = start_web_server(
        Arc::clone(&state.runtime),
        &cleaned_bind,
        resolved_token,
        state.startup_workspace_id.clone(),
        embedded_asset_lookup(),
    )
    .await
    .map_err(|e| e.to_string())?;
    let status = handle.status.clone();
    *guard = Some(handle);
    Ok(status)
}

#[tauri::command]
fn get_feishu_status(state: State<'_, DesktopState>) -> FeishuStatus {
    state.runtime.get_feishu_status()
}

#[tauri::command]
fn get_feishu_statuses(state: State<'_, DesktopState>) -> Vec<FeishuStatus> {
    state.runtime.get_feishu_statuses()
}

#[tauri::command]
async fn test_feishu_connection(
    state: State<'_, DesktopState>,
    config: FeishuConfig,
) -> Result<FeishuStatus, String> {
    state
        .runtime
        .test_feishu_connection(config)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_unread_badge(app: AppHandle, count: u32) {
    desktop_notify::apply_unread_badge(&app, count);
}

#[tauri::command]
fn send_system_notification(title: String, body: String) {
    desktop_notify::spawn_system_notification(title, body);
}

#[tauri::command]
fn get_update_info(state: State<'_, DesktopState>) -> Result<AppUpdateInfo, String> {
    state.runtime.get_update_info().map_err(|e| e.to_string())
}

#[tauri::command]
async fn check_for_updates(
    state: State<'_, DesktopState>,
    repository: Option<String>,
    mirror_prefix: Option<String>,
    include_prereleases: Option<bool>,
) -> Result<UpdateCheckResult, String> {
    state
        .runtime
        .check_for_updates(repository, mirror_prefix, include_prereleases)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn apply_update(
    state: State<'_, DesktopState>,
    repository: Option<String>,
    mirror_prefix: Option<String>,
    include_prereleases: Option<bool>,
) -> Result<ApplyUpdateResult, String> {
    state
        .runtime
        .apply_update(repository, mirror_prefix, include_prereleases)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn restart_app(app: AppHandle, state: State<'_, DesktopState>) -> Result<(), String> {
    if let Some(srv) = state.remote_server.lock().await.take() {
        srv.stop_and_wait().await;
    }
    app.restart();
}

fn main() {
    #[cfg(unix)]
    ssh::run_askpass_if_requested();
    let args = CliArgs::parse();
    if let Some(CliSubcommand::Serve {
        path,
        listen,
        token,
    }) = args.command
    {
        if let Err(err) = run_headless_serve(path, &listen, token, embedded_asset_lookup(), "airoom") {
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

    let remote_server = Arc::new(tokio::sync::Mutex::new(None));
    let rt_for_window = Arc::clone(&runtime);
    let rt_for_single = Arc::clone(&runtime);
    let rt_for_events = Arc::clone(&runtime);
    let rt_for_remote = Arc::clone(&runtime);
    let remote_for_setup = Arc::clone(&remote_server);
    let startup_for_remote = startup_workspace_id.clone();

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
            remote_server,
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

            let handle = app.handle().clone();
            {
                let restart_app_handle = app.handle().clone();
                let restart_remote_srv = Arc::clone(&remote_for_setup);
                rt_for_events.set_restart_handler(Arc::new(move || {
                    let h = restart_app_handle.clone();
                    let srv_lock = Arc::clone(&restart_remote_srv);
                    tauri::async_runtime::spawn(async move {
                        if let Some(srv) = srv_lock.lock().await.take() {
                            srv.stop_and_wait().await;
                        }
                        h.restart();
                    });
                }));
            }
            let mut rx = rt_for_events.subscribe();
            tauri::async_runtime::spawn(async move {
                use tokio::sync::broadcast::error::RecvError;
                loop {
                    match rx.recv().await {
                        Ok(ev) => {
                            let _ = handle.emit("airoom://event", &ev);
                        }
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => break,
                    }
                }
            });

            tauri::async_runtime::spawn(async move {
                rt_for_remote.start_connectors();
                if let Ok(mut cfg) = rt_for_remote.get_global_config() {
                    if cfg.remote_access.enabled {
                        if cfg.remote_access.token.trim().is_empty() {
                            cfg.remote_access.token = generate_remote_token();
                            let _ = rt_for_remote.save_global_config(cfg.clone());
                        }
                        if let Ok(srv) = start_web_server(
                            Arc::clone(&rt_for_remote),
                            &cfg.remote_access.bind_addr,
                            cfg.remote_access.token,
                            startup_for_remote,
                            embedded_asset_lookup(),
                        )
                        .await
                        {
                            *remote_for_setup.lock().await = Some(srv);
                        }
                    }
                }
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
            get_workspaces,
            get_startup_workspace_id,
            open_workspace,
            get_workspace_snapshot,
            active_work,
            get_workspace_activity,
            list_rooms,
            list_project_directory,
            open_in_file_manager,
            hardware_file::pick_hardware_file,
            list_plugins,
            manage_plugin,
            panel_request,
            hardware_file::pick_plugin_file,
            hardware_query,
            read_project_file,
            import_project_paths,
            upload_project_files,
            create_project_entry,
            rename_project_entry,
            delete_project_entry,
            remove_workspace,
            set_workspace_color,
            reorder_workspaces,
            get_agent_templates,
            manage_skills,
            account_quota,
            list_provider_models,
            get_global_config,
            save_global_config,
            active_bmad_updates,
            bmad_tasks,
            bmad_history,
            bmad_archived_task,
            bmad_command,
            list_messages,
            list_input_history,
            send_message,
            upsert_agent,
            delete_agent,
            create_agent_group,
            rename_agent_group,
            delete_agent_group,
            assign_agent_to_group,
            create_room,
            update_room,
            delete_room,
            set_room_paused,
            cancel_room,
            bind_room_worktree,
            unbind_room_worktree,
            merge_room_worktree,
            git_action,
            commit_room_changes,
            get_git_status,
            get_git_diff,
            resolve_approval,
            resolve_interaction,
            search_messages,
            search_room_messages,
            extension_records,
            api_usage,
            api_usage_24h,
            list_agent_traces,
            cancel_agent_trace,
            clear_agent_traces,
            list_serial_ports,
            serial_monitor_supported,
            start_serial_monitor,
            stop_serial_monitor,
            open_serial_port,
            close_serial_port,
            write_serial_port,
            set_serial_control_lines,
            get_terminal_status,
            start_terminal,
            write_terminal,
            resize_terminal,
            close_terminal,
            get_remote_status,
            configure_remote_access,
            get_feishu_status,
            get_feishu_statuses,
            test_feishu_connection,
            set_unread_badge,
            send_system_notification,
            get_update_info,
            check_for_updates,
            apply_update,
            restart_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running airoom desktop application");
}

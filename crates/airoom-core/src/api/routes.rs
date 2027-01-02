use super::{capabilities, parse_json_body, percent_decode, ApiContext, ApiRequest, Origin};
use crate::error::{AiRoomError, Result};
use crate::models::{
    CreateRoomInput, FeishuConfig, GlobalConfig, Room, SendImageInput, UploadProjectFileInput,
    UpsertAgentInput,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::time::Duration;

pub(super) async fn route(ctx: &ApiContext, req: &ApiRequest<'_>) -> Result<(u16, Value)> {
    let (method, path, query, body, runtime) =
        (req.method, req.path, &req.query, req.body, &ctx.runtime);
    let startup_workspace_id = ctx.startup_workspace_id.clone();
    let segs: Vec<String> = path
        .trim_start_matches('/')
        .split('/')
        .map(percent_decode)
        .collect();

    let local = ctx.origin.local();

    // The remote SSH service is installed and updated by the desktop app.
    if ctx.origin == Origin::Ssh && segs.get(1).is_some_and(|s| s == "update") {
        return Err(AiRoomError::Permission(
            "SSH server is managed by the desktop app".into(),
        ));
    }

    match (method, segs.as_slice()) {
        ("GET", [a, b]) if a == "api" && b == "capabilities" => Ok((200, capabilities(ctx))),
        // Kept for desktop clients that predate /api/capabilities.
        ("GET", [a, b, c]) if a == "api" && b == "ssh" && c == "info" && ctx.origin == Origin::Ssh => {
            Ok((200, json!({ "version": env!("CARGO_PKG_VERSION"), "tools": super::capabilities::host_tools() })))
        }
        ("GET", [a, b]) if a == "api" && b == "remote-access" => {
            Ok((200, serde_json::to_value(remote_access(ctx)?.status().await?)?))
        }
        ("POST", [a, b]) if a == "api" && b == "remote-access" => {
            #[derive(Deserialize)]
            struct Body {
                enabled: bool,
                #[serde(default)]
                bind_addr: String,
                #[serde(default)]
                token: Option<String>,
                #[serde(default)]
                regenerate_token: bool,
            }
            let remote = remote_access(ctx)?;
            let req: Body = parse_json_body(body)?;
            let status = remote
                .configure(req.enabled, &req.bind_addr, req.token, req.regenerate_token)
                .await?;
            Ok((200, serde_json::to_value(status)?))
        }
        ("GET", [a, b, id, c])
            if a == "api" && b == "plugins" && c == "picker-types" =>
        {
            ctx.origin.require_local()?;
            let generation = query.get("generation").map(String::as_str).unwrap_or("");
            let extensions = runtime.plugins().picker_types(id, generation)?;
            Ok((200, json!({ "extensions": extensions })))
        }
        ("GET",[a,b]) if a=="api" && b=="plugins" => Ok((200,runtime.plugins().list())),
        ("POST",[a,b,id,action]) if a=="api" && b=="plugins" => {
            if action == "request" {
                let request = parse_json_body(body)?;
                return Ok((200, runtime.panel_request(id, request, local).await?));
            }
            let (host,id,action)=(runtime.plugins().clone(),id.clone(),action.clone());
            let package=if body.is_empty(){None} else {Some(parse_json_body::<String>(body)?)};
            let value=host.dispatch_from(id, action, package, local).await?;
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
            if a == "api" && b == "workspaces" && d == "project" && e == "resolve" =>
        {
            // Returns a host filesystem path for local file manager / picker dialogs.
            ctx.origin.require_local()?;
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                room_id: Option<String>,
                #[serde(default)]
                path: String,
            }
            let req: Body = parse_json_body(body)?;
            let target = runtime.project_entry_path_in_room(
                ws_id,
                req.room_id.as_deref(),
                &req.path,
            )?;
            Ok((200, json!({ "path": target.to_string_lossy() })))
        }
        ("POST", [a, b, ws_id, d, e])
            if a == "api" && b == "workspaces" && d == "project" && e == "import" =>
        {
            // Source paths are paths on the caller's machine.
            ctx.origin.require_local()?;
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                room_id: Option<String>,
                target_dir: String,
                source_paths: Vec<String>,
            }
            let req: Body = parse_json_body(body)?;
            let saved = runtime.import_project_paths_in_room(
                ws_id,
                req.room_id.as_deref(),
                &req.target_dir,
                req.source_paths,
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
            if a == "api" && b == "workspaces" && d == "agents" && f == "memory" =>
        {
            let q = query.get("query").map(String::as_str).unwrap_or("");
            let limit = query.get("limit").and_then(|s| s.parse().ok()).unwrap_or(50);
            Ok((200, runtime.agent_memory(ws_id, agent_id, q, limit)?))
        }
        ("GET", [a, b, ws_id, d, agent_id, f, g])
            if a == "api" && b == "workspaces" && d == "agents" && f == "memory" && g == "file" =>
        {
            let path = query.get("path").map(String::as_str).unwrap_or("");
            let content = runtime.agent_memory_file(ws_id, agent_id, path)?;
            Ok((200, json!({ "path": path, "content": content })))
        }
        ("PUT", [a, b, ws_id, d, agent_id, f, g])
            if a == "api" && b == "workspaces" && d == "agents" && f == "memory" && g == "file" =>
        {
            #[derive(Deserialize)]
            struct Body {
                path: String,
                content: String,
            }
            let req: Body = parse_json_body(body)?;
            let bytes =
                runtime.write_agent_memory_file(ws_id, agent_id, &req.path, &req.content)?;
            Ok((200, json!({ "path": req.path, "bytes": bytes })))
        }
        ("DELETE", [a, b, ws_id, d, agent_id, f, g])
            if a == "api" && b == "workspaces" && d == "agents" && f == "memory" && g == "file" =>
        {
            let path = query.get("path").map(String::as_str).unwrap_or("");
            runtime.delete_agent_memory_file(ws_id, agent_id, path)?;
            Ok((200, json!({ "ok": true, "path": path })))
        }
        ("POST", [a, b, ws_id, d, agent_id, f, g])
            if a == "api" && b == "workspaces" && d == "agents" && f == "memory" && g == "notes" =>
        {
            #[derive(Deserialize)]
            struct Body {
                title: String,
                content: String,
                #[serde(default)]
                kind: String,
                #[serde(default)]
                source_message_ids: Vec<String>,
            }
            let req: Body = parse_json_body(body)?;
            let path = runtime.create_agent_memory_note(
                ws_id,
                agent_id,
                &req.title,
                &req.content,
                &req.kind,
                &req.source_message_ids,
            )?;
            Ok((200, json!({ "path": path })))
        }
        ("POST", [a, b, ws_id, d, agent_id, f, g])
            if a == "api"
                && b == "workspaces"
                && d == "agents"
                && f == "memory"
                && g == "consolidate" =>
        {
            #[derive(Deserialize, Default)]
            struct Body {
                #[serde(default)]
                mode: Option<String>,
            }
            let req: Body = if body.is_empty() {
                Body::default()
            } else {
                parse_json_body(body)?
            };
            let mode = crate::memory::consolidate::ConsolidateMode::parse(req.mode.as_deref())?;
            let report = runtime
                .consolidate_agent_memory(ws_id, agent_id, mode)
                .await?;
            Ok((200, serde_json::to_value(report)?))
        }
        ("DELETE", [a, b, ws_id, d, agent_id, f, g])
            if a == "api"
                && b == "workspaces"
                && d == "agents"
                && f == "memory"
                && g == "sessions" =>
        {
            let room_id = query
                .get("room_id")
                .filter(|s| !s.is_empty())
                .map(String::as_str);
            let (cleared, flushed_episodes) =
                runtime.reset_agent_memory_sessions(ws_id, agent_id, room_id)?;
            Ok((
                200,
                json!({ "cleared": cleared, "flushed_episodes": flushed_episodes }),
            ))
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
        ("POST", [a, b, c]) if a == "api" && b == "daemon" && c == "shutdown" => {
            ctx.origin.require_local()?;
            let rt_clone = Arc::clone(runtime);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(60)).await;
                let _ = rt_clone.request_shutdown();
            });
            Ok((200, json!({ "shutting_down": true })))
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

fn remote_access(ctx: &ApiContext) -> Result<&Arc<super::RemoteAccess>> {
    ctx.origin.require_local()?;
    ctx.remote_access
        .as_ref()
        .ok_or_else(|| AiRoomError::NotFound("Remote access is not available".into()))
}


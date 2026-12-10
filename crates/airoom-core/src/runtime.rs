use crate::config::ConfigStore;
use crate::db::WorkspaceDb;
use crate::error::{AiRoomError, Result};
use crate::llm::{estimate_text_tokens, infer_context_window};
use crate::media::hydrate_message_attachments;
use crate::models::{
    Agent, AgentTurnTrace, CreateRoomInput, GlobalConfig, Message, ProjectDirectory, ProjectEntry,
    ProviderKind, Room, RoomAgentStats, RuntimeEvent, SearchHit, SendImageInput, SerialPortInfo,
    SerialSessionStatus, UpsertAgentInput, WorkspaceInfo, WorkspaceSnapshot,
};
use crate::orchestrator::RoomOrchestrator;
use crate::tools::serial::SerialManager;
use dashmap::DashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast;

pub struct WorkspaceRuntime {
    pub info: WorkspaceInfo,
    pub db: WorkspaceDb,
    pub orchestrator: Arc<RoomOrchestrator>,
}

pub struct AppRuntime {
    config_store: ConfigStore,
    serial_manager: SerialManager,
    workspaces: DashMap<String, Arc<WorkspaceRuntime>>,
    unread_counts: DashMap<String, usize>,
    event_tx: broadcast::Sender<RuntimeEvent>,
}

impl AppRuntime {
    pub fn new() -> Result<Self> {
        let store = ConfigStore::new()?;
        Self::with_config_store(store)
    }

    pub fn with_config_store(config_store: ConfigStore) -> Result<Self> {
        let (event_tx, _) = broadcast::channel(512);
        let serial_manager = SerialManager::new(event_tx.clone());
        let runtime = Self {
            config_store,
            serial_manager,
            workspaces: DashMap::new(),
            unread_counts: DashMap::new(),
            event_tx,
        };
        Ok(runtime)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RuntimeEvent> {
        self.event_tx.subscribe()
    }

    pub fn get_global_config(&self) -> Result<GlobalConfig> {
        self.config_store.load_global_config()
    }

    pub fn save_global_config(&self, cfg: GlobalConfig) -> Result<()> {
        self.config_store.save_global_config(&cfg)
    }

    pub fn list_workspaces(&self) -> Result<Vec<WorkspaceInfo>> {
        self.config_store.list_workspaces()
    }

    pub fn open_workspace(&self, dir: &Path) -> Result<WorkspaceSnapshot> {
        let info = self.config_store.register_or_open_workspace(dir)?;
        let ws_rt = self.ensure_workspace_loaded(&info)?;
        let _ = self.event_tx.send(RuntimeEvent::WorkspaceOpened {
            workspace: info.clone(),
        });
        self.snapshot_from_runtime(&ws_rt)
    }

    pub fn get_workspace_snapshot(&self, workspace_id: &str) -> Result<WorkspaceSnapshot> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        self.unread_counts.insert(workspace_id.to_string(), 0);
        self.snapshot_from_runtime(&ws_rt)
    }

    pub fn list_project_directory(
        &self,
        workspace_id: &str,
        path: Option<&str>,
    ) -> Result<ProjectDirectory> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let root = std::fs::canonicalize(&ws_rt.info.path)?;
        let mut relative = PathBuf::new();
        for component in Path::new(path.unwrap_or("")).components() {
            match component {
                Component::Normal(part) => relative.push(part),
                Component::CurDir => {}
                _ => {
                    return Err(AiRoomError::Permission(
                        "Project path must stay inside the workspace".into(),
                    ))
                }
            }
        }

        let target = std::fs::canonicalize(root.join(&relative))?;
        if !target.starts_with(&root) {
            return Err(AiRoomError::Permission(
                "Project path must stay inside the workspace".into(),
            ));
        }
        if !target.is_dir() {
            return Err(AiRoomError::InvalidInput(format!(
                "Not a directory: {}",
                relative.display()
            )));
        }

        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&target)? {
            let entry = entry?;
            let entry_path = relative.join(entry.file_name());
            entries.push(ProjectEntry {
                name: entry.file_name().to_string_lossy().to_string(),
                path: entry_path.to_string_lossy().replace('\\', "/"),
                is_dir: entry.file_type()?.is_dir(),
            });
        }
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let parent = if relative.as_os_str().is_empty() {
            None
        } else {
            Some(
                relative
                    .parent()
                    .unwrap_or_else(|| Path::new(""))
                    .to_string_lossy()
                    .replace('\\', "/"),
            )
        };
        Ok(ProjectDirectory {
            path: relative.to_string_lossy().replace('\\', "/"),
            parent,
            entries,
        })
    }

    pub fn remove_workspace(&self, workspace_id: &str) -> Result<()> {
        self.workspaces.remove(workspace_id);
        self.config_store.remove_workspace_from_registry(workspace_id)
    }

    pub fn set_workspace_color(&self, workspace_id: &str, color: String) -> Result<WorkspaceInfo> {
        self.config_store.update_workspace_color(workspace_id, color)
    }

    pub fn reorder_workspaces(&self, ordered_ids: Vec<String>) -> Result<Vec<WorkspaceInfo>> {
        self.config_store.reorder_workspaces(&ordered_ids)
    }

    fn get_or_load_workspace(&self, workspace_id: &str) -> Result<Arc<WorkspaceRuntime>> {
        if let Some(existing) = self.workspaces.get(workspace_id) {
            return Ok(Arc::clone(existing.value()));
        }
        let info = self
            .config_store
            .list_workspaces()?
            .into_iter()
            .find(|w| w.id == workspace_id)
            .ok_or_else(|| AiRoomError::NotFound(format!("Workspace {workspace_id}")))?;
        self.ensure_workspace_loaded(&info)
    }

    fn ensure_workspace_loaded(&self, info: &WorkspaceInfo) -> Result<Arc<WorkspaceRuntime>> {
        if let Some(existing) = self.workspaces.get(&info.id) {
            return Ok(Arc::clone(existing.value()));
        }
        let global_cfg = self.config_store.load_global_config()?;
        let db_path = ConfigStore::workspace_db_path(&info.path);
        let db = WorkspaceDb::open(
            &db_path,
            &global_cfg.agent_templates,
            global_cfg.default_max_auto_turns,
            &global_cfg.language,
        )?;
        let orchestrator = Arc::new(RoomOrchestrator::new(
            info.id.clone(),
            PathBuf::from(&info.path),
            db.clone(),
            self.config_store.clone(),
            self.serial_manager.clone(),
            self.event_tx.clone(),
        ));
        let rt = Arc::new(WorkspaceRuntime {
            info: info.clone(),
            db,
            orchestrator,
        });
        self.workspaces.insert(info.id.clone(), Arc::clone(&rt));
        Ok(rt)
    }

    fn snapshot_from_runtime(&self, ws_rt: &WorkspaceRuntime) -> Result<WorkspaceSnapshot> {
        let latest_info = self
            .config_store
            .list_workspaces()?
            .into_iter()
            .find(|w| w.id == ws_rt.info.id)
            .unwrap_or_else(|| ws_rt.info.clone());
        let agents = ws_rt.db.list_agents()?;
        let rooms = ws_rt.db.list_rooms()?;
        let pending_approvals = ws_rt.db.list_pending_approvals()?;
        let serial_status = self.serial_manager.status_for_workspace(&ws_rt.info.id);
        let mut room_agent_stats = ws_rt.db.list_room_agent_stats()?;
        let global_cfg = self.config_store.load_global_config()?;

        // Ensure every AI's 1v1 DM always has baseline context window & token stats
        for agent in &agents {
            let has_dm = room_agent_stats
                .iter()
                .any(|s| s.room_id == agent.dm_room_id && s.agent_id == agent.id);
            if !has_dm {
                let provider = global_cfg
                    .providers
                    .iter()
                    .find(|p| p.id == agent.provider_id);
                let p_kind = provider
                    .map(|p| &p.kind)
                    .unwrap_or(&ProviderKind::OpenAiCompatible);
                let eff_model = if agent.model.trim().is_empty() {
                    provider.map(|p| p.default_model.as_str()).unwrap_or("")
                } else {
                    agent.model.as_str()
                };
                let context_window = infer_context_window(p_kind, eff_model);
                let mut est_ctx = estimate_text_tokens(&agent.system_prompt) + 32;
                if let Ok(dm_msgs) = ws_rt.db.list_messages(&agent.dm_room_id, 40) {
                    for m in &dm_msgs {
                        if !m.content.is_empty() {
                            est_ctx += estimate_text_tokens(&m.content) + 4;
                        }
                        est_ctx += (m.attachments.len() as u64) * 256;
                    }
                }
                room_agent_stats.push(RoomAgentStats {
                    room_id: agent.dm_room_id.clone(),
                    agent_id: agent.id.clone(),
                    last_context_tokens: est_ctx,
                    context_window,
                    total_tokens_consumed: 0,
                    turn_count: 0,
                    is_estimated: true,
                    updated_at: agent.created_at.clone(),
                });
            }
        }

        Ok(WorkspaceSnapshot {
            workspace: latest_info,
            agents,
            rooms,
            pending_approvals,
            serial_status,
            room_agent_stats,
        })
    }

    pub fn list_agent_traces(
        &self,
        workspace_id: &str,
        agent_id: &str,
        room_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AgentTurnTrace>> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        ws_rt.db.list_agent_traces(agent_id, room_id, limit)
    }

    pub fn list_messages(
        &self,
        workspace_id: &str,
        room_id: &str,
        limit: usize,
    ) -> Result<Vec<Message>> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let ws_root = Path::new(&ws_rt.info.path);
        let mut msgs = ws_rt.db.list_messages(room_id, limit)?;
        for msg in &mut msgs {
            hydrate_message_attachments(ws_root, msg);
        }
        Ok(msgs)
    }

    pub async fn send_message(
        &self,
        workspace_id: &str,
        room_id: &str,
        content: &str,
        reply_to_id: Option<String>,
    ) -> Result<Message> {
        self.send_message_with_images(workspace_id, room_id, content, Vec::new(), reply_to_id)
            .await
    }

    pub async fn send_message_with_images(
        &self,
        workspace_id: &str,
        room_id: &str,
        content: &str,
        images: Vec<SendImageInput>,
        reply_to_id: Option<String>,
    ) -> Result<Message> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        ws_rt
            .orchestrator
            .handle_user_message_with_images(room_id, content, images, reply_to_id)
            .await
    }

    pub fn upsert_agent(&self, workspace_id: &str, input: UpsertAgentInput) -> Result<Agent> {
        let is_new = input.id.is_none();
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let agent = ws_rt.db.upsert_agent(input)?;
        if is_new {
            if let Ok(rooms) = ws_rt.db.list_rooms() {
                for room in rooms {
                    if room.kind == crate::models::RoomKind::Group
                        && room.member_ids.iter().any(|id| id == &agent.id)
                    {
                        let _ = self.event_tx.send(RuntimeEvent::RoomUpdated {
                            workspace_id: workspace_id.to_string(),
                            room,
                        });
                    }
                }
            }
        }
        Ok(agent)
    }

    pub fn delete_agent(&self, workspace_id: &str, agent_id: &str) -> Result<()> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        ws_rt.db.delete_agent(agent_id)
    }

    pub fn create_room(&self, workspace_id: &str, input: CreateRoomInput) -> Result<Room> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let room = ws_rt.db.create_room(input)?;
        let _ = self.event_tx.send(RuntimeEvent::RoomUpdated {
            workspace_id: workspace_id.to_string(),
            room: room.clone(),
        });
        Ok(room)
    }

    pub fn update_room(&self, workspace_id: &str, room: Room) -> Result<Room> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        ws_rt.db.update_room(&room)?;
        let _ = self.event_tx.send(RuntimeEvent::RoomUpdated {
            workspace_id: workspace_id.to_string(),
            room: room.clone(),
        });
        Ok(room)
    }

    pub fn delete_room(&self, workspace_id: &str, room_id: &str) -> Result<()> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        ws_rt.orchestrator.cancel_room(room_id);
        ws_rt.db.delete_room(room_id)
    }

    pub fn set_room_paused(&self, workspace_id: &str, room_id: &str, paused: bool) -> Result<Room> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        if paused {
            ws_rt.orchestrator.cancel_room(room_id);
        }
        let room = ws_rt.db.set_room_paused(room_id, paused)?;
        let _ = self.event_tx.send(RuntimeEvent::RoomUpdated {
            workspace_id: workspace_id.to_string(),
            room: room.clone(),
        });
        if !paused {
            let _ = ws_rt.orchestrator.trigger_resume_if_unpaused(room_id);
        }
        Ok(room)
    }

    pub fn resolve_approval(
        &self,
        workspace_id: &str,
        approval_id: &str,
        approved: bool,
    ) -> Result<()> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        ws_rt.orchestrator.resolve_approval(approval_id, approved)
    }

    pub fn resolve_interaction(
        &self,
        workspace_id: &str,
        approval_id: &str,
        approved: bool,
        selected_option: Option<String>,
    ) -> Result<()> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        ws_rt
            .orchestrator
            .resolve_interaction(approval_id, approved, selected_option)
    }

    pub fn search_messages(
        &self,
        workspace_id: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        if let Some(ws_id) = workspace_id {
            let ws_rt = self.get_or_load_workspace(ws_id)?;
            return ws_rt
                .db
                .search_messages(&ws_rt.info.id, &ws_rt.info.name, query, limit);
        }

        let mut all_hits = Vec::new();
        for ws in self.list_workspaces()? {
            if Path::new(&ws.path).exists() {
                if let Ok(ws_rt) = self.ensure_workspace_loaded(&ws) {
                    if let Ok(hits) =
                        ws_rt
                            .db
                            .search_messages(&ws_rt.info.id, &ws_rt.info.name, query, limit)
                    {
                        all_hits.extend(hits);
                    }
                }
            }
        }
        all_hits.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        all_hits.truncate(limit);
        Ok(all_hits)
    }

    pub fn list_serial_ports(&self) -> Result<Vec<SerialPortInfo>> {
        self.serial_manager.list_ports()
    }

    pub async fn open_serial_port(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
    ) -> Result<SerialSessionStatus> {
        let status = self
            .serial_manager
            .open_port(workspace_id, port_name, baud_rate, None)
            .await?;
        let _ = self.config_store.update_workspace_serial_defaults(
            workspace_id,
            Some(port_name.to_string()),
            baud_rate,
        );
        Ok(status)
    }

    pub async fn close_serial_port(&self, workspace_id: &str) {
        self.serial_manager.close_port(workspace_id).await;
    }

    pub async fn write_serial_port(
        &self,
        workspace_id: &str,
        data: &str,
        hex_mode: bool,
        append_newline: bool,
    ) -> Result<usize> {
        self.serial_manager
            .write_serial(workspace_id, data, hex_mode, append_newline)
            .await
    }

    pub async fn set_serial_control_lines(
        &self,
        workspace_id: &str,
        dtr: Option<bool>,
        rts: Option<bool>,
    ) -> Result<()> {
        self.serial_manager
            .set_dtr_rts(workspace_id, dtr, rts)
            .await
    }

    pub fn serial_manager(&self) -> &SerialManager {
        &self.serial_manager
    }
}

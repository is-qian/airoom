use crate::config::ConfigStore;
use crate::db::WorkspaceDb;
use crate::error::{AiRoomError, Result};
use crate::feishu::{FeishuBots, FeishuManager};
use crate::git;
use crate::llm::{estimate_text_tokens, infer_context_window};
use crate::media::{
    decode_base64, encode_base64, hydrate_message_attachments, strip_data_url_prefix,
};
use crate::models::{
    Agent, AgentGroup, AgentTurnTrace, AppUpdateInfo, ApplyUpdateResult, CreateRoomInput,
    FeishuChatBinding, FeishuConfig, FeishuStatus, GitDiffFile, GitMergeResult, GitStatusResponse,
    GlobalConfig, Message, ModelOption, ProjectDirectory, ProjectEntry, ProjectFilePreview, ProviderKind,
    Room, RoomAgentStats, RuntimeEvent, SearchHit, SendImageInput, SerialPortInfo, SerialSessionStatus,
    TerminalStatus, UpdateCheckResult, UpdateConfig, UploadProjectFileInput, UpsertAgentInput,
    WorkspaceActivity, WorkspaceInfo, WorkspaceSnapshot,
};
use crate::orchestrator::RoomOrchestrator;
use crate::skills::SkillCatalog;
use crate::plugins::PluginHost;
use crate::updater;
use dashmap::DashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;

pub struct WorkspaceRuntime {
    pub info: WorkspaceInfo,
    pub db: WorkspaceDb,
    pub orchestrator: Arc<RoomOrchestrator>,
}

pub struct AppRuntime {
    config_store: ConfigStore,
    plugins: PluginHost,
    feishu_bots: RwLock<FeishuBots>,
    workspaces: DashMap<String, Arc<WorkspaceRuntime>>,
    unread_counts: DashMap<String, usize>,
    event_tx: broadcast::Sender<RuntimeEvent>,
    binary_kind: String,
    restart_handler: RwLock<Option<Arc<dyn Fn() + Send + Sync>>>,
    shutdown_handler: RwLock<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl AppRuntime {
    pub fn new() -> Result<Self> {
        let store = ConfigStore::new()?;
        Self::with_config_store(store)
    }

    pub fn with_config_store(config_store: ConfigStore) -> Result<Self> {
        let (event_tx, _) = broadcast::channel(512);
        let plugins = PluginHost::new(config_store.global_dir(),event_tx.clone());
        let feishu_bots = RwLock::new(FeishuBots::new(&config_store.load_global_config()?));
        let detected_kind =
            updater::detect_binary_kind(std::env::current_exe().ok().as_deref()).to_string();
        let runtime = Self {
            config_store,
            plugins,
            feishu_bots,
            workspaces: DashMap::new(),
            unread_counts: DashMap::new(),
            event_tx,
            binary_kind: detected_kind,
            restart_handler: RwLock::new(None),
            shutdown_handler: RwLock::new(None),
        };
        Ok(runtime)
    }

    pub fn global_dir(&self) -> &Path {
        self.config_store.global_dir()
    }

    pub fn start_connectors(self: &Arc<Self>) {
        self.feishu_bots.write().unwrap().start(self);
    }

    pub(crate) fn refresh_feishu_bots(&self) -> Result<()> {
        // Serialize the read with local saves so an older snapshot cannot win.
        let mut bots = self.feishu_bots.write().unwrap();
        if let Some(cfg) = self.config_store.load_if_feishu_changed(bots.revision)? {
            FeishuBots::validate(&cfg)?;
            bots.reconcile(self, &cfg);
        }
        Ok(())
    }

    pub fn get_feishu_status(&self) -> FeishuStatus {
        self.get_feishu_statuses().remove(0)
    }

    pub fn get_feishu_statuses(&self) -> Vec<FeishuStatus> {
        let refresh = self.refresh_feishu_bots();
        let mut statuses = self.feishu_bots.read().unwrap().statuses();
        if let Err(err) = refresh {
            for status in &mut statuses {
                status.last_error = Some(err.to_string());
            }
        }
        statuses
    }

    pub async fn test_feishu_connection(&self, cfg: FeishuConfig) -> Result<FeishuStatus> {
        FeishuManager::new(cfg).test_connection().await
    }

    pub async fn handle_feishu_webhook(
        self: &Arc<Self>,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.refresh_feishu_bots()?;
        let bot = self.feishu_bots.read().unwrap().webhook(&payload)?;
        bot.handle_webhook_payload(self, payload).await
    }

    pub fn with_binary_kind(mut self, binary_kind: impl Into<String>) -> Self {
        self.binary_kind = binary_kind.into();
        self
    }

    pub fn binary_kind(&self) -> &str {
        &self.binary_kind
    }

    pub fn set_restart_handler(&self, handler: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut guard) = self.restart_handler.write() {
            *guard = Some(handler);
        }
    }

    pub fn request_restart(&self) -> bool {
        let handler = self
            .restart_handler
            .read()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(cb) = handler {
            cb();
            true
        } else {
            false
        }
    }

    pub fn set_shutdown_handler(&self, handler: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut guard) = self.shutdown_handler.write() {
            *guard = Some(handler);
        }
    }

    pub fn request_shutdown(&self) -> bool {
        let handler = self
            .shutdown_handler
            .read()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(cb) = handler {
            cb();
            true
        } else {
            false
        }
    }

    /// Cancel Feishu connectors and all active workspace orchestration without
    /// waiting on plugin teardown.
    pub fn cancel_background_work(&self) {
        if let Ok(mut bots) = self.feishu_bots.write() {
            bots.shutdown();
        }
        let loaded: Vec<_> = self
            .workspaces
            .iter()
            .map(|ws| Arc::clone(ws.value()))
            .collect();
        for ws in loaded {
            ws.orchestrator.cancel_all();
        }
    }

    /// Synchronously stop connectors, in-flight tasks, and all plugin workers.
    pub fn shutdown(&self) {
        self.cancel_background_work();
        self.plugins.shutdown();
        self.workspaces.clear();
    }

    /// Gracefully stop connectors, cancel active agent/BMAD turns (giving CLI
    /// children a brief window to unwind and be killed on drop), then tear
    /// down all plugin workers off the async runtime.
    pub async fn shutdown_graceful(&self) {
        self.cancel_background_work();
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        let plugins = self.plugins.clone();
        let _ = tokio::task::spawn_blocking(move || plugins.shutdown()).await;
        self.workspaces.clear();
    }

    fn resolve_update_config(
        &self,
        repository: Option<String>,
        mirror_prefix: Option<String>,
        include_prereleases: Option<bool>,
    ) -> Result<UpdateConfig> {
        let mut cfg = self.config_store.load_global_config()?.update;
        if let Some(repo) = repository {
            cfg.repository = repo;
        }
        if let Some(mirror) = mirror_prefix {
            cfg.mirror_prefix = mirror;
        }
        if let Some(pre) = include_prereleases {
            cfg.include_prereleases = pre;
        }
        Ok(cfg)
    }

    pub fn get_update_info(&self) -> Result<AppUpdateInfo> {
        let cfg = self.config_store.load_global_config()?.update;
        Ok(updater::build_app_update_info(&self.binary_kind, &cfg))
    }

    pub async fn check_for_updates(
        &self,
        repository: Option<String>,
        mirror_prefix: Option<String>,
        include_prereleases: Option<bool>,
    ) -> Result<UpdateCheckResult> {
        let cfg = self.resolve_update_config(repository, mirror_prefix, include_prereleases)?;
        updater::check_for_updates(&self.binary_kind, &cfg).await
    }

    pub async fn apply_update(
        &self,
        repository: Option<String>,
        mirror_prefix: Option<String>,
        include_prereleases: Option<bool>,
    ) -> Result<ApplyUpdateResult> {
        let cfg = self.resolve_update_config(repository, mirror_prefix, include_prereleases)?;
        updater::download_and_apply_update(&self.binary_kind, &cfg).await
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RuntimeEvent> {
        self.event_tx.subscribe()
    }

    pub fn get_global_config(&self) -> Result<GlobalConfig> {
        self.config_store.load_global_config()
    }

    fn provider(&self, provider_id: &str) -> Result<crate::models::ProviderConfig> {
        self.get_global_config()?
            .providers
            .into_iter()
            .find(|p| p.id == provider_id)
            .ok_or_else(|| AiRoomError::NotFound("Provider".into()))
    }

    pub async fn account_quota(
        &self,
        provider_id: &str,
    ) -> Result<crate::account_quota::AccountQuota> {
        let provider = self.provider(provider_id)?;
        crate::account_quota::read(&provider, self.config_store.global_dir()).await
    }

    pub async fn list_provider_models(&self, provider_id: &str) -> Result<Vec<ModelOption>> {
        let provider = self.provider(provider_id)?;
        crate::model_catalog::list(&provider, self.config_store.global_dir()).await
    }

    pub fn save_global_config(&self, mut cfg: GlobalConfig) -> Result<()> {
        let mut bots = self.feishu_bots.write().unwrap();
        for bot in cfg.feishu_bots_mut() {
            bot.app_id = bot.app_id.trim().to_string();
            bot.verification_token = bot.verification_token.trim().to_string();
        }
        FeishuBots::validate(&cfg)?;
        let cfg = self.config_store.update_global_config(|current| {
            *current = cfg;
            Ok(())
        })?;
        bots.reconcile(self, &cfg);
        Ok(())
    }

    pub(crate) fn bind_feishu_chat(
        &self,
        manager: &FeishuManager,
        binding: FeishuChatBinding,
    ) -> Result<()> {
        let mut bots = self.feishu_bots.write().unwrap();
        let cfg = self.config_store.update_global_config(|cfg| {
            let bot = cfg
                .feishu_bots_mut()
                .find(|bot| manager.is_current(bot))
                .ok_or_else(|| AiRoomError::InvalidInput("Feishu bot is no longer active".into()))?;
            bot.bindings.retain(|b| b.chat_id != binding.chat_id);
            bot.bindings.push(binding);
            Ok(())
        })?;
        bots.reconcile(self, &cfg);
        Ok(())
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

    pub fn list_rooms(&self, workspace_id: &str) -> Result<Vec<Room>> {
        self.get_or_load_workspace(workspace_id)?.db.list_rooms()
    }

    pub fn active_work(&self) -> Result<std::collections::HashMap<String, crate::models::ActiveWork>> {
        let loaded: Vec<_> = self.workspaces.iter().map(|ws| Arc::clone(ws.value())).collect();
        let mut work = std::collections::HashMap::new();
        for ws in loaded {
            if let Some(activity) = ws.orchestrator.active_work()? {
                work.insert(ws.info.id.clone(), activity);
            }
        }
        Ok(work)
    }

    pub fn get_workspace_activity(&self, workspace_id: &str) -> Result<WorkspaceActivity> {
        self.get_or_load_workspace(workspace_id)?
            .orchestrator
            .workspace_activity()
    }

    pub async fn hardware_query(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        request: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let generation = self.plugins.project_generation("hardware")?;
        self.project_query("hardware", &generation, workspace_id, room_id, request).await
    }

    pub(crate) fn panel_root(&self, ws: &WorkspaceRuntime, room_id: Option<&str>) -> Result<PathBuf> {
        if let Some(id) = room_id {
            let room = ws.db.get_room(id)?
                .ok_or_else(|| AiRoomError::NotFound("Room unavailable".into()))?;
            return ws.orchestrator.extension_root(&room);
        }
        let root = PathBuf::from(&ws.info.path);
        if !root.is_dir() {
            return Err(AiRoomError::NotFound("Workspace unavailable".into()));
        }
        Ok(root)
    }

    pub(crate) async fn project_query(
        &self, plugin: &str, generation: &str, workspace_id: &str,
        room_id: Option<&str>, request: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let ws = self.get_or_load_workspace(workspace_id)?;
        let root = self.panel_root(&ws, room_id)?;
        if matches!(
            request["action"].as_str(),
            Some("bmad_preview" | "bmad_publish")
        ) {
            let room = room_id
                .ok_or_else(|| AiRoomError::InvalidInput("Group required".into()))?
                .to_owned();
            let orchestrator = ws.orchestrator.clone();
            let (plugin, generation) = (plugin.to_owned(), generation.to_owned());
            return tokio::task::spawn_blocking(move || {
                orchestrator.proposal_action(&plugin, &generation, &room, &request)
            })
            .await
            .map_err(|_| AiRoomError::Other("Check the output before retrying".into()))?;
        }
        self.plugins.scoped_call(plugin, generation, "query",
            serde_json::json!({"root":root,"room":room_id,"request":request})).await
    }

    fn resolve_effective_root(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
    ) -> Result<(Arc<WorkspaceRuntime>, PathBuf)> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let room = match room_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(rid) => ws_rt.db.get_room(rid)?,
            None => None,
        };
        let effective = git::resolve_room_effective_path(Path::new(&ws_rt.info.path), room.as_ref());
        Ok((ws_rt, effective))
    }

    fn resolve_workspace_path_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        path: Option<&str>,
    ) -> Result<(PathBuf, PathBuf, PathBuf)> {
        let (_ws_rt, effective) = self.resolve_effective_root(workspace_id, room_id)?;
        let root = std::fs::canonicalize(&effective)?;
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
        Ok((root, relative, target))
    }

    pub fn project_entry_path_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        path: &str,
    ) -> Result<PathBuf> {
        let (_, _, target) =
            self.resolve_workspace_path_in_room(workspace_id, room_id, Some(path))?;
        Ok(target)
    }

    pub fn list_project_directory(
        &self,
        workspace_id: &str,
        path: Option<&str>,
    ) -> Result<ProjectDirectory> {
        self.list_project_directory_in_room(workspace_id, None, path)
    }

    pub fn list_project_directory_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        path: Option<&str>,
    ) -> Result<ProjectDirectory> {
        let (_root, relative, target) =
            self.resolve_workspace_path_in_room(workspace_id, room_id, path)?;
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

    pub fn read_project_file(
        &self,
        workspace_id: &str,
        path: &str,
    ) -> Result<ProjectFilePreview> {
        self.read_project_file_in_room(workspace_id, None, path)
    }

    pub fn read_project_file_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        path: &str,
    ) -> Result<ProjectFilePreview> {
        const MAX_TEXT_PREVIEW_BYTES: usize = 256 * 1024;
        const MAX_IMAGE_PREVIEW_BYTES: u64 = 5 * 1024 * 1024;

        let (_root, relative, target) =
            self.resolve_workspace_path_in_room(workspace_id, room_id, Some(path))?;
        if !target.is_file() {
            return Err(AiRoomError::InvalidInput(format!(
                "Not a file: {}",
                relative.display()
            )));
        }

        let rel_str = relative.to_string_lossy().replace('\\', "/");
        let name = relative
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| rel_str.clone());
        let size = std::fs::metadata(&target)?.len();

        let ext = relative
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let image_mime = match ext.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "webp" => Some("image/webp"),
            "gif" => Some("image/gif"),
            "bmp" => Some("image/bmp"),
            "ico" => Some("image/x-icon"),
            _ => None,
        };

        if let Some(mime) = image_mime {
            if size > MAX_IMAGE_PREVIEW_BYTES {
                return Ok(ProjectFilePreview {
                    path: rel_str,
                    name,
                    size,
                    is_binary: true,
                    mime_type: mime.to_string(),
                    content: String::new(),
                    truncated: true,
                });
            }
            let bytes = std::fs::read(&target)?;
            return Ok(ProjectFilePreview {
                path: rel_str,
                name,
                size,
                is_binary: false,
                mime_type: mime.to_string(),
                content: format!("data:{mime};base64,{}", encode_base64(&bytes)),
                truncated: false,
            });
        }

        let mut file = std::fs::File::open(&target)?;
        let mut buf = Vec::with_capacity((size as usize).min(MAX_TEXT_PREVIEW_BYTES));
        file.by_ref()
            .take(MAX_TEXT_PREVIEW_BYTES as u64)
            .read_to_end(&mut buf)?;
        let truncated = size > MAX_TEXT_PREVIEW_BYTES as u64;

        if buf.contains(&0) {
            return Ok(ProjectFilePreview {
                path: rel_str,
                name,
                size,
                is_binary: true,
                mime_type: "application/octet-stream".to_string(),
                content: String::new(),
                truncated,
            });
        }

        let text = match std::str::from_utf8(&buf) {
            Ok(s) => s.to_string(),
            Err(err) if truncated && err.error_len().is_none() => {
                // Truncation cut through a multi-byte UTF-8 character at the boundary
                String::from_utf8_lossy(&buf[..err.valid_up_to()]).to_string()
            }
            Err(_) => {
                return Ok(ProjectFilePreview {
                    path: rel_str,
                    name,
                    size,
                    is_binary: true,
                    mime_type: "application/octet-stream".to_string(),
                    content: String::new(),
                    truncated,
                });
            }
        };

        Ok(ProjectFilePreview {
            path: rel_str,
            name,
            size,
            is_binary: false,
            mime_type: "text/plain".to_string(),
            content: text,
            truncated,
        })
    }

    pub fn import_project_paths(
        &self,
        workspace_id: &str,
        target_dir: &str,
        source_paths: Vec<String>,
    ) -> Result<Vec<String>> {
        self.import_project_paths_in_room(workspace_id, None, target_dir, source_paths)
    }

    pub fn import_project_paths_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        target_dir: &str,
        source_paths: Vec<String>,
    ) -> Result<Vec<String>> {
        let (root, rel_dir, dest_dir) =
            self.resolve_workspace_path_in_room(workspace_id, room_id, Some(target_dir))?;
        if !dest_dir.is_dir() {
            return Err(AiRoomError::InvalidInput(format!(
                "Target is not a directory: {}",
                rel_dir.display()
            )));
        }

        let mut imported = Vec::new();
        for raw_src in source_paths {
            let trimmed = raw_src.trim();
            if trimmed.is_empty() {
                continue;
            }
            let src = std::fs::canonicalize(Path::new(trimmed))?;
            let Some(file_name) = src.file_name() else {
                continue;
            };
            let dest = dest_dir.join(file_name);
            if src == dest {
                continue;
            }
            if src.is_dir() {
                if dest.starts_with(&src) {
                    return Err(AiRoomError::InvalidInput(
                        "Cannot copy a directory into itself".into(),
                    ));
                }
                copy_dir_recursive(&src, &dest)?;
            } else if src.is_file() {
                std::fs::copy(&src, &dest)?;
            } else {
                continue;
            }
            if let Ok(rel) = dest.strip_prefix(&root) {
                imported.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        Ok(imported)
    }

    pub fn save_uploaded_project_files(
        &self,
        workspace_id: &str,
        target_dir: &str,
        files: Vec<UploadProjectFileInput>,
    ) -> Result<Vec<String>> {
        self.save_uploaded_project_files_in_room(workspace_id, None, target_dir, files)
    }

    pub fn save_uploaded_project_files_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        target_dir: &str,
        files: Vec<UploadProjectFileInput>,
    ) -> Result<Vec<String>> {
        const MAX_UPLOAD_BYTES: usize = 50 * 1024 * 1024;
        let (root, rel_dir, dest_dir) =
            self.resolve_workspace_path_in_room(workspace_id, room_id, Some(target_dir))?;
        if !dest_dir.is_dir() {
            return Err(AiRoomError::InvalidInput(format!(
                "Target is not a directory: {}",
                rel_dir.display()
            )));
        }

        let mut saved = Vec::new();
        for item in files {
            let file_name = validate_single_entry_name(&item.name)?;
            let (_mime, b64) = strip_data_url_prefix(&item.data_base64);
            let bytes = decode_base64(b64)?;
            if bytes.len() > MAX_UPLOAD_BYTES {
                return Err(AiRoomError::InvalidInput(format!(
                    "Uploaded file exceeds 50 MB limit: {}",
                    item.name
                )));
            }
            let dest = dest_dir.join(file_name);
            std::fs::write(&dest, bytes)?;
            if let Ok(rel) = dest.strip_prefix(&root) {
                saved.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        Ok(saved)
    }

    pub fn create_project_entry(
        &self,
        workspace_id: &str,
        parent_dir: &str,
        name: &str,
        is_dir: bool,
    ) -> Result<ProjectEntry> {
        self.create_project_entry_in_room(workspace_id, None, parent_dir, name, is_dir)
    }

    pub fn create_project_entry_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        parent_dir: &str,
        name: &str,
        is_dir: bool,
    ) -> Result<ProjectEntry> {
        let (root, rel_parent, parent_abs) =
            self.resolve_workspace_path_in_room(workspace_id, room_id, Some(parent_dir))?;
        if !parent_abs.is_dir() {
            return Err(AiRoomError::InvalidInput(format!(
                "Not a directory: {}",
                rel_parent.display()
            )));
        }
        let clean_name = validate_single_entry_name(name)?;
        let target = parent_abs.join(&clean_name);
        if target.exists() {
            return Err(AiRoomError::InvalidInput(format!(
                "Already exists: {clean_name}"
            )));
        }
        if is_dir {
            std::fs::create_dir(&target)?;
        } else {
            std::fs::File::create(&target)?;
        }
        let rel = target
            .strip_prefix(&root)
            .map_err(|_| AiRoomError::Permission("Path escaped workspace".into()))?;
        Ok(ProjectEntry {
            name: clean_name,
            path: rel.to_string_lossy().replace('\\', "/"),
            is_dir,
        })
    }

    pub fn rename_project_entry(
        &self,
        workspace_id: &str,
        path: &str,
        new_name: &str,
    ) -> Result<ProjectEntry> {
        self.rename_project_entry_in_room(workspace_id, None, path, new_name)
    }

    pub fn rename_project_entry_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        path: &str,
        new_name: &str,
    ) -> Result<ProjectEntry> {
        let (root, rel, target) =
            self.resolve_workspace_path_in_room(workspace_id, room_id, Some(path))?;
        if rel.as_os_str().is_empty() || target == root {
            return Err(AiRoomError::InvalidInput(
                "Cannot rename workspace root directory".into(),
            ));
        }
        let clean_name = validate_single_entry_name(new_name)?;
        let parent = target.parent().ok_or_else(|| {
            AiRoomError::InvalidInput("Cannot determine parent directory".into())
        })?;
        let dest = parent.join(&clean_name);
        let is_dir = target.is_dir();
        if dest != target {
            if dest.exists() {
                return Err(AiRoomError::InvalidInput(format!(
                    "Target already exists: {clean_name}"
                )));
            }
            std::fs::rename(&target, &dest)?;
        }
        let new_rel = dest
            .strip_prefix(&root)
            .map_err(|_| AiRoomError::Permission("Path escaped workspace".into()))?;
        Ok(ProjectEntry {
            name: clean_name,
            path: new_rel.to_string_lossy().replace('\\', "/"),
            is_dir,
        })
    }

    pub fn delete_project_entry(&self, workspace_id: &str, path: &str) -> Result<()> {
        self.delete_project_entry_in_room(workspace_id, None, path)
    }

    pub fn delete_project_entry_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        path: &str,
    ) -> Result<()> {
        let (root, rel, target) =
            self.resolve_workspace_path_in_room(workspace_id, room_id, Some(path))?;
        if rel.as_os_str().is_empty() || target == root {
            return Err(AiRoomError::InvalidInput(
                "Cannot delete workspace root directory".into(),
            ));
        }
        if target.is_dir() {
            std::fs::remove_dir_all(&target)?;
        } else {
            std::fs::remove_file(&target)?;
        }
        Ok(())
    }

    pub fn remove_workspace(&self, workspace_id: &str) -> Result<()> {
        self.plugins.cancel_workspace(workspace_id);
        self.workspaces.remove(workspace_id);
        self.config_store.remove_workspace_from_registry(workspace_id)
    }

    pub fn set_workspace_color(&self, workspace_id: &str, color: String) -> Result<WorkspaceInfo> {
        self.config_store.update_workspace_color(workspace_id, color)
    }

    pub fn reorder_workspaces(&self, ordered_ids: Vec<String>) -> Result<Vec<WorkspaceInfo>> {
        self.config_store.reorder_workspaces(&ordered_ids)
    }

    pub(crate) fn get_or_load_workspace(
        &self,
        workspace_id: &str,
    ) -> Result<Arc<WorkspaceRuntime>> {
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
        let db = WorkspaceDb::open_with_defaults(
            &db_path,
            global_cfg.default_max_auto_turns,
            &global_cfg.language,
            || {
                let mut templates = global_cfg.agent_templates;
                crate::skills::roles::apply(self.global_dir(), &mut templates)?;
                Ok(templates)
            },
        )?;
        let orchestrator = Arc::new(RoomOrchestrator::new(
            info.id.clone(),
            PathBuf::from(&info.path),
            db.clone(),
            self.config_store.clone(),
            self.plugins.clone(),
            self.event_tx.clone(),
        ));
        if tokio::runtime::Handle::try_current().is_ok() {
            orchestrator.start_idle_consolidation();
        }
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
        let agents = ws_rt.db.list_sidebar_agents()?;
        let agent_groups = ws_rt.db.list_agent_groups()?;
        let available_skills = SkillCatalog::load(self.config_store.global_dir()).into_skills();
        let rooms = ws_rt.db.list_rooms()?;
        let WorkspaceActivity {
            pending_approvals,
            agent_activity,
        } = ws_rt.orchestrator.workspace_activity()?;
        let serial_status = self.plugins.status_for_workspace(&ws_rt.info.id);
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
            agent_groups,
            available_skills,
            rooms,
            pending_approvals,
            agent_activity,
            serial_status,
            room_agent_stats,
        })
    }

    pub fn api_usage(&self, workspace_id: &str, since: i64) -> Result<Vec<crate::models::ApiUsageRow>> {
        self.get_or_load_workspace(workspace_id)?.db.api_usage(since)
    }

    pub fn api_usage_24h(&self, workspace_id: &str) -> Result<Vec<crate::models::ApiUsageRow>> {
        let workspace = self.get_or_load_workspace(workspace_id)?;
        let now = chrono::Utc::now().timestamp();
        workspace.db.api_usage_between(now - 24 * 60 * 60, now)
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

    pub fn cancel_agent_trace(&self, workspace_id: &str, trace_id: &str) -> Result<bool> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        ws_rt.orchestrator.cancel_trace(trace_id)
    }

    pub fn clear_agent_traces(
        &self,
        workspace_id: &str,
        agent_id: &str,
        trace_id: Option<&str>,
    ) -> Result<usize> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        if let Some(tid) = trace_id {
            let _ = ws_rt.orchestrator.cancel_trace(tid);
        } else {
            ws_rt.orchestrator.cancel_agent_traces(agent_id);
        }
        ws_rt.db.clear_agent_traces(agent_id, trace_id)
    }

    pub fn list_messages(
        &self,
        workspace_id: &str,
        room_id: &str,
        limit: usize,
    ) -> Result<Vec<Message>> {
        self.list_messages_with_anchor(workspace_id, room_id, limit, None)
    }

    pub fn list_messages_with_anchor(
        &self,
        workspace_id: &str,
        room_id: &str,
        limit: usize,
        anchor: Option<&str>,
    ) -> Result<Vec<Message>> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let ws_root = Path::new(&ws_rt.info.path);
        let mut msgs = ws_rt.db.list_messages_with_anchor(room_id, limit, anchor)?;
        for msg in &mut msgs {
            hydrate_message_attachments(ws_root, msg);
        }
        Ok(msgs)
    }

    pub fn list_input_history(
        &self,
        workspace_id: &str,
        room_id: &str,
        before: &str,
    ) -> Result<Vec<(String, String)>> {
        let ws = self.get_or_load_workspace(workspace_id)?;
        ws.db.list_input_history(room_id, before)
    }

    pub fn active_bmad_updates(&self) -> Result<Vec<crate::bmad::TaskUpdate>> {
        let mut updates = Vec::new();
        for ws in self.list_workspaces()? {
            let path = ConfigStore::workspace_db_path(&ws.path);
            if let Ok(rows) = WorkspaceDb::active_bmad_updates(&path, &ws.id) {
                updates.extend(rows);
            }
        }
        Ok(updates)
    }

    pub fn bmad_tasks(&self, workspace_id: &str, room_id: &str) -> Result<Vec<crate::bmad::Task>> {
        self.get_or_load_workspace(workspace_id)?.orchestrator.bmad_tasks(room_id)
    }

    pub fn bmad_history(&self, workspace_id: &str, room_id: &str, before: &str) -> Result<crate::bmad::HistoryPage> {
        self.get_or_load_workspace(workspace_id)?.db.bmad_history(room_id, before)
    }

    pub fn bmad_archived_task(&self, workspace_id: &str, room_id: &str, id: &str) -> Result<crate::bmad::Task> {
        self.get_or_load_workspace(workspace_id)?.db.bmad_archived_task(room_id, id)
    }

    pub fn bmad_command(&self, workspace_id: &str, room_id: &str, command: crate::bmad::Command) -> Result<()> {
        self.get_or_load_workspace(workspace_id)?.orchestrator.bmad_command(room_id, command)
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
        if !input.reasoning_effort.is_empty() {
            let config = self.get_global_config()?;
            let provider = config
                .providers
                .iter()
                .find(|p| p.id == input.provider_id)
                .ok_or_else(|| AiRoomError::InvalidInput("Unknown model provider".into()))?;
            provider
                .kind
                .validate_reasoning_effort(&input.reasoning_effort)?;
        }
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
        if let Ok(rooms) = ws_rt.db.list_rooms() {
            for r in rooms {
                if r.member_ids.len() == 1 && r.member_ids[0] == agent_id && r.kind == crate::models::RoomKind::Dm {
                    if let Some(ref wt_path) = r.worktree_path {
                        let _ = git::remove_room_worktree(Path::new(&ws_rt.info.path), wt_path, true);
                    }
                }
            }
        }
        ws_rt.db.delete_agent(agent_id)
    }

    pub fn create_agent_group(&self, workspace_id: &str, name: &str) -> Result<AgentGroup> {
        self.get_or_load_workspace(workspace_id)?
            .db
            .create_agent_group(name)
    }

    pub fn rename_agent_group(
        &self,
        workspace_id: &str,
        group_id: &str,
        name: &str,
    ) -> Result<AgentGroup> {
        self.get_or_load_workspace(workspace_id)?
            .db
            .rename_agent_group(group_id, name)
    }

    pub fn delete_agent_group(&self, workspace_id: &str, group_id: &str) -> Result<()> {
        self.get_or_load_workspace(workspace_id)?
            .db
            .delete_agent_group(group_id)
    }

    pub fn assign_agent_to_group(
        &self,
        workspace_id: &str,
        agent_id: &str,
        group_id: Option<&str>,
        before_id: Option<&str>,
    ) -> Result<Agent> {
        self.get_or_load_workspace(workspace_id)?
            .db
            .assign_agent_to_group(agent_id, group_id, before_id)
    }

    pub fn create_room(&self, workspace_id: &str, input: CreateRoomInput) -> Result<Room> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let create_wt = input.create_worktree;
        let requested_branch = input.worktree_branch.clone();
        let mut room = ws_rt.db.create_room(input)?;
        if create_wt {
            let worktrees_root = self.config_store.global_dir().join("worktrees");
            match git::create_room_worktree(
                Path::new(&ws_rt.info.path),
                &worktrees_root,
                workspace_id,
                &room.id,
                &room.name,
                requested_branch.as_deref(),
            ) {
                Ok((wt_path, wt_branch)) => {
                    room.worktree_path = Some(wt_path);
                    room.worktree_branch = Some(wt_branch);
                    ws_rt.db.update_room(&room)?;
                }
                Err(e) => {
                    let _ = ws_rt.db.delete_room(&room.id);
                    return Err(e);
                }
            }
        }
        let _ = self.event_tx.send(RuntimeEvent::RoomUpdated {
            workspace_id: workspace_id.to_string(),
            room: room.clone(),
        });
        Ok(room)
    }

    pub fn update_room(&self, workspace_id: &str, mut room: Room) -> Result<Room> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        if let Ok(Some(existing)) = ws_rt.db.get_room(&room.id) {
            if room.worktree_path.is_none() && existing.worktree_path.is_some() {
                room.worktree_path = existing.worktree_path;
            }
            if room.worktree_branch.is_none() && existing.worktree_branch.is_some() {
                room.worktree_branch = existing.worktree_branch;
            }
        }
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
        if let Ok(Some(existing)) = ws_rt.db.get_room(room_id) {
            if let Some(ref wt_path) = existing.worktree_path {
                let _ = git::remove_room_worktree(Path::new(&ws_rt.info.path), wt_path, true);
            }
        }
        ws_rt.db.delete_room(room_id)
    }

    pub fn bind_room_worktree(
        &self,
        workspace_id: &str,
        room_id: &str,
        branch_name: Option<String>,
    ) -> Result<Room> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let mut room = ws_rt
            .db
            .get_room(room_id)?
            .ok_or_else(|| AiRoomError::NotFound(format!("Room {room_id}")))?;
        if let Some(ref existing_path) = room.worktree_path {
            if Path::new(existing_path).is_dir() {
                return Err(AiRoomError::InvalidInput(
                    "Room already has an active Git worktree".into(),
                ));
            }
        }
        let worktrees_root = self.config_store.global_dir().join("worktrees");
        let (wt_path, wt_branch) = git::create_room_worktree(
            Path::new(&ws_rt.info.path),
            &worktrees_root,
            workspace_id,
            &room.id,
            &room.name,
            branch_name.as_deref(),
        )?;
        room.worktree_path = Some(wt_path);
        room.worktree_branch = Some(wt_branch);
        ws_rt.db.update_room(&room)?;
        let _ = self.event_tx.send(RuntimeEvent::RoomUpdated {
            workspace_id: workspace_id.to_string(),
            room: room.clone(),
        });
        Ok(room)
    }

    pub fn unbind_room_worktree(
        &self,
        workspace_id: &str,
        room_id: &str,
        remove_files: bool,
        force: bool,
    ) -> Result<Room> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let mut room = ws_rt
            .db
            .get_room(room_id)?
            .ok_or_else(|| AiRoomError::NotFound(format!("Room {room_id}")))?;
        if remove_files {
            if let Some(ref wt_path) = room.worktree_path {
                git::remove_room_worktree(Path::new(&ws_rt.info.path), wt_path, force)?;
            }
        }
        room.worktree_path = None;
        room.worktree_branch = None;
        ws_rt.db.update_room(&room)?;
        let _ = self.event_tx.send(RuntimeEvent::RoomUpdated {
            workspace_id: workspace_id.to_string(),
            room: room.clone(),
        });
        Ok(room)
    }

    pub fn merge_room_worktree(
        &self,
        workspace_id: &str,
        room_id: &str,
        commit_message: Option<String>,
    ) -> Result<GitMergeResult> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let room = ws_rt
            .db
            .get_room(room_id)?
            .ok_or_else(|| AiRoomError::NotFound(format!("Room {room_id}")))?;
        let wt_path = room
            .worktree_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AiRoomError::InvalidInput("Room does not have a Git worktree".into()))?;
        let branch = room
            .worktree_branch
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AiRoomError::InvalidInput("Room worktree has no branch".into()))?;
        git::merge_room_worktree(
            Path::new(&ws_rt.info.path),
            wt_path,
            branch,
            commit_message.as_deref(),
        )
    }

    pub async fn git_action(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        repo: String,
        request: git::panel::GitAction,
    ) -> Result<git::panel::GitResult> {
        let ws = self.get_or_load_workspace(workspace_id)?;
        let room = room_id
            .map(|id| {
                ws.db.get_room(id)?
                    .ok_or_else(|| AiRoomError::NotFound(format!("Room {id}")))
            })
            .transpose()?;
        tokio::task::spawn_blocking(move || {
            git::panel::execute(Path::new(&ws.info.path), room.as_ref(), &repo, request)
        })
        .await
        .map_err(|e| AiRoomError::Other(e.to_string()))?
    }

    pub fn commit_room_changes(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        message: &str,
    ) -> Result<String> {
        let (_ws_rt, effective) = self.resolve_effective_root(workspace_id, room_id)?;
        git::commit_room_changes(&effective, message)
    }

    pub fn get_git_status(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
    ) -> Result<GitStatusResponse> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let room = match room_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(rid) => ws_rt.db.get_room(rid)?,
            None => None,
        };
        git::get_git_status(Path::new(&ws_rt.info.path), room.as_ref())
    }

    pub fn get_git_diff(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        file_path: &str,
    ) -> Result<GitDiffFile> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        let room = match room_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(rid) => ws_rt.db.get_room(rid)?,
            None => None,
        };
        git::get_git_diff(Path::new(&ws_rt.info.path), room.as_ref(), file_path)
    }

    pub fn cancel_room(&self, workspace_id: &str, room_id: &str) -> Result<bool> {
        let ws_rt = self.get_or_load_workspace(workspace_id)?;
        Ok(ws_rt.orchestrator.cancel_room(room_id))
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

    fn agent_memory_context(
        &self,
        workspace_id: &str,
        agent_id: &str,
    ) -> Result<(Arc<WorkspaceRuntime>, Agent, crate::memory::MemoryStore)> {
        let ws = self.get_or_load_workspace(workspace_id)?;
        let agent = ws
            .db
            .get_agent(agent_id)?
            .ok_or_else(|| AiRoomError::NotFound(format!("Agent {agent_id}")))?;
        let store = crate::memory::MemoryStore::for_workspace(std::path::Path::new(&ws.info.path));
        Ok((ws, agent, store))
    }

    /// Lists (empty query) or searches one agent's memory files in a project,
    /// along with pending episode paths, active CLI sessions, and consolidation history.
    pub fn agent_memory(
        &self,
        workspace_id: &str,
        agent_id: &str,
        query: &str,
        limit: usize,
    ) -> Result<serde_json::Value> {
        let (ws, agent, store) = self.agent_memory_context(workspace_id, agent_id)?;
        let limit = limit.clamp(1, 200);
        let terms: Vec<String> = query.split_whitespace().map(str::to_string).collect();
        let dir = store.agent_dir(agent_id)?;
        let consolidated_set = ws.db.consolidated_episode_paths(agent_id)?;
        let entries = if terms.is_empty() {
            let list = store.list(agent_id, limit)?;
            serde_json::Value::Array(
                list.into_iter()
                    .map(|e| {
                        let is_ep = e.category == "episode";
                        let consolidated = is_ep && consolidated_set.contains(&e.path);
                        let mut v = serde_json::to_value(&e).unwrap_or_default();
                        if let Some(obj) = v.as_object_mut() {
                            obj.insert("consolidated".into(), serde_json::Value::Bool(consolidated));
                        }
                        v
                    })
                    .collect(),
            )
        } else {
            let hits = store.search(agent_id, &terms, limit)?;
            serde_json::Value::Array(
                hits.into_iter()
                    .map(|h| {
                        let is_ep = h.category == "episode";
                        let consolidated = is_ep && consolidated_set.contains(&h.path);
                        let mut v = serde_json::to_value(&h).unwrap_or_default();
                        if let Some(obj) = v.as_object_mut() {
                            obj.insert("consolidated".into(), serde_json::Value::Bool(consolidated));
                        }
                        v
                    })
                    .collect(),
            )
        };
        let pending_episodes: Vec<String> =
            crate::memory::consolidate::pending_episodes(&ws.db, &store, agent_id)?
                .into_iter()
                .map(|p| p.path)
                .collect();
        let rooms = ws.db.list_rooms().unwrap_or_default();
        let sessions: Vec<serde_json::Value> = ws
            .db
            .list_agent_sessions(agent_id)?
            .into_iter()
            .map(|s| {
                let room_name = rooms
                    .iter()
                    .find(|r| r.id == s.room_id)
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| s.room_id.clone());
                let mut v = serde_json::to_value(&s).unwrap_or_default();
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("room_name".into(), serde_json::Value::String(room_name));
                }
                v
            })
            .collect();
        let consolidations = ws.db.list_consolidations(agent_id, 20)?;
        let global_cfg = self.config_store.load_global_config()?;
        let agent_provider = global_cfg
            .providers
            .iter()
            .find(|p| p.id == agent.provider_id);
        let fallback_api = global_cfg.providers.iter().find(|p| {
            matches!(p.kind, ProviderKind::OpenAiCompatible) && !p.base_url.trim().is_empty()
        });
        let llm_available = crate::memory::consolidate::pick_llm_provider(
            agent_provider,
            fallback_api,
            crate::memory::consolidate::ConsolidateMode::Llm,
        )
        .is_some();
        Ok(serde_json::json!({
            "dir": dir,
            "index_chars": store.index_char_count(agent_id),
            "index_budget": crate::memory::store::INDEX_BUDGET_CHARS,
            "entries": entries,
            "pending_episodes": pending_episodes,
            "sessions": sessions,
            "consolidations": consolidations,
            "llm_available": llm_available,
        }))
    }

    pub fn agent_memory_file(&self, workspace_id: &str, agent_id: &str, path: &str) -> Result<String> {
        let (_, _, store) = self.agent_memory_context(workspace_id, agent_id)?;
        store.read(agent_id, path)
    }

    pub fn write_agent_memory_file(
        &self,
        workspace_id: &str,
        agent_id: &str,
        path: &str,
        content: &str,
    ) -> Result<usize> {
        let (_, _, store) = self.agent_memory_context(workspace_id, agent_id)?;
        store.write_file(agent_id, path, content)
    }

    pub fn delete_agent_memory_file(
        &self,
        workspace_id: &str,
        agent_id: &str,
        path: &str,
    ) -> Result<()> {
        let (_, _, store) = self.agent_memory_context(workspace_id, agent_id)?;
        store.delete_file(agent_id, path)
    }

    pub fn create_agent_memory_note(
        &self,
        workspace_id: &str,
        agent_id: &str,
        title: &str,
        content: &str,
        kind: &str,
        sources: &[String],
    ) -> Result<String> {
        let (_, _, store) = self.agent_memory_context(workspace_id, agent_id)?;
        let kind = match kind.trim() {
            "decision" | "fact" | "preference" | "lesson" | "todo" => kind.trim(),
            _ => "fact",
        };
        store.remember(agent_id, title, content, kind, sources)
    }

    pub async fn consolidate_agent_memory(
        &self,
        workspace_id: &str,
        agent_id: &str,
        mode: crate::memory::consolidate::ConsolidateMode,
    ) -> Result<crate::memory::consolidate::ConsolidationReport> {
        let ws = self.get_or_load_workspace(workspace_id)?;
        ws.orchestrator.consolidate_agent_memory(agent_id, mode).await
    }

    pub fn reset_agent_memory_sessions(
        &self,
        workspace_id: &str,
        agent_id: &str,
        room_id: Option<&str>,
    ) -> Result<(usize, Vec<String>)> {
        let ws = self.get_or_load_workspace(workspace_id)?;
        ws.orchestrator.reset_agent_sessions(agent_id, room_id)
    }

    pub fn search_room_messages(
        &self,
        workspace_id: &str,
        room_id: &str,
        query: &str,
        before: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let ws = self.get_or_load_workspace(workspace_id)?;
        ws.db.search_room_messages(
            &ws.info.id, &ws.info.name, room_id, query, before, limit,
        )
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
        self.plugins.list_ports()
    }

    pub fn serial_monitor_supported(&self) -> bool {
        self.plugins.enabled("serial") && cfg!(any(target_os = "linux", target_os = "macos"))
    }

    pub async fn start_serial_monitor(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
    ) -> Result<SerialSessionStatus> {
        self.get_or_load_workspace(workspace_id)?;
        self.plugins
            .start_monitor(workspace_id, port_name, baud_rate)
            .await
    }

    pub async fn stop_serial_monitor(&self, workspace_id: &str, session_id: &str) -> Result<()> {
        self.plugins
            .stop_monitor(workspace_id, session_id)
            .await
    }

    pub async fn open_serial_port(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
    ) -> Result<SerialSessionStatus> {
        let status = self
            .plugins
            .open_port(workspace_id, port_name, baud_rate, None)
            .await?;
        self.remember_serial_defaults(workspace_id, port_name, baud_rate);
        Ok(status)
    }

    pub(crate) fn remember_serial_defaults(&self, workspace_id: &str, port_name: &str, baud_rate: u32) {
        let _ = self.config_store.update_workspace_serial_defaults(
            workspace_id,
            Some(port_name.to_string()),
            baud_rate,
        );
    }

    pub async fn close_serial_port(&self, workspace_id: &str) -> Result<()> {
        self.plugins.close_port(workspace_id).await
    }

    pub async fn write_serial_port(
        &self,
        workspace_id: &str,
        data: &str,
        hex_mode: bool,
        append_newline: bool,
    ) -> Result<usize> {
        self.plugins
            .write_serial(workspace_id, data, hex_mode, append_newline)
            .await
    }

    pub async fn set_serial_control_lines(
        &self,
        workspace_id: &str,
        dtr: Option<bool>,
        rts: Option<bool>,
    ) -> Result<()> {
        self.plugins
            .set_dtr_rts(workspace_id, dtr, rts)
            .await
    }

    pub fn plugins(&self) -> &PluginHost {
        &self.plugins
    }

    pub fn get_terminal_status(&self, workspace_id: &str) -> Result<TerminalStatus> {
        self.get_terminal_status_in_room(workspace_id, None)
    }

    pub fn get_terminal_status_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
    ) -> Result<TerminalStatus> {
        let (_ws_rt, effective) = self.resolve_effective_root(workspace_id, room_id)?;
        self.plugins.call("terminal","status",serde_json::json!({"workspace":workspace_id,"cwd":effective}))
    }

    pub fn start_terminal(
        &self,
        workspace_id: &str,
        cols: u16,
        rows: u16,
    ) -> Result<TerminalStatus> {
        self.start_terminal_in_room(workspace_id, None, cols, rows)
    }

    pub fn start_terminal_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<TerminalStatus> {
        let (_ws_rt, effective) = self.resolve_effective_root(workspace_id, room_id)?;
        self.plugins.call("terminal","start",serde_json::json!({"workspace":workspace_id,"cwd":effective,"cols":cols,"rows":rows}))
    }

    pub fn write_terminal(&self, workspace_id: &str, data: &str) -> Result<()> {
        self.get_or_load_workspace(workspace_id)?;
        self.plugins.call("terminal","write",serde_json::json!({"workspace":workspace_id,"data":data}))
    }

    pub fn resize_terminal(&self, workspace_id: &str, cols: u16, rows: u16) -> Result<()> {
        self.get_or_load_workspace(workspace_id)?;
        self.plugins.call("terminal","resize",serde_json::json!({"workspace":workspace_id,"cols":cols,"rows":rows}))
    }

    pub fn close_terminal(&self, workspace_id: &str) -> Result<TerminalStatus> {
        self.close_terminal_in_room(workspace_id, None)
    }

    pub fn close_terminal_in_room(
        &self,
        workspace_id: &str,
        room_id: Option<&str>,
    ) -> Result<TerminalStatus> {
        let (_ws_rt, effective) = self.resolve_effective_root(workspace_id, room_id)?;
        self.plugins.call("terminal","close",serde_json::json!({"workspace":workspace_id,"cwd":effective}))
    }
}

fn validate_single_entry_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') {
        return Err(AiRoomError::InvalidInput(format!(
            "Invalid file or folder name: {name}"
        )));
    }
    let mut comps = Path::new(trimmed).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(trimmed.to_string()),
        _ => Err(AiRoomError::InvalidInput(format!(
            "Invalid file or folder name: {name}"
        ))),
    }
}

fn copy_dir_recursive(src: &Path, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if file_type.is_file() {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

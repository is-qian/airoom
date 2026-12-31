use crate::error::{AiRoomError, Result};
use crate::models::{
    legacy_chinese_agent_templates, legacy_default_agent_templates, GlobalConfig, WorkspaceConfig,
    WorkspaceInfo,
};
use chrono::Utc;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const WORKSPACE_PALETTE: &[&str] = &[
    "#3b82f6", // Blue
    "#10b981", // Emerald
    "#f59e0b", // Amber
    "#ec4899", // Pink
    "#8b5cf6", // Violet
    "#06b6d4", // Cyan
    "#f97316", // Orange
    "#14b8a6", // Teal
];

fn pick_distinct_workspace_color(existing: &[WorkspaceInfo], seed: &str) -> String {
    for &c in WORKSPACE_PALETTE {
        if !existing.iter().any(|w| w.color.as_deref() == Some(c)) {
            return c.to_string();
        }
    }
    let idx = seed.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    }) % WORKSPACE_PALETTE.len();
    WORKSPACE_PALETTE[idx].to_string()
}

#[derive(Debug, Clone)]
pub struct ConfigStore {
    global_dir: PathBuf,
}

impl ConfigStore {
    pub fn default_global_dir() -> Result<PathBuf> {
        let home = dirs::home_dir()
            .ok_or_else(|| AiRoomError::Other("Cannot determine home directory".to_string()))?;
        Ok(home.join(".airoom"))
    }

    pub fn new() -> Result<Self> {
        Self::with_global_dir(Self::default_global_dir()?)
    }

    pub fn with_global_dir(global_dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&global_dir)?;
        let store = Self { global_dir };
        if !store.global_config_path().exists() {
            store.load_global_config()?;
        }
        if !store.registry_path().exists() {
            store.save_registry(&[])?;
        }
        Ok(store)
    }

    pub fn global_dir(&self) -> &Path {
        &self.global_dir
    }

    fn global_config_path(&self) -> PathBuf {
        self.global_dir.join("config.json")
    }

    fn registry_path(&self) -> PathBuf {
        self.global_dir.join("workspaces.json")
    }

    // Desktop and standalone server can share the same settings directory.
    fn lock_global_config(&self) -> Result<fs::File> {
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.global_dir.join("config.lock"))?;
        lock.lock()?;
        Ok(lock)
    }

    pub fn load_global_config(&self) -> Result<GlobalConfig> {
        let _lock = self.lock_global_config()?;
        self.read_global_config()
    }

    pub(crate) fn load_if_feishu_changed(&self, revision: u64) -> Result<Option<GlobalConfig>> {
        #[derive(serde::Deserialize)]
        struct Revision {
            #[serde(default)]
            feishu_bindings_revision: u64,
        }

        // Skip full config deserialization and migrations on unchanged routes.
        let raw = {
            let _lock = self.lock_global_config()?;
            fs::read(self.global_config_path())?
        };
        if serde_json::from_slice::<Revision>(&raw)?.feishu_bindings_revision == revision {
            return Ok(None);
        }
        Ok(Some(serde_json::from_slice(&raw)?))
    }

    fn read_global_config(&self) -> Result<GlobalConfig> {
        let path = self.global_config_path();
        if !path.exists() {
            let cfg = GlobalConfig::default();
            self.write_global_config(&cfg)?;
            return Ok(cfg);
        }
        let raw = fs::read_to_string(path)?;
        let mut cfg: GlobalConfig = serde_json::from_str(&raw)?;
        let defaults = GlobalConfig::default();
        let mut changed = false;
        let original_team = cfg.agent_templates.len() == 3
            && (cfg.agent_templates == legacy_default_agent_templates()
                || cfg.agent_templates == legacy_chinese_agent_templates());
        let previous = crate::models::previous_team_templates();
        let previous_team = cfg.agent_templates == previous
            || cfg
                .agent_templates
                .iter()
                .eq(previous.iter().filter(|t| t.id != "bmad-tester"));
        if original_team || previous_team {
            cfg.agent_templates = defaults.agent_templates;
            changed = true;
        }
        for default_provider in defaults.providers {
            if !cfg.providers.iter().any(|p| p.id == default_provider.id) {
                cfg.providers.push(default_provider);
                changed = true;
            }
        }
        if cfg.update.repository.trim().is_empty() {
            cfg.update.repository = "is-qian/airoom".to_string();
            changed = true;
        }
        if changed {
            let _ = self.write_global_config(&cfg);
        }
        Ok(cfg)
    }

    pub fn save_global_config(&self, config: &GlobalConfig) -> Result<()> {
        self.update_global_config(|current| {
            *current = config.clone();
            Ok(())
        })?;
        Ok(())
    }

    pub(crate) fn update_global_config(
        &self,
        edit: impl FnOnce(&mut GlobalConfig) -> Result<()>,
    ) -> Result<GlobalConfig> {
        let _lock = self.lock_global_config()?;
        let current = self.read_global_config()?;
        let mut next = current.clone();
        edit(&mut next)?;
        if next.feishu_bindings_revision != current.feishu_bindings_revision {
            return Err(AiRoomError::InvalidInput(
                "Feishu settings changed. Reopen settings before saving.".into(),
            ));
        }
        if next.feishu != current.feishu
            || next.additional_feishu_bots != current.additional_feishu_bots
        {
            next.feishu_bindings_revision += 1;
        }
        self.write_global_config(&next)?;
        Ok(next)
    }

    fn write_global_config(&self, config: &GlobalConfig) -> Result<()> {
        let json = serde_json::to_string_pretty(config)?;
        fs::write(self.global_config_path(), json)?;
        Ok(())
    }

    pub fn list_workspaces(&self) -> Result<Vec<WorkspaceInfo>> {
        let path = self.registry_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(path)?;
        let mut list: Vec<WorkspaceInfo> = serde_json::from_str(&raw)?;
        let mut changed = false;
        let snapshot = list.clone();
        for (idx, item) in list.iter_mut().enumerate() {
            if item.color.as_deref().unwrap_or("").is_empty() {
                let mut others = snapshot.clone();
                others.remove(idx);
                let picked = pick_distinct_workspace_color(&others, &item.id);
                item.color = Some(picked);
                changed = true;
            }
        }
        if changed {
            let _ = self.save_registry(&list);
        }
        Ok(list)
    }

    pub fn reorder_workspaces(&self, ordered_ids: &[String]) -> Result<Vec<WorkspaceInfo>> {
        let mut remaining = self.list_workspaces()?;
        let mut reordered = Vec::with_capacity(remaining.len());
        for id in ordered_ids {
            if let Some(pos) = remaining.iter().position(|w| &w.id == id) {
                reordered.push(remaining.remove(pos));
            }
        }
        reordered.extend(remaining);
        self.save_registry(&reordered)?;
        Ok(reordered)
    }

    fn save_registry(&self, list: &[WorkspaceInfo]) -> Result<()> {
        let json = serde_json::to_string_pretty(list)?;
        fs::write(self.registry_path(), json)?;
        Ok(())
    }

    pub fn register_or_open_workspace(&self, dir: &Path) -> Result<WorkspaceInfo> {
        if !dir.exists() {
            return Err(AiRoomError::NotFound(format!(
                "Workspace directory does not exist: {}",
                dir.display()
            )));
        }
        if !dir.is_dir() {
            return Err(AiRoomError::InvalidInput(format!(
                "Path is not a directory: {}",
                dir.display()
            )));
        }
        let canonical = fs::canonicalize(dir)?;
        let airoom_dir = canonical.join(".airoom");
        fs::create_dir_all(&airoom_dir)?;

        let gitignore_path = airoom_dir.join(".gitignore");
        if !gitignore_path.exists() {
            let _ = fs::write(gitignore_path, "chat.db*\n");
        }

        let ws_cfg_path = airoom_dir.join("workspace.json");
        let default_name = canonical
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("workspace")
            .to_string();

        let mut list = self.list_workspaces()?;
        let mut ws_cfg = if ws_cfg_path.exists() {
            let raw = fs::read_to_string(&ws_cfg_path)?;
            serde_json::from_str::<WorkspaceConfig>(&raw)?
        } else {
            let id = Uuid::new_v4().to_string();
            let color = pick_distinct_workspace_color(&list, &id);
            let cfg = WorkspaceConfig {
                id,
                name: default_name,
                color: Some(color),
                default_serial_port: None,
                default_baud_rate: 115200,
            };
            fs::write(&ws_cfg_path, serde_json::to_string_pretty(&cfg)?)?;
            cfg
        };
        if ws_cfg.color.as_deref().unwrap_or("").is_empty() {
            ws_cfg.color = Some(pick_distinct_workspace_color(&list, &ws_cfg.id));
            let _ = fs::write(&ws_cfg_path, serde_json::to_string_pretty(&ws_cfg)?);
        }

        let now = Utc::now().to_rfc3339();
        let canonical_str = canonical.to_string_lossy().to_string();
        let info = if let Some(existing) = list
            .iter_mut()
            .find(|item| item.id == ws_cfg.id || item.path == canonical_str)
        {
            existing.id = ws_cfg.id.clone();
            existing.name = ws_cfg.name.clone();
            existing.path = canonical_str;
            existing.last_opened_at = now;
            existing.color = ws_cfg.color.clone();
            existing.default_serial_port = ws_cfg.default_serial_port.clone();
            existing.default_baud_rate = ws_cfg.default_baud_rate;
            existing.clone()
        } else {
            let info = WorkspaceInfo {
                id: ws_cfg.id,
                name: ws_cfg.name,
                path: canonical_str,
                created_at: now.clone(),
                last_opened_at: now,
                color: ws_cfg.color,
                default_serial_port: ws_cfg.default_serial_port,
                default_baud_rate: ws_cfg.default_baud_rate,
            };
            list.push(info.clone());
            info
        };

        self.save_registry(&list)?;
        Ok(info)
    }

    pub fn update_workspace_color(
        &self,
        workspace_id: &str,
        color: String,
    ) -> Result<WorkspaceInfo> {
        let mut list = self.list_workspaces()?;
        let item = list
            .iter_mut()
            .find(|w| w.id == workspace_id)
            .ok_or_else(|| AiRoomError::NotFound(format!("Workspace {workspace_id}")))?;
        item.color = Some(color.clone());
        let updated = item.clone();

        let ws_cfg_path = Path::new(&updated.path)
            .join(".airoom")
            .join("workspace.json");
        let cfg = WorkspaceConfig {
            id: updated.id.clone(),
            name: updated.name.clone(),
            color: Some(color),
            default_serial_port: updated.default_serial_port.clone(),
            default_baud_rate: updated.default_baud_rate,
        };
        fs::write(ws_cfg_path, serde_json::to_string_pretty(&cfg)?)?;
        self.save_registry(&list)?;
        Ok(updated)
    }

    pub fn update_workspace_serial_defaults(
        &self,
        workspace_id: &str,
        port_name: Option<String>,
        baud_rate: u32,
    ) -> Result<WorkspaceInfo> {
        let mut list = self.list_workspaces()?;
        let item = list
            .iter_mut()
            .find(|w| w.id == workspace_id)
            .ok_or_else(|| AiRoomError::NotFound(format!("Workspace {workspace_id}")))?;
        item.default_serial_port = port_name.clone();
        item.default_baud_rate = baud_rate;
        let updated = item.clone();

        let ws_cfg_path = Path::new(&updated.path)
            .join(".airoom")
            .join("workspace.json");
        let cfg = WorkspaceConfig {
            id: updated.id.clone(),
            name: updated.name.clone(),
            color: updated.color.clone(),
            default_serial_port: port_name,
            default_baud_rate: baud_rate,
        };
        fs::write(ws_cfg_path, serde_json::to_string_pretty(&cfg)?)?;
        self.save_registry(&list)?;
        Ok(updated)
    }

    pub fn remove_workspace_from_registry(&self, workspace_id: &str) -> Result<()> {
        let mut list = self.list_workspaces()?;
        list.retain(|w| w.id != workspace_id);
        self.save_registry(&list)?;
        Ok(())
    }

    pub fn workspace_db_path(workspace_path: &str) -> PathBuf {
        Path::new(workspace_path).join(".airoom").join("chat.db")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::WorkspaceDb;
    use crate::models::{AgentTemplate, RoomKind};
    use crate::runtime::AppRuntime;
    use tempfile::TempDir;

    #[test]
    fn new_projects_upgrade_only_the_unmodified_legacy_default_team() {
        check_team_upgrade(legacy_default_agent_templates(), "en", "General");
    }

    #[test]
    fn new_projects_upgrade_the_original_chinese_team() {
        check_team_upgrade(legacy_chinese_agent_templates(), "zh-CN", "全员大厅");
    }

    #[test]
    fn compact_only_previous_default_teams() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(dir.path().to_path_buf()).unwrap();
        let mut cfg = GlobalConfig::default();
        cfg.agent_templates = crate::models::previous_team_templates();
        store.save_global_config(&cfg).unwrap();
        assert_eq!(store.load_global_config().unwrap().agent_templates.len(), 4);
        cfg.agent_templates.retain(|t| t.id != "bmad-tester");
        store.save_global_config(&cfg).unwrap();
        assert_eq!(
            store.load_global_config().unwrap().agent_templates,
            GlobalConfig::default().agent_templates
        );
        cfg.agent_templates[0].model = "custom".into();
        check_custom_team(cfg.agent_templates);
    }

    fn check_team_upgrade(templates: Vec<AgentTemplate>, language: &str, group_name: &str) {
        let global_dir = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(global_dir.path().to_path_buf()).unwrap();
        let mut legacy = store.load_global_config().unwrap();
        legacy.language = language.to_string();
        legacy.agent_templates = templates;

        let existing_dir = TempDir::new().unwrap();
        let existing_db = ConfigStore::workspace_db_path(existing_dir.path().to_str().unwrap());
        WorkspaceDb::open(
            &existing_db,
            &legacy.agent_templates,
            4,
            language,
        )
        .unwrap();
        // The fixture represents a workspace from before skill migrations.
        rusqlite::Connection::open(existing_db)
            .unwrap()
            .pragma_update(None, "user_version", 0)
            .unwrap();
        store.save_global_config(&legacy).unwrap();

        let runtime = AppRuntime::with_config_store(store.clone()).unwrap();
        let new_dir = TempDir::new().unwrap();
        let new_snapshot = runtime.open_workspace(new_dir.path()).unwrap();
        let names = new_snapshot
            .agents
            .iter()
            .map(|agent| agent.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["Alice", "Amelia", "Bob", "Carol"]);
        let defaults = crate::db::built_in_agent_templates(language);
        for (agent, template) in new_snapshot.agents.iter().zip(&defaults) {
            assert_eq!(agent.skill_ids, template.skill_ids);
            assert_eq!(agent.role, template.role);
            assert_eq!(agent.system_prompt, template.system_prompt);
        }
        assert_eq!(
            new_snapshot
                .rooms
                .iter()
                .filter(|room| room.kind == RoomKind::Dm)
                .count(),
            4
        );
        let group = new_snapshot
            .rooms
            .iter()
            .find(|room| room.kind == RoomKind::Group)
            .unwrap();
        assert_eq!(group.member_ids.len(), 4);
        assert_eq!(group.name, group_name);

        let existing_snapshot = runtime.open_workspace(existing_dir.path()).unwrap();
        let existing_names = existing_snapshot
            .agents
            .iter()
            .map(|agent| agent.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(existing_names, vec!["Alice", "Bob", "Carol"]);
        for agent in &existing_snapshot.agents {
            assert_eq!(
                agent.skill_ids,
                defaults
                    .iter()
                    .find(|t| t.name == agent.name)
                    .unwrap()
                    .skill_ids
            );
        }

        let saved: GlobalConfig =
            serde_json::from_str(&fs::read_to_string(store.global_config_path()).unwrap()).unwrap();
        assert_eq!(
            saved.agent_templates,
            GlobalConfig::default().agent_templates
        );
        assert_eq!(saved.language, language);

        let mut customized = saved;
        customized.agent_templates[0].system_prompt = "Custom prompt".to_string();
        store.save_global_config(&customized).unwrap();
        assert_eq!(
            store.load_global_config().unwrap().agent_templates,
            customized.agent_templates
        );
    }

    #[test]
    fn legacy_architect_upgrade_respects_customizations_and_later_unbinding() {
        for version in [0, 1, 2] {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join("chat.db");
            let templates = legacy_chinese_agent_templates();
            let open = || WorkspaceDb::open(&path, &templates, 4, "zh").unwrap();
            drop(open());
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "UPDATE agents SET skill_ids_json = '[]', model = 'custom', can_use_shell = 1
                 WHERE name = 'Alice';",
            )
            .unwrap();
            if version == 2 {
                conn.execute(
                    "UPDATE agents SET skill_ids_json = ? WHERE name = 'Alice'",
                    [r#"["bmad-task-brief"]"#],
                )
                .unwrap();
            }
            conn.pragma_update(None, "user_version", version).unwrap();
            let agents = open().list_agents().unwrap();
            assert_eq!(
                agents[0].skill_ids,
                GlobalConfig::default().agent_templates[0].skill_ids
            );
            assert_eq!(agents[0].model, "custom");
            assert!(agents[0].can_use_shell);
            conn.execute("UPDATE agents SET skill_ids_json = '[]'", [])
                .unwrap();
            assert!(open().list_agents().unwrap()[0].skill_ids.is_empty());
        }
    }

    #[test]
    fn legacy_architect_upgrade_skips_custom_prompts_and_skills() {
        for mut templates in [
            legacy_default_agent_templates(),
            legacy_chinese_agent_templates(),
        ] {
            let dir = TempDir::new().unwrap();
            let path = dir.path().join("chat.db");
            let mut custom = templates[0].clone();
            custom.system_prompt = "Custom architect".into();
            templates[0].skill_ids = vec!["code-analysis".into()];
            templates.push(custom);
            let agents = WorkspaceDb::open(&path, &templates, 4, "en")
                .unwrap()
                .list_agents()
                .unwrap();
            assert_eq!(agents[0].skill_ids, ["code-analysis"]);
            assert!(agents[3].skill_ids.is_empty());
        }
    }

    #[test]
    fn customized_legacy_templates_are_not_replaced() {
        let mut english = legacy_default_agent_templates();
        english[0].system_prompt = "Custom legacy prompt".to_string();
        let mut chinese = legacy_chinese_agent_templates();
        chinese[1].can_use_serial = false;
        for templates in [english, chinese] {
            check_custom_team(templates);
        }
    }

    fn check_custom_team(templates: Vec<AgentTemplate>) {
        let global_dir = TempDir::new().unwrap();
        let store = ConfigStore::with_global_dir(global_dir.path().to_path_buf()).unwrap();
        let mut config = store.load_global_config().unwrap();
        config.agent_templates = templates;
        store.save_global_config(&config).unwrap();

        assert_eq!(
            store.load_global_config().unwrap().agent_templates,
            config.agent_templates
        );
    }
}

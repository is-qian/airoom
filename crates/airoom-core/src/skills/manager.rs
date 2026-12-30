use super::*;
use crate::config::ConfigStore;
use crate::error::{AiRoomError, AiRoomError::InvalidInput, Result};
use crate::models::WorkspaceInfo;
use crate::runtime::AppRuntime;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde::Serialize;
use std::io::{self, Read, Write};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SkillRequest {
    List,
    RoleSkills {
        language: String,
        #[serde(default)]
        changes: Vec<RoleChange>,
    },
    Read {
        id: String,
    },
    Save {
        raw: String,
        previous: Option<SkillFile>,
    },
    PrepareDelete {
        previous: SkillFile,
    },
    Delete {
        previous: SkillFile,
        #[serde(default)]
        unbind: Vec<SkillBinding>,
    },
    Import {
        path: PathBuf,
        replace: Option<SkillFile>,
    },
    Export {
        id: String,
        path: PathBuf,
    },
    AddRoot {
        path: PathBuf,
    },
    RemoveRoot {
        path: PathBuf,
    },
}

#[derive(Deserialize, Serialize)]
pub struct SkillFile {
    id: String,
    raw: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub struct SkillBinding {
    workspace_id: String,
    workspace_name: String,
    agent_id: String,
    agent_name: String,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum SkillResponse {
    File(SkillFile),
    Roles(Vec<RoleSkills>),
    Library {
        skills: Vec<SkillDefinition>,
        roots: Vec<PathBuf>,
        external: HashMap<String, PathBuf>,
        bindings: HashMap<String, Vec<SkillBinding>>,
        conflict: Option<SkillFile>,
        warnings: Vec<String>,
        selected: Option<String>,
    },
}

pub(super) fn roots(global: &Path) -> Result<Vec<PathBuf>> {
    match fs::read(global.join("skill-roots.json")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err.into()),
    }
}

pub(super) fn directory(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        Ok(())
    } else {
        Err(io::Error::other(
            "需要普通目录 / Expected a directory, not a link",
        ))
    }
}

fn selected_dir(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err(InvalidInput(
            "请选择绝对路径 / Select an absolute path".into(),
        ));
    }
    directory(path)?;
    Ok(path.canonicalize()?)
}

pub(super) fn document(dir: &Path) -> Result<String> {
    directory(dir)?;
    let path = dir.join("SKILL.md");
    if !fs::symlink_metadata(&path)?.is_file() {
        return Err(InvalidInput(
            "SKILL.md 必须是普通文件 / Expected a regular SKILL.md file".into(),
        ));
    }
    let mut raw = String::new();
    fs::File::open(path)?
        .take(MAX_SKILL_BYTES + 1)
        .read_to_string(&mut raw)?;
    check_size(&raw)?;
    Ok(raw)
}

fn check_size(raw: &str) -> Result<()> {
    if raw.len() as u64 > MAX_SKILL_BYTES {
        return Err(InvalidInput(
            "SKILL.md 超过 256 KB / File exceeds 256 KB".into(),
        ));
    }
    Ok(())
}

fn require_free(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
        Ok(_) => Err(InvalidInput(
            "目标已存在 / Destination already exists".into(),
        )),
    }
}

pub(super) fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(bytes)?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn copy_tree(src: &Path, dest: &Path, depth: usize, budget: &mut (usize, u64)) -> Result<()> {
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if depth > 16 || budget.0 == 0 || meta.len() > budget.1 {
            return Err(InvalidInput(
                "技能目录过大 / Skill exceeds 16 levels, 2048 entries or 64 MiB".into(),
            ));
        }
        budget.0 -= 1;
        budget.1 -= meta.len();
        let target = dest.join(entry.file_name());
        if meta.is_dir() {
            fs::create_dir(&target)?;
            copy_tree(&entry.path(), &target, depth + 1, budget)?;
        } else if meta.is_file() {
            fs::copy(entry.path(), target)?;
        } else {
            return Err(InvalidInput(
                "不支持链接或特殊文件 / Links and special files are not supported".into(),
            ));
        }
    }
    Ok(())
}

fn trash_path(global: &Path, id: &str) -> Result<PathBuf> {
    let trash = global.join("skills-trash");
    fs::create_dir_all(&trash)?;
    directory(&trash)?;
    Ok(trash.join(format!("{id}-{}", uuid::Uuid::new_v4())))
}

fn install(
    parent: &Path,
    id: &str,
    raw: &str,
    source: Option<&Path>,
    backup: Option<PathBuf>,
) -> Result<()> {
    let dest = parent.join(id);
    if backup.is_none() {
        require_free(&dest)?;
    } else if source.is_some_and(|dir| dir.starts_with(&dest)) {
        return Err(InvalidInput(
            "不能用自身或其子目录替换技能 / Choose a folder outside the existing skill".into(),
        ));
    }
    if source.is_some_and(|dir| parent.starts_with(dir)) {
        return Err(InvalidInput(
            "目标不能位于源目录内 / Cannot copy into the source folder".into(),
        ));
    }
    let stage = tempfile::tempdir_in(parent)?;
    if let Some(dir) = source {
        copy_tree(dir, stage.path(), 1, &mut (2048, 64 * 1024 * 1024))?;
        if document(stage.path())? != raw {
            return Err(stale());
        }
    } else {
        fs::write(stage.path().join("SKILL.md"), raw)?;
    }
    if let Some(path) = &backup {
        fs::rename(&dest, path)?;
    }
    if let Err(err) = fs::rename(stage.path(), &dest) {
        if let Some(path) = backup {
            fs::rename(path, dest)?;
        }
        return Err(err.into());
    }
    Ok(())
}

fn stale() -> AiRoomError {
    InvalidInput("文件已变化，请刷新 / File changed. Refresh and retry.".into())
}

fn workspace_bindings(
    db: &Connection,
    ws: &WorkspaceInfo,
) -> Result<Vec<(SkillBinding, Vec<String>)>> {
    let mut stmt = db.prepare("SELECT id, name, skill_ids_json FROM agents ORDER BY name, id")?;
    let mut rows = stmt.query([])?;
    let mut agents = Vec::new();
    while let Some(row) = rows.next()? {
        let binding = SkillBinding {
            workspace_id: ws.id.clone(),
            workspace_name: ws.name.clone(),
            agent_id: row.get(0)?,
            agent_name: row.get(1)?,
        };
        agents.push((binding, serde_json::from_str(&row.get::<_, String>(2)?)?));
    }
    Ok(agents)
}

fn bindings_changed() -> AiRoomError {
    InvalidInput("员工绑定已变化，请重新点击删除并勾选全部员工 / Bindings changed. Click delete again and select all members.".into())
}

fn unbind_and_trash(
    global: &Path,
    workspaces: &[WorkspaceInfo],
    previous: &SkillFile,
    unbind: Vec<SkillBinding>,
) -> Result<()> {
    validate_skill_id(&previous.id).map_err(InvalidInput)?;
    let mut expected: HashSet<_> = unbind.into_iter().collect();
    // Lock projects in a stable order so an employee cannot be added between validation and removal.
    let mut workspaces = workspaces.iter().collect::<Vec<_>>();
    workspaces.sort_by(|a, b| a.id.cmp(&b.id));
    let mut databases = workspaces
        .iter()
        .map(|ws| {
            Connection::open_with_flags(
                ConfigStore::workspace_db_path(&ws.path),
                OpenFlags::SQLITE_OPEN_READ_WRITE,
            )
            .map_err(|_| {
                InvalidInput(format!(
                    "无法检查员工绑定 / Cannot check bindings: {}",
                    ws.name
                ))
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut pending = Vec::new();
    for (ws, db) in workspaces.iter().zip(&mut databases) {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut changes = Vec::new();
        for (member, mut ids) in workspace_bindings(&tx, ws)? {
            if !ids.contains(&previous.id) {
                continue;
            }
            if !expected.remove(&member) {
                return Err(bindings_changed());
            }
            let original = serde_json::to_string(&ids)?;
            ids.retain(|id| id != &previous.id);
            let updated = serde_json::to_string(&ids)?;
            if tx.execute(
                "UPDATE agents SET skill_ids_json = ?1 WHERE id = ?2",
                params![updated, member.agent_id],
            )? != 1
            {
                return Err(bindings_changed());
            }
            changes.push((member.agent_id, original, updated));
        }
        pending.push((tx, changes));
    }
    if !expected.is_empty() {
        return Err(bindings_changed());
    }
    let dir = check_file(&global.join("skills"), previous)?;
    let trash = trash_path(global, &previous.id)?;
    fs::rename(&dir, &trash)?;
    // Separate SQLite files can commit independently. Restore prior commits on a later failure.
    let mut committed = Vec::new();
    let result = pending.into_iter().try_for_each(|(tx, changes)| {
        tx.commit()?;
        committed.push(changes);
        Ok::<_, rusqlite::Error>(())
    });
    if let Err(error) = result {
        fs::rename(trash, dir)?;
        for (db, changes) in databases.iter().zip(committed) {
            for (agent, original, updated) in changes {
                db.execute(
                    "UPDATE agents SET skill_ids_json = ?1 WHERE id = ?2 AND skill_ids_json = ?3",
                    params![original, agent, updated],
                )?;
            }
        }
        return Err(error.into());
    }
    Ok(())
}

fn check_file(root: &Path, previous: &SkillFile) -> Result<PathBuf> {
    validate_skill_id(&previous.id).map_err(InvalidInput)?;
    directory(root)?;
    let dir = root.join(&previous.id);
    if document(&dir)? != previous.raw {
        return Err(stale());
    }
    Ok(dir)
}

impl SkillCatalog {
    fn file(&self, root: &Path, id: &str) -> Result<(String, Option<PathBuf>)> {
        validate_skill_id(id).map_err(InvalidInput)?;
        let skill = self
            .skills()
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| AiRoomError::NotFound(id.into()))?;
        if skill.source == SkillSource::BuiltIn {
            let raw = BUILTIN_SKILLS.iter().find(|(key, _)| *key == id).unwrap().1;
            return Ok((raw.to_string(), None));
        }
        let parent = self.external.get(id).map_or(root, PathBuf::as_path);
        directory(parent)?;
        let dir = parent.join(id);
        Ok((document(&dir)?, Some(dir.canonicalize()?)))
    }

    fn conflict(&self, root: &Path, id: &str) -> Result<Option<SkillFile>> {
        if self
            .skills()
            .iter()
            .any(|s| s.id == id && s.source == SkillSource::Global)
        {
            let (raw, _) = self.file(root, id)?;
            return Ok(Some(SkillFile { id: id.into(), raw }));
        }
        self.check_new(id)?;
        Ok(None)
    }

    fn check_new(&self, id: &str) -> Result<()> {
        if self.skills().iter().any(|s| s.id == id) {
            return Err(InvalidInput(format!(
                "技能已存在 / Skill already exists: {id}"
            )));
        }
        Ok(())
    }
}

impl AppRuntime {
    pub async fn manage_skills(
        self: &std::sync::Arc<Self>,
        request: SkillRequest,
    ) -> Result<SkillResponse> {
        let runtime = self.clone();
        tokio::task::spawn_blocking(move || runtime.skill_request(request))
            .await
            .map_err(|e| AiRoomError::Other(e.to_string()))?
    }

    fn skill_request(&self, request: SkillRequest) -> Result<SkillResponse> {
        let global = self.global_dir();
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(global.join("skills.lock"))?;
        lock.lock()?;
        let root = global.join("skills");
        if let SkillRequest::Read { id } = request {
            let (raw, _) = SkillCatalog::load(global).file(&root, &id)?;
            return Ok(SkillResponse::File(SkillFile { id, raw }));
        }
        if let SkillRequest::RoleSkills { language, changes } = request {
            return self
                .role_skills(&language, changes)
                .map(SkillResponse::Roles);
        }
        let mut paths = roots(global)?;
        let workspaces = self.list_workspaces()?;
        let request = match request {
            SkillRequest::Delete { previous, unbind } => {
                roles::check_unbound(global, [&previous.id])?;
                unbind_and_trash(global, &workspaces, &previous, unbind)?;
                SkillRequest::List
            }
            request => request,
        };
        let mut catalog = SkillCatalog::load(global);
        let mut bindings: HashMap<String, Vec<SkillBinding>> = HashMap::new();
        let mut warnings = Vec::new();
        for ws in workspaces {
            let db = Connection::open_with_flags(
                ConfigStore::workspace_db_path(&ws.path),
                OpenFlags::SQLITE_OPEN_READ_ONLY,
            );
            match db
                .map_err(AiRoomError::from)
                .and_then(|db| workspace_bindings(&db, &ws))
            {
                Ok(agents) => {
                    for (member, ids) in agents {
                        for id in ids.into_iter().collect::<HashSet<_>>() {
                            bindings.entry(id).or_default().push(member.clone());
                        }
                    }
                }
                Err(_) => warnings.push(format!(
                    "无法检查员工绑定 / Could not check bindings: {}",
                    ws.name
                )),
            }
        }
        let ensure_root = || -> Result<PathBuf> {
            fs::create_dir_all(&root)?;
            selected_dir(&root)
        };
        let mut selected = None;
        let mut conflict = None;
        let mut changed = true;
        match request {
            SkillRequest::List => changed = false,
            SkillRequest::PrepareDelete { previous } => {
                roles::check_unbound(global, [&previous.id])?;
                check_file(&root, &previous)?;
                if !warnings.is_empty() {
                    return Err(InvalidInput(warnings.join(" / ")));
                }
                changed = false;
            }
            SkillRequest::RoleSkills { .. }
            | SkillRequest::Read { .. }
            | SkillRequest::Delete { .. } => unreachable!(),
            SkillRequest::Save { raw, previous } => {
                check_size(&raw)?;
                let id = parse_raw(&raw).map_err(InvalidInput)?.0.name;
                if let Some(previous) = previous {
                    let rename = previous.id != id;
                    let dir = check_file(&root, &previous)?;
                    let dest = root.join(&id);
                    if rename {
                        roles::check_unbound(global, [&previous.id])?;
                        if bindings.contains_key(&previous.id) {
                            return Err(InvalidInput(
                                "改名前请先解除员工绑定 / Unbind this skill before renaming it"
                                    .into(),
                            ));
                        }
                        catalog.check_new(&id)?;
                        require_free(&dest)?;
                        fs::rename(&dir, &dest)?;
                    }
                    if let Err(err) = write_file(&dest.join("SKILL.md"), raw.as_bytes()) {
                        if rename {
                            fs::rename(dest, dir)?;
                        }
                        return Err(err);
                    }
                } else {
                    conflict = catalog.conflict(&root, &id)?;
                    if conflict.is_none() {
                        install(&ensure_root()?, &id, &raw, None, None)?;
                    }
                }
                selected = conflict.is_none().then_some(id);
            }
            SkillRequest::Import { path, replace } => {
                let source = selected_dir(&path)?;
                let raw = document(&source)?;
                let id = parse_raw(&raw).map_err(InvalidInput)?.0.name;
                let backup = if let Some(previous) = replace {
                    if previous.id != id {
                        return Err(stale());
                    }
                    check_file(&root, &previous)?;
                    Some(trash_path(global, &id)?)
                } else {
                    conflict = catalog.conflict(&root, &id)?;
                    None
                };
                if conflict.is_none() {
                    install(&ensure_root()?, &id, &raw, Some(&source), backup)?;
                    selected = Some(id);
                }
            }
            SkillRequest::Export { id, path } => {
                let target = selected_dir(&path)?;
                if root.canonicalize().is_ok_and(|dir| target.starts_with(dir))
                    || paths.iter().any(|dir| target.starts_with(dir))
                {
                    return Err(InvalidInput(
                        "请选择技能库外的目录 / Export outside the library".into(),
                    ));
                }
                let (raw, source) = catalog.file(&root, &id)?;
                parse_document(&id, &raw).map_err(InvalidInput)?;
                install(&target, &id, &raw, source.as_deref(), None)?;
                changed = false;
            }
            SkillRequest::AddRoot { path } => {
                let source = selected_dir(&path)?;
                if paths.contains(&source) || root.canonicalize().is_ok_and(|p| p == source) {
                    return Err(InvalidInput("目录已添加 / Directory already listed".into()));
                }
                if !fs::read_dir(&source)?.flatten().any(|e| {
                    !e.file_name().to_string_lossy().starts_with('.')
                        && e.file_type().is_ok_and(|t| t.is_dir())
                        && fs::symlink_metadata(e.path().join("SKILL.md"))
                            .is_ok_and(|m| m.is_file())
                }) {
                    return Err(InvalidInput("请选择包含技能子目录的文件夹 / Select a folder containing skill directories".into()));
                }
                paths.push(source);
                write_file(
                    &global.join("skill-roots.json"),
                    &serde_json::to_vec(&paths)?,
                )?;
            }
            SkillRequest::RemoveRoot { path } => {
                if catalog
                    .external
                    .iter()
                    .any(|(id, p)| p == &path && bindings.contains_key(id))
                {
                    return Err(InvalidInput(
                        "请先解除该目录的员工绑定 / Unbind skills from this directory first".into(),
                    ));
                }
                roles::check_unbound(
                    global,
                    catalog
                        .external
                        .iter()
                        .filter_map(|(id, dir)| (dir == &path).then_some(id)),
                )?;
                paths.retain(|p| p != &path);
                write_file(
                    &global.join("skill-roots.json"),
                    &serde_json::to_vec(&paths)?,
                )?;
            }
        }
        if changed && conflict.is_none() {
            catalog = SkillCatalog::load(global);
        }
        warnings.extend(catalog.warnings);
        Ok(SkillResponse::Library {
            skills: catalog.skills,
            roots: paths,
            external: catalog.external,
            bindings,
            conflict,
            warnings,
            selected,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SkillRequest::*;

    fn app(temp: &tempfile::TempDir) -> AppRuntime {
        AppRuntime::with_config_store(
            ConfigStore::with_global_dir(temp.path().join("global")).unwrap(),
        )
        .unwrap()
    }

    fn raw(name: &str) -> String {
        format!(
            "---\nname: {name}\ndescription: Example\nmetadata: {{label: test}}\n---\nOriginal\n"
        )
    }

    fn file(id: &str) -> SkillFile {
        SkillFile {
            id: id.into(),
            raw: raw(id),
        }
    }

    fn create(id: &str) -> SkillRequest {
        Save {
            raw: raw(id),
            previous: None,
        }
    }

    fn change(role: &crate::models::AgentTemplate, ids: &[&str]) -> RoleChange {
        RoleChange {
            id: role.id.clone(),
            previous: role.skill_ids.clone(),
            skill_ids: ids.iter().map(|id| id.to_string()).collect(),
        }
    }

    fn save_roles(changes: Vec<RoleChange>) -> SkillRequest {
        SkillRequest::RoleSkills {
            language: "zh-CN".into(),
            changes,
        }
    }

    #[test]
    fn role_defaults_persist_and_only_seed_new_members() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        let existing = tmp.path().join("existing");
        fs::create_dir(&existing).unwrap();
        fs::create_dir(tmp.path().join("new")).unwrap();
        let before = rt.open_workspace(&existing).unwrap();
        let defaults = crate::db::built_in_agent_templates("en");
        let role = |id: &str| defaults.iter().find(|t| t.id == id).unwrap();
        let carol = ["code-review", "test-coverage-review", "meeting-minutes"];
        rt.skill_request(create("example")).unwrap();
        rt.skill_request(save_roles(vec![
            change(role("bmad-architect"), &[]),
            change(role("tpl-reviewer"), &carol),
            change(role("hw-pcb"), &["example"]),
        ]))
        .unwrap();
        assert!(rt
            .skill_request(PrepareDelete {
                previous: file("example")
            })
            .is_err());
        drop(rt);

        let rt = app(&tmp);
        let roles = rt.agent_templates("en").unwrap();
        assert_eq!(roles.len(), defaults.len());
        assert_eq!(
            roles.iter().find(|t| t.id == "hw-pcb").unwrap().skill_ids,
            ["example"]
        );
        let after = rt.open_workspace(&existing).unwrap();
        for (old, new) in before.agents.iter().zip(after.agents) {
            assert_eq!(old.skill_ids, new.skill_ids);
        }
        let new = rt.open_workspace(&tmp.path().join("new")).unwrap();
        for agent in &new.agents {
            let template = roles.iter().find(|t| t.name == agent.name).unwrap();
            assert_eq!(agent.skill_ids, template.skill_ids);
            match agent.name.as_str() {
                "Alice" => assert!(agent.skill_ids.is_empty()),
                "Carol" => assert_eq!(agent.skill_ids, carol),
                _ => assert_eq!(template, role(&template.id)),
            }
        }
        let reset = roles
            .iter()
            .filter(|t| t.skill_ids != role(&t.id).skill_ids)
            .map(|t| RoleChange {
                id: t.id.clone(),
                previous: t.skill_ids.clone(),
                skill_ids: role(&t.id).skill_ids.clone(),
            })
            .collect();
        rt.skill_request(save_roles(reset)).unwrap();
        assert_eq!(rt.agent_templates("en").unwrap(), defaults);
        assert!(rt
            .skill_request(PrepareDelete {
                previous: file("example")
            })
            .is_ok());
    }

    #[test]
    fn broken_role_defaults_do_not_block_existing_workspaces() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        let original = rt.open_workspace(tmp.path()).unwrap();
        fs::write(rt.global_dir().join("role-skills.json"), "{").unwrap();
        drop(rt);
        let rt = app(&tmp);
        assert!(rt.agent_templates("en").is_err());
        let reopened = rt.open_workspace(tmp.path()).unwrap();
        assert_eq!(reopened.agents[0].id, original.agents[0].id);
    }

    #[test]
    fn role_edits_reject_stale_or_invalid_batches_without_partial_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        let roles = rt.agent_templates("en").unwrap();
        let mut unknown = change(&roles[1], &[]);
        unknown.id = "unknown-role".into();
        for bad in [
            unknown,
            change(&roles[1], &["unknown-skill"]),
            change(&roles[1], &["code-review", "code-review"]),
            change(&roles[1], &["!code-review"]),
            change(&roles[1], &["unavailable:plugin"]),
            change(&roles[0], &[]),
        ] {
            assert!(rt
                .skill_request(save_roles(vec![change(&roles[0], &[]), bad]))
                .is_err());
            assert_eq!(rt.agent_templates("en").unwrap(), roles);
        }
        rt.skill_request(save_roles(vec![change(&roles[0], &[])]))
            .unwrap();
        let saved = rt.agent_templates("en").unwrap();
        assert!(rt
            .skill_request(save_roles(vec![
                change(&roles[1], &[]),
                change(&roles[0], &["code-review"]),
            ]))
            .is_err());
        assert_eq!(rt.agent_templates("en").unwrap(), saved);
    }

    #[test]
    fn validates_before_writing_and_rejects_stale_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        for id in ["../outside", "bad--name", "code-review"] {
            assert!(rt.skill_request(create(id)).is_err());
        }
        assert!(rt
            .skill_request(Save {
                raw: "x".repeat(MAX_SKILL_BYTES as usize + 1),
                previous: None
            })
            .is_err());
        rt.skill_request(create("example")).unwrap();
        assert!(matches!(
            rt.skill_request(create("example")),
            Ok(SkillResponse::Library {
                conflict: Some(_),
                selected: None,
                ..
            })
        ));
        let updated = raw("example").replace("Original", "Changed");
        rt.skill_request(Save {
            raw: updated.clone(),
            previous: Some(file("example")),
        })
        .unwrap();
        assert!(rt
            .skill_request(Save {
                raw: raw("old"),
                previous: Some(file("example"))
            })
            .is_err());
        assert!(rt
            .skill_request(Delete {
                unbind: vec![],
                previous: file("example")
            })
            .is_err());
        let SkillResponse::File(saved) = rt
            .skill_request(SkillRequest::Read {
                id: "example".into(),
            })
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(saved.raw, updated);
        assert!(SkillCatalog::load(rt.global_dir())
            .render_for(&["example".into()])
            .contains("Changed"));
    }

    #[test]
    fn import_rename_export_and_trash_keep_companion_files() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        let src = tmp.path().join("incoming");
        fs::create_dir_all(src.join("references")).unwrap();
        fs::write(src.join("SKILL.md"), raw("example")).unwrap();
        fs::write(src.join("references/notes.md"), "notes").unwrap();
        rt.skill_request(Import {
            path: src.clone(),
            replace: None,
        })
        .unwrap();
        rt.skill_request(Save {
            previous: Some(file("example")),
            raw: raw("renamed"),
        })
        .unwrap();
        let export = || Export {
            id: "renamed".into(),
            path: tmp.path().to_owned(),
        };
        rt.skill_request(export()).unwrap();
        assert!(rt.skill_request(export()).is_err());
        assert_eq!(
            fs::read_to_string(tmp.path().join("renamed/references/notes.md")).unwrap(),
            "notes"
        );
        rt.skill_request(Delete {
            unbind: vec![],
            previous: file("renamed"),
        })
        .unwrap();
        assert!(!rt.global_dir().join("skills/renamed").exists());
        assert_eq!(document(&src).unwrap(), raw("example"));
        let trash = fs::read_dir(rt.global_dir().join("skills-trash"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert!(trash.path().join("references/notes.md").is_file());
    }

    #[test]
    fn external_skills_are_live_read_only_and_do_not_shadow_local_skills() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        let path = tmp.path().join("linked");
        for id in ["shared", "code-review", "custom"] {
            fs::create_dir_all(path.join(id)).unwrap();
            fs::write(path.join(id).join("SKILL.md"), raw(id)).unwrap();
        }
        rt.skill_request(create("custom")).unwrap();
        let SkillResponse::Library {
            external, warnings, ..
        } = rt.skill_request(AddRoot { path: path.clone() }).unwrap()
        else {
            panic!()
        };
        assert!(rt
            .skill_request(Export {
                id: "test-design".into(),
                path: path.clone()
            })
            .is_err());
        assert_eq!(external.len(), 1);
        assert!(external.contains_key("shared"));
        assert_eq!(warnings.len(), 2);
        assert!(rt
            .skill_request(Delete {
                unbind: vec![],
                previous: file("shared")
            })
            .is_err());
        assert!(rt.skill_request(create("shared")).is_err());
        fs::write(
            path.join("shared/SKILL.md"),
            raw("shared").replace("Original", "Updated"),
        )
        .unwrap();
        assert!(SkillCatalog::load(rt.global_dir())
            .render_for(&["shared".into()])
            .contains("Updated"));
        rt.skill_request(RemoveRoot {
            path: path.canonicalize().unwrap(),
        })
        .unwrap();
        assert!(path.join("shared/SKILL.md").is_file());
        assert!(!SkillCatalog::load(rt.global_dir())
            .skills()
            .iter()
            .any(|s| s.id == "shared"));
    }

    fn bound_workspace(rt: &AppRuntime, name: &str) -> Connection {
        let store = ConfigStore::with_global_dir(rt.global_dir().to_owned()).unwrap();
        let path = rt.global_dir().parent().unwrap().join(name);
        fs::create_dir(&path).unwrap();
        let ws = store.register_or_open_workspace(&path).unwrap();
        let db = Connection::open(ConfigStore::workspace_db_path(&ws.path)).unwrap();
        db.execute_batch(
            "CREATE TABLE agents(id TEXT PRIMARY KEY, name TEXT, skill_ids_json TEXT)",
        )
        .unwrap();
        db.execute(
            "INSERT INTO agents VALUES ('a', 'Reviewer', ?1)",
            [r#"["example","code-review","example","!plugin:extra"]"#],
        )
        .unwrap();
        db
    }

    fn bound_members(rt: &AppRuntime) -> Vec<SkillBinding> {
        let SkillResponse::Library { mut bindings, .. } = rt
            .skill_request(PrepareDelete {
                previous: file("example"),
            })
            .unwrap()
        else {
            panic!()
        };
        bindings.remove("example").unwrap()
    }

    #[test]
    fn delete_requires_current_bindings_and_preserves_other_skills() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        rt.skill_request(create("example")).unwrap();
        let a = bound_workspace(&rt, "first");
        let b = bound_workspace(&rt, "second");
        let delete = |unbind| {
            rt.skill_request(Delete {
                previous: file("example"),
                unbind,
            })
        };
        let members = bound_members(&rt);
        assert_eq!(members.len(), 2);
        assert_ne!(members[0].workspace_id, members[1].workspace_id);
        assert!(rt
            .skill_request(Save {
                raw: raw("renamed"),
                previous: Some(file("example"))
            })
            .is_err());
        assert!(delete(vec![]).is_err());
        assert!(delete(vec![members[0].clone()]).is_err());
        assert!(delete(vec![members[1].clone()]).is_err());
        b.execute("UPDATE agents SET id = 'changed'", []).unwrap();
        assert!(delete(members).is_err());
        assert_eq!(bound_members(&rt).len(), 2);
        let SkillResponse::Library { bindings, .. } = delete(bound_members(&rt)).unwrap() else {
            panic!()
        };
        assert!(!bindings.contains_key("example"));
        assert!(!rt.global_dir().join("skills/example").exists());
        for db in [a, b] {
            let ids: String = db
                .query_row("SELECT skill_ids_json FROM agents", [], |row| row.get(0))
                .unwrap();
            assert_eq!(ids, r#"["code-review","!plugin:extra"]"#);
        }
    }

    #[test]
    fn delete_aborts_on_incomplete_scan_or_failed_move() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        rt.skill_request(create("example")).unwrap();
        let db = bound_workspace(&rt, "project");
        let unbind = bound_members(&rt);
        fs::write(rt.global_dir().join("skills-trash"), "blocked").unwrap();
        assert!(rt
            .skill_request(Delete {
                previous: file("example"),
                unbind: unbind.clone()
            })
            .is_err());
        assert_eq!(bound_members(&rt), unbind);
        db.execute("DROP TABLE agents", []).unwrap();
        assert!(rt
            .skill_request(PrepareDelete {
                previous: file("example")
            })
            .is_err());
        assert!(rt
            .skill_request(Delete {
                previous: file("example"),
                unbind: vec![]
            })
            .is_err());
        assert_eq!(
            document(&rt.global_dir().join("skills/example")).unwrap(),
            raw("example")
        );
    }

    #[test]
    fn confirmed_replacements_preserve_bindings_and_guard_against_stale_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        rt.skill_request(create("example")).unwrap();
        let _db = bound_workspace(&rt, "project");
        let members = bound_members(&rt);
        let dir = rt.global_dir().join("skills/example");
        fs::write(dir.join("old.txt"), "old").unwrap();
        let revised = raw("example") + "Revised";
        let save = |previous| {
            rt.skill_request(Save {
                raw: revised.clone(),
                previous,
            })
        };
        let SkillResponse::Library {
            conflict: Some(original),
            ..
        } = save(None).unwrap()
        else {
            panic!()
        };
        assert_eq!(document(&dir).unwrap(), raw("example"));
        let incoming = tmp.path().join("incoming");
        fs::create_dir(&incoming).unwrap();
        let imported = raw("example") + "Imported";
        fs::write(incoming.join("SKILL.md"), &imported).unwrap();
        fs::write(incoming.join("new.txt"), "new").unwrap();
        let import = |replace| {
            rt.skill_request(Import {
                path: incoming.clone(),
                replace,
            })
        };
        let SkillResponse::Library {
            conflict: Some(stale),
            ..
        } = import(None).unwrap()
        else {
            panic!()
        };
        assert_eq!(document(&dir).unwrap(), raw("example"));
        let SkillResponse::Library { bindings, .. } = save(Some(original)).unwrap() else {
            panic!()
        };
        assert_eq!(bindings["example"], members);
        assert!(dir.join("old.txt").exists());
        assert!(import(Some(stale)).is_err());
        assert_eq!(document(&dir).unwrap(), revised);
        let SkillResponse::Library {
            conflict: Some(previous),
            ..
        } = import(None).unwrap()
        else {
            panic!()
        };
        let SkillResponse::Library { bindings, .. } = import(Some(previous)).unwrap() else {
            panic!()
        };
        assert_eq!(bindings["example"], members);
        assert_eq!(document(&dir).unwrap(), imported);
        assert!(dir.join("new.txt").exists());
        assert!(!dir.join("old.txt").exists());
        let trash = fs::read_dir(rt.global_dir().join("skills-trash"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(trash.join("old.txt").exists());
        assert_eq!(document(&trash).unwrap(), revised);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_imported_or_edited() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let rt = app(&tmp);
        let src = tmp.path().join("incoming");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("SKILL.md"), raw("example")).unwrap();
        symlink(tmp.path(), src.join("references")).unwrap();
        assert!(rt
            .skill_request(Import {
                path: src.clone(),
                replace: None
            })
            .is_err());
        let dest = rt.global_dir().join("skills/example");
        assert!(!dest.exists());
        rt.skill_request(create("example")).unwrap();
        assert!(rt
            .skill_request(Import {
                path: src.clone(),
                replace: Some(file("example"))
            })
            .is_err());
        assert_eq!(document(&dest).unwrap(), raw("example"));
        rt.skill_request(Delete {
            previous: file("example"),
            unbind: vec![],
        })
        .unwrap();
        symlink(&src, dest).unwrap();
        assert!(rt
            .skill_request(Save {
                raw: raw("example") + "New",
                previous: Some(file("example"))
            })
            .is_err());
        assert!(rt
            .skill_request(Delete {
                unbind: vec![],
                previous: file("example")
            })
            .is_err());
        assert_eq!(document(&src).unwrap(), raw("example"));
    }
}

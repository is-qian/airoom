use super::SkillCatalog;
use crate::error::{AiRoomError::InvalidInput, Result};
use crate::models::AgentTemplate;
use crate::runtime::AppRuntime;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

const FILE: &str = "role-skills.json";
type Overrides = BTreeMap<String, Vec<String>>;

#[derive(Deserialize)]
pub struct RoleChange {
    pub id: String,
    pub previous: Vec<String>,
    pub skill_ids: Vec<String>,
}

#[derive(Serialize)]
pub struct RoleSkills {
    id: String,
    name: String,
    role: String,
    avatar: String,
    skill_ids: Vec<String>,
    default_skill_ids: Vec<String>,
}

fn read(global: &Path) -> Result<Overrides> {
    match std::fs::read(global.join(FILE)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Overrides::new()),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn apply(global: &Path, templates: &mut [AgentTemplate]) -> Result<()> {
    let overrides = read(global)?;
    for template in templates {
        if let Some(ids) = overrides.get(&template.id) {
            template.skill_ids.clone_from(ids);
        }
    }
    Ok(())
}

pub(crate) fn templates(global: &Path, language: &str) -> Result<Vec<AgentTemplate>> {
    let mut roles = crate::db::built_in_agent_templates(language);
    apply(global, &mut roles)?;
    Ok(roles)
}

pub(super) fn check_unbound<'a>(
    global: &Path,
    ids: impl IntoIterator<Item = &'a String>,
) -> Result<()> {
    let roles = templates(global, "en")?;
    for id in ids {
        let names: Vec<_> = roles
            .iter()
            .filter(|role| role.skill_ids.contains(id))
            .map(|role| role.name.as_str())
            .collect();
        if !names.is_empty() {
            return Err(InvalidInput(format!(
                "请先在默认角色技能中取消勾选 / Unbind from role defaults first: {id} ({})",
                names.join(", ")
            )));
        }
    }
    Ok(())
}

impl AppRuntime {
    pub fn agent_templates(&self, language: &str) -> Result<Vec<AgentTemplate>> {
        templates(self.global_dir(), language)
    }

    pub(super) fn role_skills(
        &self,
        language: &str,
        changes: Vec<RoleChange>,
    ) -> Result<Vec<RoleSkills>> {
        let defaults = crate::db::built_in_agent_templates(language);
        let mut overrides = read(self.global_dir())?;
        if !changes.is_empty() {
            let mut available: HashSet<_> = SkillCatalog::load(self.global_dir())
                .into_skills()
                .into_iter()
                .filter(|s| s.error.is_none())
                .map(|s| s.id)
                .collect();
            if changes
                .iter()
                .any(|c| c.skill_ids.iter().any(|id| id.contains(':')))
            {
                for (plugin, profile) in self.plugins().profiles() {
                    for skill in profile.skills {
                        available.insert(format!("{plugin}:{}", skill.id));
                    }
                }
            }
            let mut seen = HashSet::new();
            for change in changes {
                let role = defaults
                    .iter()
                    .find(|t| t.id == change.id)
                    .filter(|_| seen.insert(change.id.clone()))
                    .ok_or_else(|| {
                        InvalidInput("无效或重复的角色 / Invalid or duplicate role".into())
                    })?;
                let current = overrides.get(&role.id).unwrap_or(&role.skill_ids);
                if current != &change.previous {
                    return Err(InvalidInput(
                        "角色技能已变化，请重新打开 / Role skills changed. Reopen and retry."
                            .into(),
                    ));
                }
                let mut ids = HashSet::new();
                for id in &change.skill_ids {
                    let key = id.strip_prefix('!').unwrap_or(id);
                    if !ids.insert(key)
                        || (key != id && !key.contains(':'))
                        || !(available.contains(key)
                            || current.contains(id)
                            || role.skill_ids.contains(id))
                    {
                        return Err(InvalidInput(format!(
                            "无效或重复的技能 / Invalid or duplicate skill: {id}"
                        )));
                    }
                }
                if change.skill_ids == role.skill_ids {
                    overrides.remove(&role.id);
                } else {
                    overrides.insert(change.id, change.skill_ids);
                }
            }
            super::manager::write_file(
                &self.global_dir().join(FILE),
                &serde_json::to_vec_pretty(&overrides)?,
            )?;
        }
        Ok(defaults
            .into_iter()
            .map(|t| RoleSkills {
                skill_ids: overrides
                    .remove(&t.id)
                    .unwrap_or_else(|| t.skill_ids.clone()),
                default_skill_ids: t.skill_ids,
                id: t.id,
                name: t.name,
                role: t.role,
                avatar: t.avatar,
            })
            .collect())
    }
}

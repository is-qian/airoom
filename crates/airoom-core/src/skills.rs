use crate::models::{SkillDefinition, SkillSource};
use crate::plugins::contributions::Contribution;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

mod manager;
pub(crate) mod roles;
pub use roles::{RoleChange, RoleSkills};
pub use manager::{SkillRequest, SkillResponse};

const MAX_SKILL_BYTES: u64 = 256 * 1024;

const BUILTIN_SKILLS: &[(&str, &str)] = &[
    (
        "hardware-design",
        include_str!("../skills/hardware-design/SKILL.md"),
    ),
    (
        "mechanical-design",
        include_str!("../skills/mechanical-design/SKILL.md"),
    ),
    (
        "hardware-architecture",
        include_str!("../skills/hardware-architecture/SKILL.md"),
    ),
    (
        "component-selection",
        include_str!("../skills/component-selection/SKILL.md"),
    ),
    (
        "datasheet-review",
        include_str!("../skills/datasheet-review/SKILL.md"),
    ),
    (
        "kicad-schematic",
        include_str!("../skills/kicad-schematic/SKILL.md"),
    ),
    (
        "kicad-pcb-layout",
        include_str!("../skills/kicad-pcb-layout/SKILL.md"),
    ),
    (
        "kicad-routing",
        include_str!("../skills/kicad-routing/SKILL.md"),
    ),
    (
        "power-integrity",
        include_str!("../skills/power-integrity/SKILL.md"),
    ),
    (
        "signal-integrity",
        include_str!("../skills/signal-integrity/SKILL.md"),
    ),
    (
        "hardware-review",
        include_str!("../skills/hardware-review/SKILL.md"),
    ),
    (
        "dfm-review",
        include_str!("../skills/dfm-review/SKILL.md"),
    ),
    (
        "hardware-firmware-integration",
        include_str!("../skills/hardware-firmware-integration/SKILL.md"),
    ),
    (
        "independent-testing",
        include_str!("../skills/independent-testing/SKILL.md"),
    ),
    (
        "feature-implementation",
        include_str!("../skills/feature-implementation/SKILL.md"),
    ),
    (
        "bmad-team-planning",
        include_str!("../skills/bmad-team-planning/SKILL.md"),
    ),
    (
        "requirements-clarification",
        include_str!("../skills/requirements-clarification/SKILL.md"),
    ),
    (
        "business-analysis",
        include_str!("../skills/business-analysis/SKILL.md"),
    ),
    (
        "risk-analysis",
        include_str!("../skills/risk-analysis/SKILL.md"),
    ),
    (
        "product-planning",
        include_str!("../skills/product-planning/SKILL.md"),
    ),
    (
        "requirements-documentation",
        include_str!("../skills/requirements-documentation/SKILL.md"),
    ),
    (
        "acceptance-criteria",
        include_str!("../skills/acceptance-criteria/SKILL.md"),
    ),
    (
        "story-decomposition",
        include_str!("../skills/story-decomposition/SKILL.md"),
    ),
    (
        "dependency-analysis",
        include_str!("../skills/dependency-analysis/SKILL.md"),
    ),
    (
        "delivery-check",
        include_str!("../skills/delivery-check/SKILL.md"),
    ),
    (
        "architecture-design",
        include_str!("../skills/architecture-design/SKILL.md"),
    ),
    (
        "code-analysis",
        include_str!("../skills/code-analysis/SKILL.md"),
    ),
    (
        "test-design",
        include_str!("../skills/test-design/SKILL.md"),
    ),
    (
        "bmad-task-brief",
        include_str!("../skills/bmad-task-brief/SKILL.md"),
    ),
    ("ux-design", include_str!("../skills/ux-design/SKILL.md")),
    (
        "interface-review",
        include_str!("../skills/interface-review/SKILL.md"),
    ),
    (
        "experience-audit",
        include_str!("../skills/experience-audit/SKILL.md"),
    ),
    (
        "embedded-debugging",
        include_str!("../skills/embedded-debugging/SKILL.md"),
    ),
    (
        "serial-diagnostics",
        include_str!("../skills/serial-diagnostics/SKILL.md"),
    ),
    (
        "implementation-verification",
        include_str!("../skills/implementation-verification/SKILL.md"),
    ),
    (
        "code-review",
        include_str!("../skills/code-review/SKILL.md"),
    ),
    (
        "test-coverage-review",
        include_str!("../skills/test-coverage-review/SKILL.md"),
    ),
    (
        "meeting-minutes",
        include_str!("../skills/meeting-minutes/SKILL.md"),
    ),
];

#[derive(Debug, Default)]
pub struct SkillCatalog {
    skills: Vec<SkillDefinition>,
    documents: HashMap<String, String>,
    external: HashMap<String, PathBuf>,
    warnings: Vec<String>,
}

#[derive(Deserialize)]
struct SkillMetadata {
    name: String,
    description: String,
}

impl SkillCatalog {
    pub fn load(global_dir: &Path) -> Self {
        let mut catalog = Self::default();
        for (id, raw) in BUILTIN_SKILLS {
            catalog.insert_document(id, raw, SkillSource::BuiltIn);
        }

        catalog.scan(&global_dir.join("skills"), SkillSource::Global);
        match manager::roots(global_dir) {
            Ok(roots) => {
                for root in roots {
                    catalog.scan(&root, SkillSource::External);
                }
            }
            Err(error) => catalog.warnings.push(error.to_string()),
        }
        catalog.finish()
    }

    fn scan(&mut self, root: &Path, source: SkillSource) {
        let external = source == SkillSource::External;
        let entries = match manager::directory(root).and_then(|_| fs::read_dir(root)) {
            Ok(entries) => entries,
            Err(error) if !external && error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                let message = format!(
                    "无法读取技能目录 / Cannot read skill directory {}: {error}",
                    root.display()
                );
                if !external {
                    self.insert_error("skills", message.clone());
                }
                self.warnings.push(message);
                return;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.warnings.push(error.to_string());
                    continue;
                }
            };
            let id = entry.file_name().to_string_lossy().into_owned();
            if id.starts_with('.') || !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if external {
                if !entry.path().join("SKILL.md").exists() {
                    continue;
                }
                if self.skills.iter().any(|s| s.id == id) {
                    self.warnings.push(format!(
                        "同名技能已跳过 / Duplicate skipped: {}",
                        entry.path().display()
                    ));
                    continue;
                }
                self.external.insert(id.clone(), root.to_owned());
            }
            match manager::document(&entry.path()) {
                Ok(raw) => self.insert_document(&id, &raw, source.clone()),
                Err(error) => self.insert_error(&id, error.to_string()),
            }
        }
    }

    pub fn skills(&self) -> &[SkillDefinition] {
        &self.skills
    }

    pub fn into_skills(self) -> Vec<SkillDefinition> {
        self.skills
    }

    pub fn render_for(&self, skill_ids: &[String]) -> String {
        if skill_ids.is_empty() {
            return String::new();
        }
        let definitions = self
            .skills
            .iter()
            .map(|skill| (skill.id.as_str(), skill))
            .collect::<HashMap<_, _>>();
        let mut seen = HashSet::new();
        let mut documents = Vec::new();
        let mut warnings = Vec::new();
        for id in skill_ids {
            if !seen.insert(id) {
                continue;
            }
            match definitions.get(id.as_str()) {
                Some(skill) if skill.error.is_none() => {
                    if let Some(body) = self.documents.get(id) {
                        documents.push(format!(
                            "## {}\n{}\n\n{}",
                            skill.id, skill.description, body
                        ));
                    }
                }
                Some(skill) => warnings.push(format!(
                    "- {}：{}",
                    skill.id,
                    skill.error.as_deref().unwrap_or("技能无效")
                )),
                None => warnings.push(format!("- {id}：技能不存在")),
            }
        }

        let mut prompt = String::new();
        if !documents.is_empty() {
            prompt.push_str(
                "[已绑定技能]\n根据当前任务采用以下流程。只加载当前员工明确绑定的技能。\n\n",
            );
            prompt.push_str(&documents.join("\n\n"));
        }
        if !warnings.is_empty() {
            if !prompt.is_empty() {
                prompt.push_str("\n\n");
            }
            prompt.push_str("[技能加载警告]\n以下技能未加载，继续完成其他工作并说明该限制。\n");
            prompt.push_str(&warnings.join("\n"));
        }
        prompt
    }

    pub(crate) fn render_scoped(
        &self,
        ids: &[String],
        bindings: &[String],
        contributions: &[(&str, &[Contribution])],
        stage: Option<&str>,
        tools: &[&str],
    ) -> String {
        let mut base: Vec<_> = ids.iter().filter(|id| !id.contains(':')).cloned().collect();
        let mut extra = Vec::new();
        for &(plugin, rules) in contributions {
            for rule in rules {
                let key = format!("{plugin}:{}", rule.id);
                let explicit = bindings.contains(&key);
                let selected = explicit
                    || bindings.contains(&rule.id)
                    || rule.bind.iter().any(|id| bindings.contains(id));
                if !selected
                    || bindings.contains(&format!("!{key}"))
                    || !stage.map_or(rule.chat, |s| rule.stages.iter().any(|v| v == s))
                    || rule
                        .tool
                        .as_ref()
                        .is_some_and(|t| !tools.contains(&t.as_str()))
                    || (!explicit
                        && self
                            .skills
                            .iter()
                            .any(|s| s.id == rule.id && s.source != SkillSource::BuiltIn))
                {
                    continue;
                }
                let Ok((meta, body)) = parse_document(&rule.id, &rule.document) else {
                    continue;
                };
                if stage.is_none() && !explicit && rule.tool.is_some() && rule.bind.is_empty() {
                    base.retain(|id| id != &rule.id);
                }
                extra.push(format!("## {key}\n{}\n\n{body}", meta.description));
            }
        }
        let mut prompt = self.render_for(&base);
        if !extra.is_empty() {
            prompt
                .push_str("\n\n[插件扩展技能] 只使用本轮实际开放的工具，不改变授权和任务格式。\n");
            prompt.push_str(&extra.join("\n\n"));
        }
        prompt
    }

    fn insert_document(&mut self, expected_id: &str, raw: &str, source: SkillSource) {
        match parse_document(expected_id, raw) {
            Ok((metadata, body)) => {
                self.upsert(SkillDefinition {
                    id: metadata.name.clone(),
                    description: metadata.description,
                    source,
                    error: None,
                });
                self.documents.insert(metadata.name, body);
            }
            Err(error) => self.insert_error(expected_id, error),
        }
    }

    fn insert_error(&mut self, id: &str, error: String) {
        self.documents.remove(id);
        self.upsert(SkillDefinition {
            id: id.to_string(),
            description: String::new(),
            source: if self.external.contains_key(id) {
                SkillSource::External
            } else {
                SkillSource::Global
            },
            error: Some(error),
        });
    }

    fn upsert(&mut self, skill: SkillDefinition) {
        if let Some(existing) = self.skills.iter_mut().find(|item| item.id == skill.id) {
            *existing = skill;
        } else {
            self.skills.push(skill);
        }
    }

    fn finish(mut self) -> Self {
        self.skills.sort_by(|a, b| a.id.cmp(&b.id));
        self
    }
}

pub(crate) fn contribution_info(plugin: &str, rules: &[Contribution]) -> Vec<serde_json::Value> {
    rules
        .iter()
        .filter_map(|r| {
            let (meta, _) = parse_document(&r.id, &r.document).ok()?;
            Some(serde_json::json!({
                "id": format!("{plugin}:{}", r.id),
                "description": meta.description,
                "bind": r.bind,
                "stages": r.stages,
                "chat": r.chat,
                "tool": r.tool,
                "checks": r.checks,
            }))
        })
        .collect()
}

fn parse_document(
    expected_id: &str,
    raw: &str,
) -> std::result::Result<(SkillMetadata, String), String> {
    let (metadata, body) = parse_raw(raw)?;
    if metadata.name != expected_id {
        return Err(format!(
            "技能名称 {} 与目录名 {} 不一致 / Skill name must match the directory",
            metadata.name, expected_id
        ));
    }
    Ok((metadata, body))
}

fn parse_raw(raw: &str) -> std::result::Result<(SkillMetadata, String), String> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let normalized = raw.replace("\r\n", "\n");
    let content = normalized
        .strip_prefix("---\n")
        .ok_or_else(|| "SKILL.md 必须以 --- 开头 / SKILL.md must start with ---".to_string())?;
    let (frontmatter, body) = content
        .split_once("\n---\n")
        .ok_or_else(|| "缺少有效的 YAML Front Matter 或结束标记 / Missing YAML header or closing delimiter".to_string())?;
    let body = body.trim();
    let metadata: SkillMetadata =
        serde_yaml::from_str(frontmatter).map_err(|error| format!("Front Matter 无效：{error}"))?;
    validate_skill_id(&metadata.name)?;
    if metadata.description.trim().is_empty() {
        return Err("技能描述不能为空 / Description is required".into());
    }
    if body.is_empty() {
        return Err("技能正文不能为空 / Body is required".into());
    }
    Ok((metadata, body.to_string()))
}

fn validate_skill_id(id: &str) -> std::result::Result<(), String> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
        && !id.contains("--");
    if valid {
        Ok(())
    } else {
        Err("技能名称只能包含小写字母、数字和单个连字符，最长 64 字符 / Invalid skill name".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contributions_match_stages_preferences_and_available_tools() {
        let temp = tempfile::tempdir().unwrap();
        let catalog = SkillCatalog::load(temp.path());
        let rules = [Contribution {
            id: "workflow-planning".into(),
            checks: vec![],
            bind: vec!["architecture-design".into()],
            document: "---\nname: workflow-planning\ndescription: System design\n---\nPlan a board"
                .into(),
            stages: vec!["design".into()],
            chat: true,
            tool: Some("hardware_query".into()),
        }];
        let render = |ids: &[&str], stage: Option<&str>, tools: &[&str]| {
            let ids = ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            catalog.render_scoped(&ids, &ids, &[("hardware", &rules)], stage, tools)
        };
        let architect = &["architecture-design"];
        let tool = &["hardware_query"];
        let design = Some("design");
        let auto = render(architect, design, tool);
        assert!(
            auto.contains("## hardware:workflow-planning")
                && auto.contains("## architecture-design")
        );
        assert!(render(architect, None, tool).contains("Plan a board"));
        assert!(!render(architect, Some("test"), tool).contains("Plan a board"));
        assert!(!render(architect, design, &[]).contains("Plan a board"));
        assert!(render(&["hardware:workflow-planning"], design, tool).contains("Plan a board"));
        assert!(render(&["other:workflow-planning"], design, tool).is_empty());
        assert_eq!(
            render(
                &["architecture-design", "!hardware:workflow-planning"],
                design,
                tool
            ),
            catalog.render_for(&["architecture-design".into()])
        );
        let ids = [
            "architecture-design".into(),
            "hardware:workflow-planning".into(),
        ];
        assert_eq!(
            catalog.render_scoped(&ids, &ids, &[], design, tool),
            catalog.render_for(&ids[..1])
        );
    }

    #[test]
    fn builtins_are_valid_and_have_unique_bindings() {
        let catalog = SkillCatalog::load(Path::new("unused-global-directory"));
        assert_eq!(catalog.skills.len(), BUILTIN_SKILLS.len());
        assert!(catalog.skills.iter().all(|skill| skill.error.is_none()));
        let ids = BUILTIN_SKILLS
            .iter()
            .map(|(id, _)| id.to_string())
            .collect::<Vec<_>>();
        let unique = ids.iter().collect::<HashSet<_>>();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn hardware_roles_are_opt_in_localized_and_render_bound_skills() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = SkillCatalog::load(dir.path());
        let en = crate::db::built_in_agent_templates("en");
        let zh = crate::db::built_in_agent_templates("zh-CN");
        let roles = en.iter().filter(|t| t.id.starts_with("hw-")).collect::<Vec<_>>();
        assert_eq!(roles.len(), 7);
        assert!(crate::models::team_templates().iter().all(|t| !t.id.starts_with("hw-")));
        let mut ids = HashSet::new();
        for role in roles {
            assert!(ids.insert(&role.id));
            let localized = zh.iter().find(|t| t.id == role.id).unwrap();
            assert_ne!(role.role, localized.role);
            assert_ne!(role.system_prompt, localized.system_prompt);
            assert_eq!(role.skill_ids, localized.skill_ids);
            assert!(role.require_approval_for_write && !role.can_use_shell && !role.can_use_serial);
            assert!(!role.skill_ids.is_empty());
            let prompt = catalog.render_for(&role.skill_ids);
            for skill in &role.skill_ids {
                assert!(prompt.contains(&format!("## {skill}\n")), "{skill}");
            }
        }
    }

    #[test]
    fn global_skill_overrides_builtin_and_rendering_is_isolated() {
        let temp = tempfile::tempdir().unwrap();
        let skill_dir = temp.path().join("skills/code-review");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: code-review\ndescription: 项目定制审查\n---\n使用项目审查清单。\n",
        )
        .unwrap();
        let catalog = SkillCatalog::load(temp.path());
        let skill = catalog
            .skills
            .iter()
            .find(|skill| skill.id == "code-review")
            .unwrap();
        assert_eq!(skill.source, SkillSource::Global);
        assert_eq!(skill.description, "项目定制审查");

        let prompt = catalog.render_for(&["code-review".into()]);
        assert!(prompt.contains("使用项目审查清单"));
        assert!(!prompt.contains("串口"));
        assert!(catalog.render_for(&[]).is_empty());
        assert!(catalog.render_for(&["test-design".into()]).contains("测试"));
    }

    #[test]
    fn invalid_and_missing_skills_produce_warnings() {
        let temp = tempfile::tempdir().unwrap();
        let skill_dir = temp.path().join("skills/broken");
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(skill_dir.join("SKILL.md"), "invalid").unwrap();
        let catalog = SkillCatalog::load(temp.path());
        let prompt = catalog.render_for(&["broken".into(), "missing".into()]);
        assert!(prompt.contains("技能加载警告"));
        assert!(prompt.contains("broken"));
        assert!(prompt.contains("missing"));
    }

    #[cfg(unix)]
    #[test]
    fn skill_symlinks_are_not_followed() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(
            outside.path().join("SKILL.md"),
            "---\nname: external-only\ndescription: 外部技能\n---\n不应加载。\n",
        )
        .unwrap();
        fs::create_dir(temp.path().join("skills")).unwrap();
        symlink(outside.path(), temp.path().join("skills/external-only")).unwrap();
        let catalog = SkillCatalog::load(temp.path());
        assert!(!catalog
            .skills
            .iter()
            .any(|skill| skill.id == "external-only"));
    }
}

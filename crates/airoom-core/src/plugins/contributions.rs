use super::*;
use crate::bmad::{Spec, StageDefinition};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Contribution {
    pub id: String,
    pub checks: Vec<String>,
    pub bind: Vec<String>,
    pub stages: Vec<String>,
    pub chat: bool,
    pub tool: Option<String>,
    pub document: String,
}

type Team = BTreeMap<String, Vec<String>>;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Track {
    id: String,
    title: String,
    title_zh: String,
    team: Team,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Workflow {
    pub kind: String,
    pub default_checks: Vec<String>,
    pub inputs: BTreeMap<String, String>,
}

impl Workflow {
    fn parse(registered: bool, spec: &Value, checks: &[String]) -> Option<Self> {
        let value = serde_json::from_value::<Self>(spec.get("workflow")?.clone()).ok()?;
        if !registered
            || value.kind != "project-review"
            || value
                .default_checks
                .iter()
                .enumerate()
                .any(|(i, c)| !checks.contains(c) || value.default_checks[..i].contains(c))
            || value.inputs.values().any(|c| !checks.contains(c))
        {
            return None;
        }
        Some(value)
    }
}

pub(crate) type Stages = BTreeMap<String, StageDefinition>;

fn parse_stages(plugin: &str, spec: &Value) -> Option<Stages> {
    let Some(raw) = spec.get("stages") else {
        return Some(Stages::new());
    };
    let entries = serde_json::from_value::<Stages>(raw.clone()).ok()?;
    if entries.len() > 24 {
        return None;
    }
    let line = |s: &str, max| {
        !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
    };
    entries
        .into_iter()
        .map(|(id, stage)| {
            if !valid_id(&id)
                || !line(&stage.title, 80)
                || !line(&stage.title_zh, 80)
                || !line(&stage.description, 500)
                || stage.flows.is_empty()
                || stage
                    .flows
                    .iter()
                    .enumerate()
                    .any(|(i, f)| stage.flows[..i].contains(f))
                || stage.skills.len() > 24
                || stage.skills.iter().any(|s| !line(s, 128))
            {
                return None;
            }
            Some((format!("{plugin}:{id}"), stage))
        })
        .collect()
}

pub(crate) struct Profile {
    pub stages: Stages,
    pub workflow: Option<Workflow>,
    pub scoped_mcp: bool,
    pub regenerate_placement: bool,
    pub shared_inputs: BTreeMap<String, Vec<String>>,
    pub skills: Vec<Contribution>,
    pub checks: Vec<String>,
    pub team: Team,
    pub tracks: Vec<Track>,
    pub version: String,
    pub generation: String,
    pub fingerprint: String,
}

impl PluginHost {
    pub(crate) fn resolve_stages(&self, spec: &mut Spec, configuring: bool) -> Result<()> {
        if spec.plugin_stages.is_empty() {
            return Ok(());
        }
        if spec.plugin_stages.len() > 24 {
            return Err(invalid("最多添加 24 个插件阶段"));
        }
        let plugins = spec
            .plugin_stages
            .iter()
            .filter_map(|step| step.id.split_once(':').map(|(id, _)| id))
            .collect::<BTreeSet<_>>();
        let available = plugins
            .into_iter()
            .filter_map(|id| self.profile(id))
            .flat_map(|p| p.stages)
            .collect();
        resolve_stages(spec, &available, configuring)
    }

    pub(crate) fn profiles(&self) -> BTreeMap<String, Profile> {
        fs::read_dir(self.0.root.join("plugins"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let id = e.file_name().into_string().ok()?;
                self.profile(&id).map(|p| (id, p))
            })
            .collect()
    }

    pub(crate) fn profile(&self, id: &str) -> Option<Profile> {
        let dir = enabled_dir(&self.0.root, id)?;
        let meta = manifest(&dir, id).ok()?;
        let spec = &meta["bmad"];
        if spec["schema"] != 1 {
            return None;
        }
        let docs: BTreeMap<String, String> = if meta["sha256"].get("skills.json").is_some() {
            serde_json::from_str(&checked_asset(&dir, id, "skills.json").ok()?).ok()?
        } else {
            BTreeMap::new()
        };
        let mut skills: Vec<Contribution> = match spec.get("skills") {
            Some(value) => serde_json::from_value(value.clone()).ok()?,
            None => Vec::new(),
        };
        let mut ids = BTreeSet::new();
        for rule in &mut skills {
            if !ids.insert(rule.id.clone()) {
                return None;
            }
            if let Some(raw) = docs.get(&rule.id) {
                rule.document = raw.clone();
            }
        }
        let checks: Vec<String> = if spec.get("checks").is_none() {
            Vec::new()
        } else {
            serde_json::from_value(spec["checks"].clone()).ok()?
        };
        let shared_inputs: BTreeMap<String, Vec<String>> = spec
            .get("sharedInputs")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .ok()?
            .unwrap_or_default();
        if shared_inputs
            .values()
            .flatten()
            .any(|c| !checks.contains(c))
        {
            return None;
        }
        if checks
            .iter()
            .enumerate()
            .any(|(i, c)| c.is_empty() || checks[..i].contains(c))
            || skills
                .iter()
                .any(|rule| rule.checks.iter().any(|c| !checks.contains(c)))
        {
            return None;
        }
        let registered = spec.get("workflow").is_some()
            && self.project_generation(id).is_ok()
            && self.query_tool(id).is_some();
        let workflow = Workflow::parse(registered, spec, &checks);
        if spec.get("workflow").is_some() && workflow.is_none() {
            return None;
        }
        Some(Profile {
            stages: parse_stages(id, spec)?,
            workflow,
            scoped_mcp: cfg!(unix)
                && spec["scopedMcp"] == 1
                && self.capabilities(id).ok()?.0.mcp.is_some(),
            regenerate_placement: spec["regeneratePlacement"] == true,
            shared_inputs,
            generation: fs::read_to_string(dir.join("generation")).ok()?,
            version: meta["version"].as_str()?.into(),
            fingerprint: format!("{:x}", Sha256::digest(meta.to_string())),
            team: serde_json::from_value(spec["team"].clone()).unwrap_or_default(),
            tracks: serde_json::from_value(spec["tracks"].clone()).unwrap_or_default(),
            checks,
            skills,
        })
    }
}

fn resolve_stages(spec: &mut Spec, available: &Stages, configuring: bool) -> Result<()> {
    for step in &mut spec.plugin_stages {
        let definition = available
            .get(&step.id)
            .filter(|d| d.flows.contains(&spec.flow))
            .filter(|_| {
                spec.extension.as_ref().is_none_or(|link| {
                    step.id
                        .split_once(':')
                        .is_some_and(|(plugin, _)| plugin == link.plugin)
                })
            })
            .ok_or_else(|| {
                invalid(
                    "插件阶段不可用，请启用对应插件并检查流程及关联工程 / Plugin stage unavailable",
                )
            })?;
        if configuring {
            step.definition = Some(definition.clone());
        } else if step.definition.as_ref() != Some(definition) {
            return Err(invalid(
                "插件阶段已变化，请编辑任务核对分工 / Plugin stage changed",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_stages_are_namespaced_and_reject_invalid_metadata() {
        assert!(parse_stages("boards", &json!({})).unwrap().is_empty());
        let def =
            json!({"title":"Layout","titleZh":"布局","description":"核对间距","flows":["fix"]});
        for id in ["", "other:layout", "../layout", "Layout"] {
            assert!(parse_stages("boards", &json!({"stages":{(id):def}})).is_none());
        }
        for (field, value) in [
            ("title", json!(" ")),
            ("flows", json!(["other"])),
            ("flows", json!([])),
            ("description", json!("x\ny")),
            ("write", json!(true)),
        ] {
            let mut bad = def.clone();
            bad[field] = value;
            assert!(parse_stages("boards", &json!({"stages":{"layout":bad}})).is_none());
        }
        let stages = parse_stages("boards", &json!({"stages":{"layout":def}})).unwrap();
        assert!(stages.contains_key("boards:layout"));
    }

    #[test]
    fn plugin_stages_keep_their_identity_on_resume_and_review_rework() {
        use crate::bmad::{Action, Stage, Status, Task};
        let design =
            json!({"title":"Layout","titleZh":"布局布线","description":"核对间距","flows":["fix"]});
        let mut review = design.clone();
        review["titleZh"] = json!("硬件审查");
        review["review"] = json!(true);
        let mut available = parse_stages(
            "boards",
            &json!({"stages":{"layout":design,"review":review}}),
        )
        .unwrap();
        let mut spec: Spec = serde_json::from_value(json!({
            "flow":"fix","goal":"Board","criteria":["Check"],
            "members":["a","b","c","d","a","e"],
            "specialist_roles":["Structure"],"specialist_positions":[1],
            "plugin_stages":[{"id":"boards:layout","position":0,"definition":review},{"id":"boards:review","position":4}]
        })).unwrap();
        assert!(resolve_stages(&mut spec, &Stages::new(), true).is_err());
        resolve_stages(&mut spec, &available, true).unwrap();
        spec.validate(&spec.members).unwrap();
        let mut bad = spec.clone();
        bad.plugin_stages[1].position = 1;
        assert!(bad.validate(&bad.members).is_err());
        bad = spec.clone();
        bad.plugin_stages[1].id = "boards:layout".into();
        assert!(bad.validate(&bad.members).is_err());
        let mut task = Task::new("room", spec);
        task.apply(Action::Start).unwrap();
        assert_eq!(task.stage(), Stage::Plugin(0));
        assert!(!task.stage().allows_file_write());
        assert!(!task.spec.serial_enabled(task.stage()));
        assert!(task.prompt().contains("boards:layout"));
        assert!(!task.prompt().contains("[BMAD_FIX]"));
        for stage in [
            Stage::Plugin(0),
            Stage::Specialist(0),
            Stage::Build,
            Stage::Test,
        ] {
            assert_eq!(task.stage(), stage);
            task.finish("agent".into(), "report\n[BMAD_OK]");
        }
        let mut task: Task = serde_json::from_value(json!(task)).unwrap();
        resolve_stages(&mut task.spec, &available, false).unwrap();
        assert_eq!(task.stage(), Stage::Plugin(1));
        assert!(task.prompt().contains("布局布线"));
        assert!(task.prompt().contains("[BMAD_FIX]"));
        task.finish("agent".into(), "incorrect spacing\n[BMAD_FIX]");
        assert_eq!(task.status, Status::Changes);
        task.apply(Action::Rework {
            reason: "spacing".into(),
        })
        .unwrap();
        task.apply(Action::Start).unwrap();
        for stage in [Stage::Build, Stage::Test, Stage::Plugin(1), Stage::Review] {
            assert_eq!(task.stage(), stage);
            task.finish("agent".into(), "report\n[BMAD_OK]");
        }
        assert_eq!(task.status, Status::Acceptance);
        available.get_mut("boards:review").unwrap().title = "Updated".into();
        assert!(resolve_stages(&mut task.spec, &available, false).is_err());
    }

    #[test]
    fn workflow_requires_registered_service_and_declared_checks() {
        let checks = vec!["DRC".to_string(), "Power".to_string()];
        let spec = json!({"workflow":{"kind":"project-review","defaultChecks":["DRC"],"inputs":{"power":"Power"}}});
        assert!(Workflow::parse(false, &spec, &checks).is_none());
        assert!(Workflow::parse(true, &spec, &checks[..1]).is_none());
        assert!(Workflow::parse(true, &spec, &checks[1..]).is_none());
        assert!(Workflow::parse(true, &spec, &checks).is_some());
        assert!(Workflow::parse(true, &Value::Null, &checks).is_none());
    }
}

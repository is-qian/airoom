use super::*;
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
    fn parse(id: &str, spec: &Value, checks: &[String]) -> Option<Self> {
        let value = match spec.get("workflow") {
            Some(value) => serde_json::from_value::<Self>(value.clone()).ok()?,
            None if id == "hardware" => Self {
                kind: "project-review".into(),
                default_checks: checks
                    .iter()
                    .filter(|s| matches!(s.as_str(), "ERC" | "DRC"))
                    .cloned()
                    .collect(),
                inputs: workflow::legacy_inputs(checks),
            },
            _ => return None,
        };
        if id != "hardware"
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

pub(crate) struct Profile {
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
        let legacy = spec.is_null() && id == "hardware";
        if !legacy && spec["schema"] != 1 {
            return None;
        }
        if id == "hardware" {
            self.hardware_tool()?;
        }
        let docs: BTreeMap<String, String> = if meta["sha256"].get("skills.json").is_some() {
            serde_json::from_str(&checked_asset(&dir, id, "skills.json").ok()?).ok()?
        } else {
            BTreeMap::new()
        };
        let mut skills: Vec<Contribution> = if legacy {
            docs.keys()
                .map(|key| Contribution {
                    id: key.clone(),
                    chat: true,
                    tool: Some("hardware_query".into()),
                    ..Default::default()
                })
                .collect()
        } else {
            serde_json::from_value(spec["skills"].clone()).ok()?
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
        let checks: Vec<String> = if legacy {
            vec!["ERC".into(), "DRC".into(), "Gerber".into()]
        } else if spec.get("checks").is_none() {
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
        let workflow = Workflow::parse(id, spec, &checks);
        if spec.get("workflow").is_some() && workflow.is_none() {
            return None;
        }
        Some(Profile {
            workflow,
            scoped_mcp: cfg!(unix) && spec["scopedMcp"] == 1,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_requires_registered_service_and_declared_checks() {
        let checks = vec!["DRC".to_string(), "Power".to_string()];
        let spec = json!({"workflow":{"kind":"project-review","defaultChecks":["DRC"],"inputs":{"power":"Power"}}});
        assert!(Workflow::parse("other", &spec, &checks).is_none());
        assert!(Workflow::parse("hardware", &spec, &checks[..1]).is_none());
        assert!(Workflow::parse("hardware", &spec, &checks[1..]).is_none());
        assert!(Workflow::parse("hardware", &spec, &checks).is_some());
        let old = Workflow::parse("hardware", &Value::Null, &checks).unwrap();
        assert_eq!(old.default_checks, ["DRC"]);
        assert_eq!(old.inputs["power"], "Power");
    }
}

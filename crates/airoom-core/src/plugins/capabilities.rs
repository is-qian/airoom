use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Scope {
    #[default]
    Global,
    Workspace,
    Worktree,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub(super) struct Capabilities {
    pub scope: Scope,
    pub query: bool,
    pub serial_defaults: bool,
    pub local_only: bool,
    pub methods: BTreeMap<String, Vec<String>>,
    pub events: Vec<String>,
    pub release: Option<String>,
    pub exclusive: Option<resources::Exclusive>,
    pub timeout_seconds: u64,
    pub project: bool,
    pub file_types: Vec<String>,
    pub agent_query: bool,
    pub tools: Vec<Value>,
    pub mcp: Option<String>,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            scope: Scope::Global,
            query: false,
            serial_defaults: false,
            local_only: false,
            methods: BTreeMap::new(),
            events: Vec::new(),
            release: None,
            exclusive: None,
            timeout_seconds: 20,
            project: false,
            file_types: Vec::new(),
            agent_query: false,
            tools: Vec::new(),
            mcp: None,
        }
    }
}

fn legacy(id: &str) -> Value {
    match id {
        "terminal" => json!({"scope":"worktree","release":"close","events":["status","output"],
            "methods":{"status":[],"start":["cols","rows"],"resize":["cols","rows"],"write":["data"],"close":[]}}),
        "serial" => {
            json!({"scope":"workspace","serialDefaults":true,"release":"cancel","events":["status","log"],
            "methods":{"status":[],"open":["port","baud"],"monitor":["port","baud"],"stop":["session"],
                "close":[],"write":["data","hex","newline"],"lines":["dtr","rts"]}})
        }
        "hardware" => json!({"scope":"worktree","project":true,"timeoutSeconds":600,
            "fileTypes":["kicad_sch","kicad_pcb"],"agentQuery":true,"mcp":"airoom-hardware-mcp"}),
        "desktop-pet" => json!({"query":true,"localOnly":true}),
        _ => json!({"query":true}),
    }
}

fn unique(names: &[String]) -> bool {
    names.iter().collect::<BTreeSet<_>>().len() == names.len()
}

impl Capabilities {
    pub fn parse(id: &str, meta: &Value, official: bool) -> Result<Self> {
        let mut raw = meta.get("host").cloned().unwrap_or_else(|| legacy(id));
        if meta.get("host").is_none()
            && id == "hardware"
            && meta["sha256"].get("airoom-hardware-mcp").is_none()
        {
            raw.as_object_mut().unwrap().remove("mcp");
        }
        let spec: Self = serde_json::from_value(raw)
            .map_err(|_| invalid("Invalid extension capability manifest"))?;
        let privileged = !spec.tools.is_empty()
            || spec.scope == Scope::Worktree
            || spec.agent_query
            || spec.project
            || spec.mcp.is_some()
            || !spec.file_types.is_empty()
            || spec.timeout_seconds > 20;
        let reserved = [
            "agent-tool",
            "hello",
            "query",
            "agent",
            "event",
            "panel-event",
            "workspace-event",
            "pick",
        ];
        if (!official && privileged)
            || !super::agent_tools::valid_tools(id, &spec)
            || spec
                .exclusive
                .as_ref()
                .is_some_and(|rule| !rule.valid(&spec))
            || (id == "serial" && meta.get("host").is_some() && spec.tools.is_empty())
            || (spec.serial_defaults
                && (id != "serial" || !official || spec.scope != Scope::Workspace))
            || (id == "desktop-pet" && !spec.local_only)
            || (matches!(id, "serial" | "terminal" | "hardware") && spec.query)
            || (spec.scope != Scope::Global && spec.query)
            || (spec.scope == Scope::Global && (spec.release.is_some() || !spec.events.is_empty()))
            || (spec.project && spec.scope != Scope::Worktree)
            || (spec.agent_query && spec.scope != Scope::Worktree)
            || (spec.local_only && (spec.agent_query || spec.project))
            || spec.mcp.as_ref().is_some_and(|name| {
                !spec.agent_query
                    || !package::valid_file(name)
                    || !name.starts_with("airoom-")
                    || meta["sha256"].get(name).is_none()
            })
            || !(1..=600).contains(&spec.timeout_seconds)
            || spec.file_types.len() > 16
            || spec.file_types.iter().any(|s| {
                s.is_empty()
                    || s.len() > 32
                    || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
            || spec
                .release
                .as_deref()
                .is_some_and(|s| !valid_id(s) || reserved.contains(&s))
            || spec.events.len() > 64
            || !unique(&spec.events)
            || spec
                .events
                .iter()
                .any(|s| !valid_id(s) || matches!(s.as_str(), "activity" | "reconnect"))
            || spec.methods.len() > 64
            || spec.methods.iter().any(|(method, fields)| {
                !valid_id(method)
                    || reserved.contains(&method.as_str())
                    || fields.len() > 16
                    || !unique(fields)
                    || fields.iter().any(|f| {
                        !valid_id(f)
                            || matches!(f.as_str(), "workspace" | "cwd" | "room" | "root" | "owner")
                    })
            })
        {
            return Err(invalid("Unsupported or unauthorized extension capability"));
        }
        Ok(spec)
    }

    pub fn authorize(&self, local: bool) -> Result<()> {
        if self.local_only && !local {
            return Err(AiRoomError::Permission(
                "Requires the local desktop app".into(),
            ));
        }
        Ok(())
    }
}

impl PluginHost {
    pub(super) fn capabilities(&self, id: &str) -> Result<(Capabilities, String)> {
        let dir = enabled_path(&self.0.root, id).ok_or_else(|| invalid("Extension unavailable"))?;
        let generation = fs::read_to_string(dir.join("generation"))?;
        let source = Source::read(&dir)?;
        let (_, spec) = verified_manifest(&dir, id, source.as_ref())?;
        Ok((spec, generation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_policy_and_untrusted_declarations() {
        for id in ["serial", "terminal", "hardware"] {
            let meta = json!({"sha256":{"airoom-hardware-mcp":"hash"}});
            assert!(!Capabilities::parse(id, &meta, true).unwrap().query);
            assert!(Capabilities::parse(id, &json!({"host":{"query":true}}), true).is_err());
        }
        assert!(Capabilities::parse("desktop-pet", &json!({}), true)
            .unwrap()
            .authorize(false)
            .is_err());
        for host in [
            json!({"scope":"worktree"}),
            json!({"project":true}),
            json!({"timeoutSeconds":21}),
            json!({"agentQuery":true}),
            json!({"fileTypes":["txt"]}),
            json!({"unknown":true}),
            json!({"methods":{"hello":[]}}),
            json!({"methods":{"read":["workspace"]}}),
            json!({"scope":"workspace","events":["reconnect"]}),
        ] {
            assert!(Capabilities::parse("sample", &json!({"host":host}), false).is_err());
        }
    }
}

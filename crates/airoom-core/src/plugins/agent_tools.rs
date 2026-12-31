use super::capabilities::Scope;
use super::*;
use crate::models::Agent;

pub(super) fn valid_tools(id: &str, caps: &Capabilities) -> bool {
    if caps.tools.is_empty() {
        return true;
    }
    let mut names = BTreeSet::new();
    !caps.local_only
        && caps.tools.len() <= 24
        && caps.tools.iter().all(|f| {
            let Some(name) = f["name"].as_str() else {
                return false;
            };
            let allowed = if id == "serial" {
                caps.scope == Scope::Workspace
                    && matches!(
                        name,
                        "serial_list_ports"
                            | "serial_open"
                            | "serial_read_logs"
                            | "serial_write"
                            | "serial_set_control_lines"
                    )
            } else {
                caps.scope == Scope::Worktree
                    && name.len() <= 64
                    && !name.ends_with("_query")
                    && name
                        .strip_prefix(&format!("plugin_{id}_"))
                        .is_some_and(valid_id)
            };
            allowed
                && names.insert(name)
                && f.as_object().is_some_and(|o| o.len() == 3)
                && f["description"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
                && f["parameters"]["type"] == "object"
        })
}

fn allowed(id: &str, agent: &Agent) -> bool {
    if id == "serial" {
        agent.can_use_serial
    } else {
        agent.can_use_fs
    }
}

impl PluginHost {
    pub(crate) fn agent_tools(&self, agent: &Agent) -> Vec<Value> {
        let mut tools = vec![];
        for id in self
            .installed_ids()
            .into_iter()
            .filter(|id| allowed(id, agent))
        {
            let Ok((caps, _)) = self.capabilities(&id) else {
                continue;
            };
            if id == "serial" && caps.tools.is_empty() {
                tools.extend(legacy_serial::definitions());
            } else {
                tools.extend(
                    caps.tools
                        .into_iter()
                        .map(|f| json!({"type":"function","function":f})),
                );
            }
        }
        tools
    }

    pub(crate) async fn execute_agent_tool(
        &self,
        ws: &str,
        root: &Path,
        agent: &Agent,
        name: &str,
        args: &Value,
    ) -> Result<String> {
        let id = if name.starts_with("serial_") {
            "serial"
        } else {
            name.strip_prefix("plugin_")
                .and_then(|v| v.split_once('_'))
                .ok_or_else(|| invalid("Unknown tool"))?
                .0
        };
        if !allowed(id, agent) {
            return Err(AiRoomError::Permission(
                "Agent lacks extension permission".into(),
            ));
        }
        let (caps, generation) = self.capabilities(id)?;
        if id == "serial" && caps.tools.is_empty() {
            return legacy_serial::execute(self, ws, agent, name, args).await;
        }
        if !caps.tools.iter().any(|f| f["name"] == name) {
            return Err(invalid("Unknown extension tool"));
        }
        let mut params = json!({"workspace":ws,"owner":agent.id,"name":name,"arguments":args});
        if caps.scope == Scope::Worktree {
            params["cwd"] = json!(root);
        }
        self.scoped_call(id, &generation, "agent-tool", params)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_require_their_namespace_and_an_authorized_worktree() {
        let tool = |name: &str| json!({"name":name,"description":"Inspect","parameters":{"type":"object"}});
        let caps = |tools: Value, official| {
            Capabilities::parse(
                "sample",
                &json!({"host":{"scope":"worktree","tools":tools}}),
                official,
            )
        };
        let valid = tool("plugin_sample_inspect");
        assert!(caps(json!([valid]), true).is_ok());
        assert!(caps(json!([valid]), false).is_err());
        assert!(caps(json!([valid, valid]), true).is_err());
        for name in [
            "serial_write",
            "write_file",
            "other_query",
            "plugin_other_inspect",
        ] {
            assert!(caps(json!([tool(name)]), true).is_err());
        }
    }
}

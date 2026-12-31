use super::*;
use crate::models::{SerialLogEntry, SerialPortInfo, SerialSessionStatus};

impl PluginHost {
    pub(crate) fn project_generation(&self, id: &str) -> Result<String> {
        let (caps, generation) = self.capabilities(id)?;
        if !caps.project {
            return Err(invalid("Project service unavailable"));
        }
        Ok(generation)
    }

    pub(super) fn installed_ids(&self) -> Vec<String> {
        let mut ids = fs::read_dir(self.0.root.join("plugins"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|id| valid_id(id))
            .collect::<Vec<_>>();
        ids.sort();
        ids
    }

    pub(crate) fn query_plugins(&self) -> Vec<String> {
        self.installed_ids()
            .into_iter()
            .filter(|id| self.query_tool(id).is_some())
            .collect()
    }

    pub(crate) fn cli_query_enabled(&self, id: &str, skills: &[String]) -> bool {
        if id == "hardware" {
            return skills.iter().any(|skill| {
                skill.starts_with("hardware-")
                    || skill.starts_with("kicad-")
                    || matches!(
                        skill.as_str(),
                        "mechanical-design"
                            | "component-selection"
                            | "datasheet-review"
                            | "dfm-review"
                            | "power-integrity"
                            | "signal-integrity"
                    )
            });
        }
        let tool = format!("{id}_query");
        self.profile(id).is_some_and(|p| {
            p.skills.iter().any(|s| {
                s.chat
                    && s.tool.as_ref() == Some(&tool)
                    && skills
                        .iter()
                        .any(|skill| skill == &s.id || s.bind.contains(skill))
            })
        })
    }

    pub(crate) fn query_tool(&self, id: &str) -> Option<Value> {
        let (caps, _) = self.capabilities(id).ok()?;
        if !caps.agent_query {
            return None;
        }
        self.contributed_tool(id, &format!("{id}_query"))
    }

    pub(crate) async fn agent_query(&self, id: &str, root: &Path, args: &Value) -> Result<String> {
        let (caps, generation) = self.capabilities(id)?;
        if !caps.agent_query || self.query_tool(id).is_none() {
            return Err(invalid("Agent tool unavailable"));
        }
        self.scoped_call(
            id,
            &generation,
            "agent",
            json!({"root":root,"request":args}),
        )
        .await
    }

    pub(crate) fn mcp_helper(&self, id: &str) -> Option<PathBuf> {
        let dir = enabled_dir(&self.0.root, id)?;
        let name = self.capabilities(id).ok()?.0.mcp?;
        verify(&dir, id).ok()?;
        Some(dir.join(name))
    }
    fn contributed_tool(&self, id: &str, name: &str) -> Option<Value> {
        let dir = enabled_dir(&self.0.root, id)?;
        let meta = manifest(&dir, id).ok()?;
        let asset = meta["toolContributions"]
            .as_array()?
            .iter()
            .find(|t| t["name"] == name)?["asset"]
            .as_str()?;
        if !package::valid_file(asset) || !files(id, &meta).ok()?.iter().any(|s| s == asset) {
            return None;
        }
        let tool: Value = serde_json::from_str(&checked_asset(&dir, id, asset).ok()?).ok()?;
        (tool["function"]["name"] == name).then_some(tool)
    }

    pub fn list_ports(&self) -> Result<Vec<SerialPortInfo>> {
        self.call("serial", "list", Value::Null)
    }
    pub fn status_for_workspace(&self, ws: &str) -> Option<SerialSessionStatus> {
        if self.slot("serial").ok()?.lock().ok()?.is_none() {
            return None;
        }
        self.call("serial", "status", json!({"workspace":ws}))
            .ok()
            .flatten()
    }
    pub async fn open_port(
        &self,
        ws: &str,
        port: &str,
        baud: u32,
        owner: Option<String>,
    ) -> Result<SerialSessionStatus> {
        self.request(
            "serial",
            "open",
            json!({"workspace":ws,"port":port,"baud":baud,"owner":owner}),
        )
        .await
    }
    pub async fn start_monitor(
        &self,
        ws: &str,
        port: &str,
        baud: u32,
    ) -> Result<SerialSessionStatus> {
        self.request(
            "serial",
            "monitor",
            json!({"workspace":ws,"port":port,"baud":baud}),
        )
        .await
    }
    pub async fn stop_monitor(&self, ws: &str, session: &str) -> Result<()> {
        self.request("serial", "stop", json!({"workspace":ws,"session":session}))
            .await
    }
    pub async fn close_port(&self, ws: &str) -> Result<()> {
        self.request("serial", "close", json!({"workspace":ws}))
            .await
    }
    pub fn cancel_workspace(&self, ws: &str) {
        let slots: Vec<_> = self
            .0
            .slots
            .iter()
            .map(|e| (e.key().clone(), e.value().clone()))
            .collect();
        for (id, slot) in slots {
            let Ok((caps, generation)) = self.capabilities(&id) else {
                continue;
            };
            if caps.release.is_none() && caps.events.is_empty() {
                continue;
            }
            let Ok(mut guard) = slot.lock() else { continue };
            let Some(worker) = guard.as_mut().filter(|w| w.generation() == generation) else {
                continue;
            };
            if worker
                .release_workspace(ws, caps.release.as_deref())
                .is_err()
            {
                guard.take();
            }
        }
    }
    pub fn read_recent_logs(&self, ws: &str, limit: usize) -> Result<Vec<SerialLogEntry>> {
        self.call("serial", "logs", json!({"workspace":ws,"limit":limit}))
    }
    pub async fn write_serial(
        &self,
        ws: &str,
        data: &str,
        hex: bool,
        newline: bool,
    ) -> Result<usize> {
        self.request(
            "serial",
            "write",
            json!({"workspace":ws,"data":data,"hex":hex,"newline":newline}),
        )
        .await
    }
    pub async fn set_dtr_rts(&self, ws: &str, dtr: Option<bool>, rts: Option<bool>) -> Result<()> {
        self.request(
            "serial",
            "lines",
            json!({"workspace":ws,"dtr":dtr,"rts":rts}),
        )
        .await
    }
}

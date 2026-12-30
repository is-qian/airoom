use super::*;
use crate::models::{SerialLogEntry, SerialPortInfo, SerialSessionStatus};

impl PluginHost {
    pub async fn agent_query(&self, root: &Path, args: &Value) -> Result<String> {
        self.request("hardware", "agent", json!({"root":root,"request":args}))
            .await
    }
    pub async fn hardware_query(
        &self,
        root: &Path,
        room: Option<&str>,
        args: Value,
    ) -> Result<Value> {
        self.request(
            "hardware",
            "query",
            json!({"root":root,"room":room,"request":args}),
        )
        .await
    }
    pub fn hardware_mcp(&self) -> Option<PathBuf> {
        let dir = enabled_dir(&self.0.root, "hardware")?;
        verify(&dir, "hardware").ok()?;
        Some(dir.join(format!(
            "airoom-hardware-mcp{}",
            std::env::consts::EXE_SUFFIX
        )))
    }
    fn contributed_tool(&self, id: &str, name: &str) -> Option<Value> {
        let dir = enabled_dir(&self.0.root, id)?;
        let meta = manifest(&dir, id).ok()?;
        let asset = match meta.get("toolContributions") {
            Some(tools) => {
                tools.as_array()?.iter().find(|t| t["name"] == name)?["asset"].as_str()?
            }
            None if id == "hardware" => "tool.json",
            _ => return None,
        };
        if !package::valid_file(asset) || !files(id, &meta).ok()?.iter().any(|s| s == asset) {
            return None;
        }
        let tool: Value = serde_json::from_str(&checked_asset(&dir, id, asset).ok()?).ok()?;
        (tool["function"]["name"] == name).then_some(tool)
    }

    pub fn hardware_tool(&self) -> Option<Value> {
        self.contributed_tool("hardware", "hardware_query")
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
        for (id, method) in [("serial", "cancel"), ("terminal", "close")] {
            if self.slot(id).unwrap().lock().is_ok_and(|g| g.is_some()) {
                let _ = self.call::<Value>(id, method, json!({"workspace":ws}));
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

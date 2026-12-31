use super::capabilities::Scope;
use super::*;
use crate::runtime::AppRuntime;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PanelRequest {
    pub generation: String,
    pub workspace_id: Option<String>,
    pub room_id: Option<String>,
    pub method: String,
    pub args: Vec<Value>,
}

impl PluginHost {
    fn panel_capabilities(&self, id: &str, generation: &str, local: bool) -> Result<Capabilities> {
        let (caps, current) = self.capabilities(id)?;
        if generation.is_empty() || generation != current {
            return Err(invalid("Stale extension session"));
        }
        caps.authorize(local)?;
        Ok(caps)
    }

    pub fn picker_types(&self, id: &str, generation: &str) -> Result<Vec<String>> {
        let types = self.panel_capabilities(id, generation, true)?.file_types;
        if types.is_empty() {
            return Err(invalid("File picker unavailable"));
        }
        Ok(types)
    }

    pub(crate) async fn scoped_call<T: DeserializeOwned + Send + 'static>(
        &self,
        id: &str,
        generation: &str,
        method: &str,
        params: Value,
    ) -> Result<T> {
        let (host, id, generation, method) = (
            self.clone(),
            id.to_owned(),
            generation.to_owned(),
            method.to_owned(),
        );
        tokio::task::spawn_blocking(move || {
            host.call_generation(&id, Some(&generation), &method, params)
        })
        .await
        .map_err(|_| invalid("Extension request failed"))?
    }
}

impl AppRuntime {
    pub async fn panel_request(&self, id: &str, req: PanelRequest, local: bool) -> Result<Value> {
        let host = self.plugins();
        let PanelRequest {
            generation,
            workspace_id,
            room_id,
            method,
            mut args,
        } = req;
        let caps = host.panel_capabilities(id, &generation, local)?;
        let ws = workspace_id.as_deref();
        let room = room_id.as_deref();
        let unsupported = || invalid("Unsupported extension method or arguments");
        if method == "query" {
            if !caps.query || args.len() != 1 || serde_json::to_vec(&args[0])?.len() > 65536 {
                return Err(unsupported());
            }
            return host
                .scoped_call(id, &generation, "query", args.remove(0))
                .await;
        }
        if method == "project" {
            if !caps.project || args.len() != 1 || !args[0].is_object() {
                return Err(unsupported());
            }
            return self
                .project_query(
                    id,
                    &generation,
                    ws.ok_or_else(unsupported)?,
                    room,
                    args.remove(0),
                )
                .await;
        }
        if caps.serial_defaults && method == "ports" && args.is_empty() {
            let projects = self.list_workspaces()?;
            let selected = projects.iter().find(|p| Some(p.id.as_str()) == ws);
            let ports: Value = host
                .scoped_call(id, &generation, "list", Value::Null)
                .await?;
            return Ok(json!({
                "serialPorts":ports,"monitorSupported":self.serial_monitor_supported(),
                "workspaces":projects.iter().map(|p|json!({"id":p.id,"name":p.name})).collect::<Vec<_>>(),
                "defaultPort":selected.and_then(|p|p.default_serial_port.as_deref()),
                "defaultBaudRate":selected.map_or(115200, |p|p.default_baud_rate)
            }));
        }
        let fields = caps
            .methods
            .get(&method)
            .filter(|f| f.len() == args.len())
            .ok_or_else(unsupported)?;
        let mut params = Value::Object(fields.iter().cloned().zip(args).collect());
        if caps.scope != Scope::Global {
            let ws = ws.ok_or_else(unsupported)?;
            let project = self.get_or_load_workspace(ws)?;
            params["workspace"] = json!(ws);
            if caps.scope == Scope::Worktree {
                let root = self.panel_root(&project, room)?;
                params["cwd"] = json!(root);
                params["room"] = json!(room);
            }
        }
        let defaults = if caps.serial_defaults && method == "open" {
            Some((
                ws.ok_or_else(unsupported)?,
                params["port"].as_str().ok_or_else(unsupported)?.to_owned(),
                serde_json::from_value::<u32>(params["baud"].clone())?,
            ))
        } else {
            None
        };
        let result = host.scoped_call(id, &generation, &method, params).await?;
        if let Some((ws, port, baud)) = defaults {
            self.remember_serial_defaults(ws, &port, baud);
        }
        Ok(result)
    }
}

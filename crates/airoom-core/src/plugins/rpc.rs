use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

pub(super) struct Worker {
    child: Child,
    input: Option<ChildStdin>,
    replies: mpsc::Receiver<Value>,
    seq: u64,
    generation: String,
    timeout: Duration,
    workspaces: Arc<Mutex<BTreeSet<String>>>,
    pub(super) resources: resources::Resources,
}

fn panel_event(source: &str, generation: &str, params: &Value) -> Option<RuntimeEvent> {
    let name = params["name"].as_str()?;
    if !valid_id(name) || params.as_object()?.len() != 2 {
        return None;
    }
    Some(RuntimeEvent::PluginEvent {
        plugin_id: source.to_owned(),
        generation: generation.to_owned(),
        name: name.to_owned(),
        data: params.get("data")?.clone(),
    })
}

fn workspace_event(
    source: &str,
    generation: &str,
    params: &Value,
    names: &[String],
    workspaces: &Mutex<BTreeSet<String>>,
) -> Option<RuntimeEvent> {
    let name = params["name"].as_str()?;
    let ws = params["workspace"].as_str()?;
    if params.as_object()?.len() != 3
        || !names.iter().any(|n| n == name)
        || !workspaces.lock().ok()?.contains(ws)
    {
        return None;
    }
    Some(RuntimeEvent::WorkspacePluginEvent {
        plugin_id: source.to_owned(),
        generation: generation.to_owned(),
        workspace_id: ws.to_owned(),
        name: name.to_owned(),
        data: params.get("data")?.clone(),
    })
}

impl Worker {
    pub(super) fn launch(
        dir: &Path,
        id: &str,
        events: broadcast::Sender<RuntimeEvent>,
    ) -> Result<Self> {
        let generation = fs::read_to_string(dir.join("generation"))?;
        let (_, caps) = verified_manifest(dir, id, Source::read(dir)?.as_ref())?;
        let workspaces = Arc::new(Mutex::new(BTreeSet::new()));
        let active = workspaces.clone();
        let mut cmd = Command::new(dir.join(format!(
            "airoom-plugin-{id}{}",
            std::env::consts::EXE_SUFFIX
        )));
        cmd.env(
            "AIROOM_WORKSPACE_EVENTS",
            if caps.events.is_empty() { "0" } else { "1" },
        )
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        for var in crate::web::SYSTEMD_SERVICE_ENV_VARS {
            cmd.env_remove(var);
        }
        let mut child = cmd.spawn()?;
        let input = child.stdin.take();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let (tx, replies) = mpsc::sync_channel(1);
        let source = id.to_owned();
        let origin = generation.clone();
        std::thread::spawn(move || loop {
            let mut line = String::new();
            if out
                .by_ref()
                .take(128 * 1024 * 1024)
                .read_line(&mut line)
                .is_err()
                || !line.ends_with('\n')
            {
                break;
            }
            let Ok(mut msg) = serde_json::from_str::<Value>(&line) else {
                break;
            };
            if msg["method"] == "workspace_event" {
                if line.len() > 8 * 1024 * 1024
                    || msg["jsonrpc"] != "2.0"
                    || msg.get("id").is_some()
                {
                    break;
                }
                if let Some(event) =
                    workspace_event(&source, &origin, &msg["params"], &caps.events, &active)
                {
                    let _ = events.send(event);
                }
            } else if msg["method"] == "panel_event" {
                if line.len() > 65536 || msg["jsonrpc"] != "2.0" || msg.get("id").is_some() {
                    break;
                }
                let Some(event) = panel_event(&source, &origin, &msg["params"]) else {
                    break;
                };
                let _ = events.send(event);
            } else if msg["method"] == "event" {
                let Ok(event) = serde_json::from_value::<RuntimeEvent>(msg["params"].take()) else {
                    break;
                };
                match (source.as_str(), &event) {
                    (
                        "serial",
                        RuntimeEvent::SerialLog { .. } | RuntimeEvent::SerialStatusChanged { .. },
                    )
                    | (
                        "terminal",
                        RuntimeEvent::TerminalOutput { .. }
                        | RuntimeEvent::TerminalStatusChanged { .. },
                    ) => {
                        let _ = events.send(event);
                    }
                    _ => break,
                }
            } else if tx.send(msg).is_err() {
                break;
            }
        });
        let mut worker = Self {
            child,
            input,
            replies,
            generation,
            workspaces,
            resources: resources::Resources::new(caps.exclusive),
            seq: 0,
            timeout: Duration::from_secs(5),
        };
        let reply = worker.call("hello", Value::Null)?;
        if reply["result"] != json!({"api":1,"id":id}) {
            return Err(invalid("Extension handshake failed"));
        }
        worker.timeout = Duration::from_secs(caps.timeout_seconds);
        Ok(worker)
    }
    pub(super) fn generation(&self) -> &str {
        &self.generation
    }
    pub(super) fn release_workspace(&mut self, ws: &str, method: Option<&str>) -> Result<()> {
        if !self.workspaces.lock().unwrap().remove(ws) {
            return Ok(());
        }
        let Some(method) = method else { return Ok(()) };
        let result = self.call(method, json!({"workspace":ws}))?;
        if result.get("error").is_some() {
            return Err(invalid("Workspace release failed"));
        }
        self.resources.commit(resources::Change::Release(ws.into()));
        Ok(())
    }
    pub(super) fn bind_workspace(&mut self, ws: &str) {
        self.workspaces.lock().unwrap().insert(ws.to_owned());
    }
    pub(super) fn matches(&self, dir: &Path) -> bool {
        fs::read_to_string(dir.join("generation")).is_ok_and(|id| id == self.generation)
    }
    pub(super) fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    pub(super) fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.seq += 1;
        let msg = json!({"jsonrpc":"2.0","id":self.seq,"method":method,"params":params});
        let mut bytes = serde_json::to_vec(&msg)?;
        bytes.push(b'\n');
        self.input.as_mut().unwrap().write_all(&bytes)?;
        let response = self.replies.recv_timeout(self.timeout).map_err(|_| {
            invalid("Extension exited or timed out. Check the operation before retrying")
        })?;
        if response["id"] != self.seq || response["jsonrpc"] != "2.0" {
            return Err(invalid("Invalid extension response"));
        }
        Ok(response)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.input.take();
        for _ in 0..20 {
            if !self.alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_source_is_assigned_by_the_worker() {
        let event = panel_event("demo", "rev", &json!({"name":"updated","data":42})).unwrap();
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            json!({
                "type":"plugin_event","plugin_id":"demo","generation":"rev","name":"updated","data":42
            })
        );
        assert!(panel_event(
            "demo",
            "rev",
            &json!({"name":"updated","data":42,"plugin_id":"other"})
        )
        .is_none());
        assert!(panel_event("demo", "rev", &json!({"name":"a:b","data":42})).is_none());
    }
}

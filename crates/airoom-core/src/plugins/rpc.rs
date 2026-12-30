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

impl Worker {
    pub(super) fn launch(
        dir: &Path,
        id: &str,
        events: broadcast::Sender<RuntimeEvent>,
    ) -> Result<Self> {
        let generation = fs::read_to_string(dir.join("generation"))?;
        let mut child = Command::new(dir.join(format!(
            "airoom-plugin-{id}{}",
            std::env::consts::EXE_SUFFIX
        )))
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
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
            if msg["method"] == "panel_event" {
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
            seq: 0,
            timeout: Duration::from_secs(5),
        };
        let reply = worker.call("hello", Value::Null)?;
        if reply["result"] != json!({"api":1,"id":id}) {
            return Err(invalid("Extension handshake failed"));
        }
        worker.timeout = Duration::from_secs(if id == "hardware" { 600 } else { 20 });
        Ok(worker)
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

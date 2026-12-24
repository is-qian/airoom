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
            if msg["method"] == "event" {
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

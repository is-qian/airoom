use crate::error::{AiRoomError, Result};
use crate::models::{
    RuntimeEvent, SerialDisconnectError, SerialLogEntry, SerialPortInfo, SerialPortUsage,
    SerialSessionStatus,
};
use chrono::Utc;
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_serial::{SerialPort, SerialPortBuilderExt, SerialPortType, SerialStream};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[cfg(target_os = "linux")]
mod monitor;
#[cfg(target_os = "linux")]
use monitor::VirtualPort;
#[cfg(not(target_os = "linux"))]
type VirtualPort = ();

const MAX_LOG_ENTRIES: usize = 300;

enum SerialActorCmd {
    Write {
        bytes: Vec<u8>,
        hex_mode: bool,
        reply: oneshot::Sender<Result<usize>>,
    },
    SetControlLines {
        dtr: Option<bool>,
        rts: Option<bool>,
        reply: oneshot::Sender<Result<()>>,
    },
}

struct Session {
    status: Mutex<SerialSessionStatus>,
    event_tx: broadcast::Sender<RuntimeEvent>,
}

impl Session {
    fn log_bytes(&self, direction: &str, bytes: &[u8], text: Option<&str>) {
        let mut hex = String::with_capacity(bytes.len() * 3);
        for b in bytes {
            if !hex.is_empty() {
                hex.push(' ');
            }
            write!(hex, "{b:02X}").unwrap();
        }
        match text {
            Some(text) => self.log(direction, text.into(), Some(hex)),
            None => self.log(direction, format!("[HEX] {hex}"), None),
        }
    }

    fn log(&self, direction: &str, data: String, hex: Option<String>) {
        let mut status = self.status.lock().unwrap();
        let entry = SerialLogEntry {
            sequence: status
                .recent_logs
                .back()
                .map_or(1, |last| last.sequence + 1),
            timestamp: Utc::now().to_rfc3339(),
            direction: direction.into(),
            data,
            hex,
        };
        if status.recent_logs.len() == MAX_LOG_ENTRIES {
            status.recent_logs.pop_front();
        }
        status.recent_logs.push_back(entry.clone());
        let _ = self.event_tx.send(RuntimeEvent::SerialLog {
            session_id: status.session_id.clone(),
            workspace_id: status.workspace_id.clone(),
            port_name: status.port_name.clone(),
            entry,
        });
    }

    fn publish(&self, connected: bool, error: Option<std::io::Error>) -> SerialSessionStatus {
        let mut status = self.status.lock().unwrap();
        status.connected = connected;
        status.disconnect_error = error.map(|e| SerialDisconnectError {
            timed_out: e.kind() == std::io::ErrorKind::TimedOut,
            message: e.to_string(),
        });
        let _ = self.event_tx.send(RuntimeEvent::SerialStatusChanged {
            status: status.clone(),
        });
        status.clone()
    }
}

struct ActivePort {
    session: Arc<Session>,
    device_id: Option<u64>,
    virtual_id: Option<u64>,
    cmd_tx: mpsc::Sender<SerialActorCmd>,
    stop: CancellationToken,
    finished: CancellationToken,
}

// A device can have several paths, including persistent serial aliases.
#[cfg(unix)]
fn device_id(name: &str) -> Option<u64> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let metadata = std::fs::metadata(name).ok()?;
    metadata
        .file_type()
        .is_char_device()
        .then(|| metadata.rdev())
}

#[cfg(not(unix))]
fn device_id(_: &str) -> Option<u64> {
    None
}

impl Drop for ActivePort {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

#[derive(Clone)]
pub struct SerialManager {
    by_workspace: Arc<Mutex<HashMap<String, ActivePort>>>,
    opening: Arc<tokio::sync::Mutex<()>>,
    event_tx: broadcast::Sender<RuntimeEvent>,
}

impl SerialManager {
    pub fn new(event_tx: broadcast::Sender<RuntimeEvent>) -> Self {
        Self {
            by_workspace: Default::default(),
            opening: Default::default(),
            event_tx,
        }
    }

    pub fn list_ports(&self) -> Result<Vec<SerialPortInfo>> {
        let ports = serialport::available_ports()
            .map_err(|e| AiRoomError::Serial(format!("Failed to enumerate serial ports: {e}")))?;

        let mut list = Vec::with_capacity(ports.len());
        for p in ports {
            let (port_type, description, manufacturer, serial_number, vid, pid) = match p.port_type
            {
                SerialPortType::UsbPort(info) => (
                    "USB".to_string(),
                    info.product,
                    info.manufacturer,
                    info.serial_number,
                    Some(info.vid),
                    Some(info.pid),
                ),
                SerialPortType::PciPort => ("PCI".to_string(), None, None, None, None, None),
                SerialPortType::BluetoothPort => {
                    ("Bluetooth".to_string(), None, None, None, None, None)
                }
                SerialPortType::Unknown => ("Unknown".to_string(), None, None, None, None, None),
            };
            list.push(SerialPortInfo {
                usage: self.port_usage(&p.port_name, None),
                port_name: p.port_name,
                port_type,
                description,
                manufacturer,
                serial_number,
                vid,
                pid,
            });
        }
        Ok(list)
    }

    pub fn status_for_workspace(&self, workspace_id: &str) -> Option<SerialSessionStatus> {
        self.by_workspace
            .lock()
            .unwrap()
            .get(workspace_id)
            .map(|port| port.session.status.lock().unwrap().clone())
    }

    pub async fn open_port(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
        owner_agent_id: Option<String>,
    ) -> Result<SerialSessionStatus> {
        self.open(workspace_id, port_name, baud_rate, owner_agent_id, false)
            .await
    }

    pub async fn start_monitor(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
    ) -> Result<SerialSessionStatus> {
        if port_name.trim().is_empty() || baud_rate == 0 {
            return Err(AiRoomError::InvalidInput(
                "Select a port and a positive baud rate".into(),
            ));
        }
        self.open(workspace_id, port_name, baud_rate, None, true)
            .await
    }

    fn port_usage(&self, name: &str, requester: Option<&str>) -> Option<SerialPortUsage> {
        let device = device_id(name);
        for (id, port) in self.by_workspace.lock().unwrap().iter() {
            let state = port.session.status.lock().unwrap();
            let same_device =
                state.port_name == name || (device.is_some() && device == port.device_id);
            if (requester != Some(id.as_str()) && same_device)
                || state.virtual_port.as_deref() == Some(name)
                || (device.is_some() && device == port.virtual_id)
            {
                return Some(SerialPortUsage {
                    workspace_id: id.clone(),
                    monitoring: state.virtual_port.is_some(),
                });
            }
        }
        None
    }

    fn check_port(&self, workspace_id: &str, name: &str) -> Result<()> {
        if self.port_usage(name, Some(workspace_id)).is_some() {
            return Err(AiRoomError::Permission(format!(
                "Serial port {name} is already in use"
            )));
        }
        Ok(())
    }

    async fn open(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
        owner: Option<String>,
        monitor: bool,
    ) -> Result<SerialSessionStatus> {
        let _guard = self.opening.lock().await;
        self.check_port(workspace_id, port_name)?;
        if let Some(existing) = self.status_for_workspace(workspace_id) {
            if monitor || existing.virtual_port.is_some() {
                return Err(AiRoomError::Serial(
                    "Stop the active serial session first".into(),
                ));
            }
            if existing.port_name == port_name && existing.baud_rate == baud_rate {
                return Ok(existing);
            }
            self.close_port(workspace_id).await;
        }

        let proxy: Option<(String, VirtualPort)> = if monitor {
            #[cfg(target_os = "linux")]
            {
                Some(monitor::create()?)
            }
            #[cfg(not(target_os = "linux"))]
            return Err(AiRoomError::Serial(
                "Serial monitoring requires a Linux host".into(),
            ));
        } else {
            None
        };
        if proxy.as_ref().is_some_and(|(name, _)| {
            name == port_name || device_id(name).is_some_and(|id| Some(id) == device_id(port_name))
        }) {
            return Err(AiRoomError::Serial("Selected port no longer exists".into()));
        }
        let stream = tokio_serial::new(port_name, baud_rate)
            .open_native_async()
            .map_err(|e| {
                AiRoomError::Serial(format!("Failed to open {port_name} @ {baud_rate}: {e}"))
            })?;
        self.install(workspace_id, port_name, baud_rate, owner, stream, proxy)
    }

    pub fn install_stream(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
        owner_agent_id: Option<String>,
        stream: SerialStream,
    ) -> Result<SerialSessionStatus> {
        let _guard = self
            .opening
            .try_lock()
            .map_err(|_| AiRoomError::Serial("Serial port opening".into()))?;
        self.check_port(workspace_id, port_name)?;
        self.install(
            workspace_id,
            port_name,
            baud_rate,
            owner_agent_id,
            stream,
            None,
        )
    }

    fn install(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
        owner_agent_id: Option<String>,
        stream: SerialStream,
        proxy: Option<(String, VirtualPort)>,
    ) -> Result<SerialSessionStatus> {
        let virtual_id = proxy.as_ref().and_then(|(name, _)| device_id(name));
        let device_id = device_id(port_name);
        let mut ports = self.by_workspace.lock().unwrap();
        if ports.contains_key(workspace_id) {
            return Err(AiRoomError::Serial("Serial session already active".into()));
        }
        let session = Arc::new(Session {
            event_tx: self.event_tx.clone(),
            status: Mutex::new(SerialSessionStatus {
                session_id: Uuid::new_v4().to_string(),
                workspace_id: workspace_id.into(),
                port_name: port_name.into(),
                virtual_port: proxy.as_ref().map(|(name, _)| name.clone()),
                baud_rate,
                connected: true,
                disconnect_error: None,
                owner_agent_id,
                recent_logs: VecDeque::with_capacity(MAX_LOG_ENTRIES),
            }),
        });
        let (cmd_tx, cmd_rx) = mpsc::channel(32);
        let stop = CancellationToken::new();
        let finished = CancellationToken::new();
        ports.insert(
            workspace_id.into(),
            ActivePort {
                session: session.clone(),
                device_id,
                virtual_id,
                cmd_tx,
                stop: stop.clone(),
                finished: finished.clone(),
            },
        );
        let message = match &proxy {
            Some((name, _)) => format!("Monitoring {port_name} @ {baud_rate} bps via {name}"),
            None => format!("Connected to {port_name} @ {baud_rate} bps"),
        };
        session.log("sys", message, None);
        let status = session.publish(true, None);
        let registry = Arc::downgrade(&self.by_workspace);
        let id = workspace_id.to_string();
        tokio::spawn(async move {
            // Drop both endpoints before allowing the next session to open.
            let result = tokio::select! {
                _ = stop.cancelled() => Ok(()),
                result = async {
                    #[cfg(target_os = "linux")]
                    if let Some((_, port)) = proxy {
                        return monitor::forward(stream, port, &session).await;
                    }
                    run_serial_actor(stream, cmd_rx, &session).await
                } => result,
            };
            if let Some(registry) = registry.upgrade() {
                let mut ports = registry.lock().unwrap();
                ports.remove(&id);
                match &result {
                    Ok(()) => session.log("sys", "Serial session stopped".into(), None),
                    Err(e) => session.log("sys", format!("Serial disconnected: {e}"), None),
                }
                session.publish(false, result.err());
            }
            finished.cancel();
        });
        Ok(status)
    }

    pub(crate) fn cancel_workspace(&self, workspace_id: &str) {
        if let Some(active) = self.by_workspace.lock().unwrap().get(workspace_id) {
            active.stop.cancel();
        }
    }

    pub async fn close_port(&self, workspace_id: &str) {
        let _ = self.stop(workspace_id, None).await;
    }

    pub async fn stop_monitor(&self, workspace_id: &str, session_id: &str) -> Result<()> {
        self.stop(workspace_id, Some(session_id)).await
    }

    async fn stop(&self, workspace_id: &str, monitor_id: Option<&str>) -> Result<()> {
        let finished = {
            let ports = self.by_workspace.lock().unwrap();
            let port = ports
                .get(workspace_id)
                .ok_or_else(|| AiRoomError::Serial("No active serial session".into()))?;
            let status = port.session.status.lock().unwrap();
            let expected = status
                .virtual_port
                .as_ref()
                .map(|_| status.session_id.as_str());
            if expected != monitor_id {
                return Err(AiRoomError::Serial("Serial session changed".into()));
            }
            port.stop.cancel();
            port.finished.clone()
        };
        finished.cancelled().await;
        Ok(())
    }

    fn direct_sender(&self, workspace_id: &str) -> Result<mpsc::Sender<SerialActorCmd>> {
        let ports = self.by_workspace.lock().unwrap();
        let port = ports.get(workspace_id).ok_or_else(|| {
            AiRoomError::Serial("No serial port connected in this workspace".into())
        })?;
        if port.session.status.lock().unwrap().virtual_port.is_some() {
            return Err(AiRoomError::Permission("Monitoring is read-only".into()));
        }
        Ok(port.cmd_tx.clone())
    }

    pub async fn write_serial(
        &self,
        workspace_id: &str,
        data: &str,
        hex_mode: bool,
        append_newline: bool,
    ) -> Result<usize> {
        let cmd_tx = self.direct_sender(workspace_id)?;

        let bytes = if hex_mode {
            parse_hex_bytes(data)?
        } else {
            let mut text = data.to_string();
            if append_newline && !text.ends_with('\n') {
                text.push_str("\r\n");
            }
            text.into_bytes()
        };

        let (reply_tx, reply_rx) = oneshot::channel();
        cmd_tx
            .send(SerialActorCmd::Write {
                bytes,
                hex_mode,
                reply: reply_tx,
            })
            .await
            .map_err(|_| AiRoomError::Serial("Serial port task stopped".into()))?;

        reply_rx
            .await
            .map_err(|_| AiRoomError::Serial("Serial port write canceled".into()))?
    }

    pub fn read_recent_logs(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<SerialLogEntry>> {
        let ports = self.by_workspace.lock().unwrap();
        let entry = ports.get(workspace_id).ok_or_else(|| {
            AiRoomError::Serial("No serial port connected in this workspace".into())
        })?;
        let status = entry.session.status.lock().unwrap();
        let logs = &status.recent_logs;
        let skip = logs.len().saturating_sub(limit);
        Ok(logs.iter().skip(skip).cloned().collect())
    }

    pub async fn set_dtr_rts(
        &self,
        workspace_id: &str,
        dtr: Option<bool>,
        rts: Option<bool>,
    ) -> Result<()> {
        let cmd_tx = self.direct_sender(workspace_id)?;

        let (reply_tx, reply_rx) = oneshot::channel();
        cmd_tx
            .send(SerialActorCmd::SetControlLines {
                dtr,
                rts,
                reply: reply_tx,
            })
            .await
            .map_err(|_| AiRoomError::Serial("Serial port task stopped".into()))?;

        reply_rx
            .await
            .map_err(|_| AiRoomError::Serial("Serial control command canceled".into()))?
    }
}

async fn run_serial_actor(
    mut stream: SerialStream,
    mut cmd_rx: mpsc::Receiver<SerialActorCmd>,
    session: &Session,
) -> std::io::Result<()> {
    let mut buf = [0u8; 1024];
    loop {
        tokio::select! {
            read_res = stream.read(&mut buf) => {
                let n = read_res?;
                if n == 0 {
                    return Err(std::io::ErrorKind::UnexpectedEof.into());
                }
                let bytes = &buf[..n];
                session.log_bytes("rx", bytes, rx_text(bytes));
            }
            maybe_cmd = cmd_rx.recv() => {
                match maybe_cmd {
                    Some(SerialActorCmd::Write { bytes, hex_mode, reply }) => {
                        let result = stream.write_all(&bytes).await.map(|_| {
                            let text = if hex_mode {
                                None
                            } else {
                                std::str::from_utf8(&bytes).ok().map(|s| s.trim_end_matches(['\r', '\n']))
                            };
                            session.log_bytes("tx", &bytes, text);
                            bytes.len()
                        }).map_err(|e| AiRoomError::Serial(format!("Write failed: {e}")));
                        let _ = reply.send(result);
                    }
                    Some(SerialActorCmd::SetControlLines { dtr, rts, reply }) => {
                        let result = (|| {
                            if let Some(level) = dtr {
                                stream.write_data_terminal_ready(level).map_err(|e| AiRoomError::Serial(format!("Set DTR failed: {e}")))?;
                            }
                            if let Some(level) = rts {
                                stream.write_request_to_send(level).map_err(|e| AiRoomError::Serial(format!("Set RTS failed: {e}")))?;
                            }
                            session.log("sys", format!("Control lines updated: DTR={dtr:?}, RTS={rts:?}"), None);
                            Ok(())
                        })();
                        let _ = reply.send(result);
                    }
                    None => return Ok(()),
                }
            }
        }
    }
}

fn rx_text(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    let printable = text
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\r' || *c == '\t')
        .count();
    (printable * 10 >= text.chars().count() * 7).then_some(text)
}

fn parse_hex_bytes(input: &str) -> Result<Vec<u8>> {
    let cleaned = input.replace([',', '-', ':'], " ");
    let mut bytes = Vec::new();
    for token in cleaned.split_whitespace() {
        let t = token.trim_start_matches("0x").trim_start_matches("0X");
        let val = u8::from_str_radix(t, 16)
            .map_err(|_| AiRoomError::InvalidInput(format!("Invalid hex byte: '{token}'")))?;
        bytes.push(val);
    }
    if bytes.is_empty() {
        return Err(AiRoomError::InvalidInput("Empty hex payload".into()));
    }
    Ok(bytes)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn port_usage_follows_direct_and_monitor_sessions_across_aliases() {
        let (events, _) = broadcast::channel(16);
        let manager = SerialManager::new(events);
        let (_device, endpoint) = SerialStream::pair().unwrap();
        let name = endpoint.name().unwrap();
        drop(endpoint);
        let dir = tempfile::tempdir().unwrap();
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&name, &alias).unwrap();
        let alias = alias.to_str().unwrap();

        manager.open_port("a", &name, 115200, None).await.unwrap();
        let usage = manager.port_usage(alias, None).unwrap();
        assert_eq!(usage.workspace_id, "a");
        assert!(!usage.monitoring);
        assert!(manager.start_monitor("b", alias, 115200).await.is_err());
        manager.close_port("a").await;
        assert!(manager.port_usage(alias, None).is_none());

        let status = manager.start_monitor("b", alias, 115200).await.unwrap();
        let usage = manager.port_usage(&name, None).unwrap();
        assert_eq!(usage.workspace_id, "b");
        assert!(usage.monitoring);
        assert!(manager.open_port("a", &name, 115200, None).await.is_err());
        manager.stop_monitor("b", &status.session_id).await.unwrap();
        assert!(manager.port_usage(&name, None).is_none());
    }
}

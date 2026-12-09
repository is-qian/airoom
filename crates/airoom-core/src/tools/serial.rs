use crate::error::{AiRoomError, Result};
use crate::models::{RuntimeEvent, SerialLogEntry, SerialPortInfo, SerialSessionStatus};
use chrono::Utc;
use dashmap::DashMap;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_serial::{SerialPort, SerialPortBuilderExt, SerialPortType, SerialStream};

const MAX_LOG_ENTRIES: usize = 300;

enum SerialActorCmd {
    Write {
        bytes: Vec<u8>,
        display: String,
        reply: oneshot::Sender<Result<usize>>,
    },
    SetControlLines {
        dtr: Option<bool>,
        rts: Option<bool>,
        reply: oneshot::Sender<Result<()>>,
    },
    Close,
}

struct ActivePort {
    workspace_id: String,
    port_name: String,
    baud_rate: u32,
    owner_agent_id: Option<String>,
    cmd_tx: mpsc::Sender<SerialActorCmd>,
    logs: Arc<Mutex<VecDeque<SerialLogEntry>>>,
}

#[derive(Clone)]
pub struct SerialManager {
    /// Keyed by workspace_id
    by_workspace: Arc<DashMap<String, ActivePort>>,
    /// Global physical port ownership lock: port_name -> workspace_id
    port_locks: Arc<DashMap<String, String>>,
    event_tx: broadcast::Sender<RuntimeEvent>,
}

impl SerialManager {
    pub fn new(event_tx: broadcast::Sender<RuntimeEvent>) -> Self {
        Self {
            by_workspace: Arc::new(DashMap::new()),
            port_locks: Arc::new(DashMap::new()),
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
        self.by_workspace.get(workspace_id).map(|entry| {
            let logs = entry.logs.lock().unwrap();
            SerialSessionStatus {
                workspace_id: entry.workspace_id.clone(),
                port_name: entry.port_name.clone(),
                baud_rate: entry.baud_rate,
                connected: true,
                owner_agent_id: entry.owner_agent_id.clone(),
                recent_logs: logs.iter().cloned().collect(),
            }
        })
    }

    pub async fn open_port(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
        owner_agent_id: Option<String>,
    ) -> Result<SerialSessionStatus> {
        // Ensure the physical port is not already locked by another workspace
        if let Some(holder) = self.port_locks.get(port_name) {
            if holder.value() != workspace_id {
                return Err(AiRoomError::Permission(format!(
                    "Serial port {port_name} is currently locked by another workspace ({})",
                    holder.value()
                )));
            }
        }

        // If this workspace already had a different port open, close it first
        if let Some(existing) = self.by_workspace.get(workspace_id) {
            if existing.port_name == port_name && existing.baud_rate == baud_rate {
                return Ok(self.status_for_workspace(workspace_id).unwrap());
            }
        }
        self.close_port(workspace_id).await;

        let stream = tokio_serial::new(port_name, baud_rate)
            .open_native_async()
            .map_err(|e| AiRoomError::Serial(format!("Failed to open {port_name} @ {baud_rate}: {e}")))?;

        self.install_stream(workspace_id, port_name, baud_rate, owner_agent_id, stream)
    }

    /// Installs an already-opened SerialStream (also used by unit tests with PTY pairs).
    pub fn install_stream(
        &self,
        workspace_id: &str,
        port_name: &str,
        baud_rate: u32,
        owner_agent_id: Option<String>,
        stream: SerialStream,
    ) -> Result<SerialSessionStatus> {
        self.port_locks
            .insert(port_name.to_string(), workspace_id.to_string());

        let (cmd_tx, cmd_rx) = mpsc::channel::<SerialActorCmd>(32);
        let logs = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_ENTRIES)));

        let sys_entry = SerialLogEntry {
            timestamp: Utc::now().to_rfc3339(),
            direction: "sys".to_string(),
            data: format!("Connected to {port_name} @ {baud_rate} bps"),
        };
        push_log(&logs, sys_entry.clone());
        let _ = self.event_tx.send(RuntimeEvent::SerialLog {
            workspace_id: workspace_id.to_string(),
            port_name: port_name.to_string(),
            entry: sys_entry,
        });

        let logs_bg = Arc::clone(&logs);
        let ws_id = workspace_id.to_string();
        let p_name = port_name.to_string();
        let tx_bg = self.event_tx.clone();
        let by_ws_bg = Arc::clone(&self.by_workspace);
        let locks_bg = Arc::clone(&self.port_locks);

        tokio::spawn(async move {
            run_serial_actor(
                ws_id,
                p_name,
                stream,
                cmd_rx,
                logs_bg,
                tx_bg,
                by_ws_bg,
                locks_bg,
            )
            .await;
        });

        self.by_workspace.insert(
            workspace_id.to_string(),
            ActivePort {
                workspace_id: workspace_id.to_string(),
                port_name: port_name.to_string(),
                baud_rate,
                owner_agent_id,
                cmd_tx,
                logs,
            },
        );

        let status = self.status_for_workspace(workspace_id).unwrap();
        let _ = self.event_tx.send(RuntimeEvent::SerialStatusChanged {
            status: status.clone(),
        });
        Ok(status)
    }

    pub async fn close_port(&self, workspace_id: &str) {
        if let Some((_, active)) = self.by_workspace.remove(workspace_id) {
            self.port_locks.remove(&active.port_name);
            let _ = active.cmd_tx.send(SerialActorCmd::Close).await;
            let _ = self.event_tx.send(RuntimeEvent::SerialStatusChanged {
                status: SerialSessionStatus {
                    workspace_id: workspace_id.to_string(),
                    port_name: active.port_name,
                    baud_rate: active.baud_rate,
                    connected: false,
                    owner_agent_id: None,
                    recent_logs: Vec::new(),
                },
            });
        }
    }

    pub async fn write_serial(
        &self,
        workspace_id: &str,
        data: &str,
        hex_mode: bool,
        append_newline: bool,
    ) -> Result<usize> {
        let cmd_tx = self
            .by_workspace
            .get(workspace_id)
            .map(|e| e.cmd_tx.clone())
            .ok_or_else(|| AiRoomError::Serial("No serial port connected in this workspace".into()))?;

        let (bytes, display) = if hex_mode {
            let parsed = parse_hex_bytes(data)?;
            let hex_disp = parsed
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
            (parsed, format!("[HEX] {hex_disp}"))
        } else {
            let mut text = data.to_string();
            if append_newline && !text.ends_with('\n') {
                text.push_str("\r\n");
            }
            let disp = text.trim_end_matches(['\r', '\n']).to_string();
            (text.into_bytes(), disp)
        };

        let (reply_tx, reply_rx) = oneshot::channel();
        cmd_tx
            .send(SerialActorCmd::Write {
                bytes,
                display,
                reply: reply_tx,
            })
            .await
            .map_err(|_| AiRoomError::Serial("Serial port task stopped".into()))?;

        reply_rx
            .await
            .map_err(|_| AiRoomError::Serial("Serial port write canceled".into()))?
    }

    pub fn read_recent_logs(&self, workspace_id: &str, limit: usize) -> Result<Vec<SerialLogEntry>> {
        let entry = self
            .by_workspace
            .get(workspace_id)
            .ok_or_else(|| AiRoomError::Serial("No serial port connected in this workspace".into()))?;
        let logs = entry.logs.lock().unwrap();
        let skip = logs.len().saturating_sub(limit);
        Ok(logs.iter().skip(skip).cloned().collect())
    }

    pub async fn set_dtr_rts(
        &self,
        workspace_id: &str,
        dtr: Option<bool>,
        rts: Option<bool>,
    ) -> Result<()> {
        let cmd_tx = self
            .by_workspace
            .get(workspace_id)
            .map(|e| e.cmd_tx.clone())
            .ok_or_else(|| AiRoomError::Serial("No serial port connected in this workspace".into()))?;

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

#[allow(clippy::too_many_arguments)]
async fn run_serial_actor(
    workspace_id: String,
    port_name: String,
    mut stream: SerialStream,
    mut cmd_rx: mpsc::Receiver<SerialActorCmd>,
    logs: Arc<Mutex<VecDeque<SerialLogEntry>>>,
    event_tx: broadcast::Sender<RuntimeEvent>,
    by_workspace: Arc<DashMap<String, ActivePort>>,
    port_locks: Arc<DashMap<String, String>>,
) {
    let mut buf = [0u8; 1024];
    loop {
        tokio::select! {
            read_res = stream.read(&mut buf) => {
                match read_res {
                    Ok(0) => break,
                    Ok(n) => {
                        let text = format_rx_bytes(&buf[..n]);
                        let entry = SerialLogEntry {
                            timestamp: Utc::now().to_rfc3339(),
                            direction: "rx".to_string(),
                            data: text,
                        };
                        push_log(&logs, entry.clone());
                        let _ = event_tx.send(RuntimeEvent::SerialLog {
                            workspace_id: workspace_id.clone(),
                            port_name: port_name.clone(),
                            entry,
                        });
                    }
                    Err(e) => {
                        let entry = SerialLogEntry {
                            timestamp: Utc::now().to_rfc3339(),
                            direction: "sys".to_string(),
                            data: format!("Serial read error: {e}"),
                        };
                        push_log(&logs, entry.clone());
                        let _ = event_tx.send(RuntimeEvent::SerialLog {
                            workspace_id: workspace_id.clone(),
                            port_name: port_name.clone(),
                            entry,
                        });
                        break;
                    }
                }
            }
            maybe_cmd = cmd_rx.recv() => {
                match maybe_cmd {
                    Some(SerialActorCmd::Write { bytes, display, reply }) => {
                        let res = stream.write_all(&bytes).await.and_then(|_| Ok(bytes.len()));
                        match res {
                            Ok(n) => {
                                let entry = SerialLogEntry {
                                    timestamp: Utc::now().to_rfc3339(),
                                    direction: "tx".to_string(),
                                    data: display,
                                };
                                push_log(&logs, entry.clone());
                                let _ = event_tx.send(RuntimeEvent::SerialLog {
                                    workspace_id: workspace_id.clone(),
                                    port_name: port_name.clone(),
                                    entry,
                                });
                                let _ = reply.send(Ok(n));
                            }
                            Err(e) => {
                                let _ = reply.send(Err(AiRoomError::Serial(format!("Write failed: {e}"))));
                            }
                        }
                    }
                    Some(SerialActorCmd::SetControlLines { dtr, rts, reply }) => {
                        let mut err_msg = None;
                        if let Some(level) = dtr {
                            if let Err(e) = stream.write_data_terminal_ready(level) {
                                err_msg = Some(format!("Set DTR failed: {e}"));
                            }
                        }
                        if err_msg.is_none() {
                            if let Some(level) = rts {
                                if let Err(e) = stream.write_request_to_send(level) {
                                    err_msg = Some(format!("Set RTS failed: {e}"));
                                }
                            }
                        }
                        if let Some(msg) = err_msg {
                            let _ = reply.send(Err(AiRoomError::Serial(msg)));
                        } else {
                            let entry = SerialLogEntry {
                                timestamp: Utc::now().to_rfc3339(),
                                direction: "sys".to_string(),
                                data: format!("Control lines updated: DTR={dtr:?}, RTS={rts:?}"),
                            };
                            push_log(&logs, entry.clone());
                            let _ = event_tx.send(RuntimeEvent::SerialLog {
                                workspace_id: workspace_id.clone(),
                                port_name: port_name.clone(),
                                entry,
                            });
                            let _ = reply.send(Ok(()));
                        }
                    }
                    Some(SerialActorCmd::Close) | None => break,
                }
            }
        }
    }

    by_workspace.remove(&workspace_id);
    port_locks.remove(&port_name);
}

fn push_log(logs: &Arc<Mutex<VecDeque<SerialLogEntry>>>, entry: SerialLogEntry) {
    let mut guard = logs.lock().unwrap();
    if guard.len() >= MAX_LOG_ENTRIES {
        guard.pop_front();
    }
    guard.push_back(entry);
}

fn format_rx_bytes(bytes: &[u8]) -> String {
    let lossy = String::from_utf8_lossy(bytes);
    let printable_ratio = lossy
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\r' || *c == '\t')
        .count();
    if bytes.is_empty() || printable_ratio * 10 >= lossy.chars().count() * 7 {
        lossy.to_string()
    } else {
        let hex = bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        format!("[HEX] {hex}")
    }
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

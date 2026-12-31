use super::*;
use crate::models::Agent;

pub(super) fn definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "serial_list_ports",
                "description": "List serial/UART ports attached to the host machine.",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "serial_open",
                "description": "Open a host serial port for this workspace.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port_name": { "type": "string", "description": "Host serial port name" },
                        "baud_rate": { "type": "integer", "description": "Baud rate e.g. 115200" }
                    },
                    "required": ["port_name"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "serial_read_logs",
                "description": "Read recent serial RX/TX logs from the connected serial port.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "description": "Maximum number of recent log lines (default 40)" }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "serial_write",
                "description": "Write text or hex bytes to the connected serial port.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "data": { "type": "string", "description": "Data string or space-separated hex bytes" },
                        "hex_mode": { "type": "boolean", "description": "Set true to parse data as hex bytes" },
                        "append_newline": { "type": "boolean", "description": "Append CRLF when hex_mode is false (default true)" }
                    },
                    "required": ["data"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "serial_set_control_lines",
                "description": "Toggle serial DTR/RTS lines (e.g. to reset MCU or enter bootloader).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "dtr": { "type": "boolean" },
                        "rts": { "type": "boolean" }
                    }
                }
            }
        }),
    ]
}

pub(super) async fn execute(
    plugins: &PluginHost,
    workspace_id: &str,
    agent: &Agent,
    tool_name: &str,
    args: &Value,
) -> Result<String> {
    match tool_name {
        "serial_list_ports" => {
            let ports = plugins.list_ports()?;
            Ok(serde_json::to_string_pretty(&ports)?)
        }
        "serial_open" => {
            let port_name = args
                .get("port_name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AiRoomError::InvalidInput("Missing 'port_name'".into()))?;
            let baud_rate = args
                .get("baud_rate")
                .and_then(|v| v.as_u64())
                .unwrap_or(115200) as u32;
            let status = plugins
                .open_port(workspace_id, port_name, baud_rate, Some(agent.id.clone()))
                .await?;
            Ok(serde_json::to_string_pretty(&status)?)
        }
        "serial_read_logs" => {
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(40) as usize;
            let logs = plugins.read_recent_logs(workspace_id, limit).map_err(|err| {
                match err {
                    AiRoomError::Serial(detail) => AiRoomError::Serial(format!(
                        "{detail}. Reading logs does not request approval. Opening a connection requires serial_open. Verify the target, baud rate and permissions first."
                    )),
                    other => other,
                }
            })?;
            Ok(serde_json::to_string_pretty(&logs)?)
        }
        "serial_write" => {
            let data = args
                .get("data")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AiRoomError::InvalidInput("Missing 'data'".into()))?;
            let hex_mode = args
                .get("hex_mode")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let append_newline = args
                .get("append_newline")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let n = plugins
                .write_serial(workspace_id, data, hex_mode, append_newline)
                .await?;
            Ok(format!("Sent {n} bytes to serial port"))
        }
        "serial_set_control_lines" => {
            let dtr = args.get("dtr").and_then(|v| v.as_bool());
            let rts = args.get("rts").and_then(|v| v.as_bool());
            plugins.set_dtr_rts(workspace_id, dtr, rts).await?;
            Ok("Updated serial control lines".to_string())
        }
        _ => Err(invalid("Unknown serial tool")),
    }
}

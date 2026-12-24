pub mod fs;
pub mod shell;

use crate::error::{AiRoomError, Result};
use crate::models::Agent;
use serde_json::{json, Value};
use crate::plugins::PluginHost;
use std::path::Path;

pub fn tool_definitions_for_agent(agent: &Agent, plugins: &PluginHost) -> Vec<Value> {
    let mut tools = Vec::new();

    if agent.can_use_fs {
        tools.extend(plugins.hardware_tool());
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "list_dir",
                "description": "List files and directories inside the current project workspace.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative path inside workspace (empty for root)" }
                    }
                }
            }
        }));
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Read a file inside the current project workspace.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative file path inside workspace" }
                    },
                    "required": ["path"]
                }
            }
        }));
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "write_file",
                "description": "Create or overwrite a file inside the current project workspace.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative file path inside workspace" },
                        "content": { "type": "string", "description": "Full file contents" }
                    },
                    "required": ["path", "content"]
                }
            }
        }));
    }

    if agent.can_use_shell {
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "run_command",
                "description": "Run a shell command inside the current project workspace.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": { "type": "string", "description": "Shell command to execute" }
                    },
                    "required": ["command"]
                }
            }
        }));
    }

    if agent.can_use_serial && plugins.enabled("serial") {
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "serial_list_ports",
                "description": "List serial/UART ports attached to the host machine.",
                "parameters": { "type": "object", "properties": {} }
            }
        }));
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "serial_open",
                "description": "Open a host serial port for this workspace.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port_name": { "type": "string", "description": "Port path e.g. /dev/ttyUSB0 or COM3" },
                        "baud_rate": { "type": "integer", "description": "Baud rate e.g. 115200" }
                    },
                    "required": ["port_name"]
                }
            }
        }));
        tools.push(json!({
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
        }));
        tools.push(json!({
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
        }));
        tools.push(json!({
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
        }));
    }

    tools
}

pub fn requires_approval(agent: &Agent, tool_name: &str) -> bool {
    if !agent.require_approval_for_write {
        return false;
    }
    matches!(
        tool_name,
        "write_file" | "run_command" | "serial_open" | "serial_write" | "serial_set_control_lines"
    )
}

pub fn describe_tool_call(tool_name: &str, args: &Value) -> String {
    match tool_name {
        "write_file" => format!(
            "写入文件: {}",
            args.get("path").and_then(|v| v.as_str()).unwrap_or("")
        ),
        "run_command" => format!(
            "执行命令: {}",
            args.get("command").and_then(|v| v.as_str()).unwrap_or("")
        ),
        "serial_write" => format!(
            "串口发送数据: {}",
            args.get("data").and_then(|v| v.as_str()).unwrap_or("")
        ),
        "serial_set_control_lines" => format!(
            "设置串口控制线: DTR={:?}, RTS={:?}",
            args.get("dtr").and_then(|v| v.as_bool()),
            args.get("rts").and_then(|v| v.as_bool())
        ),
        other => format!("调用工具 {other}: {args}"),
    }
}

pub async fn execute_tool(
    workspace_id: &str,
    workspace_root: &Path,
    agent: &Agent,
    plugins: &PluginHost,
    tool_name: &str,
    args: &Value,
) -> Result<String> {
    match tool_name {
        "hardware_query" => {
            if !agent.can_use_fs {
                return Err(AiRoomError::Permission("Agent lacks filesystem permission".into()));
            }
            plugins.agent_query(workspace_root,args).await
        }
        "list_dir" => {
            if !agent.can_use_fs {
                return Err(AiRoomError::Permission("Agent lacks filesystem permission".into()));
            }
            let rel = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            fs::list_dir(workspace_root, rel)
        }
        "read_file" => {
            if !agent.can_use_fs {
                return Err(AiRoomError::Permission("Agent lacks filesystem permission".into()));
            }
            let rel = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AiRoomError::InvalidInput("Missing 'path'".into()))?;
            fs::read_file(workspace_root, rel, 32 * 1024)
        }
        "write_file" => {
            if !agent.can_use_fs {
                return Err(AiRoomError::Permission("Agent lacks filesystem permission".into()));
            }
            let rel = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AiRoomError::InvalidInput("Missing 'path'".into()))?;
            let content = args
                .get("content")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AiRoomError::InvalidInput("Missing 'content'".into()))?;
            fs::write_file(workspace_root, rel, content)
        }
        "run_command" => {
            if !agent.can_use_shell {
                return Err(AiRoomError::Permission("Agent lacks shell permission".into()));
            }
            let command = args
                .get("command")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AiRoomError::InvalidInput("Missing 'command'".into()))?;
            shell::run_command(workspace_root, command, 30).await
        }
        "serial_list_ports" => {
            if !agent.can_use_serial {
                return Err(AiRoomError::Permission("Agent lacks serial permission".into()));
            }
            let ports = plugins.list_ports()?;
            Ok(serde_json::to_string_pretty(&ports)?)
        }
        "serial_open" => {
            if !agent.can_use_serial {
                return Err(AiRoomError::Permission("Agent lacks serial permission".into()));
            }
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
            if !agent.can_use_serial {
                return Err(AiRoomError::Permission("Agent lacks serial permission".into()));
            }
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
            if !agent.can_use_serial {
                return Err(AiRoomError::Permission("Agent lacks serial permission".into()));
            }
            let data = args
                .get("data")
                .and_then(|v| v.as_str())
                .ok_or_else(|| AiRoomError::InvalidInput("Missing 'data'".into()))?;
            let hex_mode = args.get("hex_mode").and_then(|v| v.as_bool()).unwrap_or(false);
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
            if !agent.can_use_serial {
                return Err(AiRoomError::Permission("Agent lacks serial permission".into()));
            }
            let dtr = args.get("dtr").and_then(|v| v.as_bool());
            let rts = args.get("rts").and_then(|v| v.as_bool());
            plugins.set_dtr_rts(workspace_id, dtr, rts).await?;
            Ok("Updated serial control lines".to_string())
        }
        _ => Err(AiRoomError::InvalidInput(format!("Unknown tool: {tool_name}"))),
    }
}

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
        tools.extend(plugins.query_plugins().iter().filter_map(|id| plugins.query_tool(id)));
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

    tools.extend(plugins.agent_tools(agent));

    tools
}

pub fn requires_approval(agent: &Agent, tool_name: &str) -> bool {
    if tool_name.starts_with("plugin_") { return true; }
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
        name if name.ends_with("_query") && !name.starts_with("plugin_") => {
            if !agent.can_use_fs {
                return Err(AiRoomError::Permission("Agent lacks filesystem permission".into()));
            }
            plugins.agent_query(name.trim_end_matches("_query"), workspace_root, args).await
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
        name if name.starts_with("serial_") || name.starts_with("plugin_") => {
            plugins.execute_agent_tool(workspace_id,workspace_root,agent,name,args).await
        }
        _ => Err(AiRoomError::InvalidInput(format!("Unknown tool: {tool_name}"))),
    }
}

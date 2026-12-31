#[cfg(unix)]
use super::{AiRoomError, CliEvent};
use super::{CliTurnContext, Result, ToolCallRecord};
#[cfg(unix)]
use serde_json::{json, Value};

pub(super) struct Relay {
    #[cfg(unix)]
    _dir: tempfile::TempDir,
    #[cfg(unix)]
    listener: tokio::net::UnixListener,
    #[cfg(unix)]
    tool: Value,
}

#[cfg(unix)]
impl Relay {
    pub(super) fn configure(
        ctx: &CliTurnContext<'_>,
        args: &mut Vec<String>,
    ) -> Result<Option<Self>> {
        use std::os::unix::fs::PermissionsExt;
        let Some(scope) = ctx.bmad.as_ref().and_then(|t| t.extension.as_ref()) else {
            return Ok(None);
        };
        let mut config = json!({"mcpServers":{}});
        let mut relay = None;
        if let Some(tool) = scope
            .task
            .extension_tool()
            .filter(|_| scope.agent.can_use_fs)
        {
            let profile = ctx.plugins.active_profile(scope.task)?;
            if profile.scoped_mcp {
                let bin = ctx
                    .plugins
                    .mcp_helper(&scope.task.binding()?.0.plugin)
                    .ok_or_else(|| AiRoomError::InvalidInput("MCP helper unavailable".into()))?;
                let dir = tempfile::tempdir()?;
                std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
                let socket = dir.path().join("task");
                let listener = tokio::net::UnixListener::bind(&socket)?;
                config["mcpServers"]["airoom"] =
                    json!({"type":"stdio","command":bin,"args":["--bmad",socket]});
                args.extend([
                    "--allowedTools".into(),
                    format!("mcp__airoom__{}", tool["function"]["name"].as_str().unwrap()),
                ]);
                relay = Some(Self {
                    _dir: dir,
                    listener,
                    tool,
                });
            }
        }
        args.extend([
            "--tools".into(),
            String::new(),
            "--strict-mcp-config".into(),
            "--mcp-config".into(),
            config.to_string(),
        ]);
        Ok(relay)
    }

    pub(super) async fn serve(
        relay: Option<&Self>,
        ctx: &CliTurnContext<'_>,
        records: &mut Vec<ToolCallRecord>,
    ) -> Result<()> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let Some(relay) = relay else {
            return std::future::pending().await;
        };
        let scope = ctx
            .bmad
            .as_ref()
            .and_then(|t| t.extension.as_ref())
            .unwrap();
        let definition = &relay.tool["function"];
        loop {
            let (stream, _) = relay.listener.accept().await?;
            let (read, mut write) = stream.into_split();
            let mut reader = BufReader::new(read);
            loop {
                let mut line = String::new();
                (&mut reader).take(131073).read_line(&mut line).await?;
                if !line.ends_with('\n') {
                    break;
                }
                let request: Value = serde_json::from_str(&line)?;
                let mut response = json!({"jsonrpc":"2.0","id":request["id"]});
                let params = &request["params"];
                let result = match request["method"].as_str() {
                    Some("initialize") => Some(
                        json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},
                        "serverInfo":{"name":"airoom","version":env!("CARGO_PKG_VERSION")}}),
                    ),
                    Some("ping") => Some(json!({})),
                    Some("tools/list") => Some(json!({"tools":[{"name":definition["name"],
                        "description":definition["description"],"inputSchema":definition["parameters"]}]})),
                    Some("tools/call") if params["name"] == definition["name"] => {
                        let arguments = &params["arguments"];
                        let result = scope.query(arguments).await;
                        let failed = result.is_err();
                        let text = result.unwrap_or_else(|e| e.to_string());
                        let record = ToolCallRecord {
                            id: uuid::Uuid::new_v4().to_string(),
                            name: definition["name"].as_str().unwrap().into(),
                            arguments: arguments.clone(),
                            result: Some(text.clone()),
                            status: if failed { "error" } else { "completed" }.into(),
                        };
                        let _ = ctx.event_tx.send(CliEvent::Tool(record.clone())).await;
                        records.push(record);
                        Some(json!({"isError":failed,"content":[{"type":"text","text":text}]}))
                    }
                    _ => None,
                };
                if let Some(result) = result {
                    response["result"] = result;
                } else {
                    response["error"] =
                        json!({"code":-32601,"message":"Unsupported task method or tool"});
                }
                write.write_all(format!("{response}\n").as_bytes()).await?;
            }
        }
    }
}

#[cfg(not(unix))]
impl Relay {
    pub(super) fn configure(
        ctx: &CliTurnContext<'_>,
        args: &mut Vec<String>,
    ) -> Result<Option<Self>> {
        if ctx
            .bmad
            .as_ref()
            .is_some_and(|turn| turn.extension.is_some())
        {
            args.extend([
                "--tools".into(),
                String::new(),
                "--strict-mcp-config".into(),
                "--mcp-config".into(),
                r#"{"mcpServers":{}}"#.into(),
            ]);
        }
        Ok(None)
    }
    pub(super) async fn serve(
        _: Option<&Self>,
        _: &CliTurnContext<'_>,
        _: &mut Vec<ToolCallRecord>,
    ) -> Result<()> {
        std::future::pending().await
    }
}

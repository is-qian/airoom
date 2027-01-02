use super::{
    ask_user_interaction, build_cli_prompt, collect_prompt_images, default_cli_usage,
    effective_cli_tokens, effective_model, send_trace_step, spawn_ndjson_cli,
    update_reported_usage, write_ndjson, CliEvent, CliTurnContext, CliTurnOutcome, CliTurnResult,
};
use super::spawn_memory_relay;
use crate::error::{AiRoomError, Result};
use crate::memory::service::McpRelay;
use crate::models::{PromptOption, TokenUsage, ToolCallRecord};
use serde_json::{json, Value};

pub(crate) async fn run_turn(ctx: CliTurnContext<'_>) -> Result<CliTurnOutcome> {
    let raw_bin = if ctx.provider.base_url.trim().is_empty() {
        "agy"
    } else {
        ctx.provider.base_url.trim()
    };

    let custom_tokens = effective_cli_tokens(ctx.provider, ctx.extra_cli_args);
    let model = effective_model(ctx.provider, ctx.model);

    let mut spawn_args = vec![
        "acp".to_string(),
        "--stdio".to_string(),
        "--add-dir".to_string(),
        ctx.workspace_root.to_string_lossy().to_string(),
    ];
    for tok in &custom_tokens {
        if matches!(
            tok.as_str(),
            "--dangerously-skip-permissions" | "--sandbox" | "--agent"
        ) || tok.starts_with("--agent=")
        {
            spawn_args.push(tok.clone());
        }
    }

    let cli_command = format!("{raw_bin} {}", spawn_args.join(" "));
    let mut proc = spawn_ndjson_cli(raw_bin, &spawn_args, ctx.workspace_root, false).await?;

    // 1. initialize
    write_ndjson(
        &mut proc.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false
                },
                "clientInfo": {
                    "name": "airoom",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
    )
    .await?;

    let init_res = wait_for_id(&mut proc.stdout_lines, 1, &ctx.cancel).await?;

    // 2. session/load or session/new (memory tools are offered as an MCP server on chat turns)
    let memory_relay = if ctx.memory.is_some() && ctx.bmad.is_none() {
        McpRelay::bind().ok().flatten()
    } else {
        None
    };
    let mcp_servers: Vec<Value> = memory_relay.iter().map(McpRelay::acp_server).collect();
    let _memory_task = spawn_memory_relay(memory_relay, ctx.memory.as_ref());
    let sess_res = if let Some(resume_sid) = ctx.resume_session_id {
        let can_load = init_res
            .pointer("/agentCapabilities/loadSession")
            .or_else(|| init_res.pointer("/agentCapabilities/load_session"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if !can_load {
            let _ = proc.child.kill().await;
            let _ = proc.stderr_task.await;
            return Ok(CliTurnOutcome::ResumeFailed(
                "Agy ACP server does not support session/load".into(),
            ));
        }
        write_ndjson(
            &mut proc.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "session/load",
                "params": {
                    "sessionId": resume_sid,
                    "cwd": ctx.workspace_root.to_string_lossy(),
                    "mcpServers": mcp_servers
                }
            }),
        )
        .await?;
        // wait_for_id_raw discards replayed historical session/update chunks until id=2 completes.
        let val = wait_for_id_raw(&mut proc.stdout_lines, 2, &ctx.cancel).await?;
        if let Some(err) = val.get("error") {
            let _ = proc.child.kill().await;
            let _ = proc.stderr_task.await;
            return Ok(CliTurnOutcome::ResumeFailed(err.to_string()));
        }
        val.get("result").cloned().unwrap_or(Value::Null)
    } else {
        write_ndjson(
            &mut proc.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "session/new",
                "params": {
                    "cwd": ctx.workspace_root.to_string_lossy(),
                    "mcpServers": mcp_servers
                }
            }),
        )
        .await?;
        wait_for_id(&mut proc.stdout_lines, 2, &ctx.cancel).await?
    };

    let session_id = sess_res
        .get("sessionId")
        .and_then(Value::as_str)
        .or(ctx.resume_session_id)
        .ok_or_else(|| AiRoomError::Other(format!("Agy ACP missing sessionId: {sess_res}")))?
        .to_string();

    // Agy exposes base model IDs via configOptions and legacy IDs via session/set_model.
    let mut next_id = 3i64;
    let mut config = sess_res;
    if !model.is_empty() {
        let model_req_id = next_id;
        next_id += 1;
        let model_option = config_option(&config, "model").filter(|option| {
            !ctx.reasoning_effort.is_empty()
                && option["options"]
                    .as_array()
                    .is_some_and(|options| options.iter().any(|item| item["value"] == model))
        });
        let (method, params) = if let Some(option) = model_option {
            (
                "session/set_config_option",
                json!({"sessionId": session_id, "configId": option["id"], "value": model}),
            )
        } else {
            (
                "session/set_model",
                json!({"sessionId": session_id, "modelId": model}),
            )
        };
        write_ndjson(
            &mut proc.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": model_req_id,
                "method": method,
                "params": params
            }),
        )
        .await?;
        if ctx.reasoning_effort.is_empty() {
            wait_for_id_raw(&mut proc.stdout_lines, model_req_id, &ctx.cancel).await?;
        } else {
            let result = wait_for_id(&mut proc.stdout_lines, model_req_id, &ctx.cancel).await?;
            if result.get("configOptions").is_some() {
                config = result;
            }
        }
    }

    if !ctx.reasoning_effort.is_empty() {
        let effort = ctx.reasoning_effort;
        let option_id = config_option(&config, "thought_level")
            .and_then(|option| option["id"].as_str())
            .ok_or_else(|| {
                AiRoomError::InvalidInput(
                    "Agy does not offer reasoning effort for this model. Use default.".into(),
                )
            })?;
        write_ndjson(
            &mut proc.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": next_id,
                "method": "session/set_config_option",
                "params": {"sessionId": session_id, "configId": option_id, "value": effort}
            }),
        )
        .await?;
        let result = wait_for_id(&mut proc.stdout_lines, next_id, &ctx.cancel).await?;
        if !config_option(&result, "thought_level").is_some_and(|o| o["currentValue"] == effort) {
            return Err(AiRoomError::InvalidInput(format!(
                "Agy did not apply reasoning effort '{effort}'. Choose another level or default."
            )));
        }
        next_id += 1;
    }

    // 4. session/prompt
    let prompt_req_id = next_id;
    let prompt_text = build_cli_prompt(ctx.messages);
    let mut prompt_blocks = vec![json!({ "type": "text", "text": prompt_text })];
    for img in collect_prompt_images(ctx.messages) {
        prompt_blocks.push(json!({
            "type": "image",
            "mimeType": img.mime_type,
            "data": img.data_base64
        }));
    }
    write_ndjson(
        &mut proc.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": prompt_req_id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": prompt_blocks
            }
        }),
    )
    .await?;

    let mut full_content = String::new();
    let mut reasoning_buf = String::new();
    let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
    let mut reported_usage: Option<TokenUsage> = None;
    let mut last_used_context: Option<u64> = None;
    let mut reported_window: Option<u64> = None;

    loop {
        let next_line = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                let _ = write_ndjson(&mut proc.stdin, &json!({
                    "jsonrpc": "2.0",
                    "method": "session/cancel",
                    "params": { "sessionId": session_id }
                })).await;
                let _ = proc.child.kill().await;
                return Err(AiRoomError::Other("Agy ACP canceled".into()));
            }
            line = proc.stdout_lines.next_line() => line?,
        };

        let Some(raw) = next_line else {
            let _ = proc.child.kill().await;
            let stderr = proc.stderr_task.await.unwrap_or_default();
            return Err(AiRoomError::Other(format!(
                "Agy ACP closed before completing the turn: {}",
                stderr.trim()
            )));
        };
        let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };

        // Completion response to session/prompt
        if msg.get("id").and_then(Value::as_i64) == Some(prompt_req_id)
            && msg.get("method").is_none()
        {
            if let Some(err) = msg.get("error") {
                let _ = proc.child.kill().await;
                return Err(AiRoomError::Other(format!("Agy ACP prompt error: {err}")));
            }
            if let Some(u) = msg.pointer("/result/usage").filter(|v| v.is_object()) {
                if let Some(usage) = agy_usage(
                    u,
                    &ctx.provider.kind,
                    &model,
                    last_used_context,
                    reported_window,
                ) {
                    update_reported_usage(&ctx, &mut reported_usage, usage).await;
                }
            }
            break;
        }

        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            continue;
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        // Agent -> Client Request (has "id")
        if let Some(req_id) = msg.get("id").cloned() {
            if method == "session/request_permission" {
                let trace_key = format!("agy:approval:{req_id}");
                send_trace_step(
                    &ctx,
                    trace_key.clone(),
                    "approval",
                    "Agy ACP permission",
                    "Waiting for user approval",
                    "running",
                )
                .await;
                let result = handle_acp_permission(&ctx, &params).await;
                send_trace_step(
                    &ctx,
                    trace_key,
                    "approval",
                    "Agy ACP permission",
                    &result.to_string(),
                    if result.pointer("/outcome/outcome").and_then(Value::as_str)
                        == Some("cancelled")
                    {
                        "rejected"
                    } else {
                        "completed"
                    },
                )
                .await;
                write_ndjson(
                    &mut proc.stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": result
                    }),
                )
                .await?;
            } else {
                write_ndjson(
                    &mut proc.stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": { "code": -32601, "message": format!("Unsupported client method: {method}") }
                    }),
                )
                .await?;
            }
            continue;
        }

        // Agent -> Client Notification: session/update
        if method == "session/update" {
            let update = params.get("update").unwrap_or(&params);
            let update_kind = update
                .get("sessionUpdate")
                .or_else(|| update.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("");

            match update_kind {
                "agent_message_chunk" => {
                    if let Some(txt) = extract_acp_text(update) {
                        if !txt.is_empty() {
                            full_content.push_str(&txt);
                            let _ = ctx.event_tx.send(CliEvent::Text(txt)).await;
                        }
                    }
                }
                "agent_thought_chunk" | "thought" => {
                    if let Some(txt) = extract_acp_text(update) {
                        if !txt.is_empty() {
                            reasoning_buf.push_str(&txt);
                            let _ = ctx.event_tx.send(CliEvent::ReasoningDelta(txt)).await;
                        }
                    }
                }
                "tool_call" | "tool_call_update" => {
                    let id = update
                        .get("toolCallId")
                        .and_then(Value::as_str)
                        .unwrap_or("acp_tc")
                        .to_string();
                    let rec = if let Some(existing) = tool_calls.iter_mut().find(|t| t.id == id) {
                        existing
                    } else {
                        tool_calls.push(ToolCallRecord {
                            id,
                            name: update
                                .get("kind")
                                .and_then(Value::as_str)
                                .unwrap_or("agy_tool")
                                .into(),
                            arguments: Value::Null,
                            result: None,
                            status: "running".into(),
                        });
                        tool_calls.last_mut().unwrap()
                    };
                    if let Some(title) = update.get("title").and_then(Value::as_str) {
                        rec.name = title.into();
                    }
                    if let Some(input) = update.get("rawInput").filter(|v| !v.is_null()) {
                        rec.arguments = input.clone();
                    }
                    if let Some(output) = update.get("rawOutput").filter(|v| !v.is_null()) {
                        rec.result = Some(output.to_string().chars().take(1200).collect());
                    }
                    if let Some(status) = update.get("status").and_then(Value::as_str) {
                        rec.status = match status {
                            "pending" | "in_progress" => "running",
                            "failed" => "error",
                            "cancelled" => "canceled",
                            other => other,
                        }
                        .into();
                    }
                    let _ = ctx.event_tx.send(CliEvent::Tool(rec.clone())).await;
                }
                "usage_update" => {
                    if let Some(used) = update.get("used").and_then(Value::as_u64).filter(|&u| u > 0) {
                        last_used_context = Some(used);
                    }
                    if let Some(size) = update.get("size").and_then(Value::as_u64).filter(|&s| s > 0) {
                        reported_window = Some(size);
                    }
                    if let Some(u) = update
                        .pointer("/_meta/antigravity/turnUsage")
                        .or_else(|| update.get("usage"))
                        .filter(|v| v.is_object())
                    {
                        if let Some(usage) = agy_usage(
                            u,
                            &ctx.provider.kind,
                            &model,
                            last_used_context,
                            reported_window,
                        ) {
                            update_reported_usage(&ctx, &mut reported_usage, usage).await;
                        }
                    } else if let Some(used) = last_used_context {
                        if let Some(mut existing) = reported_usage.clone() {
                            existing.last_context_tokens = Some(used);
                            if let Some(w) = reported_window {
                                existing.context_window = w;
                            }
                            update_reported_usage(&ctx, &mut reported_usage, existing).await;
                        }
                    }
                }
                _ => {
                    if let Some(u) = update.get("usage").filter(|v| v.is_object()) {
                        if let Some(usage) = agy_usage(
                            u,
                            &ctx.provider.kind,
                            &model,
                            last_used_context,
                            reported_window,
                        ) {
                            update_reported_usage(&ctx, &mut reported_usage, usage).await;
                        }
                    }
                }
            }
        }
    }

    let _ = proc.child.kill().await;
    let stderr_text = proc.stderr_task.await.unwrap_or_default();
    if full_content.trim().is_empty() && !stderr_text.trim().is_empty() {
        return Err(AiRoomError::Other(format!(
            "Agy ACP 未返回内容: {}",
            stderr_text.trim()
        )));
    }

    Ok(CliTurnOutcome::Completed(CliTurnResult {
        content: full_content,
        tool_calls,
        cli_command,
        reasoning: reasoning_buf,
        usage: reported_usage,
        stderr_log: stderr_text,
        session_id: Some(session_id),
        compacted: false,
    }))
}

fn agy_usage(
    u: &Value,
    kind: &crate::models::ProviderKind,
    model: &str,
    last_used_context: Option<u64>,
    reported_window: Option<u64>,
) -> Option<TokenUsage> {
    let get = |a: &str, b: &str| {
        u.get(a)
            .or_else(|| u.get(b))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let raw_in = get("inputTokens", "input_tokens");
    let cached_read = get("cachedReadTokens", "cached_read_tokens");
    let cached_write = get("cachedWriteTokens", "cached_write_tokens");
    let input_t = raw_in + cached_read + cached_write;
    let output_t = get("outputTokens", "output_tokens");
    if input_t == 0 && output_t == 0 {
        return None;
    }
    let mut usage = default_cli_usage(kind, model, input_t, output_t, cached_read, reported_window);
    usage.last_context_tokens = last_used_context;
    Some(usage)
}

async fn handle_acp_permission(ctx: &CliTurnContext<'_>, params: &Value) -> Value {
    // airoom's own read-only history/memory MCP tools need no human approval.
    let raw = params.pointer("/toolCall/rawInput");
    let memory_tool = ctx.memory.is_some()
        && raw.and_then(|r| r.get("ServerName")).and_then(Value::as_str)
            == Some(crate::memory::service::MCP_SERVER_NAME)
        && raw
            .and_then(|r| r.get("ToolName"))
            .and_then(Value::as_str)
            .is_some_and(crate::memory::MemoryService::is_tool);
    if memory_tool {
        if let Some(id) = params["options"].as_array().and_then(|opts| {
            opts.iter()
                .find(|o| o["kind"].as_str().is_some_and(|k| k.starts_with("allow_once")))
                .or_else(|| opts.iter().find(|o| o["kind"].as_str().is_some_and(|k| k.starts_with("allow"))))
                .and_then(|o| o["optionId"].as_str())
        }) {
            return json!({"outcome": {"outcome": "selected", "optionId": id}});
        }
    }
    let title = params
        .pointer("/toolCall/title")
        .and_then(Value::as_str)
        .or_else(|| params.get("message").and_then(Value::as_str))
        .unwrap_or("Agy 请求工具执行权限");

    let options: Vec<PromptOption> = params
        .get("options")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|o| PromptOption {
                    id: o
                        .get("optionId")
                        .and_then(Value::as_str)
                        .unwrap_or("allow_once")
                        .to_string(),
                    label: o
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("允许")
                        .to_string(),
                    description: o
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .collect()
        })
        .unwrap_or_default();

    let kind = if options.len() > 2 {
        "choice"
    } else {
        "approval"
    };
    let decision = ask_user_interaction(
        &ctx.event_tx,
        kind,
        "acp_permission",
        params.clone(),
        title.to_string(),
        options.clone(),
        &ctx.cancel,
    )
    .await;

    if let Some(selected_id) = decision.selected_option {
        return json!({
            "outcome": {
                "outcome": "selected",
                "optionId": selected_id
            }
        });
    }

    if decision.approved {
        let allow_opt = options
            .iter()
            .find(|o| o.id.contains("allow") || o.description.contains("allow"))
            .or_else(|| options.first())
            .map(|o| o.id.clone())
            .unwrap_or_else(|| "allow_once".to_string());
        json!({
            "outcome": {
                "outcome": "selected",
                "optionId": allow_opt
            }
        })
    } else {
        json!({
            "outcome": {
                "outcome": "cancelled"
            }
        })
    }
}

fn extract_acp_text(update: &Value) -> Option<String> {
    if let Some(txt) = update.pointer("/content/text").and_then(Value::as_str) {
        return Some(txt.to_string());
    }
    if let Some(arr) = update.get("content").and_then(Value::as_array) {
        let combined = arr
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        if !combined.is_empty() {
            return Some(combined);
        }
    }
    None
}

async fn wait_for_id(
    lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    expected_id: i64,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Value> {
    let val = wait_for_id_raw(lines, expected_id, cancel).await?;
    if let Some(err) = val.get("error") {
        return Err(AiRoomError::Other(format!("Agy ACP RPC error: {err}")));
    }
    Ok(val.get("result").cloned().unwrap_or(Value::Null))
}

fn config_option<'a>(config: &'a Value, category: &str) -> Option<&'a Value> {
    config["configOptions"]
        .as_array()?
        .iter()
        .find(|option| option["category"] == category || option["id"] == category)
}

async fn wait_for_id_raw(
    lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    expected_id: i64,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Value> {
    loop {
        let line = tokio::select! {
            _ = cancel.cancelled() => return Err(AiRoomError::Other("Agy ACP canceled".into())),
            res = lines.next_line() => res?,
        };
        let Some(raw) = line else {
            return Err(AiRoomError::Other("Agy ACP closed unexpectedly".into()));
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if val.get("id").and_then(Value::as_i64) == Some(expected_id) && val.get("method").is_none()
        {
            return Ok(val);
        }
    }
}

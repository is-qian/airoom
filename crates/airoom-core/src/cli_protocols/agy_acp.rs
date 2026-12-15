use super::{
    ask_user_interaction, build_cli_prompt, collect_prompt_images, default_cli_usage,
    effective_cli_tokens, effective_model, send_trace_step, spawn_ndjson_cli,
    update_reported_usage, write_ndjson, CliEvent, CliTurnContext, CliTurnResult,
};
use crate::error::{AiRoomError, Result};
use crate::models::{PromptOption, TokenUsage, ToolCallRecord};
use serde_json::{json, Value};

pub(crate) async fn run_turn(ctx: CliTurnContext<'_>) -> Result<CliTurnResult> {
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

    let _init_res = wait_for_id(&mut proc.stdout_lines, 1, &ctx.cancel).await?;

    // 2. session/new
    write_ndjson(
        &mut proc.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": {
                "cwd": ctx.workspace_root.to_string_lossy(),
                "mcpServers": []
            }
        }),
    )
    .await?;

    let sess_res = wait_for_id(&mut proc.stdout_lines, 2, &ctx.cancel).await?;
    let session_id = sess_res
        .get("sessionId")
        .and_then(Value::as_str)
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
                let input_t = u
                    .get("inputTokens")
                    .or_else(|| u.get("input_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let output_t = u
                    .get("outputTokens")
                    .or_else(|| u.get("output_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                if input_t > 0 || output_t > 0 {
                    update_reported_usage(
                        &ctx,
                        &mut reported_usage,
                        default_cli_usage(&ctx.provider.kind, &model, input_t, output_t, 0, None),
                    )
                    .await;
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
                _ => {
                    if let Some(u) = update.get("usage").filter(|v| v.is_object()) {
                        let input_t = u
                            .get("inputTokens")
                            .or_else(|| u.get("input_tokens"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let output_t = u
                            .get("outputTokens")
                            .or_else(|| u.get("output_tokens"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        if input_t > 0 || output_t > 0 {
                            update_reported_usage(
                                &ctx,
                                &mut reported_usage,
                                default_cli_usage(
                                    &ctx.provider.kind,
                                    &model,
                                    input_t,
                                    output_t,
                                    0,
                                    None,
                                ),
                            )
                            .await;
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

    Ok(CliTurnResult {
        content: full_content,
        tool_calls,
        cli_command,
        reasoning: reasoning_buf,
        usage: reported_usage,
        stderr_log: stderr_text,
    })
}

async fn handle_acp_permission(ctx: &CliTurnContext<'_>, params: &Value) -> Value {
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

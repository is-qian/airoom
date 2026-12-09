use super::{
    ask_user_interaction, build_cli_prompt, collect_prompt_images, effective_cli_tokens,
    effective_model, spawn_ndjson_cli, write_ndjson, CliTurnContext, CliTurnResult,
};
use crate::error::{AiRoomError, Result};
use crate::models::{PromptOption, ToolCallRecord};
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

    let mut proc = spawn_ndjson_cli(raw_bin, &spawn_args, ctx.workspace_root, false)?;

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
                    "version": "0.1.0"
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

    // 3. optional session/set_model
    let mut next_id = 3i64;
    if !model.is_empty() {
        let model_req_id = next_id;
        next_id += 1;
        write_ndjson(
            &mut proc.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": model_req_id,
                "method": "session/set_model",
                "params": {
                    "sessionId": session_id,
                    "modelId": model
                }
            }),
        )
        .await?;
        let _ = wait_for_id_allow_err(&mut proc.stdout_lines, model_req_id, &ctx.cancel).await?;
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
    let mut tool_calls: Vec<ToolCallRecord> = Vec::new();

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
            break;
        };
        let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };

        // Completion response to session/prompt
        if msg.get("id").and_then(Value::as_i64) == Some(prompt_req_id) && msg.get("method").is_none()
        {
            if let Some(err) = msg.get("error") {
                let _ = proc.child.kill().await;
                return Err(AiRoomError::Other(format!("Agy ACP prompt error: {err}")));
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
                let result = handle_acp_permission(&ctx, &params).await;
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
                            let _ = ctx.delta_tx.send(txt);
                        }
                    }
                }
                "tool_call" | "tool_call_update" => {
                    let id = update
                        .get("toolCallId")
                        .and_then(Value::as_str)
                        .unwrap_or("acp_tc")
                        .to_string();
                    let name = update
                        .get("title")
                        .or_else(|| update.get("kind"))
                        .and_then(Value::as_str)
                        .unwrap_or("agy_tool")
                        .to_string();
                    let status = update
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("running")
                        .to_string();
                    let rec = ToolCallRecord {
                        id: id.clone(),
                        name,
                        arguments: update.get("rawInput").cloned().unwrap_or(Value::Null),
                        result: update
                            .get("rawOutput")
                            .map(|v| v.to_string().chars().take(1200).collect()),
                        status,
                    };
                    let _ = ctx.tool_tx.send(rec.clone());
                    if let Some(existing) = tool_calls.iter_mut().find(|t| t.id == id) {
                        *existing = rec;
                    } else {
                        tool_calls.push(rec);
                    }
                }
                _ => {}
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

    let kind = if options.len() > 2 { "choice" } else { "approval" };
    let decision = ask_user_interaction(
        &ctx.interaction_tx,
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

async fn wait_for_id_allow_err(
    lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    expected_id: i64,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Value> {
    wait_for_id_raw(lines, expected_id, cancel).await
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

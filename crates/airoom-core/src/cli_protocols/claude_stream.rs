use super::scoped_mcp::Relay;
use super::{
    ask_user_interaction, build_cli_prompt, collect_prompt_images, default_cli_usage,
    effective_cli_tokens, effective_model, send_trace_step, spawn_ndjson_cli,
    update_reported_usage, write_ndjson, CliEvent, CliTurnContext, CliTurnResult,
};
use crate::error::{AiRoomError, Result};
use crate::models::{PromptOption, TokenUsage, ToolCallRecord};
use serde_json::{json, Value};

pub fn build_claude_stream_args(
    provider: &crate::models::ProviderConfig,
    model: &str,
    extra_cli_args: &str,
) -> Vec<String> {
    build_claude_stream_args_with_effort(provider, model, extra_cli_args, "")
}

pub fn build_claude_stream_args_with_effort(
    provider: &crate::models::ProviderConfig,
    model: &str,
    extra_cli_args: &str,
    reasoning_effort: &str,
) -> Vec<String> {
    let custom_tokens = effective_cli_tokens(provider, extra_cli_args);
    let mut args = vec![
        "--print".to_string(),
        "--verbose".to_string(),
        "--input-format".to_string(),
        "stream-json".to_string(),
        "--output-format".to_string(),
        "stream-json".to_string(),
        "--include-partial-messages".to_string(),
    ];

    let has_skip = custom_tokens
        .iter()
        .any(|t| t == "--dangerously-skip-permissions");
    let has_perm_tool = custom_tokens
        .iter()
        .any(|t| t == "--permission-prompt-tool" || t.starts_with("--permission-prompt-tool="));
    if !has_skip && !has_perm_tool {
        args.push("--permission-prompt-tool".to_string());
        args.push("stdio".to_string());
    }

    let has_explicit_model = custom_tokens
        .iter()
        .any(|t| t == "--model" || t == "-m" || t.starts_with("--model="));
    let effective = effective_model(provider, model);
    if !effective.is_empty() && !has_explicit_model {
        args.push("--model".to_string());
        args.push(effective);
    }

    if reasoning_effort.is_empty() {
        args.extend(custom_tokens);
        return args;
    }
    args.extend(["--effort".into(), reasoning_effort.into()]);
    let mut tokens = custom_tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        if token == "--" {
            args.push(token);
            args.extend(tokens);
            break;
        } else if token == "--effort" {
            tokens.next_if(|v| !v.starts_with('-'));
        } else if !token.starts_with("--effort=") {
            args.push(token);
        }
    }
    args
}

pub(crate) async fn run_turn(ctx: CliTurnContext<'_>) -> Result<CliTurnResult> {
    let raw_bin = if ctx.provider.base_url.trim().is_empty() {
        "claude"
    } else {
        ctx.provider.base_url.trim()
    };

    let effective_m = effective_model(ctx.provider, ctx.model);
    let linked = ctx.bmad.as_ref().is_some_and(|t| t.extension.is_some());
    let mut provider = ctx.provider.clone();
    if linked {
        provider.cli_args.clear();
    }
    let mut args = build_claude_stream_args_with_effort(
        &provider,
        ctx.model,
        if linked { "" } else { ctx.extra_cli_args },
        ctx.reasoning_effort,
    );
    let cli_command = format!("{raw_bin} {}", args.join(" "));
    let relay = Relay::configure(&ctx, &mut args)?;
    if !ctx.chat_plugins.is_empty()
        && ctx.bmad.is_none()
        && !args
            .iter()
            .any(|a| a.starts_with("--mcp-config") || a == "--strict-mcp-config")
    {
        let mut config = json!({"mcpServers":{}});
        for id in &ctx.chat_plugins {
            if let Some(bin) = ctx.plugins.mcp_helper(id).filter(|_|ctx.workspace_root.is_absolute()) {
                let name = if ctx.chat_plugins.len() == 1 { "airoom".into() } else { format!("airoom-{id}") };
                config["mcpServers"][name] = json!({"type":"stdio","command":bin,"args":[ctx.workspace_root]});
            }
        }
        if config["mcpServers"].as_object().is_some_and(|m| !m.is_empty()) {
            args.splice(1..1, ["--mcp-config".into(), config.to_string()]);
        }
    }
    let mut proc = spawn_ndjson_cli(raw_bin, &args, ctx.workspace_root, false).await?;

    let prompt = build_cli_prompt(ctx.messages);
    let prompt_images = collect_prompt_images(ctx.messages);
    let user_content = if prompt_images.is_empty() {
        Value::String(prompt)
    } else {
        let mut blocks = vec![json!({ "type": "text", "text": prompt })];
        for img in prompt_images {
            blocks.push(json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": img.mime_type,
                    "data": img.data_base64
                }
            }));
        }
        Value::Array(blocks)
    };
    write_ndjson(
        &mut proc.stdin,
        &json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": user_content
            }
        }),
    )
    .await?;

    let mut streamed_text = String::new();
    let mut reasoning_buf = String::new();
    let mut final_result_text = String::new();
    let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
    let mut verified = Vec::new();
    let mut serve = Box::pin(Relay::serve(relay.as_ref(), &ctx, &mut verified));
    let mut reported_usage: Option<TokenUsage> = None;
    let is_error;

    loop {
        let next_line = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                let _ = proc.child.kill().await;
                return Err(AiRoomError::Other("Claude CLI canceled".into()));
            }
            result = &mut serve => {
                let _ = proc.child.kill().await;
                result?;
                return Err(AiRoomError::Other("Task MCP stopped".into()));
            }
            line = proc.stdout_lines.next_line() => line?,
        };

        let Some(raw) = next_line else {
            let _ = proc.child.kill().await;
            let stderr = proc.stderr_task.await.unwrap_or_default();
            return Err(AiRoomError::Other(format!(
                "Claude CLI closed before completing the turn: {}",
                stderr.trim()
            )));
        };
        let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };

        let msg_type = msg.get("type").and_then(Value::as_str).unwrap_or("");
        match msg_type {
            "stream_event" => {
                if let Some(txt) = msg.pointer("/event/delta/text").and_then(Value::as_str) {
                    if !txt.is_empty() {
                        streamed_text.push_str(txt);
                        let _ = ctx.event_tx.send(CliEvent::Text(txt.to_string())).await;
                    }
                }
                if let Some(thinking) = msg.pointer("/event/delta/thinking").and_then(Value::as_str)
                {
                    if !thinking.is_empty() {
                        reasoning_buf.push_str(thinking);
                        let _ = ctx
                            .event_tx
                            .send(CliEvent::ReasoningDelta(thinking.to_string()))
                            .await;
                    }
                }
            }
            "assistant" => {
                if let Some(arr) = msg.pointer("/message/content").and_then(Value::as_array) {
                    if streamed_text.is_empty() {
                        let txt = arr
                            .iter()
                            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                            .filter_map(|b| b.get("text").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join("");
                        if !txt.is_empty() {
                            streamed_text.push_str(&txt);
                            let _ = ctx.event_tx.send(CliEvent::Text(txt)).await;
                        }
                    }
                    for b in arr {
                        let btype = b.get("type").and_then(Value::as_str).unwrap_or("");
                        if btype == "thinking" {
                            if let Some(th) = b.get("thinking").and_then(Value::as_str) {
                                if !th.is_empty() && !reasoning_buf.contains(th) {
                                    reasoning_buf.push_str(th);
                                    let _ = ctx
                                        .event_tx
                                        .send(CliEvent::ReasoningDelta(th.to_string()))
                                        .await;
                                }
                            }
                        } else if btype == "tool_use" && !linked {
                            let id = b
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("claude_tc")
                                .to_string();
                            let name = b
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .to_string();
                            let input = b.get("input").cloned().unwrap_or(Value::Null);

                            let rec = ToolCallRecord {
                                id: id.clone(),
                                name,
                                arguments: input,
                                result: None,
                                status: "running".to_string(),
                            };
                            if !tool_calls.iter().any(|t| t.id == id) {
                                tool_calls.push(rec.clone());
                                let _ = ctx.event_tx.send(CliEvent::Tool(rec)).await;
                            }
                        }
                    }
                }
            }
            "user" if !linked => {
                if let Some(arr) = msg.pointer("/message/content").and_then(Value::as_array) {
                    for block in arr {
                        if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                            continue;
                        }
                        let Some(id) = block.get("tool_use_id").and_then(Value::as_str) else {
                            continue;
                        };
                        let result = claude_tool_result_text(block.get("content"));
                        let status = if block.get("is_error").and_then(Value::as_bool) == Some(true)
                        {
                            "error"
                        } else {
                            "completed"
                        };
                        let rec = if let Some(tool) = tool_calls.iter_mut().find(|t| t.id == id) {
                            tool.result = Some(result);
                            tool.status = status.into();
                            tool.clone()
                        } else {
                            let tool = ToolCallRecord {
                                id: id.into(),
                                name: "tool".into(),
                                arguments: Value::Null,
                                result: Some(result),
                                status: status.into(),
                            };
                            tool_calls.push(tool.clone());
                            tool
                        };
                        let _ = ctx.event_tx.send(CliEvent::Tool(rec)).await;
                    }
                }
            }
            "control_request" => {
                let req_id = msg
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or("req")
                    .to_string();
                let req = msg.get("request").cloned().unwrap_or(Value::Null);
                let subtype = req.get("subtype").and_then(Value::as_str).unwrap_or("");

                if subtype == "can_use_tool" {
                    let trace_key = format!("claude:approval:{req_id}");
                    let tool_name = req
                        .get("tool_name")
                        .and_then(Value::as_str)
                        .unwrap_or("Tool");
                    let input = req.get("input").cloned().unwrap_or(json!({}));
                    send_trace_step(
                        &ctx,
                        trace_key.clone(),
                        "approval",
                        &format!("Tool approval: {tool_name}"),
                        "Waiting for user approval",
                        "running",
                    )
                    .await;

                    let response_payload = if linked && tool_name != "AskUserQuestion" {
                        let allowed = relay.is_some() && ctx.bmad.as_ref().and_then(|t|t.extension.as_ref())
                            .and_then(|q|q.task.binding().ok()).is_some_and(|(link,_)|
                                tool_name == format!("mcp__airoom__{}_query",link.plugin));
                        send_trace_step(
                            &ctx,
                            trace_key,
                            "approval",
                            tool_name,
                            "Task permissions",
                            if allowed { "completed" } else { "rejected" },
                        )
                        .await;
                        if allowed {
                            json!({"behavior":"allow","updatedInput":input})
                        } else {
                            json!({"behavior":"deny","message":"Tool unavailable in this stage"})
                        }
                    } else if tool_name == "AskUserQuestion" {
                        let ans = handle_claude_ask_user(&ctx, &input).await;
                        send_trace_step(
                            &ctx,
                            trace_key,
                            "approval",
                            "Claude AskUserQuestion",
                            &ans.to_string(),
                            "completed",
                        )
                        .await;
                        ans
                    } else {
                        let decision = ask_user_interaction(
                            &ctx.event_tx,
                            "approval",
                            tool_name,
                            input.clone(),
                            format!("Claude 请求调用工具 `{tool_name}`"),
                            Vec::new(),
                            &ctx.cancel,
                        )
                        .await;
                        send_trace_step(
                            &ctx,
                            trace_key,
                            "approval",
                            &format!("Tool approval: {tool_name}"),
                            &format!("approved={}", decision.approved),
                            if decision.approved {
                                "completed"
                            } else {
                                "rejected"
                            },
                        )
                        .await;
                        if decision.approved {
                            json!({
                                "behavior": "allow",
                                "updatedInput": input
                            })
                        } else {
                            json!({
                                "behavior": "deny",
                                "message": "用户拒绝了此操作"
                            })
                        }
                    };

                    write_ndjson(
                        &mut proc.stdin,
                        &json!({
                            "type": "control_response",
                            "response": {
                                "subtype": "success",
                                "request_id": req_id,
                                "response": response_payload
                            }
                        }),
                    )
                    .await?;
                }
            }
            "result" => {
                is_error = msg.get("is_error").and_then(Value::as_bool) == Some(true);
                if let Some(res) = msg.get("result").and_then(Value::as_str) {
                    final_result_text = res.trim().to_string();
                }
                if let Some(u) = msg.get("usage").filter(|v| v.is_object()) {
                    let input_t = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                    let output_t = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
                    let cached_t = u
                        .get("cache_read_input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let created_t = u
                        .get("cache_creation_input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cw = msg
                        .get("modelUsage")
                        .and_then(Value::as_object)
                        .and_then(|m| m.values().next())
                        .and_then(|v| v.get("contextWindow"))
                        .and_then(Value::as_u64);
                    if input_t > 0 || output_t > 0 || cached_t > 0 || created_t > 0 {
                        let mut usage = default_cli_usage(
                            &ctx.provider.kind,
                            &effective_m,
                            input_t + cached_t + created_t,
                            output_t,
                            cached_t,
                            cw,
                        );
                        usage.cost_usd = msg
                            .get("total_cost_usd")
                            .and_then(Value::as_f64)
                            .filter(|c| *c >= 0.0);
                        update_reported_usage(&ctx, &mut reported_usage, usage).await;
                    }
                }
                for rec in tool_calls
                    .iter_mut()
                    .filter(|tool| tool.status == "running")
                {
                    rec.status = if is_error { "error" } else { "completed" }.to_string();
                    let _ = ctx.event_tx.send(CliEvent::Tool(rec.clone())).await;
                }
                break;
            }
            _ => {}
        }
    }

    drop(serve);
    drop(relay);
    tool_calls.extend(verified);
    let _ = proc.child.kill().await;
    let stderr_text = proc.stderr_task.await.unwrap_or_default();

    let final_reply = if !final_result_text.is_empty() {
        if streamed_text.is_empty() && final_result_text != "[PASS]" {
            let _ = ctx
                .event_tx
                .send(CliEvent::Text(final_result_text.clone()))
                .await;
        }
        final_result_text
    } else {
        streamed_text
    };

    if is_error {
        return Err(AiRoomError::Other(format!(
            "Claude CLI 执行失败: {}",
            if final_reply.is_empty() {
                stderr_text.trim()
            } else {
                &final_reply
            }
        )));
    }

    Ok(CliTurnResult {
        content: final_reply,
        tool_calls,
        cli_command,
        reasoning: reasoning_buf,
        usage: reported_usage,
        stderr_log: stderr_text,
    })
}

fn claude_tool_result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

async fn handle_claude_ask_user(ctx: &CliTurnContext<'_>, input: &Value) -> Value {
    let mut answers = serde_json::Map::new();
    if let Some(questions) = input.get("questions").and_then(Value::as_array) {
        for q in questions {
            let q_text = q
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or("请选择方案")
                .to_string();
            let options: Vec<PromptOption> = q
                .get("options")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .enumerate()
                        .map(|(i, o)| {
                            let label = o
                                .get("label")
                                .and_then(Value::as_str)
                                .unwrap_or("选项")
                                .to_string();
                            let description = o
                                .get("description")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            PromptOption {
                                id: format!("opt_{i}_{label}"),
                                label,
                                description,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();

            let decision = ask_user_interaction(
                &ctx.event_tx,
                "choice",
                "AskUserQuestion",
                q.clone(),
                q_text.clone(),
                options.clone(),
                &ctx.cancel,
            )
            .await;

            let chosen = decision
                .selected_option
                .or_else(|| options.first().map(|o| o.label.clone()))
                .unwrap_or_default();
            answers.insert(q_text, Value::String(chosen));
        }
    }

    let mut updated = input.clone();
    if let Some(obj) = updated.as_object_mut() {
        obj.insert("answers".to_string(), Value::Object(answers));
    }
    json!({
        "behavior": "allow",
        "updatedInput": updated
    })
}

use super::scoped_mcp::Relay;
use super::spawn_memory_relay;
use crate::memory::service::{McpRelay, MCP_SERVER_NAME};
use crate::memory::MemoryService;
use super::{
    ask_user_interaction, build_cli_prompt, collect_prompt_images, default_cli_usage,
    effective_cli_tokens, effective_model, send_trace_step, spawn_ndjson_cli,
    update_reported_usage, write_ndjson, CliEvent, CliTurnContext, CliTurnOutcome, CliTurnResult,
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

/// Whether Claude should own the agent's `MEMORY.md` via `autoMemoryDirectory`
/// (skipped when the user already passes their own `--settings`).
pub(crate) fn uses_native_memory(provider: &crate::models::ProviderConfig, extra_cli_args: &str) -> bool {
    !effective_cli_tokens(provider, extra_cli_args)
        .iter()
        .any(|t| t == "--settings" || t.starts_with("--settings="))
}

/// False when user-supplied CLI flags already control Claude's session lifecycle.
pub(crate) fn allows_session_reuse(provider: &crate::models::ProviderConfig, extra_cli_args: &str) -> bool {
    !effective_cli_tokens(provider, extra_cli_args).iter().any(|t| {
        matches!(
            t.as_str(),
            "--resume" | "-r" | "--continue" | "-c" | "--session-id" | "--no-session-persistence"
        ) || t.starts_with("--resume=")
            || t.starts_with("--session-id=")
    })
}

pub(crate) async fn run_turn(ctx: CliTurnContext<'_>) -> Result<CliTurnOutcome> {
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
    if let Some(sid) = ctx.resume_session_id {
        args.splice(1..1, ["--resume".into(), sid.to_string()]);
    }
    let cli_command = format!("{raw_bin} {}", args.join(" "));
    let relay = Relay::configure(&ctx, &mut args)?;
    let user_mcp = args
        .iter()
        .any(|a| a.starts_with("--mcp-config") || a == "--strict-mcp-config");
    let memory_relay = if ctx.memory.is_some() && ctx.bmad.is_none() && !user_mcp {
        McpRelay::bind().ok().flatten()
    } else {
        None
    };
    if (!ctx.chat_plugins.is_empty() || memory_relay.is_some()) && ctx.bmad.is_none() && !user_mcp {
        let mut config = json!({"mcpServers":{}});
        for id in &ctx.chat_plugins {
            if let Some(bin) = ctx.plugins.mcp_helper(id).filter(|_|ctx.workspace_root.is_absolute()) {
                let name = if ctx.chat_plugins.len() == 1 { "airoom".into() } else { format!("airoom-{id}") };
                config["mcpServers"][name] = json!({"type":"stdio","command":bin,"args":[ctx.workspace_root]});
            }
        }
        if let Some(relay) = &memory_relay {
            config["mcpServers"][MCP_SERVER_NAME] = relay.claude_server();
        }
        if config["mcpServers"].as_object().is_some_and(|m| !m.is_empty()) {
            args.splice(1..1, ["--mcp-config".into(), config.to_string()]);
        }
    }
    if let Some(dir) = ctx.memory_dir.as_ref().filter(|_| ctx.bmad.is_none()) {
        if !args.iter().any(|a| a == "--settings" || a.starts_with("--settings=")) {
            let settings = json!({"autoMemoryDirectory": dir}).to_string();
            args.splice(1..1, ["--settings".into(), settings]);
        }
    }
    let memory_enabled = memory_relay.is_some();
    let _memory_task = spawn_memory_relay(memory_relay, ctx.memory.as_ref());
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
    let mut captured_session_id: Option<String> = None;
    let mut last_call_context_tokens: Option<u64> = None;
    let mut compacted = false;
    let mut resume_error: Option<String> = None;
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
            if ctx.resume_session_id.is_some()
                && streamed_text.is_empty()
                && tool_calls.is_empty()
                && is_resume_error_text(&stderr)
            {
                return Ok(CliTurnOutcome::ResumeFailed(stderr.trim().to_string()));
            }
            return Err(AiRoomError::Other(format!(
                "Claude CLI closed before completing the turn: {}",
                stderr.trim()
            )));
        };
        let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if let Some(sid) = msg
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            captured_session_id = Some(sid.to_string());
        }

        let msg_type = msg.get("type").and_then(Value::as_str).unwrap_or("");
        match msg_type {
            "system" => {
                if msg.get("subtype").and_then(Value::as_str) == Some("compact_boundary") {
                    compacted = true;
                    let pre = msg
                        .pointer("/compact_metadata/pre_tokens")
                        .and_then(Value::as_u64);
                    let post = msg
                        .pointer("/compact_metadata/post_tokens")
                        .and_then(Value::as_u64);
                    if let Some(p) = post.filter(|&p| p > 0) {
                        last_call_context_tokens = Some(p);
                    }
                    let detail = match (pre, post) {
                        (Some(a), Some(b)) => format!("Claude compacted context ({a} -> {b} tokens)"),
                        _ => "Claude compacted this session before continuing the turn".into(),
                    };
                    let _ = ctx
                        .event_tx
                        .send(CliEvent::ContextCompacted { detail })
                        .await;
                }
            }
            "stream_event" => {
                if let Some(inp) = claude_call_context_tokens(msg.pointer("/event/message/usage")) {
                    last_call_context_tokens = Some(inp);
                }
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
                if let Some(inp) = claude_call_context_tokens(msg.pointer("/message/usage")) {
                    last_call_context_tokens = Some(inp);
                }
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

                    let memory_tool = tool_name
                        .strip_prefix(&format!("mcp__{MCP_SERVER_NAME}__"))
                        .is_some_and(MemoryService::is_tool);
                    let response_payload = if memory_tool && memory_enabled && !linked {
                        send_trace_step(&ctx, trace_key, "approval", tool_name, "Memory tool (auto-allowed)", "completed").await;
                        json!({"behavior":"allow","updatedInput":input})
                    } else if linked && tool_name != "AskUserQuestion" {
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
                if is_error
                    && ctx.resume_session_id.is_some()
                    && streamed_text.is_empty()
                    && tool_calls.is_empty()
                {
                    resume_error = claude_resume_failure_reason(&msg, &final_result_text);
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
                        usage.last_context_tokens = last_call_context_tokens;
                        let turn_cost = msg
                            .get("model_usage_since_last_result")
                            .and_then(Value::as_object)
                            .map(|m| {
                                m.values()
                                    .filter_map(|v| v.get("costUSD").and_then(Value::as_f64))
                                    .filter(|c| *c >= 0.0)
                                    .sum::<f64>()
                            });
                        usage.cost_usd = turn_cost.or_else(|| {
                            msg.get("total_cost_usd")
                                .and_then(Value::as_f64)
                                .filter(|c| *c >= 0.0)
                        });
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

    if is_error {
        if let Some(reason) = resume_error.or_else(|| {
            (ctx.resume_session_id.is_some()
                && streamed_text.is_empty()
                && tool_calls.is_empty()
                && is_resume_error_text(&stderr_text))
            .then(|| stderr_text.trim().to_string())
        }) {
            return Ok(CliTurnOutcome::ResumeFailed(reason));
        }
        let detail = if !final_result_text.is_empty() {
            final_result_text.as_str()
        } else if !streamed_text.is_empty() {
            streamed_text.as_str()
        } else {
            stderr_text.trim()
        };
        return Err(AiRoomError::Other(format!("Claude CLI 执行失败: {detail}")));
    }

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

    Ok(CliTurnOutcome::Completed(CliTurnResult {
        content: final_reply,
        tool_calls,
        cli_command,
        reasoning: reasoning_buf,
        usage: reported_usage,
        stderr_log: stderr_text,
        session_id: captured_session_id.or_else(|| ctx.resume_session_id.map(str::to_string)),
        compacted,
    }))
}

fn claude_call_context_tokens(usage: Option<&Value>) -> Option<u64> {
    let u = usage.filter(|v| v.is_object())?;
    let total = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0)
        + u.get("cache_read_input_tokens").and_then(Value::as_u64).unwrap_or(0)
        + u.get("cache_creation_input_tokens").and_then(Value::as_u64).unwrap_or(0);
    (total > 0).then_some(total)
}

fn is_resume_error_text(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("no conversation found")
        || lower.contains("session not found")
        || lower.contains("invalid session")
        || lower.contains("failed to resume")
        || lower.contains("could not resume")
        || lower.contains("resume_target_not_found")
}

fn claude_resume_failure_reason(msg: &Value, result_text: &str) -> Option<String> {
    let startup = msg
        .get("startup_failure_reason")
        .and_then(Value::as_str)
        .unwrap_or("");
    let errors: Vec<&str> = msg
        .get("errors")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let joined = errors.join("; ");
    if startup.contains("resume")
        || startup.contains("session")
        || is_resume_error_text(&joined)
        || is_resume_error_text(result_text)
    {
        let detail = if !joined.is_empty() {
            joined
        } else if !result_text.is_empty() {
            result_text.to_string()
        } else {
            startup.to_string()
        };
        return Some(detail);
    }
    None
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

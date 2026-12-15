use super::{
    ask_user_interaction, build_cli_prompt, collect_prompt_images, default_cli_usage,
    effective_cli_tokens, effective_model, make_trace_step, spawn_ndjson_cli, write_ndjson,
    CliTurnContext, CliTurnResult,
};
use crate::error::{AiRoomError, Result};
use crate::models::{PromptOption, TokenUsage, ToolCallRecord, TraceStep};
use serde_json::{json, Value};

pub(crate) async fn run_turn(ctx: CliTurnContext<'_>) -> Result<CliTurnResult> {
    let raw_bin = if ctx.provider.base_url.trim().is_empty() {
        "codex"
    } else {
        ctx.provider.base_url.trim()
    };

    let custom_tokens = effective_cli_tokens(ctx.provider, ctx.extra_cli_args);
    let model = effective_model(ctx.provider, ctx.model);

    let (approval_policy, sandbox_mode) = map_codex_policies(&custom_tokens);
    let mut spawn_args = vec!["app-server".to_string()];
    // Forward user `-c key=value` overrides if specified
    let mut iter = custom_tokens.iter();
    while let Some(tok) = iter.next() {
        if tok == "-c" || tok == "--config" {
            if let Some(val) = iter.next() {
                spawn_args.push("-c".to_string());
                spawn_args.push(val.clone());
            }
        }
    }

    let cli_command = format!("{raw_bin} {}", spawn_args.join(" "));
    let mut proc = spawn_ndjson_cli(raw_bin, &spawn_args, ctx.workspace_root, true).await?;

    // 1. initialize
    write_ndjson(
        &mut proc.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": {
                    "name": "airoom",
                    "title": "airoom desktop",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": {
                    "experimentalApi": true
                }
            }
        }),
    )
    .await?;

    wait_for_response(&mut proc.stdout_lines, 1, &ctx.cancel).await?;

    // 2. initialized notification
    write_ndjson(
        &mut proc.stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {}
        }),
    )
    .await?;

    // 3. thread/start
    let sys_prompt = ctx
        .messages
        .first()
        .filter(|m| m.role == "system")
        .and_then(|m| m.content.as_deref())
        .unwrap_or("");

    let mut thread_params = json!({
        "cwd": ctx.workspace_root.to_string_lossy(),
        "approvalPolicy": approval_policy,
        "sandbox": sandbox_mode,
        "ephemeral": true
    });
    if !model.is_empty() {
        thread_params["model"] = Value::String(model.clone());
    }
    if !sys_prompt.is_empty() {
        thread_params["developerInstructions"] = Value::String(sys_prompt.to_string());
    }

    write_ndjson(
        &mut proc.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "thread/start",
            "params": thread_params
        }),
    )
    .await?;

    let thread_res = wait_for_response(&mut proc.stdout_lines, 2, &ctx.cancel).await?;
    let thread_id = thread_res
        .pointer("/thread/id")
        .and_then(Value::as_str)
        .ok_or_else(|| AiRoomError::Other(format!("Codex app-server missing thread.id: {thread_res}")))?
        .to_string();

    // 4. turn/start
    let history_msgs: Vec<_> = ctx
        .messages
        .iter()
        .filter(|m| m.role != "system")
        .cloned()
        .collect();
    let prompt_text = if history_msgs.is_empty() {
        build_cli_prompt(ctx.messages)
    } else {
        build_cli_prompt(&history_msgs)
    };

    let mut input_items = vec![json!({ "type": "text", "text": prompt_text })];
    for img in collect_prompt_images(ctx.messages) {
        input_items.push(json!({
            "type": "localImage",
            "path": img.abs_path.to_string_lossy()
        }));
    }

    let mut turn_params = json!({
        "threadId": thread_id,
        "cwd": ctx.workspace_root.to_string_lossy(),
        "input": input_items
    });
    if !model.is_empty() {
        turn_params["model"] = Value::String(model.clone());
    }
    // Per-turn override; wins over `model_reasoning_effort` from the CLI args or config.toml.
    if !ctx.reasoning_effort.is_empty() {
        turn_params["effort"] = Value::String(ctx.reasoning_effort.to_string());
    }

    write_ndjson(
        &mut proc.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "turn/start",
            "params": turn_params
        }),
    )
    .await?;

    let turn_res = wait_for_response(&mut proc.stdout_lines, 3, &ctx.cancel).await?;
    let turn_id = turn_res
        .pointer("/turn/id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let mut full_content = String::new();
    let mut reasoning_buf = String::new();
    let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
    let mut steps: Vec<TraceStep> = Vec::new();
    let mut reported_usage: Option<TokenUsage> = None;
    let mut turn_error: Option<String> = None;

    loop {
        let next_line = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                if !turn_id.is_empty() {
                    let _ = write_ndjson(&mut proc.stdin, &json!({
                        "jsonrpc": "2.0",
                        "id": 999,
                        "method": "turn/interrupt",
                        "params": { "threadId": thread_id, "turnId": turn_id }
                    })).await;
                }
                let _ = proc.child.kill().await;
                return Err(AiRoomError::Other("Codex app-server canceled".into()));
            }
            line = proc.stdout_lines.next_line() => line?,
        };

        let Some(raw) = next_line else {
            break;
        };
        let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };

        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            continue;
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        // ServerRequest (has "id" and expects JSON-RPC response)
        if let Some(req_id) = msg.get("id").cloned() {
            match method {
                "item/commandExecution/requestApproval" | "execCommandApproval" => {
                    let command = params
                        .get("command")
                        .and_then(Value::as_str)
                        .or_else(|| params.pointer("/parsedCmd/0").and_then(Value::as_str))
                        .unwrap_or("(shell command)");
                    let reason = params
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("Codex 请求执行终端命令");
                    let decision = ask_user_interaction(
                        &ctx.interaction_tx,
                        "approval",
                        "codex_exec_command",
                        params.clone(),
                        format!("{reason}: `{command}`"),
                        Vec::new(),
                        &ctx.cancel,
                    )
                    .await;
                    let dec_str = if decision.approved { "accept" } else { "decline" };
                    steps.push(make_trace_step(
                        "approval",
                        &format!("Command approval: {command}"),
                        &format!("decision={dec_str}"),
                        if decision.approved { "completed" } else { "rejected" },
                    ));
                    write_ndjson(
                        &mut proc.stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": { "decision": dec_str }
                        }),
                    )
                    .await?;
                }
                "item/fileChange/requestApproval" | "applyPatchApproval" => {
                    let reason = params
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("Codex 请求修改工作区文件");
                    let decision = ask_user_interaction(
                        &ctx.interaction_tx,
                        "approval",
                        "codex_file_change",
                        params.clone(),
                        reason.to_string(),
                        Vec::new(),
                        &ctx.cancel,
                    )
                    .await;
                    let dec_str = if decision.approved { "accept" } else { "decline" };
                    steps.push(make_trace_step(
                        "approval",
                        "File change approval",
                        &format!("{reason} (decision={dec_str})"),
                        if decision.approved { "completed" } else { "rejected" },
                    ));
                    write_ndjson(
                        &mut proc.stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": { "decision": dec_str }
                        }),
                    )
                    .await?;
                }
                "item/tool/requestUserInput" => {
                    let answers = handle_codex_user_input(&ctx, &params).await;
                    steps.push(make_trace_step(
                        "approval",
                        "User route choice",
                        &answers.to_string(),
                        "completed",
                    ));
                    write_ndjson(
                        &mut proc.stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": { "answers": answers }
                        }),
                    )
                    .await?;
                }
                _ => {
                    // Gracefully answer unhandled server requests so app-server never hangs
                    write_ndjson(
                        &mut proc.stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": {}
                        }),
                    )
                    .await?;
                }
            }
            continue;
        }

        // ServerNotification
        match method {
            "item/agentMessage/delta" => {
                if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        full_content.push_str(delta);
                        let _ = ctx.delta_tx.send(delta.to_string());
                    }
                }
            }
            "item/reasoning/delta" | "item/reasoning/summaryTextDelta" => {
                if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        reasoning_buf.push_str(delta);
                    }
                }
            }
            "thread/tokenUsage/updated" => {
                let u = params.get("tokenUsage").unwrap_or(&params);
                let last_u = u.get("last").or_else(|| u.get("total")).unwrap_or(u);
                let input_t = last_u
                    .get("inputTokens")
                    .or_else(|| last_u.get("input_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let output_t = last_u
                    .get("outputTokens")
                    .or_else(|| last_u.get("output_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let cached_t = last_u
                    .get("cachedInputTokens")
                    .or_else(|| last_u.get("cached_input_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let cw = u
                    .get("modelContextWindow")
                    .or_else(|| u.get("contextWindow"))
                    .and_then(Value::as_u64);
                if input_t > 0 || output_t > 0 {
                    reported_usage = Some(default_cli_usage(
                        &ctx.provider.kind,
                        &model,
                        input_t,
                        output_t,
                        cached_t,
                        cw,
                    ));
                }
            }
            "item/started" => {
                if let Some(item) = params.get("item") {
                    if let Some(rec) = item_to_tool_record(item, "running") {
                        steps.push(make_trace_step(
                            "tool_call",
                            &format!("Start {}", rec.name),
                            &rec.arguments.to_string(),
                            "running",
                        ));
                        tool_calls.push(rec.clone());
                        let _ = ctx.tool_tx.send(rec);
                    }
                }
            }
            "item/completed" => {
                if let Some(item) = params.get("item") {
                    if item.get("type").and_then(Value::as_str) == Some("reasoning") {
                        if let Some(summary) = item.get("summary").and_then(Value::as_array) {
                            for s in summary {
                                if let Some(txt) = s.as_str() {
                                    if !reasoning_buf.contains(txt) {
                                        if !reasoning_buf.is_empty() {
                                            reasoning_buf.push('\n');
                                        }
                                        reasoning_buf.push_str(txt);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(rec) = item_to_tool_record(item, "completed") {
                        steps.push(make_trace_step(
                            "tool_call",
                            &format!("Completed {}", rec.name),
                            rec.result.as_deref().unwrap_or(""),
                            &rec.status,
                        ));
                        let _ = ctx.tool_tx.send(rec.clone());
                        if let Some(existing) = tool_calls.iter_mut().find(|t| t.id == rec.id) {
                            *existing = rec;
                        } else {
                            tool_calls.push(rec);
                        }
                    }
                }
            }
            "error" => {
                if let Some(err_msg) = params.pointer("/error/message").and_then(Value::as_str) {
                    turn_error = Some(err_msg.to_string());
                    steps.push(make_trace_step("error", "Codex error", err_msg, "error"));
                }
            }
            "turn/completed" => {
                if let Some(err_msg) = params.pointer("/turn/error/message").and_then(Value::as_str) {
                    turn_error = Some(err_msg.to_string());
                }
                if let Some(u) = params.pointer("/turn/usage").filter(|v| v.is_object()) {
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
                        reported_usage = Some(default_cli_usage(
                            &ctx.provider.kind,
                            &model,
                            input_t,
                            output_t,
                            0,
                            None,
                        ));
                    }
                }
                break;
            }
            _ => {}
        }
    }

    let _ = proc.child.kill().await;
    let stderr_text = proc.stderr_task.await.unwrap_or_default();

    if let Some(err) = turn_error {
        if full_content.trim().is_empty() {
            return Err(AiRoomError::Other(format!("Codex app-server 错误: {err}")));
        }
    }
    if full_content.trim().is_empty() && !stderr_text.trim().is_empty() {
        return Err(AiRoomError::Other(format!(
            "Codex app-server 未返回内容: {}",
            stderr_text.trim()
        )));
    }

    if !reasoning_buf.trim().is_empty() {
        steps.insert(
            0,
            make_trace_step("reasoning", "Codex reasoning", &reasoning_buf, "completed"),
        );
    }

    Ok(CliTurnResult {
        content: full_content,
        tool_calls,
        cli_command,
        reasoning: reasoning_buf,
        steps,
        usage: reported_usage,
        stderr_log: stderr_text,
    })
}

async fn handle_codex_user_input(ctx: &CliTurnContext<'_>, params: &Value) -> Value {
    let mut answers_map = serde_json::Map::new();
    let Some(questions) = params.get("questions").and_then(Value::as_array) else {
        return Value::Object(answers_map);
    };

    for q in questions {
        let qid = q.get("id").and_then(Value::as_str).unwrap_or("q1").to_string();
        let header = q.get("header").and_then(Value::as_str).unwrap_or("");
        let question_text = q.get("question").and_then(Value::as_str).unwrap_or("请选择方案");
        let desc = if header.is_empty() {
            question_text.to_string()
        } else {
            format!("[{header}] {question_text}")
        };

        let options: Vec<PromptOption> = q
            .get("options")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .enumerate()
                    .map(|(idx, opt)| {
                        let label = opt
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or("选项")
                            .to_string();
                        let description = opt
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        PromptOption {
                            id: format!("opt_{idx}_{label}"),
                            label,
                            description,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let decision = ask_user_interaction(
            &ctx.interaction_tx,
            "choice",
            "request_user_input",
            q.clone(),
            desc,
            options.clone(),
            &ctx.cancel,
        )
        .await;

        let chosen = decision
            .selected_option
            .or_else(|| options.first().map(|o| o.label.clone()))
            .unwrap_or_default();

        answers_map.insert(qid, json!({ "answers": [chosen] }));
    }

    Value::Object(answers_map)
}

pub fn map_codex_policies(tokens: &[String]) -> (&'static str, &'static str) {
    if tokens
        .iter()
        .any(|t| t == "--dangerously-bypass-approvals-and-sandbox")
    {
        return ("never", "danger-full-access");
    }

    let mut sandbox = "workspace-write";
    let mut iter = tokens.iter();
    while let Some(tok) = iter.next() {
        if tok == "-s" || tok == "--sandbox" {
            if let Some(val) = iter.next() {
                sandbox = match val.as_str() {
                    "read-only" => "read-only",
                    "danger-full-access" => "danger-full-access",
                    _ => "workspace-write",
                };
            }
        }
    }
    ("on-request", sandbox)
}

async fn wait_for_response(
    lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    expected_id: i64,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Value> {
    loop {
        let line = tokio::select! {
            _ = cancel.cancelled() => return Err(AiRoomError::Other("Codex app-server canceled".into())),
            res = lines.next_line() => res?,
        };
        let Some(raw) = line else {
            return Err(AiRoomError::Other("Codex app-server closed unexpectedly".into()));
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if val.get("id").and_then(Value::as_i64) == Some(expected_id) {
            if let Some(err) = val.get("error") {
                return Err(AiRoomError::Other(format!("Codex app-server RPC error: {err}")));
            }
            return Ok(val.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

fn item_to_tool_record(item: &Value, status: &str) -> Option<ToolCallRecord> {
    let kind = item.get("type").and_then(Value::as_str)?;
    let id = item
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("item")
        .to_string();
    match kind {
        "commandExecution" => Some(ToolCallRecord {
            id,
            name: "codex_command".to_string(),
            arguments: json!({ "command": item.get("command").cloned().unwrap_or(Value::Null) }),
            result: item
                .get("aggregatedOutput")
                .and_then(Value::as_str)
                .map(|s| s.chars().take(1200).collect()),
            status: status.to_string(),
        }),
        "fileChange" => Some(ToolCallRecord {
            id,
            name: "codex_file_change".to_string(),
            arguments: json!({ "changes": item.get("changes").cloned().unwrap_or(Value::Null) }),
            result: None,
            status: status.to_string(),
        }),
        _ => None,
    }
}

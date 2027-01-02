use super::{
    ask_user_interaction, build_cli_prompt, collect_prompt_images, default_cli_usage,
    effective_cli_tokens, effective_model, send_trace_step, spawn_ndjson_cli,
    update_reported_usage, write_ndjson, CliEvent, CliTurnContext, CliTurnOutcome, CliTurnResult,
};
use crate::bmad::Stage;
use crate::error::{AiRoomError, Result};
use crate::models::{PromptOption, TokenUsage, ToolCallRecord};
use crate::tools;
use serde_json::{json, Value};

pub(crate) async fn start_server(
    raw_bin: &str,
    custom_tokens: &[String],
    workspace_root: &std::path::Path,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<(super::SpawnedCli, String)> {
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
    let mut proc = spawn_ndjson_cli(raw_bin, &spawn_args, workspace_root, true).await?;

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

    wait_for_response(&mut proc.stdout_lines, 1, cancel).await?;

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

    Ok((proc, cli_command))
}

fn extract_codex_totals(event: &Value) -> Option<(u64, u64, u64)> {
    let total = event.get("total").filter(|v| v.is_object())?;
    let count = |key: &str, alias: &str| {
        total
            .get(key)
            .or_else(|| total.get(alias))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let input = count("inputTokens", "input_tokens");
    let output = count("outputTokens", "output_tokens");
    let cached = count("cachedInputTokens", "cached_input_tokens");
    (input > 0 || output > 0).then_some((input, output, cached))
}

fn codex_usage(
    event: &Value,
    model: &str,
    previous: Option<&TokenUsage>,
    baseline: Option<(u64, u64, u64)>,
    is_resumed: bool,
) -> Option<TokenUsage> {
    let count = |v: &Value, key: &str, alias: &str| {
        v.get(key).or_else(|| v.get(alias)).and_then(Value::as_u64)
    };
    // `total` is thread-cumulative on resumed threads, whereas `last` is the
    // final API request (current context occupancy).
    let last = event.get("last").filter(|v| v.is_object());
    let total = event.get("total").filter(|v| v.is_object());
    let (input, output, cached) = if is_resumed {
        if let (Some(tot), Some((base_in, base_out, base_cached))) = (total, baseline) {
            (
                count(tot, "inputTokens", "input_tokens")
                    .unwrap_or(0)
                    .saturating_sub(base_in),
                count(tot, "outputTokens", "output_tokens")
                    .unwrap_or(0)
                    .saturating_sub(base_out),
                count(tot, "cachedInputTokens", "cached_input_tokens")
                    .unwrap_or(0)
                    .saturating_sub(base_cached),
            )
        } else if let Some(l) = last {
            (
                count(l, "inputTokens", "input_tokens").unwrap_or(0),
                count(l, "outputTokens", "output_tokens").unwrap_or(0),
                count(l, "cachedInputTokens", "cached_input_tokens").unwrap_or(0),
            )
        } else {
            let src = total.unwrap_or(event);
            (
                count(src, "inputTokens", "input_tokens").unwrap_or(0),
                count(src, "outputTokens", "output_tokens").unwrap_or(0),
                count(src, "cachedInputTokens", "cached_input_tokens")
                    .or_else(|| previous.map(|p| p.cached_input_tokens))
                    .unwrap_or(0),
            )
        }
    } else {
        let src = total.or(last).unwrap_or(event);
        (
            count(src, "inputTokens", "input_tokens").unwrap_or(0),
            count(src, "outputTokens", "output_tokens").unwrap_or(0),
            count(src, "cachedInputTokens", "cached_input_tokens")
                .or_else(|| previous.map(|p| p.cached_input_tokens))
                .unwrap_or(0),
        )
    };
    if input == 0 && output == 0 {
        return None;
    }
    let window = count(event, "modelContextWindow", "contextWindow")
        .or_else(|| previous.map(|p| p.context_window));
    let mut usage = default_cli_usage(
        &crate::models::ProviderKind::CodexCli,
        model,
        input,
        output,
        cached,
        window,
    );
    usage.last_context_tokens = last
        .and_then(|v| count(v, "inputTokens", "input_tokens"))
        .or_else(|| previous.map(TokenUsage::context_tokens));
    Some(usage)
}

pub(crate) async fn run_turn(ctx: CliTurnContext<'_>) -> Result<CliTurnOutcome> {
    let raw_bin = if ctx.provider.base_url.trim().is_empty() {
        "codex"
    } else {
        ctx.provider.base_url.trim()
    };

    let custom_tokens = if ctx.bmad.as_ref().is_some_and(|turn| turn.extension.is_some()) {
        Vec::new()
    } else {
        effective_cli_tokens(ctx.provider, ctx.extra_cli_args)
    };
    let model = effective_model(ctx.provider, ctx.model);

    let (approval_policy, sandbox_mode) = turn_policies(&custom_tokens, ctx.bmad.as_ref());
    let (mut proc, cli_command) =
        start_server(raw_bin, &custom_tokens, ctx.workspace_root, &ctx.cancel).await?;

    let mut turn_tools = serial_tool_specs(ctx.bmad.as_ref());
    if let Some(query) = ctx.bmad.as_ref().and_then(|t| t.extension.as_ref()) {
        if let Some(tool) = query
            .task
            .extension_tool()
            .filter(|_| query.agent.can_use_fs)
        {
            let f = &tool["function"];
            turn_tools.push(json!({"type":"function","name":f["name"],"description":f["description"],"inputSchema":f["parameters"]}));
        }
    } else if ctx.bmad.is_none() {
        for tool in ctx.chat_plugins.iter().filter_map(|id|ctx.plugins.query_tool(id)) {
            let f=&tool["function"];
            turn_tools.push(json!({"type":"function","name":f["name"],"description":f["description"],"inputSchema":f["parameters"]}));
        }
        if ctx.memory.is_some() {
            for (name, description, schema) in crate::memory::MemoryService::tool_specs() {
                turn_tools.push(json!({"type":"function","name":name,"description":description,"inputSchema":schema}));
            }
        }
    }

    // 3. thread/resume or thread/start
    let is_resumed = ctx.resume_session_id.is_some();
    let mut baseline_total: Option<(u64, u64, u64)> = None;
    let thread_id = if let Some(resume_tid) = ctx.resume_session_id {
        let mut resume_params = json!({
            "threadId": resume_tid,
            "cwd": ctx.workspace_root.to_string_lossy(),
            "approvalPolicy": approval_policy,
            "sandbox": sandbox_mode,
            "excludeTurns": true
        });
        if !model.is_empty() {
            resume_params["model"] = Value::String(model.clone());
        }
        write_ndjson(
            &mut proc.stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "thread/resume",
                "params": resume_params
            }),
        )
        .await?;
        match wait_for_response_capturing(
            &mut proc.stdout_lines,
            2,
            &ctx.cancel,
            &mut baseline_total,
        )
        .await?
        {
            Ok(thread_res) => thread_res
                .pointer("/thread/id")
                .and_then(Value::as_str)
                .unwrap_or(resume_tid)
                .to_string(),
            Err(rpc_err) => {
                let _ = proc.child.kill().await;
                let _ = proc.stderr_task.await;
                return Ok(CliTurnOutcome::ResumeFailed(rpc_err.to_string()));
            }
        }
    } else {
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
            "ephemeral": !ctx.persist_session
        });
        if !turn_tools.is_empty() {
            thread_params["dynamicTools"] = Value::Array(turn_tools.clone());
        }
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
        thread_res
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                AiRoomError::Other(format!("Codex app-server missing thread.id: {thread_res}"))
            })?
            .to_string()
    };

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

    let turn_res = match wait_for_response_capturing(
        &mut proc.stdout_lines,
        3,
        &ctx.cancel,
        &mut baseline_total,
    )
    .await?
    {
        Ok(res) => res,
        Err(err) => {
            return Err(AiRoomError::Other(format!(
                "Codex app-server RPC error: {err}"
            )))
        }
    };
    let turn_id = turn_res
        .pointer("/turn/id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let mut full_content = String::new();
    let mut reasoning_buf = String::new();
    let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
    let mut reported_usage: Option<TokenUsage> = None;
    let mut turn_error: Option<String> = None;
    let mut compacted = false;
    let mut commands = CommandApprovals {
        thread: &thread_id,
        turn: &turn_id,
        eligible: sandbox_mode == "workspace-write"
            && ctx.bmad.as_ref().is_none_or(|b| {
                b.agent.can_use_shell && matches!(b.stage, Stage::Build | Stage::Test)
            }),
        granted: false,
    };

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
            let _ = proc.child.kill().await;
            let stderr = proc.stderr_task.await.unwrap_or_default();
            return Err(AiRoomError::Other(format!(
                "Codex app-server closed before completing the turn: {}",
                stderr.trim()
            )));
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
            if ctx.bmad.as_ref().is_some_and(|t| t.extension.is_some())
                && matches!(
                    method,
                    "item/commandExecution/requestApproval"
                        | "execCommandApproval"
                        | "item/fileChange/requestApproval"
                        | "applyPatchApproval"
                )
            {
                write_ndjson(
                    &mut proc.stdin,
                    &json!({"jsonrpc":"2.0","id":req_id,
                    "result":{"decision":"decline"}}),
                )
                .await?;
                continue;
            }
            match method {
                "item/tool/call" => {
                    let name = params["tool"].as_str().unwrap_or_default();
                    let args = &params["arguments"];
                    let allowed = params["threadId"] == thread_id
                        && params["turnId"] == turn_id
                        && !turn_id.is_empty()
                        && params["namespace"].is_null()
                        && args.is_object()
                        && turn_tools.iter().any(|spec| spec["name"] == name);
                    let memory_call = ctx
                        .memory
                        .as_ref()
                        .filter(|_| allowed && ctx.bmad.is_none() && crate::memory::MemoryService::is_tool(name));
                    let (status, text) = if let Some(memory) = memory_call {
                        match memory.call(name, args) {
                            Ok(text) => ("completed", text),
                            Err(error) => ("error", error.to_string()),
                        }
                    } else if allowed
                        && name.strip_suffix("_query").is_some_and(|id| ctx.chat_plugins.iter().any(|p|p==id))
                        && ctx.bmad.is_none()
                    {
                        tokio::select! {
                            _ = ctx.cancel.cancelled()=>("rejected","Turn canceled".into()),
                            result=ctx.plugins.agent_query(name.trim_end_matches("_query"),ctx.workspace_root,args)=>match result{
                                Ok(text)=>("completed",text),
                                Err(error)=>("error",error.to_string()),
                            }
                        }
                    } else if allowed && name.ends_with("_query") {
                        match ctx.bmad.as_ref().and_then(|turn| turn.extension.as_ref()) {
                            Some(query) => tokio::select! {
                                _ = ctx.cancel.cancelled()=>("rejected","Turn canceled".into()),
                                result=query.query(args)=>match result {
                                    Ok(text)=>("completed",text),
                                    Err(error)=>("error",error.to_string()),
                                }
                            },
                            None => ("rejected", "Task extension unavailable".into()),
                        }
                    } else {
                        match ctx.bmad.as_ref().filter(|_| allowed) {
                            Some(turn) => run_serial_tool(&ctx, turn, name, args).await,
                            None => ("rejected", "Tool not available for this turn".to_string()),
                        }
                    };
                    let rec = ToolCallRecord {
                        id: format!("codex:{}:{req_id}", if memory_call.is_some() { "memory" } else { name.strip_suffix("_query").unwrap_or("serial") }),
                        name: name.into(),
                        arguments: args.clone(),
                        result: Some(text.clone()),
                        status: status.into(),
                    };
                    tool_calls.push(rec.clone());
                    let _ = ctx.event_tx.send(CliEvent::Tool(rec)).await;
                    write_ndjson(
                        &mut proc.stdin,
                        &json!({
                            "jsonrpc": "2.0", "id": req_id,
                            "result": {
                                "success": status == "completed",
                                "contentItems": [{ "type": "inputText", "text": text }]
                            }
                        }),
                    )
                    .await?;
                }
                "item/commandExecution/requestApproval" | "execCommandApproval" => {
                    let trace_key = format!("codex:approval:{req_id}");
                    let command = params
                        .get("command")
                        .and_then(Value::as_str)
                        .or_else(|| params.pointer("/parsedCmd/0").and_then(Value::as_str))
                        .unwrap_or("(shell command)");
                    let reason = params
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("Codex 请求执行终端命令");
                    send_trace_step(
                        &ctx,
                        trace_key.clone(),
                        "approval",
                        &format!("Command approval: {command}"),
                        reason,
                        "running",
                    )
                    .await;
                    let (approved, source) = commands
                        .decide(
                            &ctx.event_tx,
                            &ctx.cancel,
                            &params,
                            format!("{reason}: `{command}`"),
                        )
                        .await;
                    let dec_str = if approved { "accept" } else { "decline" };
                    send_trace_step(
                        &ctx,
                        trace_key,
                        "approval",
                        &format!("Command approval: {command}"),
                        &format!("decision={dec_str}, source={source}"),
                        if approved { "completed" } else { "rejected" },
                    )
                    .await;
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
                    let trace_key = format!("codex:approval:{req_id}");
                    let reason = params
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("Codex 请求修改工作区文件");
                    send_trace_step(
                        &ctx,
                        trace_key.clone(),
                        "approval",
                        "File change approval",
                        reason,
                        "running",
                    )
                    .await;
                    let decision = ask_user_interaction(
                        &ctx.event_tx,
                        "approval",
                        "codex_file_change",
                        params.clone(),
                        reason.to_string(),
                        Vec::new(),
                        &ctx.cancel,
                    )
                    .await;
                    let dec_str = if decision.approved {
                        "accept"
                    } else {
                        "decline"
                    };
                    send_trace_step(
                        &ctx,
                        trace_key,
                        "approval",
                        "File change approval",
                        &format!("{reason} (decision={dec_str})"),
                        if decision.approved {
                            "completed"
                        } else {
                            "rejected"
                        },
                    )
                    .await;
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
                    let trace_key = format!("codex:user_input:{req_id}");
                    send_trace_step(
                        &ctx,
                        trace_key.clone(),
                        "approval",
                        "User route choice",
                        "Waiting for user input",
                        "running",
                    )
                    .await;
                    let answers = handle_codex_user_input(&ctx, &params).await;
                    send_trace_step(
                        &ctx,
                        trace_key,
                        "approval",
                        "User route choice",
                        &answers.to_string(),
                        "completed",
                    )
                    .await;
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
                        let _ = ctx.event_tx.send(CliEvent::Text(delta.to_string())).await;
                    }
                }
            }
            "item/reasoning/delta" | "item/reasoning/summaryTextDelta" => {
                if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        reasoning_buf.push_str(delta);
                        let _ = ctx
                            .event_tx
                            .send(CliEvent::ReasoningDelta(delta.to_string()))
                            .await;
                    }
                }
            }
            "thread/compacted" => {
                compacted = true;
                let _ = ctx
                    .event_tx
                    .send(CliEvent::ContextCompacted {
                        detail: "Codex compacted this thread before continuing the turn"
                            .to_string(),
                    })
                    .await;
            }
            "thread/tokenUsage/updated" => {
                let u = params.get("tokenUsage").unwrap_or(&params);
                let event_turn = params.get("turnId").and_then(Value::as_str);
                if is_resumed && event_turn.is_some_and(|t| !turn_id.is_empty() && t != turn_id) {
                    if let Some(tot) = extract_codex_totals(u) {
                        baseline_total = Some(tot);
                    }
                } else if let Some(usage) =
                    codex_usage(u, &model, reported_usage.as_ref(), baseline_total, is_resumed)
                {
                    update_reported_usage(&ctx, &mut reported_usage, usage).await;
                }
            }
            "item/started" => {
                if let Some(item) = params.get("item") {
                    if let Some(rec) = item_to_tool_record(item, "running") {
                        tool_calls.push(rec.clone());
                        let _ = ctx.event_tx.send(CliEvent::Tool(rec)).await;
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
                                        let delta = if reasoning_buf.is_empty() {
                                            txt.to_owned()
                                        } else {
                                            format!("\n{txt}")
                                        };
                                        reasoning_buf.push_str(&delta);
                                        let _ = ctx
                                            .event_tx
                                            .send(CliEvent::ReasoningDelta(delta))
                                            .await;
                                    }
                                }
                            }
                        }
                    }
                    if let Some(rec) = item_to_tool_record(item, "completed") {
                        let _ = ctx.event_tx.send(CliEvent::Tool(rec.clone())).await;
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
                    send_trace_step(
                        &ctx,
                        "codex:error",
                        "error",
                        "Codex error",
                        err_msg,
                        "error",
                    )
                    .await;
                }
            }
            "turn/completed" => {
                let status = params.pointer("/turn/status").and_then(Value::as_str);
                if matches!(status, Some("failed" | "interrupted"))
                    || params.pointer("/turn/error/message").is_some()
                {
                    let error = params
                        .pointer("/turn/error/message")
                        .and_then(Value::as_str)
                        .or(turn_error.as_deref())
                        .or(status)
                        .unwrap_or("turn failed");
                    let _ = proc.child.kill().await;
                    return Err(AiRoomError::Other(format!("Codex app-server: {error}")));
                }
                if status == Some("completed") {
                    turn_error = None;
                }
                if let Some(u) = params.pointer("/turn/usage").filter(|v| v.is_object()) {
                    if let Some(usage) =
                        codex_usage(u, &model, reported_usage.as_ref(), baseline_total, is_resumed)
                    {
                        update_reported_usage(&ctx, &mut reported_usage, usage).await;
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

    Ok(CliTurnOutcome::Completed(CliTurnResult {
        content: full_content,
        tool_calls,
        cli_command,
        reasoning: reasoning_buf,
        usage: reported_usage,
        stderr_log: stderr_text,
        session_id: Some(thread_id),
        compacted,
    }))
}

async fn handle_codex_user_input(ctx: &CliTurnContext<'_>, params: &Value) -> Value {
    let mut answers_map = serde_json::Map::new();
    let Some(questions) = params.get("questions").and_then(Value::as_array) else {
        return Value::Object(answers_map);
    };

    for q in questions {
        let qid = q
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("q1")
            .to_string();
        let header = q.get("header").and_then(Value::as_str).unwrap_or("");
        let question_text = q
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or("请选择方案");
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
            &ctx.event_tx,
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

pub(crate) const APPROVE_TURN: &str = "approve_commands_for_turn";

struct CommandApprovals<'a> {
    thread: &'a str,
    turn: &'a str,
    eligible: bool,
    granted: bool,
}

impl CommandApprovals<'_> {
    fn matches(&self, params: &Value) -> bool {
        self.eligible
            && !self.thread.is_empty()
            && !self.turn.is_empty()
            && params["threadId"] == self.thread
            && params["turnId"] == self.turn
            && (params.get("kind").is_none() || params["kind"] == "command")
            && params["command"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
            && params["additionalPermissions"].is_null()
            && params["networkApprovalContext"].is_null()
            && (params["availableDecisions"].is_null()
                || params["availableDecisions"]
                    .as_array()
                    .is_some_and(|choices| choices.iter().any(|choice| choice == "accept")))
    }

    async fn decide(
        &mut self,
        events: &tokio::sync::mpsc::Sender<CliEvent>,
        cancel: &tokio_util::sync::CancellationToken,
        params: &Value,
        mut description: String,
    ) -> (bool, &'static str) {
        if cancel.is_cancelled() {
            return (false, "canceled");
        }
        let eligible = self.matches(params);
        if eligible && self.granted {
            return (true, "turn");
        }
        let options = if eligible {
            description.push_str("\n批准本轮全部命令后，该成员本轮后续普通命令可在沙箱外执行，无需逐条确认。重试或换阶段后失效。");
            [
                ("approve_once", "仅批准本次"),
                (APPROVE_TURN, "批准本轮全部命令"),
                ("reject", "拒绝"),
            ]
            .into_iter()
            .map(|(id, label)| PromptOption {
                id: id.into(),
                label: label.into(),
                description: String::new(),
            })
            .collect()
        } else {
            Vec::new()
        };
        let decision = ask_user_interaction(
            events,
            "approval",
            "codex_exec_command",
            params.clone(),
            description,
            options,
            cancel,
        )
        .await;
        if cancel.is_cancelled() || !decision.approved {
            return (false, "manual");
        }
        match decision.selected_option.as_deref() {
            None | Some("approve_once") => (true, "manual"),
            Some(APPROVE_TURN) if eligible => {
                self.granted = true;
                (true, "grant_turn")
            }
            _ => (false, "invalid_option"),
        }
    }
}

fn turn_policies(
    tokens: &[String],
    bmad: Option<&super::BmadTurn<'_>>,
) -> (&'static str, &'static str) {
    let configured = map_codex_policies(tokens);
    let Some(turn) = bmad else { return configured };
    if turn.extension.is_some()
        || !turn.agent.can_use_fs
        || configured.1 == "read-only"
        || tokens.iter().any(|s| s == "--sandbox=read-only")
        || tokens
            .windows(2)
            .any(|pair| matches!(pair[0].as_str(), "-s" | "--sandbox") && pair[1] == "read-only")
    {
        return ("never", "read-only");
    }
    match turn.stage {
        Stage::Build | Stage::Test if turn.agent.can_use_shell => configured,
        stage if stage.allows_file_write() => ("on-request", "workspace-write"),
        _ => ("never", "read-only"),
    }
}

fn serial_tool_specs(turn: Option<&super::BmadTurn<'_>>) -> Vec<Value> {
    let Some(turn) =
        turn.filter(|t| matches!(t.stage, Stage::Build | Stage::Test) && t.agent.can_use_serial)
    else {
        return Vec::new();
    };
    tools::tool_definitions_for_agent(turn.agent, turn.plugins)
        .into_iter()
        .map(|tool| tool["function"].clone())
        .filter(|f| {
            f["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("serial_"))
        })
        .map(|f| {
            json!({
                "type": "function", "name": f["name"], "description": f["description"],
                "inputSchema": f["parameters"]
            })
        })
        .collect()
}

async fn run_serial_tool(
    ctx: &CliTurnContext<'_>,
    turn: &super::BmadTurn<'_>,
    name: &str,
    args: &Value,
) -> (&'static str, String) {
    if !matches!(name, "serial_list_ports" | "serial_read_logs") {
        let decision = ask_user_interaction(
            &ctx.event_tx,
            "approval",
            name,
            args.clone(),
            tools::describe_tool_call(name, args),
            Vec::new(),
            &ctx.cancel,
        )
        .await;
        if !decision.approved {
            return ("rejected", "Serial operation not approved".into());
        }
    }
    if ctx.cancel.is_cancelled() {
        return ("rejected", "Turn canceled".into());
    }
    match tools::execute_tool(
        turn.workspace_id,
        ctx.workspace_root,
        turn.agent,
        turn.plugins,
        name,
        args,
    )
    .await
    {
        Ok(output) => ("completed", output),
        Err(error) => ("error", error.to_string()),
    }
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

pub(crate) async fn wait_for_response(
    lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    expected_id: i64,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Value> {
    let mut ignored = None;
    match wait_for_response_capturing(lines, expected_id, cancel, &mut ignored).await? {
        Ok(res) => Ok(res),
        Err(err) => Err(AiRoomError::Other(format!(
            "Codex app-server RPC error: {err}"
        ))),
    }
}

async fn wait_for_response_capturing(
    lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    expected_id: i64,
    cancel: &tokio_util::sync::CancellationToken,
    baseline_total: &mut Option<(u64, u64, u64)>,
) -> Result<std::result::Result<Value, Value>> {
    loop {
        let line = tokio::select! {
            _ = cancel.cancelled() => return Err(AiRoomError::Other("Codex app-server canceled".into())),
            res = lines.next_line() => res?,
        };
        let Some(raw) = line else {
            return Err(AiRoomError::Other(
                "Codex app-server closed unexpectedly".into(),
            ));
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if val.get("method").and_then(Value::as_str) == Some("thread/tokenUsage/updated") {
            let u = val
                .pointer("/params/tokenUsage")
                .or_else(|| val.get("params"))
                .unwrap_or(&Value::Null);
            if let Some(tot) = extract_codex_totals(u) {
                *baseline_total = Some(tot);
            }
            continue;
        }
        if val.get("id").and_then(Value::as_i64) == Some(expected_id) && val.get("method").is_none()
        {
            if let Some(err) = val.get("error") {
                return Ok(Err(err.clone()));
            }
            return Ok(Ok(val.get("result").cloned().unwrap_or(Value::Null)));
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
    let status = match item.get("status").and_then(Value::as_str) {
        Some("declined" | "rejected" | "denied") => "rejected",
        Some("cancelled" | "canceled" | "interrupted") => "canceled",
        Some("failed" | "error") => "error",
        _ if item
            .get("exitCode")
            .and_then(Value::as_i64)
            .is_some_and(|code| code != 0) =>
        {
            "error"
        }
        _ => status,
    };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_access_respects_stage_and_member_limits() {
        let mut data = serde_json::to_value(&crate::models::team_templates()[1]).unwrap();
        data["dm_room_id"] = json!("");
        data["created_at"] = json!("");
        let mut agent: crate::models::Agent = serde_json::from_value(data).unwrap();
        let serial = crate::plugins::PluginHost::new(std::path::Path::new("."),tokio::sync::broadcast::channel(1).0);
        let policies = |agent: &crate::models::Agent, stage, args: &str| {
            let turn = super::super::BmadTurn {
                extension: None,
                agent,
                stage,
                workspace_id: "workspace",
                plugins: &serial,
            };
            let tokens: Vec<_> = args.split_whitespace().map(str::to_string).collect();
            turn_policies(&tokens, Some(&turn))
        };
        let full = "--dangerously-bypass-approvals-and-sandbox";
        let read = ("never", "read-only");
        let workspace = ("on-request", "workspace-write");
        for stage in [
            Stage::Analyze,
            Stage::Business,
            Stage::Product,
            Stage::Design,
            Stage::Breakdown,
            Stage::Review,
        ] {
            assert_eq!(policies(&agent, stage, full), read);
        }
        assert_eq!(policies(&agent, Stage::UiDesign, full), workspace);
        for stage in [Stage::Build, Stage::Test] {
            assert_eq!(policies(&agent, stage, ""), workspace);
            assert_eq!(policies(&agent, stage, "--sandbox=read-only"), read);
            assert_eq!(
                policies(&agent, stage, &format!("{full} -s read-only")),
                read
            );
        }
        agent.can_use_shell = false;
        assert_eq!(policies(&agent, Stage::Build, full), workspace);
        assert_eq!(policies(&agent, Stage::Test, full), read);
        agent.can_use_shell = true;
        agent.can_use_fs = false;
        assert_eq!(policies(&agent, Stage::Build, full), read);
        assert_eq!(policies(&agent, Stage::Test, full), read);
    }

    #[test]
    fn only_ordinary_commands_in_the_current_turn_can_share_approval() {
        let mut scope = CommandApprovals {
            thread: "thread",
            turn: "turn",
            eligible: true,
            granted: true,
        };
        let params = json!({"threadId":"thread","turnId":"turn","command":"echo test"});
        assert!(scope.matches(&params));
        for (field, value) in [
            ("threadId", json!("other")),
            ("turnId", json!("other")),
            ("kind", json!("stdin")),
            ("command", json!(" ")),
            ("additionalPermissions", json!({})),
            ("networkApprovalContext", json!({})),
            ("availableDecisions", json!(["decline"])),
        ] {
            let mut request = params.clone();
            request[field] = value;
            assert!(!scope.matches(&request), "{field}");
        }
        scope.eligible = false;
        assert!(!scope.matches(&params));
    }
}

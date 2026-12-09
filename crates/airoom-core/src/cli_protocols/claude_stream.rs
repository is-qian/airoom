use super::{
    ask_user_interaction, build_cli_prompt, collect_prompt_images, effective_cli_tokens,
    effective_model, spawn_ndjson_cli, write_ndjson, CliTurnContext, CliTurnResult,
};
use crate::error::{AiRoomError, Result};
use crate::models::PromptOption;
use serde_json::{json, Value};

pub fn build_claude_stream_args(
    provider: &crate::models::ProviderConfig,
    model: &str,
    extra_cli_args: &str,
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

    args.extend(custom_tokens);
    args
}

pub(crate) async fn run_turn(ctx: CliTurnContext<'_>) -> Result<CliTurnResult> {
    let raw_bin = if ctx.provider.base_url.trim().is_empty() {
        "claude"
    } else {
        ctx.provider.base_url.trim()
    };

    let args = build_claude_stream_args(ctx.provider, ctx.model, ctx.extra_cli_args);
    let mut proc = spawn_ndjson_cli(raw_bin, &args, ctx.workspace_root, false)?;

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
    let mut final_result_text = String::new();
    let mut is_error = false;

    loop {
        let next_line = tokio::select! {
            _ = ctx.cancel.cancelled() => {
                let _ = proc.child.kill().await;
                return Err(AiRoomError::Other("Claude CLI canceled".into()));
            }
            line = proc.stdout_lines.next_line() => line?,
        };

        let Some(raw) = next_line else {
            break;
        };
        let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };

        let msg_type = msg.get("type").and_then(Value::as_str).unwrap_or("");
        match msg_type {
            "stream_event" => {
                if let Some(txt) = msg
                    .pointer("/event/delta/text")
                    .and_then(Value::as_str)
                {
                    if !txt.is_empty() {
                        streamed_text.push_str(txt);
                        let _ = ctx.delta_tx.send(txt.to_string());
                    }
                }
            }
            "assistant" => {
                if streamed_text.is_empty() {
                    if let Some(arr) = msg.pointer("/message/content").and_then(Value::as_array) {
                        let txt = arr
                            .iter()
                            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                            .filter_map(|b| b.get("text").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join("");
                        if !txt.is_empty() {
                            streamed_text.push_str(&txt);
                            let _ = ctx.delta_tx.send(txt);
                        }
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
                    let tool_name = req
                        .get("tool_name")
                        .and_then(Value::as_str)
                        .unwrap_or("Tool");
                    let input = req.get("input").cloned().unwrap_or(json!({}));

                    let response_payload = if tool_name == "AskUserQuestion" {
                        handle_claude_ask_user(&ctx, &input).await
                    } else {
                        let decision = ask_user_interaction(
                            &ctx.interaction_tx,
                            "approval",
                            tool_name,
                            input.clone(),
                            format!("Claude 请求调用工具 `{tool_name}`"),
                            Vec::new(),
                            &ctx.cancel,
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
                break;
            }
            _ => {}
        }
    }

    let _ = proc.child.kill().await;
    let stderr_text = proc.stderr_task.await.unwrap_or_default();

    let final_reply = if !final_result_text.is_empty() {
        if streamed_text.is_empty() && final_result_text != "[PASS]" {
            let _ = ctx.delta_tx.send(final_result_text.clone());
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
        tool_calls: Vec::new(),
    })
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
                &ctx.interaction_tx,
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

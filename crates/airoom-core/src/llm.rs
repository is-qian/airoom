use crate::error::{AiRoomError, Result};
use crate::models::{ContextMessageSnapshot, ProviderConfig, ProviderKind, TokenUsage};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct LlmImage {
    pub name: String,
    pub mime_type: String,
    pub abs_path: PathBuf,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<LlmToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip)]
    pub images: Vec<LlmImage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub call_type: String,
    pub function: LlmFunctionCall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmFunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone)]
pub struct LlmCompletion {
    pub content: String,
    pub tool_calls: Vec<LlmToolCall>,
    pub usage: Option<TokenUsage>,
    pub reasoning: String,
}

pub fn infer_context_window(provider_kind: &ProviderKind, model: &str) -> u64 {
    let lower = model.trim().to_ascii_lowercase();
    if lower.contains("gemini") || matches!(provider_kind, ProviderKind::AgyCli) {
        return 1_000_000;
    }
    if lower.contains("claude")
        || lower.contains("sonnet")
        || lower.contains("opus")
        || lower.contains("haiku")
        || matches!(provider_kind, ProviderKind::ClaudeCli)
    {
        return 200_000;
    }
    if lower.contains("gpt-5")
        || lower.contains("gpt-4.1")
        || lower.contains("o3")
        || lower.contains("o4")
        || lower.contains("codex")
        || matches!(provider_kind, ProviderKind::CodexCli)
    {
        return 200_000;
    }
    128_000
}

pub fn estimate_text_tokens(text: &str) -> u64 {
    if text.is_empty() {
        return 0;
    }
    let mut ascii_chars = 0u64;
    let mut non_ascii_chars = 0u64;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii_chars += 1;
        } else {
            non_ascii_chars += 1;
        }
    }
    let est = ascii_chars.div_ceil(4) + (non_ascii_chars * 2).div_ceil(3);
    est.max(1)
}

pub fn build_context_snapshot(messages: &[LlmMessage]) -> Vec<ContextMessageSnapshot> {
    messages
        .iter()
        .map(|m| {
            let content = m.content.clone().unwrap_or_default();
            let tool_calls_summary = m.tool_calls.as_ref().map(|tcs| {
                tcs.iter()
                    .map(|t| format!("{}({})", t.function.name, t.function.arguments))
                    .collect::<Vec<_>>()
                    .join("; ")
            });
            let image_names: Vec<String> = m.images.iter().map(|i| i.name.clone()).collect();
            let mut est = estimate_text_tokens(&content) + 4;
            if let Some(ref tc) = tool_calls_summary {
                est += estimate_text_tokens(tc);
            }
            est += (image_names.len() as u64) * 256;
            ContextMessageSnapshot {
                role: m.role.clone(),
                content,
                tool_calls_summary,
                image_names,
                estimated_tokens: est,
            }
        })
        .collect()
}

pub fn finalize_token_usage(
    reported: Option<TokenUsage>,
    context_messages: &[ContextMessageSnapshot],
    output_text: &str,
    provider_kind: &ProviderKind,
    model: &str,
) -> TokenUsage {
    let default_window = infer_context_window(provider_kind, model);
    if let Some(mut u) = reported {
        if u.context_window == 0 {
            u.context_window = default_window;
        }
        if u.total_tokens == 0 {
            u.total_tokens = u.input_tokens + u.output_tokens;
        }
        return u;
    }
    let input_tokens: u64 = context_messages.iter().map(|m| m.estimated_tokens).sum();
    let output_tokens = estimate_text_tokens(output_text);
    TokenUsage {
        input_tokens,
        output_tokens,
        cached_input_tokens: 0,
        total_tokens: input_tokens + output_tokens,
        context_window: default_window,
        is_estimated: true,
        ..Default::default()
    }
}

pub async fn complete_chat(
    provider: &ProviderConfig,
    model: &str,
    extra_cli_args: &str,
    workspace_root: &Path,
    messages: &[LlmMessage],
    tools: &[Value],
    delta_tx: mpsc::UnboundedSender<String>,
    cancel: CancellationToken,
) -> Result<LlmCompletion> {
    match provider.kind {
        ProviderKind::CodexCli => {
            codex_cli_complete(
                provider,
                model,
                extra_cli_args,
                workspace_root,
                messages,
                delta_tx,
                cancel,
            )
            .await
        }
        ProviderKind::ClaudeCli => {
            claude_cli_complete(
                provider,
                model,
                extra_cli_args,
                workspace_root,
                messages,
                delta_tx,
                cancel,
            )
            .await
        }
        ProviderKind::AgyCli => {
            agy_cli_complete(
                provider,
                model,
                extra_cli_args,
                workspace_root,
                messages,
                delta_tx,
                cancel,
            )
            .await
        }
        ProviderKind::Mock | ProviderKind::OpenAiCompatible => {
            complete_api_chat(provider, model, "", messages, tools, delta_tx, cancel).await
        }
    }
}

fn build_openai_messages_json(messages: &[LlmMessage]) -> Vec<Value> {
    messages
        .iter()
        .map(|msg| {
            if msg.images.is_empty() {
                return serde_json::to_value(msg).unwrap_or(Value::Null);
            }
            let mut parts: Vec<Value> = Vec::new();
            if let Some(ref txt) = msg.content {
                if !txt.is_empty() {
                    parts.push(json!({ "type": "text", "text": txt }));
                }
            }
            for img in &msg.images {
                parts.push(json!({
                    "type": "image_url",
                    "image_url": {
                        "url": format!("data:{};base64,{}", img.mime_type, img.data_base64)
                    }
                }));
            }
            let mut obj = serde_json::Map::new();
            obj.insert("role".to_string(), Value::String(msg.role.clone()));
            obj.insert("content".to_string(), Value::Array(parts));
            if let Some(ref name) = msg.name {
                obj.insert("name".to_string(), Value::String(name.clone()));
            }
            Value::Object(obj)
        })
        .collect()
}

pub(crate) async fn complete_api_chat(
    provider: &ProviderConfig,
    model: &str,
    reasoning_effort: &str,
    messages: &[LlmMessage],
    tools: &[Value],
    delta_tx: mpsc::UnboundedSender<String>,
    cancel: CancellationToken,
) -> Result<LlmCompletion> {
    match provider.kind {
        ProviderKind::Mock => return mock_complete(messages, tools, delta_tx, cancel).await,
        ProviderKind::OpenAiCompatible => {}
        _ => return Err(AiRoomError::InvalidInput("Not an API provider".into())),
    }
    let base = provider.base_url.trim_end_matches('/');
    let url = format!("{base}/chat/completions");

    let serialized_messages = build_openai_messages_json(messages);
    let effective_model = if model.is_empty() {
        &provider.default_model
    } else {
        model
    };
    let mut body = json!({
        "model": effective_model,
        "messages": serialized_messages,
        "stream": true,
        "stream_options": { "include_usage": true }
    });
    if !reasoning_effort.is_empty() {
        body["reasoning_effort"] = json!(reasoning_effort);
    }
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools.to_vec());
    }

    let client = reqwest::Client::new();
    let send_req = |payload: &Value| {
        let mut req = client.post(&url).json(payload);
        if !provider.api_key.trim().is_empty() {
            req = req.bearer_auth(provider.api_key.trim());
        }
        req.send()
    };

    let mut resp = tokio::select! {
        _ = cancel.cancelled() => return Err(AiRoomError::Other("Generation canceled".into())),
        res = send_req(&body) => res?,
    };

    if resp.status().as_u16() == 400 {
        let err_body = resp.text().await.unwrap_or_default();
        if err_body.contains("stream_options") {
            body.as_object_mut().map(|m| m.remove("stream_options"));
            resp = tokio::select! {
                _ = cancel.cancelled() => return Err(AiRoomError::Other("Generation canceled".into())),
                res = send_req(&body) => res?,
            };
        } else {
            return Err(AiRoomError::Other(format!("LLM API HTTP 400: {err_body}")));
        }
    }

    if !resp.status().is_success() {
        let status = resp.status();
        let err_body = resp.text().await.unwrap_or_default();
        return Err(AiRoomError::Other(format!(
            "LLM API HTTP {status}: {err_body}"
        )));
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();
    let mut full_content = String::new();
    let mut reasoning = String::new();
    let mut reported_usage: Option<TokenUsage> = None;
    let mut tc_acc: Vec<(String, String, String)> = Vec::new(); // (id, name, args)

    loop {
        let next_chunk = tokio::select! {
            _ = cancel.cancelled() => return Err(AiRoomError::Other("Generation canceled".into())),
            chunk = stream.next() => chunk,
        };
        let Some(chunk_res) = next_chunk else {
            break;
        };
        let bytes = chunk_res?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim().to_string();
            buffer.drain(..=pos);
            if !line.starts_with("data:") {
                continue;
            }
            let data = line.trim_start_matches("data:").trim();
            if data == "[DONE]" {
                break;
            }
            let Ok(val) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            if let Some(u) = val.get("usage").filter(|u| u.is_object()) {
                let input_tokens = u
                    .get("prompt_tokens")
                    .or_else(|| u.get("input_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let output_tokens = u
                    .get("completion_tokens")
                    .or_else(|| u.get("output_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let cached = u
                    .pointer("/prompt_tokens_details/cached_tokens")
                    .or_else(|| u.pointer("/input_tokens_details/cached_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let total_tokens = u
                    .get("total_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(input_tokens + output_tokens);
                if input_tokens > 0 || output_tokens > 0 || total_tokens > 0 {
                    reported_usage = Some(TokenUsage {
                        input_tokens,
                        output_tokens,
                        cached_input_tokens: cached,
                        total_tokens,
                        context_window: infer_context_window(&provider.kind, effective_model),
                        cost_usd: u.get("cost_usd").and_then(Value::as_f64).filter(|c| *c >= 0.0),
                        ..Default::default()
                    });
                }
            }
            let Some(delta) = val
                .get("choices")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("delta"))
            else {
                continue;
            };

            if let Some(reason_txt) = delta
                .get("reasoning_content")
                .or_else(|| delta.get("reasoning"))
                .and_then(|v| v.as_str())
            {
                if !reason_txt.is_empty() {
                    reasoning.push_str(reason_txt);
                }
            }

            if let Some(txt) = delta.get("content").and_then(|v| v.as_str()) {
                if !txt.is_empty() {
                    full_content.push_str(txt);
                    let _ = delta_tx.send(txt.to_string());
                }
            }

            if let Some(tcs) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                for tc in tcs {
                    let idx = tc.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    while tc_acc.len() <= idx {
                        tc_acc.push((String::new(), String::new(), String::new()));
                    }
                    if let Some(id) = tc.get("id").and_then(|v| v.as_str()) {
                        tc_acc[idx].0.push_str(id);
                    }
                    if let Some(func) = tc.get("function") {
                        if let Some(name) = func.get("name").and_then(|v| v.as_str()) {
                            tc_acc[idx].1.push_str(name);
                        }
                        if let Some(args) = func.get("arguments").and_then(|v| v.as_str()) {
                            tc_acc[idx].2.push_str(args);
                        }
                    }
                }
            }
        }
    }

    let tool_calls = tc_acc
        .into_iter()
        .filter(|(_, name, _)| !name.is_empty())
        .enumerate()
        .map(|(i, (id, name, args))| LlmToolCall {
            id: if id.is_empty() {
                format!("call_{i}")
            } else {
                id
            },
            call_type: "function".to_string(),
            function: LlmFunctionCall {
                name,
                arguments: if args.is_empty() {
                    "{}".to_string()
                } else {
                    args
                },
            },
        })
        .collect();

    Ok(LlmCompletion {
        content: full_content,
        tool_calls,
        usage: reported_usage,
        reasoning,
    })
}

pub(crate) async fn mock_bmad(
    task: &crate::bmad::Task,
    tx: mpsc::UnboundedSender<String>,
    cancel: &CancellationToken,
) -> Result<LlmCompletion> {
    use crate::bmad::Stage::*;
    let summary = match task.stage() {
        Plugin(i) => format!("{} · 模拟插件阶段交接，未执行实际操作。", task.spec.plugin_stages[i].id),
        Specialist(i) => format!("{} · 模拟专业分析交接，未执行实际检查。", task.spec.specialist_roles[i]),
        Business => "业务分析 · 模拟核对业务场景和边界。".into(),
        Product => "产品规划 · 模拟梳理版本目标与验收指标。".into(),
        UiDesign => "界面预览 · 模拟设计交接，未生成实际图片。请确认是否继续演示。".into(),
        Breakdown => "任务拆分 · 模拟梳理交付顺序和依赖。".into(),
        Analyze => format!("需求分析 · 需核对 {} 条验收标准。", task.spec.criteria.len()),
        Design => "方案设计 · 建议先覆盖正常流程，再验证异常和恢复。请确认是否继续演示。".into(),
        Build => "开发实现 · 已模拟开发交接，没有修改文件或执行测试。".into(),
        Test => "测试验收 · 已模拟测试交接，没有执行实际测试。".into(),
        Review => "审查 · 已模拟审查交接，没有检查实际代码或验证结果。".into(),
    };
    let content = format!("【BMAD 演示】{summary}\n[BMAD_OK]");
    stream_mock_text(&content, &tx, cancel).await?;
    Ok(LlmCompletion {
        content, tool_calls: Vec::new(), usage: None, reasoning: String::new(),
    })
}

async fn mock_complete(
    messages: &[LlmMessage],
    tools: &[Value],
    delta_tx: mpsc::UnboundedSender<String>,
    cancel: CancellationToken,
) -> Result<LlmCompletion> {
    let sys_prompt = messages
        .first()
        .and_then(|m| m.content.as_deref())
        .unwrap_or("");
    let is_architect = sys_prompt.contains("Alice") || sys_prompt.contains("Winston");
    let is_serial_tester = sys_prompt.contains("Bob") || sys_prompt.contains("Amelia");
    let last_msg = messages.last();

    // If we just received a tool result, summarize it clearly
    if let Some(msg) = last_msg {
        if msg.role == "tool" {
            let tool_out = msg.content.as_deref().unwrap_or("");
            let reply = if is_serial_tester {
                let architect = if sys_prompt.contains("Amelia") { "@Winston" } else { "@Alice" };
                format!(
                    "已通过主机工具拿到结果：\n```text\n{}\n```\n{} 请结合这个输出继续分析下一步。",
                    tool_out.chars().take(500).collect::<String>(),
                    architect
                )
            } else {
                format!(
                    "已查看工具返回信息：\n```text\n{}\n```\n目前状态正常，等待你的进一步指示。",
                    tool_out.chars().take(500).collect::<String>()
                )
            };
            stream_mock_text(&reply, &delta_tx, &cancel).await?;
            return Ok(LlmCompletion {
                content: reply,
                tool_calls: Vec::new(),
                usage: None,
                reasoning: String::new(),
            });
        }
    }

    let last_user_msg = messages.iter().rev().find(|m| m.role == "user");
    let user_text = last_user_msg
        .and_then(|m| m.content.as_deref())
        .unwrap_or("");
    let last_user_images = last_user_msg.map(|m| m.images.as_slice()).unwrap_or(&[]);

    if !last_user_images.is_empty() && !user_text.contains("[Alice]:") && !user_text.contains("[Bob]:") {
        let names = last_user_images
            .iter()
            .map(|img| format!("`{}` ({})", img.name, img.mime_type))
            .collect::<Vec<_>>()
            .join(", ");
        let reply = format!(
            "Received {} attached image(s): {}. (Running in Local Mock mode — switch to an OpenAI-compatible vision model, Codex CLI, Claude CLI, or Agy CLI to inspect visual contents.)",
            last_user_images.len(),
            names
        );
        stream_mock_text(&reply, &delta_tx, &cancel).await?;
        return Ok(LlmCompletion {
            content: reply,
            tool_calls: Vec::new(),
            usage: None,
            reasoning: String::new(),
        });
    }

    let has_tool = |name: &str| {
        tools.iter().any(|t| {
            t.get("function")
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str())
                == Some(name)
        })
    };

    // Simulate realistic tool calls in Mock mode when user asks about serial / files / write
    if (user_text.contains("串口") || user_text.contains("serial"))
        && is_serial_tester
        && !user_text.contains("[Bob]:")
        && !user_text.contains("[Amelia]:")
    {
        if user_text.contains("发送") && has_tool("serial_write") {
            return Ok(LlmCompletion {
                content: "收到，我准备向串口发送测试指令（会先请求你的审批确认）。".to_string(),
                tool_calls: vec![LlmToolCall {
                    id: "mock_tc_serial_write".to_string(),
                    call_type: "function".to_string(),
                    function: LlmFunctionCall {
                        name: "serial_write".to_string(),
                        arguments: json!({
                            "data": "AT+INFO",
                            "hex_mode": false,
                            "append_newline": true
                        })
                        .to_string(),
                    },
                }],
                usage: None,
                reasoning: String::new(),
            });
        }
        if has_tool("serial_list_ports") {
            return Ok(LlmCompletion {
                content: "我先扫描一下当前主机上连接的串口设备：".to_string(),
                tool_calls: vec![LlmToolCall {
                    id: "mock_tc_list_ports".to_string(),
                    call_type: "function".to_string(),
                    function: LlmFunctionCall {
                        name: "serial_list_ports".to_string(),
                        arguments: "{}".to_string(),
                    },
                }],
                usage: None,
                reasoning: String::new(),
            });
        }
    }

    if (user_text.contains("目录") || user_text.contains("文件"))
        && is_architect
        && has_tool("list_dir")
        && !user_text.contains("[Alice]:")
        && !user_text.contains("[Winston]:")
    {
        return Ok(LlmCompletion {
            content: "我先查看当前项目工作区的文件列表：".to_string(),
            tool_calls: vec![LlmToolCall {
                id: "mock_tc_list_dir".to_string(),
                call_type: "function".to_string(),
                function: LlmFunctionCall {
                    name: "list_dir".to_string(),
                    arguments: json!({ "path": "" }).to_string(),
                },
            }],
            usage: None,
            reasoning: String::new(),
        });
    }

    // Check if an agent already spoke in the immediately preceding turn without mentioning this agent
    let last_line = user_text.lines().last().unwrap_or("");
    let reply = if sys_prompt.contains("Alice") {
        if last_line.starts_with("[Bob]:") && !last_line.contains("@Alice") {
            "[PASS]".to_string()
        } else {
            "收到！从架构角度，我建议先确认当前工作区代码结构，再由 @Bob 检查主机串口设备连接情况。".to_string()
        }
    } else if sys_prompt.contains("Bob") {
        if last_line.starts_with("[Carol]:") && !last_line.contains("@Bob") {
            "[PASS]".to_string()
        } else {
            "明白，硬件与串口这边我随时待命。如果需要枚举主机串口或发送指令，可以直接告诉我或点右侧串口面板连接。".to_string()
        }
    } else if sys_prompt.contains("Winston") {
        "收到！从架构角度，我建议先确认当前工作区代码结构，再由 @Amelia 检查主机串口设备连接情况。".to_string()
    } else if sys_prompt.contains("Amelia") {
        "明白，硬件与串口这边我随时待命。如果需要枚举主机串口或发送指令，可以直接告诉我或点右侧串口面板连接。".to_string()
    } else if sys_prompt.contains("Carol") {
        if last_line.starts_with("[Alice]:")
            || last_line.starts_with("[Bob]:")
            || last_line.starts_with("[Winston]:")
            || last_line.starts_with("[Amelia]:")
        {
            "我已记录当前进展：1) 已明确分工；2) 下一步确认代码与串口状态。请在右上角「模型设置」中配置你的真实 API Key（或本地 Ollama）以启用完整大模型能力。".to_string()
        } else {
            "[PASS]".to_string()
        }
    } else {
        format!(
            "收到你的指令：「{}」。当前运行在本地演示模式（Mock），可在设置中切换到真实大模型（Ollama / OpenAI / DeepSeek 等）。",
            user_text.chars().take(60).collect::<String>()
        )
    };

    if reply != "[PASS]" {
        stream_mock_text(&reply, &delta_tx, &cancel).await?;
    }

    Ok(LlmCompletion {
        content: reply,
        tool_calls: Vec::new(),
        usage: None,
        reasoning: String::new(),
    })
}

pub fn build_codex_exec_args(
    provider: &ProviderConfig,
    model: &str,
    extra_cli_args: &str,
    workspace_root: &Path,
    output_file: &Path,
) -> Vec<String> {
    let mut args = vec![
        "exec".to_string(),
        "--skip-git-repo-check".to_string(),
        "--cd".to_string(),
        workspace_root.to_string_lossy().to_string(),
    ];

    let raw_extra = if !extra_cli_args.trim().is_empty() {
        extra_cli_args.trim()
    } else {
        provider.cli_args.trim()
    };
    let custom_tokens: Vec<String> = split_cli_tokens(raw_extra);
    let has_explicit_model = custom_tokens
        .iter()
        .any(|t| t == "--model" || t == "-m" || t.starts_with("--model="));

    let effective_model = if model.trim().is_empty() {
        provider.default_model.trim()
    } else {
        model.trim()
    };
    if !effective_model.is_empty() && !has_explicit_model {
        args.push("--model".to_string());
        args.push(effective_model.to_string());
    }

    args.extend(custom_tokens);
    args.push("--output-last-message".to_string());
    args.push(output_file.to_string_lossy().to_string());
    args.push("-".to_string());
    args
}

async fn codex_cli_complete(
    provider: &ProviderConfig,
    model: &str,
    extra_cli_args: &str,
    workspace_root: &Path,
    messages: &[LlmMessage],
    delta_tx: mpsc::UnboundedSender<String>,
    cancel: CancellationToken,
) -> Result<LlmCompletion> {
    let raw_bin = if provider.base_url.trim().is_empty() {
        "codex"
    } else {
        provider.base_url.trim()
    };

    let tmp_out = std::env::temp_dir().join(format!("airoom-codex-{}.txt", Uuid::new_v4()));
    let args = build_codex_exec_args(provider, model, extra_cli_args, workspace_root, &tmp_out);
    let prompt = format_messages_for_cli(messages);

    let child_path = build_augmented_path().await;
    let (resolved_bin, managed_pkg_root) = resolve_codex_executable(raw_bin, &child_path);
    let mut extra_env = Vec::new();
    if let Some(root) = managed_pkg_root {
        extra_env.push((
            "CODEX_MANAGED_PACKAGE_ROOT".to_string(),
            root.to_string_lossy().to_string(),
        ));
        extra_env.push(("CODEX_MANAGED_BY_NPM".to_string(), "1".to_string()));
    }

    let (status, out_text, err_text) = run_cli_subprocess(
        "Codex CLI",
        &resolved_bin,
        &args,
        workspace_root,
        &child_path,
        &extra_env,
        &prompt,
        &cancel,
    )
    .await
    .map_err(|e| {
        let _ = std::fs::remove_file(&tmp_out);
        e
    })?;

    let last_msg = std::fs::read_to_string(&tmp_out).unwrap_or_default();
    let _ = std::fs::remove_file(&tmp_out);

    let final_reply = if !last_msg.trim().is_empty() {
        last_msg.trim().to_string()
    } else if !out_text.trim().is_empty() {
        out_text.trim().to_string()
    } else {
        String::new()
    };

    finish_cli_completion("Codex CLI", status, final_reply, &out_text, &err_text, delta_tx)
}

pub fn build_claude_exec_args(
    provider: &ProviderConfig,
    model: &str,
    extra_cli_args: &str,
) -> Vec<String> {
    let mut args = vec![
        "--print".to_string(),
        "--output-format".to_string(),
        "json".to_string(),
    ];
    append_model_and_extra_args(&mut args, provider, model, extra_cli_args);
    args
}

pub fn build_agy_exec_args(
    provider: &ProviderConfig,
    model: &str,
    extra_cli_args: &str,
    workspace_root: &Path,
) -> Vec<String> {
    let mut args = vec![
        "--print".to_string(),
        "--output-format".to_string(),
        "text".to_string(),
        "--add-dir".to_string(),
        workspace_root.to_string_lossy().to_string(),
    ];
    append_model_and_extra_args(&mut args, provider, model, extra_cli_args);
    args
}

fn append_model_and_extra_args(
    args: &mut Vec<String>,
    provider: &ProviderConfig,
    model: &str,
    extra_cli_args: &str,
) {
    let raw_extra = if !extra_cli_args.trim().is_empty() {
        extra_cli_args.trim()
    } else {
        provider.cli_args.trim()
    };
    let custom_tokens = split_cli_tokens(raw_extra);
    let has_explicit_model = custom_tokens
        .iter()
        .any(|token| token == "--model" || token == "-m" || token.starts_with("--model="));
    let effective_model = if model.trim().is_empty() {
        provider.default_model.trim()
    } else {
        model.trim()
    };
    if !effective_model.is_empty() && !has_explicit_model {
        args.push("--model".to_string());
        args.push(effective_model.to_string());
    }
    args.extend(custom_tokens);
}

pub fn parse_claude_json_output(output: &str) -> Result<String> {
    let value: Value = serde_json::from_str(output.trim()).map_err(|e| {
        AiRoomError::Other(format!("无法解析 Claude CLI JSON 输出: {e}; 原始输出: {}", output.trim()))
    })?;
    let result = value
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if value.get("is_error").and_then(Value::as_bool) == Some(true) {
        return Err(AiRoomError::Other(format!(
            "Claude CLI 执行失败: {}",
            if result.is_empty() { "未知错误" } else { &result }
        )));
    }
    Ok(result)
}

async fn claude_cli_complete(
    provider: &ProviderConfig,
    model: &str,
    extra_cli_args: &str,
    workspace_root: &Path,
    messages: &[LlmMessage],
    delta_tx: mpsc::UnboundedSender<String>,
    cancel: CancellationToken,
) -> Result<LlmCompletion> {
    let raw_bin = if provider.base_url.trim().is_empty() {
        "claude"
    } else {
        provider.base_url.trim()
    };
    let args = build_claude_exec_args(provider, model, extra_cli_args);
    let prompt = format_messages_for_cli(messages);
    let child_path = build_augmented_path().await;
    let resolved_bin = resolve_plain_executable(raw_bin, &child_path);

    let (status, out_text, err_text) = run_cli_subprocess(
        "Claude CLI",
        &resolved_bin,
        &args,
        workspace_root,
        &child_path,
        &[],
        &prompt,
        &cancel,
    )
    .await?;

    if !status.success() {
        let detail = pick_cli_error_detail(&out_text, &err_text);
        return Err(AiRoomError::Other(format!(
            "Claude CLI 执行失败 (exit {:?}): {detail}",
            status.code()
        )));
    }

    let final_reply = parse_claude_json_output(&out_text)?;
    if final_reply != "[PASS]" && !final_reply.is_empty() {
        let _ = delta_tx.send(final_reply.clone());
    }
    Ok(LlmCompletion {
        content: final_reply,
        tool_calls: Vec::new(),
        usage: None,
        reasoning: String::new(),
    })
}

async fn agy_cli_complete(
    provider: &ProviderConfig,
    model: &str,
    extra_cli_args: &str,
    workspace_root: &Path,
    messages: &[LlmMessage],
    delta_tx: mpsc::UnboundedSender<String>,
    cancel: CancellationToken,
) -> Result<LlmCompletion> {
    let raw_bin = if provider.base_url.trim().is_empty() {
        "agy"
    } else {
        provider.base_url.trim()
    };
    let args = build_agy_exec_args(provider, model, extra_cli_args, workspace_root);
    let prompt = format_messages_for_cli(messages);
    let child_path = build_augmented_path().await;
    let resolved_bin = resolve_plain_executable(raw_bin, &child_path);

    let (status, out_text, err_text) = run_cli_subprocess(
        "Agy CLI",
        &resolved_bin,
        &args,
        workspace_root,
        &child_path,
        &[],
        &prompt,
        &cancel,
    )
    .await?;

    let final_reply = out_text.trim().to_string();
    finish_cli_completion("Agy CLI", status, final_reply, &out_text, &err_text, delta_tx)
}

fn resolve_plain_executable(raw_bin: &str, search_path: &str) -> PathBuf {
    if Path::new(raw_bin).is_absolute() || raw_bin.contains('/') || raw_bin.contains('\\') {
        PathBuf::from(raw_bin)
    } else {
        find_in_path(raw_bin, search_path).unwrap_or_else(|| PathBuf::from(raw_bin))
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_cli_subprocess(
    label: &str,
    bin: &Path,
    args: &[String],
    workspace_root: &Path,
    child_path: &str,
    extra_env: &[(String, String)],
    stdin_prompt: &str,
    cancel: &CancellationToken,
) -> Result<(std::process::ExitStatus, String, String)> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .current_dir(workspace_root)
        .env("PATH", child_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for var in crate::web::SYSTEMD_SERVICE_ENV_VARS {
        cmd.env_remove(var);
    }

    for (k, v) in extra_env {
        cmd.env(k, v);
    }

    let mut child = cmd.spawn().map_err(|e| {
        AiRoomError::Other(format!(
            "无法启动本地 CLI 命令 `{}`: {e}（请确认已安装且在 PATH 中）",
            bin.display()
        ))
    })?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(stdin_prompt.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }

    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut stream) = stdout {
            let _ = stream.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).to_string()
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut stream) = stderr {
            let _ = stream.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).to_string()
    });

    let status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            return Err(AiRoomError::Other(format!("{label} execution canceled")));
        }
        res = child.wait() => res?,
    };
    let out_text = stdout_task.await.unwrap_or_default();
    let err_text = stderr_task.await.unwrap_or_default();
    Ok((status, out_text, err_text))
}

fn pick_cli_error_detail<'a>(out_text: &'a str, err_text: &'a str) -> &'a str {
    if !err_text.trim().is_empty() {
        err_text.trim()
    } else if !out_text.trim().is_empty() {
        out_text.trim()
    } else {
        "未知错误"
    }
}

fn finish_cli_completion(
    label: &str,
    status: std::process::ExitStatus,
    final_reply: String,
    out_text: &str,
    err_text: &str,
    delta_tx: mpsc::UnboundedSender<String>,
) -> Result<LlmCompletion> {
    if !status.success() && final_reply.is_empty() {
        let detail = pick_cli_error_detail(out_text, err_text);
        return Err(AiRoomError::Other(format!(
            "{label} 执行失败 (exit {:?}): {detail}",
            status.code()
        )));
    }

    if final_reply != "[PASS]" && !final_reply.is_empty() {
        let _ = delta_tx.send(final_reply.clone());
    }
    Ok(LlmCompletion {
        content: final_reply,
        tool_calls: Vec::new(),
        usage: None,
        reasoning: String::new(),
    })
}

pub(crate) fn format_messages_for_cli(messages: &[LlmMessage]) -> String {
    let mut parts = Vec::new();
    for m in messages {
        if let Some(ref c) = m.content {
            match m.role.as_str() {
                "system" => parts.push(format!("[系统角色与上下文]\n{c}")),
                "assistant" => parts.push(format!("[你之前的回复]\n{c}")),
                _ => parts.push(c.clone()),
            }
        }
    }
    parts.join("\n\n---\n\n")
}

pub(crate) fn split_cli_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in input.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => quote = Some(ch),
            (None, c) if c.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            (None, c) => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub(crate) async fn build_augmented_path() -> String {
    let cur_path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs_list: Vec<PathBuf> = Vec::new();
    if let Some(terminal_path) = terminal_path().await {
        extend_path_dirs(&mut dirs_list, &terminal_path);
    }
    if let Some(home) = dirs::home_dir() {
        push_unique_dir(&mut dirs_list, home.join(".local/bin"));
        push_unique_dir(&mut dirs_list, home.join(".npm-global/bin"));
        push_unique_dir(&mut dirs_list, home.join(".bun/bin"));
    }
    #[cfg(target_os = "macos")]
    {
        push_unique_dir(&mut dirs_list, PathBuf::from("/opt/homebrew/bin"));
        push_unique_dir(&mut dirs_list, PathBuf::from("/opt/homebrew/sbin"));
        push_unique_dir(&mut dirs_list, PathBuf::from("/usr/local/bin"));
    }
    extend_path_dirs(&mut dirs_list, &cur_path);
    std::env::join_paths(&dirs_list)
        .map(|joined| joined.to_string_lossy().to_string())
        .unwrap_or_else(|_| cur_path.to_string_lossy().to_string())
}

fn push_unique_dir(dirs_list: &mut Vec<PathBuf>, dir: PathBuf) {
    if !dirs_list.contains(&dir) {
        dirs_list.push(dir);
    }
}

fn extend_path_dirs(dirs_list: &mut Vec<PathBuf>, path: &OsString) {
    for existing in std::env::split_paths(path) {
        push_unique_dir(dirs_list, existing);
    }
}

#[cfg(unix)]
static TERMINAL_PATH: tokio::sync::OnceCell<Option<OsString>> =
    tokio::sync::OnceCell::const_new();

#[cfg(unix)]
async fn terminal_path() -> Option<OsString> {
    TERMINAL_PATH
        .get_or_init(|| async {
            tokio::time::timeout(
                std::time::Duration::from_secs(3),
                discover_terminal_path(),
            )
            .await
            .ok()
            .flatten()
        })
        .await
        .clone()
}

#[cfg(unix)]
async fn discover_terminal_path() -> Option<OsString> {
    let mut shells = Vec::new();
    if let Some(shell) = std::env::var_os("SHELL") {
        let shell = PathBuf::from(shell);
        if matches!(
            shell.file_name().and_then(|name| name.to_str()),
            Some("bash" | "zsh" | "sh")
        ) {
            shells.push(shell);
        }
    }
    for fallback in ["/bin/bash", "/bin/zsh", "/bin/sh"] {
        let fallback = PathBuf::from(fallback);
        if !shells.contains(&fallback) {
            shells.push(fallback);
        }
    }
    for shell in shells {
        if let Some(path) = path_from_shell(&shell).await {
            return Some(path);
        }
    }
    None
}

#[cfg(not(unix))]
async fn terminal_path() -> Option<OsString> {
    None
}

#[cfg(unix)]
async fn path_from_shell(shell: &Path) -> Option<OsString> {
    // Interactive mode loads nvm from user rc files, whose commands and side effects are expected.
    let output = Command::new(shell)
        .arg("-ic")
        .arg("printf '\\n__AIROOM_PATH__%s\\n__AIROOM_PATH_END__\\n' \"$PATH\"")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_terminal_path(&output.stdout)
}

#[cfg(unix)]
fn parse_terminal_path(stdout: &[u8]) -> Option<OsString> {
    const START_MARKER: &str = "__AIROOM_PATH__";
    const END_MARKER: &str = "__AIROOM_PATH_END__";

    let stdout = std::str::from_utf8(stdout).ok()?;
    let start = stdout.rfind(START_MARKER)? + START_MARKER.len();
    let end = start + stdout.get(start..)?.find(END_MARKER)?;
    let path = stdout
        .get(start..end)?
        .trim_matches(|ch| matches!(ch, '\r' | '\n'));
    (!path.is_empty()).then(|| OsString::from(path))
}

/// Resolves `codex` (or an npm `codex.js` shim) directly to the native platform binary
/// when present, bypassing broken optional-dependency `package.json` checks in `codex.js`.
pub fn resolve_codex_executable(bin: &str, search_path: &str) -> (PathBuf, Option<PathBuf>) {
    let candidate = if Path::new(bin).is_absolute() || bin.contains('/') || bin.contains('\\') {
        PathBuf::from(bin)
    } else {
        find_in_path(bin, search_path).unwrap_or_else(|| PathBuf::from(bin))
    };

    let canonical = std::fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
    if canonical.file_name().and_then(|s| s.to_str()) == Some("codex.js") {
        // Expect `<pkg_root>/bin/codex.js`
        if let Some(bin_dir) = canonical.parent() {
            if let Some(pkg_root) = bin_dir.parent() {
                if let Some(native) = find_native_codex_in_pkg(pkg_root) {
                    return (native, Some(pkg_root.to_path_buf()));
                }
            }
        }
    }

    (candidate, None)
}

fn find_in_path(bin: &str, search_path: &str) -> Option<PathBuf> {
    for dir in std::env::split_paths(search_path) {
        let full = dir.join(bin);
        if full.is_file() {
            return Some(full);
        }
    }
    None
}

fn find_native_codex_in_pkg(pkg_root: &Path) -> Option<PathBuf> {
    let (pkg_arch_dir, triple) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => ("codex-linux-x64", "x86_64-unknown-linux-musl"),
        ("linux", "aarch64") => ("codex-linux-arm64", "aarch64-unknown-linux-musl"),
        ("macos", "aarch64") => ("codex-darwin-arm64", "aarch64-apple-darwin"),
        ("windows", "x86_64") => ("codex-win32-x64", "x86_64-pc-windows-msvc"),
        ("windows", "aarch64") => ("codex-win32-arm64", "aarch64-pc-windows-msvc"),
        _ => return None,
    };
    let exe_name = if cfg!(windows) { "codex.exe" } else { "codex" };

    let candidates = [
        pkg_root
            .join("node_modules")
            .join("@openai")
            .join(pkg_arch_dir)
            .join("vendor")
            .join(triple)
            .join("bin")
            .join(exe_name),
        pkg_root
            .join("vendor")
            .join(triple)
            .join("bin")
            .join(exe_name),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

async fn stream_mock_text(
    text: &str,
    delta_tx: &mpsc::UnboundedSender<String>,
    cancel: &CancellationToken,
) -> Result<()> {
    for chunk in text.chars().collect::<Vec<_>>().chunks(6) {
        if cancel.is_cancelled() {
            return Err(AiRoomError::Other("Generation canceled".into()));
        }
        let s: String = chunk.iter().collect();
        let _ = delta_tx.send(s);
        tokio::time::sleep(std::time::Duration::from_millis(12)).await;
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod path_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[tokio::test]
    async fn terminal_path_ignores_shell_startup_output() {
        let temp_dir = tempfile::tempdir().unwrap();
        let shell = temp_dir.path().join("fake-shell");
        std::fs::write(
            &shell,
            "#!/bin/sh\nprintf 'startup noise\\n'\nprintf '\\n__AIROOM_PATH__%s\\n__AIROOM_PATH_END__\\n' '/terminal/bin:/shared/bin'\n",
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&shell).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&shell, permissions).unwrap();

        assert_eq!(
            path_from_shell(&shell).await,
            Some(OsString::from("/terminal/bin:/shared/bin"))
        );
    }

    #[tokio::test]
    async fn shell_discovery_can_time_out_without_leaving_a_running_shell() {
        let temp_dir = tempfile::tempdir().unwrap();
        let shell = temp_dir.path().join("stuck-shell");
        std::fs::write(&shell, "#!/bin/sh\nsleep 30\n").unwrap();
        let mut permissions = std::fs::metadata(&shell).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&shell, permissions).unwrap();

        let started = std::time::Instant::now();
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            path_from_shell(&shell),
        )
        .await;

        assert!(result.is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn terminal_path_precedes_inherited_path_without_duplicates() {
        let mut dirs_list = Vec::new();
        extend_path_dirs(
            &mut dirs_list,
            &OsString::from("/terminal/bin:/shared/bin"),
        );
        extend_path_dirs(&mut dirs_list, &OsString::from("/app/bin:/shared/bin"));

        assert_eq!(
            dirs_list,
            vec![
                PathBuf::from("/terminal/bin"),
                PathBuf::from("/shared/bin"),
                PathBuf::from("/app/bin")
            ]
        );
    }
}

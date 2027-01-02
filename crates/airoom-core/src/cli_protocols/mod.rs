pub mod agy_acp;
pub mod claude_stream;
pub mod codex_app_server;
mod scoped_mcp;

use crate::error::{AiRoomError, Result};
use crate::llm::{
    build_augmented_path, format_messages_for_cli, infer_context_window, resolve_codex_executable,
    split_cli_tokens, LlmImage, LlmMessage,
};
use crate::models::{
    PromptOption, ProviderConfig, ProviderKind, TokenUsage, ToolCallRecord, TraceStep,
};
use chrono::Utc;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct InteractionDecision {
    pub approved: bool,
    pub selected_option: Option<String>,
}

#[derive(Debug)]
pub struct CliInteractionRequest {
    pub kind: String, // "approval" | "choice"
    pub tool_name: String,
    pub arguments: Value,
    pub description: String,
    pub options: Vec<PromptOption>,
    pub reply: oneshot::Sender<InteractionDecision>,
}

#[derive(Debug)]
pub enum CliEvent {
    Text(String),
    Tool(ToolCallRecord),
    Interaction(CliInteractionRequest),
    ReasoningDelta(String),
    StepUpsert { key: String, step: TraceStep },
    UsageUpdated(TokenUsage),
    ContextCompacted { detail: String },
}

pub struct BmadTurn<'a> {
    pub(crate) extension: Option<crate::orchestrator::ScopedQuery<'a>>,
    pub stage: crate::bmad::Stage,
    pub agent: &'a crate::models::Agent,
    pub workspace_id: &'a str,
    pub plugins: &'a crate::plugins::PluginHost,
}

pub struct CliTurnContext<'a> {
    pub plugins: &'a crate::plugins::PluginHost,
    pub chat_plugins: Vec<String>,
    pub bmad: Option<BmadTurn<'a>>,
    pub provider: &'a ProviderConfig,
    pub model: &'a str,
    pub extra_cli_args: &'a str,
    pub reasoning_effort: &'a str,
    pub workspace_root: &'a Path,
    pub messages: &'a [LlmMessage],
    pub event_tx: mpsc::Sender<CliEvent>,
    pub cancel: CancellationToken,
    /// History/memory tools for chat turns (None for BMAD tasks).
    pub memory: Option<crate::memory::MemoryService>,
    /// Claude `autoMemoryDirectory`; set only when Claude should own `MEMORY.md`.
    pub memory_dir: Option<PathBuf>,
    /// Existing CLI session id to resume (`None` starts a fresh session).
    pub resume_session_id: Option<&'a str>,
    /// Whether this turn should persist a resumable CLI session.
    pub persist_session: bool,
}

/// Memory MCP relay running for the lifetime of one CLI turn.
pub(crate) struct MemoryRelayTask(tokio::task::JoinHandle<()>);

impl Drop for MemoryRelayTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Starts serving right away, so CLIs that connect to MCP servers while the
/// session is still being created never wait on us.
pub(crate) fn spawn_memory_relay(
    relay: Option<crate::memory::service::McpRelay>,
    memory: Option<&crate::memory::MemoryService>,
) -> Option<MemoryRelayTask> {
    let (relay, memory) = (relay?, memory?.clone());
    Some(MemoryRelayTask(tokio::spawn(async move {
        let _ = relay.serve(&memory).await;
    })))
}

#[derive(Debug, Clone)]
pub struct CliTurnResult {
    pub content: String,
    pub tool_calls: Vec<ToolCallRecord>,
    pub cli_command: String,
    pub reasoning: String,
    pub usage: Option<TokenUsage>,
    pub stderr_log: String,
    /// CLI-assigned session/thread id for reuse on subsequent turns.
    pub session_id: Option<String>,
    /// True when the CLI compacted its own context during this turn.
    pub compacted: bool,
}

#[derive(Debug, Clone)]
pub enum CliTurnOutcome {
    Completed(CliTurnResult),
    /// Resuming an existing session failed before producing any output; caller
    /// should drop the cached session and retry with a full fresh context.
    ResumeFailed(String),
}

pub(crate) fn make_trace_step(kind: &str, title: &str, detail: &str, status: &str) -> TraceStep {
    TraceStep {
        timestamp: Utc::now().to_rfc3339(),
        kind: kind.to_string(),
        title: title.to_string(),
        detail: detail.to_string(),
        status: status.to_string(),
    }
}

pub(crate) async fn send_trace_step(
    ctx: &CliTurnContext<'_>,
    key: impl Into<String>,
    kind: &str,
    title: &str,
    detail: &str,
    status: &str,
) {
    let _ = ctx
        .event_tx
        .send(CliEvent::StepUpsert {
            key: key.into(),
            step: make_trace_step(kind, title, detail, status),
        })
        .await;
}

pub(crate) async fn update_reported_usage(
    ctx: &CliTurnContext<'_>,
    reported_usage: &mut Option<TokenUsage>,
    usage: TokenUsage,
) {
    let _ = ctx
        .event_tx
        .send(CliEvent::UsageUpdated(usage.clone()))
        .await;
    *reported_usage = Some(usage);
}

pub(crate) fn default_cli_usage(
    kind: &ProviderKind,
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    context_window: Option<u64>,
) -> TokenUsage {
    let cw = context_window
        .filter(|&w| w > 0)
        .unwrap_or_else(|| infer_context_window(kind, model));
    TokenUsage {
        input_tokens,
        output_tokens,
        cached_input_tokens,
        total_tokens: input_tokens + output_tokens,
        context_window: cw,
        ..Default::default()
    }
}

pub async fn run_bidirectional_cli_turn(ctx: CliTurnContext<'_>) -> Result<CliTurnOutcome> {
    match ctx.provider.kind {
        ProviderKind::CodexCli => codex_app_server::run_turn(ctx).await,
        ProviderKind::AgyCli => agy_acp::run_turn(ctx).await,
        ProviderKind::ClaudeCli => claude_stream::run_turn(ctx).await,
        _ => Err(AiRoomError::InvalidInput("Not a CLI provider".into())),
    }
}

pub(crate) fn effective_cli_tokens(provider: &ProviderConfig, extra_cli_args: &str) -> Vec<String> {
    let raw = if !extra_cli_args.trim().is_empty() {
        extra_cli_args.trim()
    } else {
        provider.cli_args.trim()
    };
    split_cli_tokens(raw)
}

pub(crate) fn effective_model(provider: &ProviderConfig, model: &str) -> String {
    if model.trim().is_empty() {
        provider.default_model.trim().to_string()
    } else {
        model.trim().to_string()
    }
}

pub(crate) fn build_cli_prompt(messages: &[LlmMessage]) -> String {
    format_messages_for_cli(messages)
}

pub(crate) fn collect_prompt_images(messages: &[LlmMessage]) -> Vec<&LlmImage> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for msg in messages {
        for img in &msg.images {
            if seen.insert(img.abs_path.clone()) {
                out.push(img);
            }
        }
    }
    if out.len() > 6 {
        out.split_off(out.len() - 6)
    } else {
        out
    }
}

pub(crate) fn find_executable(raw_bin: &str, search_path: &str) -> PathBuf {
    if Path::new(raw_bin).is_absolute() || raw_bin.contains('/') || raw_bin.contains('\\') {
        PathBuf::from(raw_bin)
    } else {
        for dir in std::env::split_paths(search_path) {
            let full = dir.join(raw_bin);
            if full.is_file() {
                return full;
            }
        }
        PathBuf::from(raw_bin)
    }
}

pub(crate) struct SpawnedCli {
    pub child: Child,
    pub stdin: ChildStdin,
    pub stdout_lines: Lines<BufReader<ChildStdout>>,
    pub stderr_task: tokio::task::JoinHandle<String>,
}

pub(crate) async fn spawn_ndjson_cli(
    raw_bin: &str,
    args: &[String],
    workspace_root: &Path,
    use_codex_shim_resolver: bool,
) -> Result<SpawnedCli> {
    let child_path = build_augmented_path().await;
    let (resolved_bin, managed_pkg_root) = if use_codex_shim_resolver {
        resolve_codex_executable(raw_bin, &child_path)
    } else {
        (find_executable(raw_bin, &child_path), None)
    };

    let mut cmd = Command::new(&resolved_bin);
    cmd.args(args)
        .kill_on_drop(true)
        .current_dir(workspace_root)
        .env("PATH", &child_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for var in crate::web::SYSTEMD_SERVICE_ENV_VARS {
        cmd.env_remove(var);
    }

    if let Some(root) = managed_pkg_root {
        cmd.env("CODEX_MANAGED_PACKAGE_ROOT", root);
        cmd.env("CODEX_MANAGED_BY_NPM", "1");
    }

    let mut child = cmd.spawn().map_err(|e| {
        AiRoomError::Other(format!(
            "无法启动本地 CLI 命令 `{}`: {e}（请确认已安装且在 PATH 中）",
            resolved_bin.display()
        ))
    })?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| AiRoomError::Other("Failed to capture CLI stdin".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AiRoomError::Other("Failed to capture CLI stdout".into()))?;
    let stderr = child.stderr.take();

    let stderr_task = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).to_string()
    });

    Ok(SpawnedCli {
        child,
        stdin,
        stdout_lines: BufReader::new(stdout).lines(),
        stderr_task,
    })
}

pub(crate) async fn write_ndjson(stdin: &mut ChildStdin, payload: &Value) -> Result<()> {
    let mut line = serde_json::to_string(payload)?;
    line.push('\n');
    stdin.write_all(line.as_bytes()).await?;
    stdin.flush().await?;
    Ok(())
}

pub(crate) async fn ask_user_interaction(
    event_tx: &mpsc::Sender<CliEvent>,
    kind: &str,
    tool_name: &str,
    arguments: Value,
    description: String,
    options: Vec<PromptOption>,
    cancel: &CancellationToken,
) -> InteractionDecision {
    let (reply_tx, reply_rx) = oneshot::channel();
    let req = CliInteractionRequest {
        kind: kind.to_string(),
        tool_name: tool_name.to_string(),
        arguments,
        description,
        options,
        reply: reply_tx,
    };
    if event_tx.send(CliEvent::Interaction(req)).await.is_err() {
        return InteractionDecision {
            approved: false,
            selected_option: None,
        };
    }

    tokio::select! {
        _ = cancel.cancelled() => InteractionDecision {
            approved: false,
            selected_option: None,
        },
        res = reply_rx => res.unwrap_or(InteractionDecision {
            approved: false,
            selected_option: None,
        }),
    }
}

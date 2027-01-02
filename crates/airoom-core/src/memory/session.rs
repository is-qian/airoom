//! Policy for airoom-controlled segmented CLI sessions (one per agent × room).
//!
//! Each CLI session is treated as a disposable cache over `chat.db`. airoom
//! decides when to resume with delta messages and when to rotate to a fresh
//! segment (default: context >= 80% full, idle >= 6 hours, or config/provider
//! change), preventing opaque CLI auto-compaction from owning agent memory.

use super::window::{history_budget_tokens, truncate_middle};
use crate::db::sessions::AgentSession;
use crate::db::WorkspaceDb;
use crate::error::Result;
use crate::llm::estimate_text_tokens;
use crate::models::{Message, ProviderKind, SenderKind};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

/// Rotate before the CLI hits its own auto-compaction threshold.
pub const CONTEXT_ROTATE_PERCENT: u64 = 80;
/// Rotate after this many idle hours since the previous turn in this room.
pub const IDLE_ROTATE_HOURS: i64 = 6;
pub const IDLE_ROTATE_SECS: i64 = IDLE_ROTATE_HOURS * 3600;
/// If more unread messages piled up than this, start a fresh budgeted segment.
pub const MAX_DELTA_MESSAGES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RotateReason {
    ProviderChanged,
    ConfigChanged,
    IdleTimeout { idle_hours: i64 },
    ContextFull { tokens: u64, window: u64 },
    CursorLost,
    DeltaTooLarge,
    NoNewMessages,
}

impl RotateReason {
    /// Whether the ended segment should flush an episode before starting fresh.
    pub fn should_flush_episode(&self) -> bool {
        !matches!(self, Self::NoNewMessages)
    }

    pub fn describe(&self) -> String {
        match self {
            Self::ProviderChanged => "provider changed".into(),
            Self::ConfigChanged => "agent/room/model configuration changed".into(),
            Self::IdleTimeout { idle_hours } => format!("idle {idle_hours}h (>= {IDLE_ROTATE_HOURS}h)"),
            Self::ContextFull { tokens, window } => {
                let pct = if *window > 0 {
                    tokens.saturating_mul(100) / *window
                } else {
                    100
                };
                format!("context {tokens}/{window} ({pct}% >= {CONTEXT_ROTATE_PERCENT}%)")
            }
            Self::CursorLost => "previous message cursor missing".into(),
            Self::DeltaTooLarge => "unread backlog exceeded delta budget".into(),
            Self::NoNewMessages => "no new room messages".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum SessionPlan {
    Resume {
        session: AgentSession,
        delta: Vec<Message>,
        /// Newest raw message id in the room that has been accounted for.
        newest_delivered_id: Option<String>,
        estimated_delta_tokens: u64,
    },
    Fresh {
        previous: Option<AgentSession>,
        reason: Option<RotateReason>,
    },
}

pub fn provider_key(kind: &ProviderKind) -> &'static str {
    match kind {
        ProviderKind::ClaudeCli => "claude_cli",
        ProviderKind::CodexCli => "codex_cli",
        ProviderKind::AgyCli => "agy_cli",
        ProviderKind::OpenAiCompatible => "openai_compatible",
        ProviderKind::Mock => "mock",
    }
}

pub struct FingerprintInput<'a> {
    pub provider_kind: &'a str,
    pub provider_base_url: &'a str,
    pub effective_model: &'a str,
    pub cli_tokens: &'a [String],
    pub reasoning_effort: &'a str,
    pub agent_name: &'a str,
    pub agent_role: &'a str,
    pub system_prompt: &'a str,
    pub permissions: (bool, bool, bool, bool),
    pub effective_root: &'a str,
    pub room_context: &'a str,
    pub worktree_note: &'a str,
    pub chat_plugins: &'a [String],
    pub memory_tools_enabled: bool,
    pub native_claude_memory: bool,
    /// Rendered skills and static planning context (excluding dynamic `memory_prompt`).
    pub base_skill_prompt: &'a str,
}

/// Stable SHA-256 hex digest of everything that defines a CLI session's
/// system instructions, model, tools, and working directory.
pub fn session_fingerprint(input: &FingerprintInput<'_>) -> String {
    let mut h = Sha256::new();
    let mut feed = |label: &str, val: &str| {
        h.update(label.as_bytes());
        h.update(b"=");
        h.update((val.len() as u64).to_le_bytes());
        h.update(val.as_bytes());
        h.update(b"\n");
    };
    feed("v", "1");
    feed("provider_kind", input.provider_kind);
    feed("base_url", input.provider_base_url.trim());
    feed("model", input.effective_model);
    feed("effort", input.reasoning_effort);
    feed("name", input.agent_name);
    feed("role", input.agent_role);
    feed("sys", input.system_prompt);
    feed(
        "perms",
        &format!(
            "{},{},{},{}",
            input.permissions.0, input.permissions.1, input.permissions.2, input.permissions.3
        ),
    );
    feed("root", input.effective_root);
    feed("room", input.room_context);
    feed("worktree", input.worktree_note);
    feed("mem_tools", if input.memory_tools_enabled { "1" } else { "0" });
    feed("native_mem", if input.native_claude_memory { "1" } else { "0" });
    feed("skills", input.base_skill_prompt);
    for tok in input.cli_tokens {
        feed("cli", tok);
    }
    for plug in input.chat_plugins {
        feed("plugin", plug);
    }
    let digest = h.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn exceeds_context_limit(tokens: u64, window: u64) -> bool {
    window > 0 && tokens.saturating_mul(100) >= window.saturating_mul(CONTEXT_ROTATE_PERCENT)
}

/// Decides whether to resume an existing CLI session or rotate to a fresh segment.
pub fn plan_session(
    db: &WorkspaceDb,
    agent_id: &str,
    room_id: &str,
    provider_kind: &str,
    fingerprint: &str,
    context_window: u64,
    now: DateTime<Utc>,
) -> Result<SessionPlan> {
    let Some(existing) = db.agent_session(agent_id, room_id)? else {
        return Ok(SessionPlan::Fresh {
            previous: None,
            reason: None,
        });
    };

    if existing.provider_kind != provider_kind {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing),
            reason: Some(RotateReason::ProviderChanged),
        });
    }
    if existing.fingerprint != fingerprint {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing),
            reason: Some(RotateReason::ConfigChanged),
        });
    }

    let idle_secs = DateTime::parse_from_rfc3339(&existing.last_used_at)
        .map(|t| now.signed_duration_since(t.with_timezone(&Utc)).num_seconds())
        .unwrap_or(IDLE_ROTATE_SECS);
    if idle_secs >= IDLE_ROTATE_SECS {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing),
            reason: Some(RotateReason::IdleTimeout {
                idle_hours: idle_secs / 3600,
            }),
        });
    }

    let effective_window = if existing.context_window > 0 {
        existing.context_window
    } else {
        context_window
    };
    if exceeds_context_limit(existing.context_tokens, effective_window) {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing.clone()),
            reason: Some(RotateReason::ContextFull {
                tokens: existing.context_tokens,
                window: effective_window,
            }),
        });
    }

    let Some(cursor) = existing.last_message_id.as_deref() else {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing),
            reason: Some(RotateReason::CursorLost),
        });
    };
    let Some(raw_after) = db.messages_after(room_id, cursor, MAX_DELTA_MESSAGES + 1)? else {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing),
            reason: Some(RotateReason::CursorLost),
        });
    };
    if raw_after.len() > MAX_DELTA_MESSAGES {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing),
            reason: Some(RotateReason::DeltaTooLarge),
        });
    }

    let newest_delivered_id = raw_after.last().map(|m| m.id.clone());
    let mut delta: Vec<Message> = raw_after
        .into_iter()
        .filter(|m| {
            m.sender_kind != SenderKind::System
                && Some(m.id.as_str()) != existing.last_reply_id.as_deref()
        })
        .collect();
    if delta.is_empty() {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing),
            reason: Some(RotateReason::NoNewMessages),
        });
    }

    // Keep the newest message whole; truncate middle of any older unread messages.
    let last_idx = delta.len() - 1;
    let mut delta_tokens = 0u64;
    for (idx, msg) in delta.iter_mut().enumerate() {
        if idx < last_idx {
            truncate_middle(msg);
        }
        delta_tokens = delta_tokens.saturating_add(estimate_text_tokens(&msg.content) + 12);
    }

    let budget = history_budget_tokens(effective_window);
    if delta.len() > 1 && delta_tokens > budget {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing),
            reason: Some(RotateReason::DeltaTooLarge),
        });
    }

    let projected = existing.context_tokens.saturating_add(delta_tokens);
    if exceeds_context_limit(projected, effective_window) {
        return Ok(SessionPlan::Fresh {
            previous: Some(existing),
            reason: Some(RotateReason::ContextFull {
                tokens: projected,
                window: effective_window,
            }),
        });
    }

    Ok(SessionPlan::Resume {
        session: existing,
        delta,
        newest_delivered_id,
        estimated_delta_tokens: delta_tokens,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::GlobalConfig;

    fn msg(id: &str, room: &str, sender_id: Option<&str>, content: &str, at: &str) -> Message {
        Message {
            id: id.into(),
            room_id: room.into(),
            sender_kind: if sender_id.is_some() {
                SenderKind::Agent
            } else {
                SenderKind::User
            },
            sender_id: sender_id.map(Into::into),
            sender_name: if sender_id.is_some() { "Alice" } else { "You" }.into(),
            content: content.into(),
            tool_calls: vec![],
            attachments: vec![],
            reply_to_id: None,
            created_at: at.into(),
        }
    }

    fn setup() -> (tempfile::TempDir, WorkspaceDb, String, String) {
        let tmp = tempfile::tempdir().unwrap();
        let db = WorkspaceDb::open(
            &tmp.path().join(".airoom/chat.db"),
            &GlobalConfig::default().agent_templates,
            4,
            "zh",
        )
        .unwrap();
        let agent = db.list_agents().unwrap().remove(0);
        let room = agent.dm_room_id.clone();
        (tmp, db, agent.id, room)
    }

    fn base_session(agent_id: &str, room_id: &str, last_msg: &str, last_reply: Option<&str>) -> AgentSession {
        AgentSession {
            agent_id: agent_id.into(),
            room_id: room_id.into(),
            provider_kind: "claude_cli".into(),
            session_id: "sid-1".into(),
            fingerprint: "fp-1".into(),
            last_message_id: Some(last_msg.into()),
            last_reply_id: last_reply.map(Into::into),
            context_tokens: 20_000,
            context_window: 100_000,
            started_at: "2027-01-01T00:00:00Z".into(),
            last_used_at: "2027-01-01T01:00:00Z".into(),
            turns: 1,
        }
    }

    #[test]
    fn resumes_with_delta_skipping_own_reply_but_keeping_interleaved_messages() {
        let (_tmp, db, agent, room) = setup();
        db.insert_message(&msg("m1", &room, None, "first", "2027-01-01T00:01:00Z")).unwrap();
        db.insert_message(&msg("m2", &room, None, "arrived while thinking", "2027-01-01T00:02:00Z")).unwrap();
        db.insert_message(&msg("a1", &room, Some(&agent), "my reply", "2027-01-01T00:03:00Z")).unwrap();
        db.insert_message(&msg("m3", &room, None, "follow up", "2027-01-01T00:04:00Z")).unwrap();
        db.save_agent_session(&base_session(&agent, &room, "m1", Some("a1"))).unwrap();

        let now = DateTime::parse_from_rfc3339("2027-01-01T02:00:00Z").unwrap().with_timezone(&Utc);
        match plan_session(&db, &agent, &room, "claude_cli", "fp-1", 100_000, now).unwrap() {
            SessionPlan::Resume { delta, newest_delivered_id, .. } => {
                let ids: Vec<&str> = delta.iter().map(|m| m.id.as_str()).collect();
                assert_eq!(ids, vec!["m2", "m3"]);
                assert_eq!(newest_delivered_id.as_deref(), Some("m3"));
            }
            other => panic!("expected resume, got {other:?}"),
        }
    }

    #[test]
    fn rotates_on_context_80pct_idle_6h_provider_and_config_changes() {
        let (_tmp, db, agent, room) = setup();
        db.insert_message(&msg("m1", &room, None, "one", "2027-01-01T00:01:00Z")).unwrap();
        db.insert_message(&msg("m2", &room, None, "two", "2027-01-01T00:02:00Z")).unwrap();
        let now = DateTime::parse_from_rfc3339("2027-01-01T02:00:00Z").unwrap().with_timezone(&Utc);

        // 1. Provider switch
        db.save_agent_session(&base_session(&agent, &room, "m1", None)).unwrap();
        assert!(matches!(
            plan_session(&db, &agent, &room, "codex_cli", "fp-1", 100_000, now).unwrap(),
            SessionPlan::Fresh { reason: Some(RotateReason::ProviderChanged), .. }
        ));

        // 2. Fingerprint change
        assert!(matches!(
            plan_session(&db, &agent, &room, "claude_cli", "fp-2", 100_000, now).unwrap(),
            SessionPlan::Fresh { reason: Some(RotateReason::ConfigChanged), .. }
        ));

        // 3. Idle >= 6 hours
        let later = DateTime::parse_from_rfc3339("2027-01-01T07:00:00Z").unwrap().with_timezone(&Utc);
        assert!(matches!(
            plan_session(&db, &agent, &room, "claude_cli", "fp-1", 100_000, later).unwrap(),
            SessionPlan::Fresh { reason: Some(RotateReason::IdleTimeout { idle_hours: 6 }), .. }
        ));

        // 4. Context >= 80%
        let mut full = base_session(&agent, &room, "m1", None);
        full.context_tokens = 80_000;
        db.save_agent_session(&full).unwrap();
        assert!(matches!(
            plan_session(&db, &agent, &room, "claude_cli", "fp-1", 100_000, now).unwrap(),
            SessionPlan::Fresh { reason: Some(RotateReason::ContextFull { tokens: 80_000, window: 100_000 }), .. }
        ));
    }

    #[test]
    fn rotates_when_projected_context_with_delta_crosses_80pct() {
        let (_tmp, db, agent, room) = setup();
        db.insert_message(&msg("m1", &room, None, "one", "2027-01-01T00:01:00Z")).unwrap();
        db.insert_message(&msg("m2", &room, None, &"字".repeat(9_000), "2027-01-01T00:02:00Z")).unwrap();
        let mut s = base_session(&agent, &room, "m1", None);
        s.context_tokens = 76_000; // + ~6000 tokens -> 82k >= 80k
        db.save_agent_session(&s).unwrap();
        let now = DateTime::parse_from_rfc3339("2027-01-01T02:00:00Z").unwrap().with_timezone(&Utc);
        assert!(matches!(
            plan_session(&db, &agent, &room, "claude_cli", "fp-1", 100_000, now).unwrap(),
            SessionPlan::Fresh { reason: Some(RotateReason::ContextFull { .. }), .. }
        ));
    }
}

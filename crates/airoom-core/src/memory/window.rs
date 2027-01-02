//! Token-budgeted recent-history window. The newest message is always sent
//! in full; older ones are added newest-first until the budget runs out and
//! very long ones are cut to head + tail with a pointer to the original.

use super::short_id;
use crate::llm::estimate_text_tokens;
use crate::models::{Message, SenderKind};

/// Messages fetched before budgeting; anything older is reachable via tools.
pub const HISTORY_FETCH_LIMIT: usize = 200;
/// Older messages longer than this are truncated in the prompt.
pub const MAX_OLD_MESSAGE_CHARS: usize = 4_000;
const HEAD_CHARS: usize = 2_400;
const TAIL_CHARS: usize = 800;

/// Budget for the recent window given the model context window (tokens).
pub fn history_budget_tokens(context_window: u64) -> u64 {
    (context_window / 5).clamp(4_000, 16_000)
}

#[derive(Debug, Clone, Default)]
pub struct HistoryWindow {
    /// Ascending, possibly with truncated contents.
    pub messages: Vec<Message>,
    /// True when older messages exist that were not included.
    pub omitted_older: bool,
    pub truncated: usize,
    pub estimated_tokens: u64,
}

pub fn truncate_middle(msg: &mut Message) -> bool {
    let count = msg.content.chars().count();
    if count <= MAX_OLD_MESSAGE_CHARS {
        return false;
    }
    let head: String = msg.content.chars().take(HEAD_CHARS).collect();
    let tail: String = msg.content.chars().skip(count - TAIL_CHARS).collect();
    msg.content = format!(
        "{head}\n\n…[中间省略 {} 字，原文见 #{}，可用 history_read 查看]…\n\n{tail}",
        count - HEAD_CHARS - TAIL_CHARS,
        short_id(&msg.id)
    );
    true
}

/// `recent` is ascending; `has_more` says whether the fetch hit its limit.
pub fn select_history(recent: Vec<Message>, budget_tokens: u64, has_more: bool) -> HistoryWindow {
    let total = recent.len();
    let mut picked: Vec<Message> = Vec::new();
    let mut used = 0u64;
    let mut truncated = 0;
    let mut stopped_early = false;
    for (pos, mut msg) in recent.into_iter().rev().enumerate() {
        if msg.sender_kind == SenderKind::System {
            continue;
        }
        if pos > 0 && truncate_middle(&mut msg) {
            truncated += 1;
        }
        let cost = estimate_text_tokens(&msg.content) + 12;
        if pos > 0 && used + cost > budget_tokens {
            stopped_early = picked.len() < total;
            break;
        }
        used += cost;
        picked.push(msg);
    }
    picked.reverse();
    HistoryWindow {
        messages: picked,
        omitted_older: stopped_early || has_more,
        truncated,
        estimated_tokens: used,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(i: usize, content: String) -> Message {
        Message {
            id: format!("id-{i:04}-xxxxxxxx"),
            room_id: "r".into(),
            sender_kind: SenderKind::User,
            sender_id: None,
            sender_name: "U".into(),
            content,
            tool_calls: vec![],
            attachments: vec![],
            reply_to_id: None,
            created_at: "2027-01-01T00:00:00Z".into(),
        }
    }

    #[test]
    fn newest_message_is_kept_whole_and_old_ones_fit_the_budget() {
        let mut recent: Vec<Message> = (0..100).map(|i| msg(i, "旧消息".repeat(500))).collect();
        let huge = "最新".repeat(30_000);
        recent.push(msg(100, huge.clone()));
        let window = select_history(recent, 16_000, false);
        let last = window.messages.last().unwrap();
        assert_eq!(last.content, huge, "latest message must not be cut");
        assert_eq!(window.messages.len(), 1, "budget already spent on the latest");
        assert!(window.omitted_older);
    }

    #[test]
    fn long_old_messages_are_cut_with_a_pointer() {
        let recent = vec![msg(0, "x".repeat(10_000)), msg(1, "hi".into())];
        let window = select_history(recent, 16_000, false);
        assert_eq!(window.messages.len(), 2);
        assert_eq!(window.truncated, 1);
        let cut = &window.messages[0].content;
        assert!(cut.contains("#id-0000") && cut.contains("history_read"), "{cut}");
        assert!(cut.chars().count() < 3_400);
        assert!(!window.omitted_older);
    }
}

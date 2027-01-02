//! Per-agent, per-project long-term memory.
//!
//! The raw chat log in `chat.db` stays the only source of truth. Memory files
//! live in `{project}/.airoom/memory/{agent_id}/` and only hold short clues
//! (`MEMORY.md` index, `episodes/`, `notes/`) that point back to message ids.
//! Agents use the history/memory tools to follow those pointers on demand.

pub mod bridge;
pub mod consolidate;
pub mod episode;
pub mod service;
pub mod session;
pub mod store;
pub mod window;

pub use service::MemoryService;
pub use store::MemoryStore;

use chrono::{DateTime, Local};

/// First 8 characters of a message id, shown to agents as `#abcd1234`.
pub fn short_id(id: &str) -> &str {
    match id.char_indices().nth(8) {
        Some((idx, _)) => &id[..idx],
        None => id,
    }
}

/// `MM-DD HH:MM` in local time; falls back to the raw string.
pub fn local_time(rfc3339: &str) -> String {
    DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| t.with_timezone(&Local).format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| rfc3339.to_string())
}

/// `YYYY-MM-DD HH:MM` in local time.
pub fn local_datetime(rfc3339: &str) -> String {
    DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| rfc3339.to_string())
}

/// Truncates to `max` chars, appending an ellipsis when cut.
pub(crate) fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

/// First non-empty line with markdown markers and extra whitespace removed.
pub(crate) fn gist_line(text: &str, max: usize) -> String {
    let line = text
        .lines()
        .map(|l| l.trim().trim_start_matches(['#', '>', '-', '*', ' ']).trim())
        .find(|l| !l.is_empty() && !l.starts_with("```"))
        .unwrap_or("");
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    clip(&collapsed, max)
}

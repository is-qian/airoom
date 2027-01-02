//! Rule-based episode notes: a compact, id-anchored timeline of one stretch of
//! a room, written from `chat.db` (never from a CLI's private context).

use super::store::MemoryStore;
use super::{gist_line, local_datetime, local_time, short_id};
use crate::db::WorkspaceDb;
use crate::error::Result;
use crate::models::{Agent, Message, Room, RoomKind, SenderKind};

/// New messages needed in a room before the next episode is written.
pub const EPISODE_MIN_MESSAGES: usize = 30;
/// Minimum messages required to flush an episode when a CLI session rotates or compacts.
pub const EPISODE_ROTATE_MIN_MESSAGES: usize = 2;
/// Messages covered by one episode at most; backlog rolls into later episodes.
pub const EPISODE_MAX_MESSAGES: usize = 200;
const EPISODE_MAX_LINES: usize = 60;

fn counts(msg: &Message) -> bool {
    msg.sender_kind != SenderKind::System && msg.content.trim() != "[PASS]"
}

/// Writes an episode when enough new messages accumulated since the last one.
/// Returns the episode path relative to the agent's memory directory.
pub fn maybe_write_episode(
    db: &WorkspaceDb,
    store: &MemoryStore,
    room: &Room,
    agent: &Agent,
) -> Result<Option<String>> {
    write_episode_range(db, store, room, agent, EPISODE_MIN_MESSAGES, &[])
}

/// Flushes an episode for a CLI session segment that just rotated or compacted.
/// When `end_ids` are provided, only messages up through the latest matching id
/// are included so the triggering message of the new segment stays for the next
/// episode.
pub fn flush_segment_episode(
    db: &WorkspaceDb,
    store: &MemoryStore,
    room: &Room,
    agent: &Agent,
    end_ids: &[&str],
) -> Result<Option<String>> {
    write_episode_range(db, store, room, agent, EPISODE_ROTATE_MIN_MESSAGES, end_ids)
}

fn write_episode_range(
    db: &WorkspaceDb,
    store: &MemoryStore,
    room: &Room,
    agent: &Agent,
    min_messages: usize,
    end_ids: &[&str],
) -> Result<Option<String>> {
    let mut pending = match db.memory_cursor(&agent.id, &room.id)? {
        Some(cursor) => match db.messages_after(&room.id, &cursor, EPISODE_MAX_MESSAGES)? {
            Some(msgs) => msgs,
            None => db.list_messages(&room.id, EPISODE_MAX_MESSAGES)?,
        },
        None => db.list_messages(&room.id, EPISODE_MAX_MESSAGES)?,
    };
    if !end_ids.is_empty() {
        let Some(end_idx) = pending
            .iter()
            .rposition(|m| end_ids.iter().any(|id| *id == m.id))
        else {
            return Ok(None);
        };
        pending.truncate(end_idx + 1);
    }
    let relevant: Vec<&Message> = pending.iter().filter(|m| counts(m)).collect();
    if relevant.len() < min_messages {
        return Ok(None);
    }
    let body = render_episode(room, agent, &relevant);
    let path = store.write_episode(
        &agent.id,
        &room.id,
        &room.name,
        &relevant[0].created_at,
        &body,
    )?;
    let last = pending.last().expect("non-empty");
    db.set_memory_cursor(&agent.id, &room.id, &last.id)?;
    Ok(Some(path))
}

pub fn render_episode(room: &Room, agent: &Agent, msgs: &[&Message]) -> String {
    let first = msgs[0];
    let last = msgs[msgs.len() - 1];
    let mention = format!("@{}", agent.name);
    let mut participants: Vec<String> = Vec::new();
    for m in msgs {
        let name = if m.sender_id.as_deref() == Some(agent.id.as_str()) {
            "我".to_string()
        } else {
            m.sender_name.clone()
        };
        if !participants.contains(&name) {
            participants.push(name);
        }
    }
    // Human asks, own replies and direct mentions are kept first.
    let priority = |m: &Message| {
        m.sender_kind == SenderKind::User
            || m.sender_id.as_deref() == Some(agent.id.as_str())
            || m.content.contains(&mention)
    };
    let mut keep: Vec<usize> = (0..msgs.len()).filter(|&i| priority(msgs[i])).collect();
    if keep.len() > EPISODE_MAX_LINES {
        keep = keep.split_off(keep.len() - EPISODE_MAX_LINES);
    } else {
        let mut others: Vec<usize> = (0..msgs.len()).filter(|&i| !priority(msgs[i])).collect();
        let room_left = EPISODE_MAX_LINES - keep.len();
        if others.len() > room_left {
            others = others.split_off(others.len() - room_left);
        }
        keep.extend(others);
        keep.sort_unstable();
    }
    let mut lines = Vec::new();
    for &i in &keep {
        let m = msgs[i];
        let own = m.sender_id.as_deref() == Some(agent.id.as_str());
        let who = if own { "我" } else { m.sender_name.as_str() };
        let width = if priority(m) { 120 } else { 60 };
        let mut gist = gist_line(&m.content, width);
        if gist.is_empty() && !m.attachments.is_empty() {
            gist = format!("[{} 个附件]", m.attachments.len());
        }
        lines.push(format!(
            "- {} {} #{}：{}",
            local_time(&m.created_at),
            who,
            short_id(&m.id),
            gist
        ));
    }
    let omitted = msgs.len() - keep.len();
    let kind = match room.kind {
        RoomKind::Dm => "dm",
        RoomKind::Group => "group",
    };
    let mut out = format!(
        "---\nroom: {}\nroom_id: {}\nkind: {kind}\nfrom: {} (#{})\nto: {} (#{})\nmessages: {}\nparticipants: {}\ngenerator: airoom-rule-v1\n---\n\n# {} {}：{} 条消息\n\n",
        room.name,
        room.id,
        local_datetime(&first.created_at),
        short_id(&first.id),
        local_datetime(&last.created_at),
        short_id(&last.id),
        msgs.len(),
        participants.join(", "),
        local_datetime(&first.created_at).split(' ').next().unwrap_or(""),
        room.name,
        msgs.len(),
    );
    out.push_str(&lines.join("\n"));
    out.push('\n');
    if omitted > 0 {
        out.push_str(&format!(
            "\n（另有 {omitted} 条未列出。需要细节时用 history_read 读取 #{} 到 #{} 之间的原文。）\n",
            short_id(&first.id),
            short_id(&last.id)
        ));
    }
    out
}

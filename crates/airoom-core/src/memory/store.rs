//! File layout of one agent's memory directory.

use super::{clip, gist_line};
use crate::error::{AiRoomError, Result};
use chrono::{Local, Utc};
use serde::Serialize;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const MEMORY_INDEX: &str = "MEMORY.md";
pub const EPISODES_DIR: &str = "episodes";
pub const NOTES_DIR: &str = "notes";
const MAX_FILE_BYTES: u64 = 256 * 1024;
const INDEX_HEADER: &str = "# 记忆索引\n\n每行一条：大意 + 指向细节文件或消息 id。保持简短，过时的条目直接改掉或删掉。\n\n";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MemoryEntry {
    /// Path relative to the agent's memory directory.
    pub path: String,
    pub title: String,
    pub summary: String,
    pub modified_at: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MemoryHit {
    pub path: String,
    pub title: String,
    pub snippet: String,
    pub modified_at: String,
}

#[derive(Debug, Clone)]
pub struct MemoryStore {
    /// `{project}/.airoom/memory`
    root: PathBuf,
}

fn valid_agent_id(agent_id: &str) -> Result<()> {
    if agent_id.is_empty()
        || agent_id.len() > 128
        || !agent_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AiRoomError::InvalidInput("Invalid agent id".into()));
    }
    Ok(())
}

/// File-name friendly slug that keeps CJK characters.
pub(crate) fn slug(text: &str, max: usize) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
        } else if !out.ends_with('-') {
            out.push('-');
        }
        if out.chars().count() >= max {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "note".into()
    } else {
        trimmed.to_string()
    }
}

fn modified(path: &Path) -> String {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| chrono::DateTime::<Utc>::from(t).to_rfc3339())
        .unwrap_or_default()
}

/// Title from YAML front matter `name:` or the first heading/line.
fn title_and_summary(content: &str) -> (String, String) {
    let mut title = None;
    let mut summary = None;
    let mut body = content;
    if let Some(rest) = content.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            for line in rest[..end].lines() {
                if let Some(v) = line.strip_prefix("name:") {
                    title = Some(v.trim().to_string());
                } else if let Some(v) = line.strip_prefix("description:") {
                    summary = Some(v.trim().to_string());
                }
            }
            body = rest[end + 4..].trim_start_matches(['-', '\n']);
        }
    }
    let title = title.unwrap_or_else(|| gist_line(body, 60));
    let summary = summary.unwrap_or_else(|| {
        body.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| gist_line(l, 100))
            .next()
            .unwrap_or_default()
    });
    (title, summary)
}

impl MemoryStore {
    pub fn for_workspace(workspace_root: &Path) -> Self {
        Self {
            root: workspace_root.join(".airoom").join("memory"),
        }
    }

    pub fn agent_dir(&self, agent_id: &str) -> Result<PathBuf> {
        valid_agent_id(agent_id)?;
        Ok(self.root.join(agent_id))
    }

    /// Creates the directory tree and keeps it out of git.
    pub fn ensure_agent_dir(&self, agent_id: &str) -> Result<PathBuf> {
        let dir = self.agent_dir(agent_id)?;
        fs::create_dir_all(dir.join(EPISODES_DIR))?;
        fs::create_dir_all(dir.join(NOTES_DIR))?;
        if let Some(airoom_dir) = self.root.parent() {
            let ignore = airoom_dir.join(".gitignore");
            let current = fs::read_to_string(&ignore).unwrap_or_default();
            if !current.lines().any(|l| l.trim() == "memory/") {
                let mut next = current;
                if !next.is_empty() && !next.ends_with('\n') {
                    next.push('\n');
                }
                next.push_str("memory/\n");
                fs::write(&ignore, next)?;
            }
        }
        Ok(dir)
    }

    /// `MEMORY.md`, cut to `max_chars`.
    pub fn read_index(&self, agent_id: &str, max_chars: usize) -> Option<String> {
        let path = self.agent_dir(agent_id).ok()?.join(MEMORY_INDEX);
        let text = fs::read_to_string(path).ok()?;
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        if text.chars().count() <= max_chars {
            return Some(text.to_string());
        }
        Some(format!(
            "{}\n…[MEMORY.md 超出 {max_chars} 字，后面部分未载入。请精简索引，细节放到单独文件]",
            text.chars().take(max_chars).collect::<String>()
        ))
    }

    fn room_tag(room_id: &str) -> String {
        format!("_{}_", super::short_id(room_id))
    }

    /// Most recent episode file written for `room_id`.
    pub fn latest_episode(&self, agent_id: &str, room_id: &str) -> Option<(String, String)> {
        let dir = self.agent_dir(agent_id).ok()?.join(EPISODES_DIR);
        let tag = Self::room_tag(room_id);
        let name = fs::read_dir(dir.as_path())
            .ok()?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(".md") && n.contains(&tag))
            .max()?;
        let content = fs::read_to_string(dir.join(&name)).ok()?;
        Some((format!("{EPISODES_DIR}/{name}"), content))
    }

    pub fn write_episode(
        &self,
        agent_id: &str,
        room_id: &str,
        room_name: &str,
        started_at: &str,
        body: &str,
    ) -> Result<String> {
        let dir = self.ensure_agent_dir(agent_id)?.join(EPISODES_DIR);
        let stamp = chrono::DateTime::parse_from_rfc3339(started_at)
            .map(|t| t.with_timezone(&Local).format("%Y%m%dT%H%M%S").to_string())
            .unwrap_or_else(|_| Local::now().format("%Y%m%dT%H%M%S").to_string());
        let base = format!("{stamp}{}{}", Self::room_tag(room_id), slug(room_name, 24));
        let mut name = format!("{base}.md");
        let mut n = 2;
        while dir.join(&name).exists() {
            name = format!("{base}-{n}.md");
            n += 1;
        }
        fs::write(dir.join(&name), body)?;
        Ok(format!("{EPISODES_DIR}/{name}"))
    }

    /// Writes a note and appends a pointer line to `MEMORY.md`.
    pub fn remember(
        &self,
        agent_id: &str,
        title: &str,
        content: &str,
        kind: &str,
        sources: &[String],
    ) -> Result<String> {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() || content.trim().is_empty() {
            return Err(AiRoomError::InvalidInput("title and content are required".into()));
        }
        let dir = self.ensure_agent_dir(agent_id)?;
        let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
        let base = format!("{stamp}-{}", slug(&title, 40));
        let mut name = format!("{base}.md");
        let mut n = 2;
        while dir.join(NOTES_DIR).join(&name).exists() {
            name = format!("{base}-{n}.md");
            n += 1;
        }
        let summary = gist_line(content, 80);
        let sources_line = if sources.is_empty() {
            String::new()
        } else {
            format!(
                "sources: [{}]\n",
                sources
                    .iter()
                    .map(|s| format!("\"#{}\"", s.trim_start_matches('#')))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let note = format!(
            "---\nname: {title}\ndescription: {summary}\ntype: {kind}\n{sources_line}created: {}\n---\n\n{}\n",
            Utc::now().to_rfc3339(),
            content.trim()
        );
        fs::write(dir.join(NOTES_DIR).join(&name), note)?;
        let index = dir.join(MEMORY_INDEX);
        let mut text = fs::read_to_string(&index).unwrap_or_default();
        if text.trim().is_empty() {
            text = INDEX_HEADER.to_string();
        } else if !text.ends_with('\n') {
            text.push('\n');
        }
        let refs = if sources.is_empty() {
            String::new()
        } else {
            format!(
                " ({})",
                sources
                    .iter()
                    .take(3)
                    .map(|s| format!("#{}", super::short_id(s.trim_start_matches('#'))))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        };
        text.push_str(&format!(
            "- [{}]({NOTES_DIR}/{name}) — {}{refs}\n",
            clip(&title, 60),
            clip(&summary, 80)
        ));
        fs::write(index, text)?;
        Ok(format!("{NOTES_DIR}/{name}"))
    }

    fn md_files(&self, agent_id: &str) -> Result<(PathBuf, Vec<PathBuf>)> {
        let dir = self.agent_dir(agent_id)?;
        let mut out = Vec::new();
        let mut stack = vec![dir.clone()];
        while let Some(current) = stack.pop() {
            let Ok(entries) = fs::read_dir(&current) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else { continue };
                let path = entry.path();
                if ft.is_dir() {
                    stack.push(path);
                } else if ft.is_file()
                    && path.extension().is_some_and(|e| e == "md")
                    && entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE_BYTES)
                {
                    out.push(path);
                }
            }
        }
        Ok((dir, out))
    }

    fn rel(dir: &Path, path: &Path) -> String {
        path.strip_prefix(dir)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    pub fn list(&self, agent_id: &str, limit: usize) -> Result<Vec<MemoryEntry>> {
        let (dir, files) = self.md_files(agent_id)?;
        let mut out: Vec<MemoryEntry> = files
            .iter()
            .filter_map(|p| {
                let content = fs::read_to_string(p).ok()?;
                let (title, summary) = title_and_summary(&content);
                Some(MemoryEntry {
                    path: Self::rel(&dir, p),
                    title,
                    summary,
                    modified_at: modified(p),
                })
            })
            .collect();
        out.sort_by(|a, b| {
            (b.path == MEMORY_INDEX)
                .cmp(&(a.path == MEMORY_INDEX))
                .then_with(|| b.modified_at.cmp(&a.modified_at))
                .then_with(|| b.path.cmp(&a.path))
        });
        out.truncate(limit);
        Ok(out)
    }

    /// Case-insensitive AND match of all terms over every memory file.
    pub fn search(&self, agent_id: &str, terms: &[String], limit: usize) -> Result<Vec<MemoryHit>> {
        let (dir, files) = self.md_files(agent_id)?;
        let lowered: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
        let mut out = Vec::new();
        for p in files {
            let Ok(content) = fs::read_to_string(&p) else {
                continue;
            };
            let lower = content.to_lowercase();
            if !lowered.iter().all(|t| lower.contains(t.as_str())) {
                continue;
            }
            let (title, _) = title_and_summary(&content);
            let snippet = lowered
                .first()
                .and_then(|t| {
                    let line = content.lines().find(|l| l.to_lowercase().contains(t.as_str()))?;
                    Some(clip(line.trim(), 160))
                })
                .unwrap_or_default();
            out.push(MemoryHit {
                path: Self::rel(&dir, &p),
                title,
                snippet,
                modified_at: modified(&p),
            });
        }
        out.sort_by(|a, b| b.modified_at.cmp(&a.modified_at).then_with(|| b.path.cmp(&a.path)));
        out.truncate(limit);
        Ok(out)
    }

    /// Reads one memory file; the path must stay inside the agent's directory.
    pub fn read(&self, agent_id: &str, rel: &str) -> Result<String> {
        let dir = self.agent_dir(agent_id)?;
        let rel_path = Path::new(rel.trim());
        if rel.trim().is_empty()
            || !rel_path
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(AiRoomError::InvalidInput("Invalid memory path".into()));
        }
        let full = dir.join(rel_path);
        let canonical_dir = fs::canonicalize(&dir)
            .map_err(|_| AiRoomError::NotFound("Memory directory".into()))?;
        let canonical = fs::canonicalize(&full)
            .map_err(|_| AiRoomError::NotFound(format!("Memory file {rel}")))?;
        if !canonical.starts_with(&canonical_dir) || !canonical.is_file() {
            return Err(AiRoomError::Permission("Path outside memory directory".into()));
        }
        if fs::metadata(&canonical)?.len() > MAX_FILE_BYTES {
            return Err(AiRoomError::InvalidInput("Memory file too large".into()));
        }
        Ok(fs::read_to_string(canonical)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remember_indexes_searches_and_stays_inside_agent_dir() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join(".airoom")).unwrap();
        fs::write(tmp.path().join(".airoom/.gitignore"), "chat.db*\n").unwrap();
        let store = MemoryStore::for_workspace(tmp.path());
        let rel = store
            .remember("agent-a", "串口重连上限", "重连上限 30 秒，指数退避", "decision", &["abcdef123456".into()])
            .unwrap();
        assert!(rel.starts_with("notes/"));
        let index = store.read_index("agent-a", 4000).unwrap();
        assert!(index.contains("串口重连上限") && index.contains("#abcdef12"), "{index}");
        let hits = store.search("agent-a", &["重连".into(), "30".into()], 10).unwrap();
        assert!(hits.iter().any(|h| h.path == rel));
        assert!(store.search("agent-b", &["重连".into()], 10).unwrap().is_empty());
        assert!(store.read("agent-a", &rel).unwrap().contains("指数退避"));
        assert!(store.read("agent-a", "../agent-b/MEMORY.md").is_err());
        assert!(store.read("agent-a", "/etc/passwd").is_err());
        assert!(store.agent_dir("../x").is_err());
        let ignore = fs::read_to_string(tmp.path().join(".airoom/.gitignore")).unwrap();
        assert_eq!(ignore, "chat.db*\nmemory/\n");
        let listed = store.list("agent-a", 10).unwrap();
        assert_eq!(listed[0].path, MEMORY_INDEX);
        assert!(listed.iter().any(|e| e.path == rel && e.title == "串口重连上限"));
    }

    #[test]
    fn latest_episode_is_per_room() {
        let tmp = tempfile::tempdir().unwrap();
        let store = MemoryStore::for_workspace(tmp.path());
        store.write_episode("a", "room1111-x", "研发群", "2027-01-01T01:00:00Z", "old").unwrap();
        store.write_episode("a", "room1111-x", "研发群", "2027-01-02T01:00:00Z", "new").unwrap();
        store.write_episode("a", "room2222-y", "其他", "2027-01-03T01:00:00Z", "other").unwrap();
        let (path, body) = store.latest_episode("a", "room1111-x").unwrap();
        assert!(path.starts_with("episodes/") && path.contains("_room1111_"));
        assert_eq!(body, "new");
    }
}

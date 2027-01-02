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
/// Soft character budget for `MEMORY.md` injected into each fresh prompt.
pub const INDEX_BUDGET_CHARS: usize = 4_000;
const MAX_FILE_BYTES: u64 = 256 * 1024;
const INDEX_HEADER: &str = "# 记忆索引\n\n每行一条：大意 + 指向细节文件或消息 id。保持简短，过时的条目直接改掉或删掉。\n\n";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MemoryEntry {
    /// Path relative to the agent's memory directory.
    pub path: String,
    /// `"index"`, `"note"`, `"episode"`, or `"other"`.
    pub category: String,
    pub title: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    pub size_bytes: u64,
    pub modified_at: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MemoryHit {
    pub path: String,
    pub category: String,
    pub title: String,
    pub snippet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    pub modified_at: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FrontMatter {
    pub name: Option<String>,
    pub description: Option<String>,
    pub kind: Option<String>,
    pub sources: Vec<String>,
    pub superseded_by: Option<String>,
    pub room: Option<String>,
    pub room_id: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub messages: Option<usize>,
    pub participants: Option<String>,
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

/// Validates a relative path inside an agent's memory directory.
fn validate_rel_path(rel: &str, require_md: bool) -> Result<PathBuf> {
    let trimmed = rel.trim();
    let rel_path = Path::new(trimmed);
    let comps: Vec<_> = rel_path.components().collect();
    if trimmed.is_empty()
        || comps.is_empty()
        || comps.len() > 3
        || !comps.iter().all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(AiRoomError::InvalidInput("Invalid memory path".into()));
    }
    if require_md && rel_path.extension().and_then(|e| e.to_str()) != Some("md") {
        return Err(AiRoomError::InvalidInput(
            "Memory path must be a .md file".into(),
        ));
    }
    Ok(rel_path.to_path_buf())
}

pub(crate) fn category_for_rel(rel: &str) -> &'static str {
    if rel == MEMORY_INDEX {
        "index"
    } else if rel.starts_with("notes/") {
        "note"
    } else if rel.starts_with("episodes/") {
        "episode"
    } else {
        "other"
    }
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

fn parse_inline_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim().trim_start_matches('[').trim_end_matches(']');
    trimmed
        .split(',')
        .map(|s| s.trim().trim_matches(['"', '\'']).trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn parse_front_matter(content: &str) -> (FrontMatter, &str) {
    let mut fm = FrontMatter::default();
    let mut body = content;
    if let Some(rest) = content.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            for line in rest[..end].lines() {
                let Some((k, v)) = line.split_once(':') else {
                    continue;
                };
                let val = v.trim();
                if val.is_empty() {
                    continue;
                }
                match k.trim() {
                    "name" => fm.name = Some(val.to_string()),
                    "description" => fm.description = Some(val.to_string()),
                    "type" => fm.kind = Some(val.to_string()),
                    "sources" => fm.sources = parse_inline_list(val),
                    "superseded_by" => fm.superseded_by = Some(val.to_string()),
                    "room" => fm.room = Some(val.to_string()),
                    "room_id" => fm.room_id = Some(val.to_string()),
                    "from" => fm.from = Some(val.to_string()),
                    "to" => fm.to = Some(val.to_string()),
                    "messages" => fm.messages = val.parse().ok(),
                    "participants" => fm.participants = Some(val.to_string()),
                    _ => {}
                }
            }
            body = rest[end + 4..].trim_start_matches(['-', '\n']);
        }
    }
    (fm, body)
}

/// Title from YAML front matter `name:` or the first heading/line.
fn title_and_summary(content: &str) -> (FrontMatter, String, String) {
    let (fm, body) = parse_front_matter(content);
    let title = fm.name.clone().unwrap_or_else(|| gist_line(body, 60));
    let summary = fm.description.clone().unwrap_or_else(|| {
        body.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| gist_line(l, 100))
            .next()
            .unwrap_or_default()
    });
    (fm, title, summary)
}

fn format_sources_yaml(sources: &[String]) -> String {
    if sources.is_empty() {
        return String::new();
    }
    format!(
        "sources: [{}]\n",
        sources
            .iter()
            .map(|s| format!("\"#{}\"", s.trim().trim_start_matches('#')))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn format_index_line(rel: &str, title: &str, summary: &str, sources: &[String]) -> String {
    let refs = if sources.is_empty() {
        String::new()
    } else {
        format!(
            " ({})",
            sources
                .iter()
                .take(3)
                .map(|s| format!("#{}", super::short_id(s.trim().trim_start_matches('#'))))
                .collect::<Vec<_>>()
                .join(" ")
        )
    };
    format!(
        "- [{}]({rel}) — {}{refs}",
        clip(title, 60),
        clip(summary, 80)
    )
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

    pub fn index_char_count(&self, agent_id: &str) -> usize {
        self.agent_dir(agent_id)
            .ok()
            .and_then(|d| fs::read_to_string(d.join(MEMORY_INDEX)).ok())
            .map(|s| s.trim().chars().count())
            .unwrap_or(0)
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

    /// Lists all `episodes/*.md` sorted oldest → newest as `(rel_path, modified_at)`.
    pub fn list_episode_paths(&self, agent_id: &str) -> Result<Vec<(String, String)>> {
        let dir = self.agent_dir(agent_id)?.join(EPISODES_DIR);
        let Ok(rd) = fs::read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let mut items: Vec<(String, String)> = rd
            .flatten()
            .filter_map(|e| {
                let ft = e.file_type().ok()?;
                if !ft.is_file() {
                    return None;
                }
                let name = e.file_name().into_string().ok()?;
                if !name.ends_with(".md") {
                    return None;
                }
                let path = e.path();
                if e.metadata().ok()?.len() > MAX_FILE_BYTES {
                    return None;
                }
                Some((format!("{EPISODES_DIR}/{name}"), modified(&path)))
            })
            .collect();
        items.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(items)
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
        self.remember_with_options(agent_id, title, content, kind, sources, None, &[], None)
    }

    /// Writes a note with optional `supersedes`, `from_episodes`, and custom filename prefix.
    #[allow(clippy::too_many_arguments)]
    pub fn remember_with_options(
        &self,
        agent_id: &str,
        title: &str,
        content: &str,
        kind: &str,
        sources: &[String],
        supersedes: Option<&str>,
        from_episodes: &[String],
        file_prefix: Option<&str>,
    ) -> Result<String> {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() || content.trim().is_empty() {
            return Err(AiRoomError::InvalidInput(
                "title and content are required".into(),
            ));
        }
        let dir = self.ensure_agent_dir(agent_id)?;
        let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
        let base = match file_prefix {
            Some(prefix) if !prefix.is_empty() => format!("{prefix}-{stamp}-{}", slug(&title, 36)),
            _ => format!("{stamp}-{}", slug(&title, 40)),
        };
        let mut name = format!("{base}.md");
        let mut n = 2;
        while dir.join(NOTES_DIR).join(&name).exists() {
            name = format!("{base}-{n}.md");
            n += 1;
        }
        let rel = format!("{NOTES_DIR}/{name}");
        let summary = gist_line(content, 80);
        let sources_line = format_sources_yaml(sources);
        let supersedes_line = supersedes
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("supersedes: {s}\n"))
            .unwrap_or_default();
        let episodes_line = if from_episodes.is_empty() {
            String::new()
        } else {
            format!(
                "from_episodes: [{}]\n",
                from_episodes
                    .iter()
                    .map(|e| format!("\"{e}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let note = format!(
            "---\nname: {title}\ndescription: {summary}\ntype: {kind}\n{sources_line}{supersedes_line}{episodes_line}created: {}\n---\n\n{}\n",
            Utc::now().to_rfc3339(),
            content.trim()
        );
        fs::write(dir.join(&rel), note)?;
        if let Some(old_rel) = supersedes.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = self.mark_superseded(agent_id, old_rel, &rel);
        }
        self.upsert_index_entry(agent_id, &rel, &title, &summary, sources)?;
        let _ = self.compact_index_if_needed(agent_id, INDEX_BUDGET_CHARS);
        Ok(rel)
    }

    /// Updates an existing note under `notes/*.md` and refreshes its `MEMORY.md` pointer.
    pub fn update_note(
        &self,
        agent_id: &str,
        rel: &str,
        title: &str,
        content: &str,
        kind: &str,
        sources: &[String],
    ) -> Result<()> {
        let rel_clean = rel.trim();
        if !rel_clean.starts_with("notes/") {
            return Err(AiRoomError::InvalidInput(
                "Only files under notes/ can be updated as notes".into(),
            ));
        }
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() || content.trim().is_empty() {
            return Err(AiRoomError::InvalidInput(
                "title and content are required".into(),
            ));
        }
        let summary = gist_line(content, 80);
        let sources_line = format_sources_yaml(sources);
        let note = format!(
            "---\nname: {title}\ndescription: {summary}\ntype: {kind}\n{sources_line}updated: {}\n---\n\n{}\n",
            Utc::now().to_rfc3339(),
            content.trim()
        );
        self.write_file(agent_id, rel_clean, &note)?;
        self.upsert_index_entry(agent_id, rel_clean, &title, &summary, sources)?;
        let _ = self.compact_index_if_needed(agent_id, INDEX_BUDGET_CHARS);
        Ok(())
    }

    /// Marks an existing note under `notes/` as superseded by `new_rel` and removes it from `MEMORY.md`.
    pub fn mark_superseded(&self, agent_id: &str, old_rel: &str, new_rel: &str) -> Result<()> {
        let old_clean = old_rel.trim();
        if !old_clean.starts_with("notes/") {
            return Err(AiRoomError::InvalidInput(
                "Only notes under notes/ can be marked superseded".into(),
            ));
        }
        let existing = self.read(agent_id, old_clean)?;
        let updated = if let Some(rest) = existing.strip_prefix("---\n") {
            if let Some(end) = rest.find("\n---") {
                let header = &rest[..end];
                let tail = &rest[end..];
                let mut kept: Vec<&str> = header
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("superseded_by:"))
                    .collect();
                let tag = format!("superseded_by: {new_rel}");
                kept.push(&tag);
                format!("---\n{}{tail}", kept.join("\n"))
            } else {
                format!("---\nsuperseded_by: {new_rel}\n---\n\n{existing}")
            }
        } else {
            format!("---\nsuperseded_by: {new_rel}\n---\n\n{existing}")
        };
        self.write_file(agent_id, old_clean, &updated)?;
        self.remove_from_index(agent_id, old_clean)?;
        Ok(())
    }

    /// Replaces an existing index bullet pointing to `rel` or appends a new one.
    pub fn upsert_index_entry(
        &self,
        agent_id: &str,
        rel: &str,
        title: &str,
        summary: &str,
        sources: &[String],
    ) -> Result<()> {
        let dir = self.ensure_agent_dir(agent_id)?;
        let index = dir.join(MEMORY_INDEX);
        let current = fs::read_to_string(&index).unwrap_or_default();
        let needle = format!("({rel})");
        let new_line = format_index_line(rel, title, summary, sources);
        let next = if current.trim().is_empty() {
            format!("{INDEX_HEADER}{new_line}\n")
        } else {
            let mut replaced = false;
            let mut lines: Vec<String> = current
                .lines()
                .map(|line| {
                    if !replaced && line.contains(&needle) {
                        replaced = true;
                        new_line.clone()
                    } else {
                        line.to_string()
                    }
                })
                .collect();
            if !replaced {
                lines.push(new_line);
            }
            let mut out = lines.join("\n");
            out.push('\n');
            out
        };
        fs::write(index, next)?;
        Ok(())
    }

    /// Removes index lines pointing to `rel` from `MEMORY.md` if it exists.
    pub fn remove_from_index(&self, agent_id: &str, rel: &str) -> Result<()> {
        let dir = self.agent_dir(agent_id)?;
        let index = dir.join(MEMORY_INDEX);
        let Ok(current) = fs::read_to_string(&index) else {
            return Ok(());
        };
        let needle = format!("({rel})");
        let kept: Vec<&str> = current
            .lines()
            .filter(|line| !line.contains(&needle))
            .collect();
        let mut out = kept.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        if out != current {
            fs::write(index, out)?;
        }
        Ok(())
    }

    /// Trims oldest auto-consolidated index bullets first when `MEMORY.md` exceeds `budget_chars`.
    pub fn compact_index_if_needed(&self, agent_id: &str, budget_chars: usize) -> Result<bool> {
        let dir = self.agent_dir(agent_id)?;
        let index = dir.join(MEMORY_INDEX);
        let Ok(current) = fs::read_to_string(&index) else {
            return Ok(false);
        };
        if current.trim().chars().count() <= budget_chars {
            return Ok(false);
        }
        let mut lines: Vec<String> = current.lines().map(str::to_string).collect();
        let total_chars = |ls: &[String]| -> usize {
            ls.iter().map(|l| l.chars().count() + 1).sum::<usize>()
        };
        // First drop oldest auto-consolidated lines.
        let mut idx = 0;
        while total_chars(&lines) > budget_chars && idx < lines.len() {
            if lines[idx].trim_start().starts_with("- ")
                && lines[idx].contains("(notes/consolidated-")
            {
                lines.remove(idx);
            } else {
                idx += 1;
            }
        }
        // If still over budget, drop oldest bullet lines while keeping at least the newest 5.
        let mut bullet_positions: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.trim_start().starts_with("- "))
            .map(|(i, _)| i)
            .collect();
        while total_chars(&lines) > budget_chars && bullet_positions.len() > 5 {
            let remove_at = bullet_positions.remove(0);
            lines.remove(remove_at);
            for pos in &mut bullet_positions {
                if *pos > remove_at {
                    *pos -= 1;
                }
            }
        }
        let mut out = lines.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        if out != current {
            fs::write(index, out)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Writes or overwrites one markdown memory file inside the agent's directory.
    pub fn write_file(&self, agent_id: &str, rel: &str, content: &str) -> Result<usize> {
        let rel_path = validate_rel_path(rel, true)?;
        if content.len() as u64 > MAX_FILE_BYTES {
            return Err(AiRoomError::InvalidInput("Memory file too large".into()));
        }
        let dir = self.ensure_agent_dir(agent_id)?;
        let canonical_dir = fs::canonicalize(&dir)?;
        let full = dir.join(&rel_path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
            let canonical_parent = fs::canonicalize(parent)?;
            if !canonical_parent.starts_with(&canonical_dir) {
                return Err(AiRoomError::Permission(
                    "Path outside memory directory".into(),
                ));
            }
        }
        if let Ok(meta) = fs::symlink_metadata(&full) {
            if meta.file_type().is_symlink() {
                return Err(AiRoomError::Permission(
                    "Refusing to write through symlink".into(),
                ));
            }
            let canonical = fs::canonicalize(&full)?;
            if !canonical.starts_with(&canonical_dir) || !canonical.is_file() {
                return Err(AiRoomError::Permission(
                    "Path outside memory directory".into(),
                ));
            }
        }
        fs::write(&full, content)?;
        Ok(content.len())
    }

    /// Deletes one markdown memory file inside the agent's directory.
    /// When deleting a note under `notes/`, also removes its pointer line from `MEMORY.md`.
    pub fn delete_file(&self, agent_id: &str, rel: &str) -> Result<()> {
        let rel_path = validate_rel_path(rel, true)?;
        let dir = self.agent_dir(agent_id)?;
        let canonical_dir = fs::canonicalize(&dir)
            .map_err(|_| AiRoomError::NotFound("Memory directory".into()))?;
        let full = dir.join(&rel_path);
        if let Ok(meta) = fs::symlink_metadata(&full) {
            if meta.file_type().is_symlink() {
                return Err(AiRoomError::Permission(
                    "Refusing to delete symlink".into(),
                ));
            }
        }
        let canonical = fs::canonicalize(&full)
            .map_err(|_| AiRoomError::NotFound(format!("Memory file {rel}")))?;
        if !canonical.starts_with(&canonical_dir) || !canonical.is_file() {
            return Err(AiRoomError::Permission(
                "Path outside memory directory".into(),
            ));
        }
        fs::remove_file(&canonical)?;
        let rel_norm = rel_path.to_string_lossy().replace('\\', "/");
        if rel_norm.starts_with("notes/") {
            let _ = self.remove_from_index(agent_id, &rel_norm);
        }
        Ok(())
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
                let size_bytes = fs::metadata(p).map(|m| m.len()).unwrap_or(content.len() as u64);
                let (fm, title, summary) = title_and_summary(&content);
                let rel = Self::rel(&dir, p);
                let category = category_for_rel(&rel).to_string();
                Some(MemoryEntry {
                    path: rel,
                    category,
                    title,
                    summary,
                    kind: fm.kind,
                    sources: fm.sources,
                    superseded_by: fm.superseded_by,
                    size_bytes,
                    modified_at: modified(p),
                })
            })
            .collect();
        out.sort_by(|a, b| {
            (b.path == MEMORY_INDEX)
                .cmp(&(a.path == MEMORY_INDEX))
                .then_with(|| a.superseded_by.is_some().cmp(&b.superseded_by.is_some()))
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
            let (fm, title, _) = title_and_summary(&content);
            let snippet = lowered
                .first()
                .and_then(|t| {
                    let line = content
                        .lines()
                        .find(|l| l.to_lowercase().contains(t.as_str()))?;
                    Some(clip(line.trim(), 160))
                })
                .unwrap_or_default();
            let rel = Self::rel(&dir, &p);
            let category = category_for_rel(&rel).to_string();
            out.push(MemoryHit {
                path: rel,
                category,
                title,
                snippet,
                kind: fm.kind,
                superseded_by: fm.superseded_by,
                modified_at: modified(&p),
            });
        }
        out.sort_by(|a, b| {
            a.superseded_by
                .is_some()
                .cmp(&b.superseded_by.is_some())
                .then_with(|| b.modified_at.cmp(&a.modified_at))
                .then_with(|| b.path.cmp(&a.path))
        });
        out.truncate(limit);
        Ok(out)
    }

    /// Reads one memory file; the path must stay inside the agent's directory.
    pub fn read(&self, agent_id: &str, rel: &str) -> Result<String> {
        let dir = self.agent_dir(agent_id)?;
        let rel_path = validate_rel_path(rel, false)?;
        let full = dir.join(rel_path);
        let canonical_dir = fs::canonicalize(&dir)
            .map_err(|_| AiRoomError::NotFound("Memory directory".into()))?;
        let canonical = fs::canonicalize(&full)
            .map_err(|_| AiRoomError::NotFound(format!("Memory file {rel}")))?;
        if !canonical.starts_with(&canonical_dir) || !canonical.is_file() {
            return Err(AiRoomError::Permission(
                "Path outside memory directory".into(),
            ));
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
            .remember(
                "agent-a",
                "串口重连上限",
                "重连上限 30 秒，指数退避",
                "decision",
                &["abcdef123456".into()],
            )
            .unwrap();
        assert!(rel.starts_with("notes/"));
        let index = store.read_index("agent-a", 4000).unwrap();
        assert!(
            index.contains("串口重连上限") && index.contains("#abcdef12"),
            "{index}"
        );
        let hits = store
            .search("agent-a", &["重连".into(), "30".into()], 10)
            .unwrap();
        assert!(hits.iter().any(|h| h.path == rel && h.category == "note"));
        assert!(store
            .search("agent-b", &["重连".into()], 10)
            .unwrap()
            .is_empty());
        assert!(store.read("agent-a", &rel).unwrap().contains("指数退避"));
        assert!(store.read("agent-a", "../agent-b/MEMORY.md").is_err());
        assert!(store.read("agent-a", "/etc/passwd").is_err());
        assert!(store.agent_dir("../x").is_err());
        let ignore = fs::read_to_string(tmp.path().join(".airoom/.gitignore")).unwrap();
        assert_eq!(ignore, "chat.db*\nmemory/\n");
        let listed = store.list("agent-a", 10).unwrap();
        assert_eq!(listed[0].path, MEMORY_INDEX);
        assert_eq!(listed[0].category, "index");
        assert!(listed.iter().any(|e| {
            e.path == rel
                && e.title == "串口重连上限"
                && e.kind.as_deref() == Some("decision")
                && e.sources == vec!["#abcdef123456".to_string()]
        }));
    }

    #[test]
    fn write_delete_supersede_and_compact_index_enforce_boundaries() {
        let tmp = tempfile::tempdir().unwrap();
        let store = MemoryStore::for_workspace(tmp.path());
        let old = store
            .remember("a", "旧策略", "旧重连 10 秒", "decision", &["1111aaaa".into()])
            .unwrap();
        let newer = store
            .remember_with_options(
                "a",
                "新策略",
                "新重连 30 秒",
                "decision",
                &["2222bbbb".into()],
                Some(&old),
                &[],
                None,
            )
            .unwrap();

        let old_text = store.read("a", &old).unwrap();
        assert!(old_text.contains(&format!("superseded_by: {newer}")));
        let index = store.read_index("a", 4000).unwrap();
        assert!(!index.contains(&old), "superseded note should leave index: {index}");
        assert!(index.contains(&newer));

        // Update existing note refreshes index in place without duplicate lines.
        store
            .update_note("a", &newer, "新策略 v2", "改为 45 秒", "decision", &["3333cccc".into()])
            .unwrap();
        let index2 = store.read_index("a", 4000).unwrap();
        assert_eq!(index2.matches(&newer).count(), 1);
        assert!(index2.contains("新策略 v2") && index2.contains("#3333cccc"));

        // Reject traversal and non-.md writes.
        assert!(store.write_file("a", "../escape.md", "bad").is_err());
        assert!(store.write_file("a", "notes/script.sh", "bad").is_err());
        assert!(store.delete_file("a", "../escape.md").is_err());

        // Delete removes file and its MEMORY.md line.
        store.delete_file("a", &newer).unwrap();
        assert!(store.read("a", &newer).is_err());
        let index3 = store.read_index("a", 4000).unwrap_or_default();
        assert!(!index3.contains(&newer));

        // Index compaction prunes oldest consolidated lines first.
        let mut big = String::from(INDEX_HEADER);
        for i in 0..40 {
            big.push_str(&format!(
                "- [自动整理 {i}](notes/consolidated-{i:02}.md) — {}\n",
                "这是一条很长的自动整理摘要".repeat(4)
            ));
        }
        big.push_str("- [手工重要结论](notes/manual.md) — 必须保留\n");
        store.write_file("a", MEMORY_INDEX, &big).unwrap();
        assert!(store.compact_index_if_needed("a", 1200).unwrap());
        let compacted = store.read_index("a", 4000).unwrap();
        assert!(compacted.chars().count() <= 1200);
        assert!(compacted.contains("notes/manual.md"));
    }

    #[test]
    fn latest_episode_is_per_room() {
        let tmp = tempfile::tempdir().unwrap();
        let store = MemoryStore::for_workspace(tmp.path());
        store
            .write_episode("a", "room1111-x", "研发群", "2027-01-01T01:00:00Z", "old")
            .unwrap();
        store
            .write_episode("a", "room1111-x", "研发群", "2027-01-02T01:00:00Z", "new")
            .unwrap();
        store
            .write_episode("a", "room2222-y", "其他", "2027-01-03T01:00:00Z", "other")
            .unwrap();
        let (path, body) = store.latest_episode("a", "room1111-x").unwrap();
        assert!(path.starts_with("episodes/") && path.contains("_room1111_"));
        assert_eq!(body, "new");
    }
}

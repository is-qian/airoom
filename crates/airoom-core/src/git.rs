use crate::error::{AiRoomError, Result};
use crate::models::{
    GitDiffFile, GitDiffLine, GitFileChange, GitMergeResult, GitRepoInfo, GitStatusResponse, Room,
};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

pub mod panel;

const MAX_DIFF_BYTES: usize = 512 * 1024;
const MAX_DIFF_LINES: usize = 3000;

/// Returns the active working directory for a room: its bound worktree when present and on disk,
/// otherwise the parent workspace root.
pub fn resolve_room_effective_path(workspace_root: &Path, room: Option<&Room>) -> PathBuf {
    if let Some(r) = room {
        if let Some(ref wt_path) = r.worktree_path {
            let trimmed = wt_path.trim();
            if !trimmed.is_empty() {
                let candidate = PathBuf::from(trimmed);
                if candidate.is_dir() {
                    return candidate;
                }
            }
        }
    }
    workspace_root.to_path_buf()
}

fn run_git(dir: &Path, args: &[&str]) -> Result<std::process::Output> {
    Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| AiRoomError::Other(format!("Failed to execute git: {e}")))
}

fn git_stdout_trimmed(dir: &Path, args: &[&str]) -> Option<String> {
    let out = run_git(dir, args).ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub fn git_repo_root(dir: &Path) -> Option<PathBuf> {
    git_stdout_trimmed(dir, &["rev-parse", "--show-toplevel"]).map(PathBuf::from)
}

pub fn current_branch_name(dir: &Path) -> Option<String> {
    git_stdout_trimmed(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .or_else(|| git_stdout_trimmed(dir, &["rev-parse", "--short", "HEAD"]))
}

fn has_head_commit(dir: &Path) -> bool {
    run_git(dir, &["rev-parse", "--verify", "HEAD"])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn sanitize_branch_slug(raw: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() || lower == '_' || lower == '.' {
            slug.push(lower);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') || slug.ends_with('.') {
        slug.pop();
    }
    slug
}

fn validate_requested_branch(dir: &Path, branch: &str) -> Result<String> {
    let trimmed = branch.trim();
    if trimmed.is_empty() {
        return Err(AiRoomError::InvalidInput("Branch name cannot be empty".into()));
    }
    if trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(AiRoomError::InvalidInput(format!(
            "Invalid git branch name: {trimmed}"
        )));
    }
    let out = run_git(dir, &["check-ref-format", "--branch", trimmed])?;
    if !out.status.success() {
        return Err(AiRoomError::InvalidInput(format!(
            "Invalid git branch name: {trimmed}"
        )));
    }
    Ok(trimmed.to_string())
}

fn branch_exists(dir: &Path, branch: &str) -> bool {
    let ref_name = format!("refs/heads/{branch}");
    run_git(dir, &["show-ref", "--verify", "--quiet", &ref_name])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Creates a git worktree for `room_id` under `worktrees_root/<workspace_id>/<short_room_id>`.
/// Returns `(worktree_path, branch_name)`.
pub fn create_room_worktree(
    workspace_root: &Path,
    worktrees_root: &Path,
    workspace_id: &str,
    room_id: &str,
    room_name: &str,
    requested_branch: Option<&str>,
) -> Result<(String, String)> {
    let repo_root = git_repo_root(workspace_root).ok_or_else(|| {
        AiRoomError::InvalidInput(format!(
            "Workspace '{}' is not a Git repository",
            workspace_root.display()
        ))
    })?;

    if !has_head_commit(&repo_root) {
        return Err(AiRoomError::InvalidInput(
            "Git repository has no commits yet; create an initial commit before creating a worktree".into(),
        ));
    }

    let short_id: String = room_id.chars().filter(|c| c.is_ascii_alphanumeric()).take(8).collect();
    let short_id = if short_id.is_empty() {
        "room".to_string()
    } else {
        short_id
    };

    let branch = match requested_branch.map(str::trim).filter(|s| !s.is_empty()) {
        Some(custom) => validate_requested_branch(&repo_root, custom)?,
        None => {
            let slug = sanitize_branch_slug(room_name);
            let candidate = if slug.is_empty() {
                format!("airoom/{short_id}")
            } else {
                format!("airoom/{slug}-{short_id}")
            };
            validate_requested_branch(&repo_root, &candidate)?
        }
    };

    let ws_wt_dir = worktrees_root.join(workspace_id);
    std::fs::create_dir_all(&ws_wt_dir)?;
    let wt_path = ws_wt_dir.join(&short_id);
    if wt_path.exists() {
        return Err(AiRoomError::InvalidInput(format!(
            "Worktree directory already exists: {}",
            wt_path.display()
        )));
    }
    let wt_path_str = wt_path.to_string_lossy().to_string();

    let out = if branch_exists(&repo_root, &branch) {
        run_git(&repo_root, &["worktree", "add", &wt_path_str, &branch])?
    } else {
        run_git(
            &repo_root,
            &["worktree", "add", "-b", &branch, &wt_path_str, "HEAD"],
        )?
    };

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(AiRoomError::Other(format!(
            "git worktree add failed: {}",
            if stderr.is_empty() {
                format!("exit {}", out.status)
            } else {
                stderr
            }
        )));
    }

    let canonical_wt = std::fs::canonicalize(&wt_path).unwrap_or(wt_path);
    Ok((canonical_wt.to_string_lossy().to_string(), branch))
}

pub fn remove_room_worktree(
    workspace_root: &Path,
    worktree_path: &str,
    force: bool,
) -> Result<()> {
    let trimmed = worktree_path.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let repo_root = git_repo_root(workspace_root).unwrap_or_else(|| workspace_root.to_path_buf());
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(trimmed);

    let out = run_git(&repo_root, &args)?;
    if !out.status.success() {
        let wt = Path::new(trimmed);
        if wt.exists() {
            if force {
                std::fs::remove_dir_all(wt)?;
            } else {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(AiRoomError::Other(format!(
                    "git worktree remove failed: {stderr}"
                )));
            }
        }
    }
    let _ = run_git(&repo_root, &["worktree", "prune"]);
    Ok(())
}

pub fn build_repo_info(workspace_root: &Path, room: Option<&Room>) -> GitRepoInfo {
    let room_wt_path = room
        .and_then(|r| r.worktree_path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let room_wt_branch = room
        .and_then(|r| r.worktree_branch.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let worktree_exists = room_wt_path.map(|p| Path::new(p).is_dir()).unwrap_or(false);
    let effective = resolve_room_effective_path(workspace_root, room);
    let effective_str = effective.to_string_lossy().to_string();

    let base_repo_root = git_repo_root(workspace_root);
    let effective_repo_root = git_repo_root(&effective);
    let is_git_repo = effective_repo_root.is_some();

    GitRepoInfo {
        is_git_repo,
        repo_root: effective_repo_root
            .as_ref()
            .or(base_repo_root.as_ref())
            .map(|p| p.to_string_lossy().to_string()),
        current_branch: if is_git_repo {
            current_branch_name(&effective)
        } else {
            None
        },
        base_branch: base_repo_root.as_deref().and_then(current_branch_name),
        effective_path: effective_str,
        is_worktree: room_wt_path.is_some(),
        worktree_branch: room_wt_branch,
        worktree_exists,
    }
}

fn parse_numstat_map(dir: &Path, cached: bool) -> HashMap<String, (usize, usize)> {
    let args: &[&str] = if cached {
        &["diff", "--cached", "--numstat", "-z"]
    } else {
        &["diff", "--numstat", "-z"]
    };
    let Ok(out) = run_git(dir, args) else {
        return HashMap::new();
    };
    if !out.status.success() {
        return HashMap::new();
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    parse_numstat(raw.split_terminator('\0'))
}

fn parse_numstat<'a>(mut fields: impl Iterator<Item = &'a str>) -> HashMap<String, (usize, usize)> {
    let mut map = HashMap::new();
    while let Some(line) = fields.next() {
        let mut parts = line.splitn(3, '\t');
        let Some(add_str) = parts.next() else {
            continue;
        };
        let Some(del_str) = parts.next() else {
            continue;
        };
        let Some(path) = parts.next() else {
            continue;
        };
        let path = if path.is_empty() {
            fields.next();
            let Some(new_path) = fields.next() else { break };
            new_path
        } else {
            path
        };
        let add = add_str.parse::<usize>().unwrap_or(0);
        let del = del_str.parse::<usize>().unwrap_or(0);
        let entry = map.entry(path.to_string()).or_insert((0, 0));
        entry.0 += add;
        entry.1 += del;
    }
    map
}

fn map_porcelain_status(x: char, y: char) -> String {
    if x == '?' && y == '?' {
        return "untracked".into();
    }
    if x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D') {
        return "conflicted".into();
    }
    let code = if y != ' ' && y != '?' { y } else { x };
    let status = match code {
        'A' => "added",
        'D' => "deleted",
        'R' => "renamed",
        'C' => "copied",
        'M' | 'T' => "modified",
        _ => "modified",
    };
    status.to_string()
}

fn read_untracked_prefix(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // One extra byte detects truncation even if the file grows during the read.
    File::open(path)?
        .take(MAX_DIFF_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|&b| b == 0)
}

fn untracked_line_count(path: &Path, meta: &fs::Metadata) -> io::Result<usize> {
    if meta.is_symlink() {
        return Ok(1);
    }
    if !meta.is_file() || meta.len() > MAX_DIFF_BYTES as u64 {
        return Ok(0);
    }
    let bytes = read_untracked_prefix(path)?;
    if bytes.len() > MAX_DIFF_BYTES || looks_binary(&bytes) {
        return Ok(0);
    }
    Ok(std::str::from_utf8(&bytes).map_or(0, |s| s.lines().count()))
}

fn file_changes(dir: &Path, include_stats: bool) -> Result<Vec<GitFileChange>> {
    let out = run_git(dir, &["status", "--porcelain=v1", "-z", "-uall"])?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(AiRoomError::Other(format!("git status failed: {stderr}")));
    }
    let stats = [false, true].map(|cached| {
        if include_stats {
            parse_numstat_map(dir, cached)
        } else {
            HashMap::new()
        }
    });
    let mut tokens = out.stdout.split(|b| *b == 0);
    let mut changes = Vec::new();
    while let Some(entry) = tokens.next() {
        if entry.len() < 4 {
            continue;
        }
        let (x, y) = (entry[0] as char, entry[1] as char);
        let renamed = matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C');
        let old_path = if renamed {
            tokens.next().and_then(|p| std::str::from_utf8(p).ok())
        } else {
            None
        };
        let Ok(path) = std::str::from_utf8(&entry[3..]) else {
            continue;
        };
        // Untracked nested repositories are separate selections, never gitlinks to add in bulk.
        if path.ends_with('/') {
            continue;
        }
        let status = map_porcelain_status(x, y);
        let mut push = |status: String, staged: bool| {
            let meta = if include_stats && !staged && status != "deleted" {
                fs::symlink_metadata(dir.join(path)).ok()
            } else {
                None
            };
            let (additions, deletions) = if status == "untracked" {
                let lines = meta
                    .as_ref()
                    .and_then(|m| untracked_line_count(&dir.join(path), m).ok());
                (lines.unwrap_or(0), 0)
            } else {
                stats[staged as usize]
                    .get(path)
                    .copied()
                    .unwrap_or_default()
            };
            let old_path = if status == "renamed" {
                old_path.map(str::to_owned)
            } else {
                None
            };
            let size_bytes = meta.filter(|m| m.is_file()).map_or(0, |m| m.len());
            changes.push(GitFileChange {
                path: path.into(),
                old_path,
                status,
                staged,
                size_bytes,
                additions,
                deletions,
            });
        };
        if matches!(status.as_str(), "conflicted" | "untracked") {
            push(status, false);
        } else {
            if x != ' ' {
                push(map_porcelain_status(x, ' '), true);
            }
            if y != ' ' {
                push(map_porcelain_status(' ', y), false);
            }
        }
    }
    Ok(changes)
}

pub fn get_git_status(workspace_root: &Path, room: Option<&Room>) -> Result<GitStatusResponse> {
    let repo = build_repo_info(workspace_root, room);
    let mut status = GitStatusResponse {
        repo,
        changes: Vec::new(),
        branches: Vec::new(),
        remote_branches: Vec::new(),
        upstream: None,
        detached: false,
        ahead: 0,
        behind: 0,
    };
    let Some(root) = status
        .repo
        .repo_root
        .as_deref()
        .filter(|_| status.repo.is_git_repo)
    else {
        return Ok(status);
    };
    let dir = Path::new(root);
    status.changes = file_changes(dir, true)?;
    status.detached = git_stdout_trimmed(dir, &["symbolic-ref", "--quiet", "HEAD"]).is_none();
    let refs = git_stdout_trimmed(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname)%09%(symref)%09%(HEAD)%09%(upstream:short)",
            "refs/heads",
            "refs/remotes",
        ],
    )
    .unwrap_or_default();
    for line in refs.lines() {
        let mut parts = line.split('\t');
        let name = parts.next().unwrap_or_default();
        if !parts.next().unwrap_or_default().is_empty() {
            continue;
        }
        if let Some(local) = name.strip_prefix("refs/heads/") {
            status.branches.push(local.to_string());
            if parts.next() == Some("*") {
                status.upstream = parts.next().filter(|s| !s.is_empty()).map(str::to_owned);
            }
        } else if let Some(remote) = name.strip_prefix("refs/remotes/") {
            status.remote_branches.push(remote.to_string());
        }
    }
    let base = if status.repo.is_worktree {
        status.repo.base_branch.as_deref()
    } else {
        status.upstream.as_deref().map(|_| "@{upstream}")
    };
    if let Some(base) = base {
        let range = format!("{base}...HEAD");
        if let Some(counts) =
            git_stdout_trimmed(dir, &["rev-list", "--left-right", "--count", &range])
        {
            let mut parts = counts.split_whitespace();
            status.behind = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            status.ahead = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        }
    }
    Ok(status)
}

fn validate_relative_repo_path(rel_path: &str) -> Result<PathBuf> {
    if rel_path.is_empty() {
        return Err(AiRoomError::InvalidInput(
            "File path cannot be empty".into(),
        ));
    }
    let mut clean = PathBuf::new();
    for comp in Path::new(rel_path).components() {
        match comp {
            Component::Normal(p) => clean.push(p),
            Component::CurDir => {}
            _ => {
                return Err(AiRoomError::Permission(
                    "Diff file path must stay inside repository".into(),
                ));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(AiRoomError::InvalidInput(
            "Invalid relative file path".into(),
        ));
    }
    Ok(clean)
}

fn parse_hunk_header(line: &str) -> Option<(usize, usize)> {
    // Format: @@ -old_start[,old_count] +new_start[,new_count] @@...
    let after_at = line.strip_prefix("@@ ")?;
    let end_at = after_at.find(" @@")?;
    let range_part = &after_at[..end_at];
    let mut old_start = 1usize;
    let mut new_start = 1usize;
    for tok in range_part.split_whitespace() {
        if let Some(rest) = tok.strip_prefix('-') {
            let num = rest.split(',').next().unwrap_or("1");
            old_start = num.parse::<usize>().unwrap_or(1);
        } else if let Some(rest) = tok.strip_prefix('+') {
            let num = rest.split(',').next().unwrap_or("1");
            new_start = num.parse::<usize>().unwrap_or(1);
        }
    }
    Some((old_start, new_start))
}

fn parse_unified_diff(raw: &str) -> (bool, bool, Vec<GitDiffLine>) {
    let mut is_binary = false;
    let mut truncated = false;
    let mut lines = Vec::new();
    let mut in_hunk = false;
    let mut old_ln = 0usize;
    let mut new_ln = 0usize;

    for raw_line in raw.lines() {
        if lines.len() >= MAX_DIFF_LINES {
            truncated = true;
            break;
        }
        let binary = raw_line.starts_with("Binary files ") || raw_line == "GIT binary patch";
        if binary || raw_line.starts_with("old mode ") || raw_line.starts_with("new mode ") {
            is_binary |= binary;
            lines.push(GitDiffLine {
                kind: "meta".to_string(),
                old_line: None,
                new_line: None,
                content: raw_line.to_string(),
            });
            continue;
        }
        if raw_line.starts_with("@@ ") {
            if let Some((o, n)) = parse_hunk_header(raw_line) {
                old_ln = o;
                new_ln = n;
                in_hunk = true;
            }
            lines.push(GitDiffLine {
                kind: "hunk".to_string(),
                old_line: None,
                new_line: None,
                content: raw_line.to_string(),
            });
            continue;
        }
        if !in_hunk {
            continue;
        }
        if let Some(content) = raw_line.strip_prefix('+') {
            lines.push(GitDiffLine {
                kind: "add".to_string(),
                old_line: None,
                new_line: Some(new_ln),
                content: content.to_string(),
            });
            new_ln += 1;
        } else if let Some(content) = raw_line.strip_prefix('-') {
            lines.push(GitDiffLine {
                kind: "del".to_string(),
                old_line: Some(old_ln),
                new_line: None,
                content: content.to_string(),
            });
            old_ln += 1;
        } else if let Some(content) = raw_line.strip_prefix(' ') {
            lines.push(GitDiffLine {
                kind: "context".to_string(),
                old_line: Some(old_ln),
                new_line: Some(new_ln),
                content: content.to_string(),
            });
            old_ln += 1;
            new_ln += 1;
        } else if raw_line.starts_with('\\') {
            lines.push(GitDiffLine {
                kind: "meta".to_string(),
                old_line: None,
                new_line: None,
                content: raw_line.to_string(),
            });
        }
    }

    (is_binary, truncated, lines)
}

pub fn get_git_diff(
    workspace_root: &Path,
    room: Option<&Room>,
    file_path: &str,
) -> Result<GitDiffFile> {
    let effective = resolve_room_effective_path(workspace_root, room);
    let root = git_repo_root(&effective)
        .ok_or_else(|| AiRoomError::InvalidInput("Not a Git repository".into()))?;
    diff_file(&root, file_path, None)
}

fn read_git_prefix(dir: &Path, command: &str, args: &[&str]) -> Result<Vec<u8>> {
    // Avoid blocking on a full stderr pipe while reading a bounded amount of stdout.
    let mut errors = tempfile::tempfile()?;
    let mut child = Command::new("git")
        .current_dir(dir)
        .args(["--literal-pathspecs", command])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(errors.try_clone()?)
        .spawn()?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(MAX_DIFF_BYTES as u64 + 1)
        .read_to_end(&mut bytes);
    let truncated = bytes.len() > MAX_DIFF_BYTES;
    if truncated || read.is_err() {
        let _ = child.kill();
    }
    let result = child.wait()?;
    read?;
    if !result.success() && !truncated {
        errors.rewind()?;
        let mut stderr = Vec::new();
        errors.take(8192).read_to_end(&mut stderr)?;
        return Err(AiRoomError::Other(format!(
            "git {command} failed: {}",
            String::from_utf8_lossy(&stderr).trim()
        )));
    }
    Ok(bytes)
}

fn diff_file(effective: &Path, file_path: &str, staged: Option<bool>) -> Result<GitDiffFile> {
    let rel = validate_relative_repo_path(file_path)?;
    let rel_str = rel
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/");
    let entry = file_changes(effective, false)?
        .into_iter()
        .find(|c| c.path == rel_str && staged.is_none_or(|v| c.staged == v))
        .ok_or_else(|| AiRoomError::InvalidInput("File is no longer changed".into()))?;
    let file_status = entry.status;
    if file_status == "untracked" {
        let abs = effective.join(&rel);
        let meta = fs::symlink_metadata(&abs)?;
        let bytes = if meta.is_symlink() {
            fs::read_link(&abs)?
                .to_string_lossy()
                .into_owned()
                .into_bytes()
        } else if meta.is_file() {
            read_untracked_prefix(&abs)?
        } else {
            return Err(AiRoomError::InvalidInput(
                "Cannot preview this file type".into(),
            ));
        };
        if looks_binary(&bytes) {
            return Ok(GitDiffFile {
                path: rel_str,
                status: file_status,
                is_binary: true,
                truncated: false,
                lines: Vec::new(),
            });
        }
        let truncated_bytes = bytes.len() > MAX_DIFF_BYTES;
        let slice = if truncated_bytes {
            &bytes[..MAX_DIFF_BYTES]
        } else {
            &bytes[..]
        };
        let text = String::from_utf8_lossy(slice);
        let mut lines = Vec::new();
        let mut line_truncated = false;
        for (idx, line) in text.lines().enumerate() {
            if idx >= MAX_DIFF_LINES {
                line_truncated = true;
                break;
            }
            lines.push(GitDiffLine {
                kind: "add".to_string(),
                old_line: None,
                new_line: Some(idx + 1),
                content: line.to_string(),
            });
        }
        return Ok(GitDiffFile {
            path: rel_str,
            status: file_status,
            is_binary: false,
            truncated: truncated_bytes || line_truncated,
            lines,
        });
    }

    let mut args = vec!["--no-ext-diff", "-U3"];
    match staged {
        Some(true) => args.push("--cached"),
        Some(false) => {}
        None if has_head_commit(effective) => args.push("HEAD"),
        None if entry.staged => args.push("--cached"),
        None => {}
    }
    args.extend(["--", &rel_str]);
    if let Some(old) = entry.old_path.as_deref() {
        args.push(old);
    }
    let raw_bytes = read_git_prefix(effective, "diff", &args)?;
    Ok(parsed_diff(rel_str, file_status, &raw_bytes))
}

fn parsed_diff(path: String, status: String, raw_bytes: &[u8]) -> GitDiffFile {
    let byte_truncated = raw_bytes.len() > MAX_DIFF_BYTES;
    let slice = &raw_bytes[..raw_bytes.len().min(MAX_DIFF_BYTES)];
    let raw_str = String::from_utf8_lossy(slice);
    let (is_binary, line_truncated, lines) = parse_unified_diff(&raw_str);

    GitDiffFile {
        path,
        status,
        is_binary,
        truncated: byte_truncated || line_truncated,
        lines,
    }
}

pub fn commit_room_changes(effective_path: &Path, message: &str) -> Result<String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err(AiRoomError::InvalidInput(
            "Commit message cannot be empty".into(),
        ));
    }
    let commit_out = run_git(effective_path, &["commit", "-m", trimmed])?;
    if !commit_out.status.success() {
        let stderr = String::from_utf8_lossy(&commit_out.stderr)
            .trim()
            .to_string();
        let stdout = String::from_utf8_lossy(&commit_out.stdout)
            .trim()
            .to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(AiRoomError::Other(format!("git commit failed: {detail}")));
    }
    Ok(String::from_utf8_lossy(&commit_out.stdout)
        .trim()
        .to_string())
}

pub fn merge_room_worktree(
    workspace_root: &Path,
    worktree_path: &str,
    branch: &str,
    commit_message: Option<&str>,
) -> Result<GitMergeResult> {
    let wt = Path::new(worktree_path);
    if !wt.is_dir() {
        return Err(AiRoomError::InvalidInput(format!(
            "Worktree directory does not exist: {worktree_path}"
        )));
    }

    let changes = file_changes(wt, false)?;
    if changes.iter().any(|c| !c.staged) {
        return Err(AiRoomError::InvalidInput(
            "Worktree has unstaged changes. Stage and commit them before merging".into(),
        ));
    }
    if !changes.is_empty() {
        if let Some(msg) = commit_message.map(str::trim).filter(|s| !s.is_empty()) {
            commit_room_changes(wt, msg)?;
        } else {
            return Err(AiRoomError::InvalidInput(
                "Worktree has uncommitted changes; commit them or supply a commit message before merging".into(),
            ));
        }
    }

    let main_status = run_git(workspace_root, &["status", "--porcelain=v1"])?;
    if !String::from_utf8_lossy(&main_status.stdout).trim().is_empty() {
        return Err(AiRoomError::InvalidInput(
            "Main workspace has uncommitted changes; commit or stash them before merging".into(),
        ));
    }

    let merge_out = run_git(workspace_root, &["merge", "--no-ff", branch])?;
    if merge_out.status.success() {
        let summary = String::from_utf8_lossy(&merge_out.stdout).trim().to_string();
        return Ok(GitMergeResult {
            ok: true,
            summary: if summary.is_empty() {
                format!("Merged {branch}")
            } else {
                summary
            },
            conflicts: Vec::new(),
        });
    }

    let conflict_out = run_git(workspace_root, &["diff", "--name-only", "--diff-filter=U"])?;
    let conflicts: Vec<String> = String::from_utf8_lossy(&conflict_out.stdout)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if !conflicts.is_empty() {
        let _ = run_git(workspace_root, &["merge", "--abort"]);
    }
    let stderr = String::from_utf8_lossy(&merge_out.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&merge_out.stdout).trim().to_string();
    let summary = if !stderr.is_empty() { stderr } else { stdout };
    Ok(GitMergeResult {
        ok: false,
        summary,
        conflicts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{RoomKind, RoutingMode};
    use tempfile::TempDir;

    fn init_git_repo(dir: &Path) {
        assert!(Command::new("git").arg("init").current_dir(dir).status().unwrap().success());
        assert!(Command::new("git")
            .args(["config", "user.email", "test@airoom.local"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .args(["config", "user.name", "AiRoom Test"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success());
        std::fs::write(dir.join("main.txt"), "line 1\nline 2\nline 3\n").unwrap();
        assert!(Command::new("git")
            .args(["add", "main.txt"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success());
        assert!(Command::new("git")
            .args(["commit", "-m", "initial commit"])
            .current_dir(dir)
            .status()
            .unwrap()
            .success());
    }

    #[test]
    fn untracked_status_and_preview_bound_large_files() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path();
        init_git_repo(repo);
        let image = repo.join("disk.raw");
        File::create(&image)
            .unwrap()
            .set_len(4 * MAX_DIFF_BYTES as u64)
            .unwrap();
        fs::write(repo.join("small.bin"), b"\0\n").unwrap();
        fs::write(repo.join("small.txt"), "first\r\nsecond").unwrap();
        fs::write(repo.join("limit.txt"), vec![b'a'; MAX_DIFF_BYTES]).unwrap();
        fs::write(repo.join("large.txt"), vec![b'a'; MAX_DIFF_BYTES + 1]).unwrap();

        let status = get_git_status(repo, None).unwrap();
        let additions = |path: &str| {
            status
                .changes
                .iter()
                .find(|c| c.path == path)
                .unwrap()
                .additions
        };
        assert_eq!(additions("disk.raw"), 0);
        assert_eq!(additions("small.bin"), 0);
        assert_eq!(additions("small.txt"), 2);
        assert_eq!(additions("limit.txt"), 1);
        assert_eq!(additions("large.txt"), 0);

        assert_eq!(
            read_untracked_prefix(&image).unwrap().len(),
            MAX_DIFF_BYTES + 1
        );
        let binary = get_git_diff(repo, None, "disk.raw").unwrap();
        assert!(binary.is_binary && binary.lines.is_empty());
        assert!(!get_git_diff(repo, None, "limit.txt").unwrap().truncated);
        let text = get_git_diff(repo, None, "large.txt").unwrap();
        assert!(text.truncated && !text.is_binary);
        assert_eq!(text.lines[0].content.len(), MAX_DIFF_BYTES);
    }

    #[cfg(unix)]
    #[test]
    fn untracked_symlink_previews_the_link_without_opening_its_target() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path();
        init_git_repo(repo);
        std::os::unix::fs::symlink("missing.img", repo.join("link")).unwrap();
        let status = get_git_status(repo, None).unwrap();
        assert_eq!(status.changes[0].additions, 1);
        let diff = get_git_diff(repo, None, "link").unwrap();
        assert_eq!(diff.lines[0].content, "missing.img");
    }

    #[test]
    fn worktree_lifecycle_diff_and_merge() {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("repo");
        let worktrees = tmp.path().join("worktrees");
        std::fs::create_dir_all(&repo).unwrap();
        init_git_repo(&repo);

        let (wt_path, branch) = create_room_worktree(
            &repo,
            &worktrees,
            "ws1",
            "room-12345678",
            "Feature Auth",
            None,
        )
        .unwrap();
        assert!(Path::new(&wt_path).is_dir());
        assert_eq!(branch, "airoom/feature-auth-room1234");

        let room = Room {
            id: "room-12345678".into(),
            kind: RoomKind::Group,
            name: "Feature Auth".into(),
            topic: "".into(),
            member_ids: vec![],
            routing_mode: RoutingMode::AutoRespond,
            max_auto_turns: 4,
            is_paused: false,
            worktree_path: Some(wt_path.clone()),
            worktree_branch: Some(branch.clone()),
            created_at: "".into(),
        };

        // Modify tracked file + add untracked file in worktree only
        std::fs::write(Path::new(&wt_path).join("main.txt"), "line 1\nline 2 updated\nline 3\n")
            .unwrap();
        std::fs::write(Path::new(&wt_path).join("new_file.txt"), "hello\nworld\n").unwrap();

        let status = get_git_status(&repo, Some(&room)).unwrap();
        assert!(status.repo.is_worktree);
        assert_eq!(status.changes.len(), 2);
        // Main repo stays completely clean!
        let main_status = get_git_status(&repo, None).unwrap();
        assert!(main_status.changes.is_empty());

        let diff = get_git_diff(&repo, Some(&room), "main.txt").unwrap();
        assert!(diff.lines.iter().any(|l| l.kind == "del" && l.old_line == Some(2)));
        assert!(diff.lines.iter().any(|l| l.kind == "add" && l.new_line == Some(2)));

        let new_diff = get_git_diff(&repo, Some(&room), "new_file.txt").unwrap();
        assert_eq!(new_diff.status, "untracked");
        assert_eq!(new_diff.lines.len(), 2);
        assert_eq!(new_diff.lines[1].new_line, Some(2));

        // Path traversal rejected
        assert!(get_git_diff(&repo, Some(&room), "../escape.txt").is_err());

        // Commit & merge back to main workspace
        assert!(merge_room_worktree(&repo, &wt_path, &branch, Some("feat: auth")).is_err());
        assert!(run_git(Path::new(&wt_path), &["add", "main.txt", "new_file.txt"]).unwrap().status.success());
        let merge_res = merge_room_worktree(&repo, &wt_path, &branch, Some("feat: auth")).unwrap();
        assert!(merge_res.ok);
        let history = panel::GitAction::History { offset: 0, head: None };
        let result = panel::execute(&repo, Some(&room), ".", history).unwrap();
        let page = serde_json::to_value(result).unwrap();
        assert_eq!(page["branch"], branch);
        let tip = git_stdout_trimmed(Path::new(&wt_path), &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(page["commits"][0]["hash"], tip);
        assert_ne!(tip, git_stdout_trimmed(&repo, &["rev-parse", "HEAD"]).unwrap());
        let merged_content = std::fs::read_to_string(repo.join("main.txt")).unwrap();
        assert!(merged_content.contains("line 2 updated"));

        // Cleanup worktree
        remove_room_worktree(&repo, &wt_path, true).unwrap();
        assert!(!Path::new(&wt_path).exists());
    }
}

use super::*;
use serde::{Deserialize, Serialize};
use std::io::Write;

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum GitAction {
    Repositories,
    Status,
    History { offset: u32, head: Option<String> },
    Diff { path: String, staged: bool },
    Stage { paths: Vec<String> },
    Unstage { paths: Vec<String> },
    Commit { message: String },
    Pull,
    Push,
    Switch { branch: String, remote: bool },
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum GitResult {
    Repositories(Vec<String>),
    Status(GitStatusResponse),
    History(GitHistory),
    Diff(GitDiffFile),
    Output(String),
}

#[derive(Serialize)]
pub struct GitHistory {
    branch: Option<String>,
    offset: u32,
    commits: Vec<GitCommit>,
    has_more: bool,
}

#[derive(Serialize)]
struct GitCommit {
    hash: String,
    author: String,
    committed_at: String,
    message: String,
}

const HISTORY_PAGE_SIZE: usize = 30;

fn history(dir: &Path, offset: u32, expected_head: Option<&str>) -> Result<GitHistory> {
    let mut page = GitHistory {
        branch: current_branch_name(dir),
        offset: 0,
        commits: Vec::new(),
        has_more: false,
    };
    let revision = run_git(dir, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
    if revision.status.code() == Some(1) {
        return Ok(page);
    }
    let head = checked_output("rev-parse", revision)?;
    // A new tip invalidates offsets, including after a rebase or branch switch.
    if expected_head == Some(&head) {
        page.offset = offset;
    }
    let bytes = read_git_prefix(
        dir,
        "log",
        &[
            "--no-show-signature",
            "--no-notes",
            "--no-color",
            "--encoding=UTF-8",
            "-z",
            "--format=%H%x00%an%x00%cI%x00%B",
            &format!("--skip={}", page.offset),
            &format!("--max-count={}", HISTORY_PAGE_SIZE + 1),
            &head,
            "--",
        ],
    )?;
    let raw = String::from_utf8_lossy(&bytes);
    let mut fields = raw.split_terminator('\0').peekable();
    while let Some(hash) = fields.next() {
        if page.commits.len() == HISTORY_PAGE_SIZE {
            page.has_more = true;
            break;
        }
        let (Some(author), Some(committed_at), Some(message)) =
            (fields.next(), fields.next(), fields.next())
        else {
            break;
        };
        let incomplete = fields.peek().is_none() && !raw.ends_with('\0');
        if incomplete && !page.commits.is_empty() {
            break;
        }
        page.commits.push(GitCommit {
            hash: hash.into(),
            author: author.into(),
            committed_at: committed_at.into(),
            message: if incomplete {
                format!("{}…", message.trim_end())
            } else {
                message.trim_end().into()
            },
        });
    }
    if bytes.len() > MAX_DIFF_BYTES {
        if page.commits.is_empty() {
            return Err(AiRoomError::Other("Git commit metadata too large".into()));
        }
        page.has_more = true;
    }
    Ok(page)
}

fn is_repo(dir: &Path) -> bool {
    dir.join(".git").exists()
        && git_repo_root(dir)
            .and_then(|p| p.canonicalize().ok())
            .as_deref()
            == Some(dir)
}

fn repositories(root: &Path) -> Result<Vec<String>> {
    let mut pending = vec![root.to_path_buf()];
    let mut repos = Vec::new();
    while let Some(dir) = pending.pop() {
        if is_repo(&dir) {
            if dir == root {
                repos.push(".".into());
            } else if let Some(rel) = dir.strip_prefix(root).unwrap().to_str() {
                repos.push(rel.replace(std::path::MAIN_SEPARATOR, "/"));
            }
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if dir == root => return Err(e.into()),
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            match entry.file_name().to_str() {
                Some(".git" | ".airoom") => continue,
                Some("node_modules" | "target" | ".venv" | "__pycache__")
                    if !entry.path().join(".git").exists() =>
                {
                    continue
                }
                _ => pending.push(entry.path()),
            }
        }
    }
    repos.sort_by(|a, b| (a != ".", a).cmp(&(b != ".", b)));
    Ok(repos)
}

fn select_repository(root: &Path, repo: &str) -> Result<PathBuf> {
    let dir = if repo == "." {
        root.to_path_buf()
    } else {
        root.join(validate_relative_repo_path(repo)?)
    };
    if dir.canonicalize()? != dir || !is_repo(&dir) {
        return Err(AiRoomError::InvalidInput(
            "Select a Git repository inside the project".into(),
        ));
    }
    Ok(dir)
}

pub fn execute(
    workspace: &Path,
    room: Option<&Room>,
    repo: &str,
    action: GitAction,
) -> Result<GitResult> {
    let bound = room
        .and_then(|r| r.worktree_path.as_deref())
        .filter(|p| !p.is_empty());
    let root = bound.map(Path::new).unwrap_or(workspace).canonicalize()?;
    if matches!(action, GitAction::Repositories) {
        return repositories(&root).map(GitResult::Repositories);
    }
    let dir = select_repository(&root, repo)?;
    let output = match action {
        GitAction::Repositories => unreachable!(),
        GitAction::Status => {
            let status = if dir == root {
                get_git_status(workspace, room)?
            } else {
                get_git_status(&dir, None)?
            };
            return Ok(GitResult::Status(status));
        }
        GitAction::History { offset, head } => {
            return history(&dir, offset, head.as_deref()).map(GitResult::History);
        }
        GitAction::Diff { path, staged } => {
            return diff_file(&dir, &path, Some(staged)).map(GitResult::Diff);
        }
        GitAction::Stage { paths } => update_index(&dir, &paths, false)?,
        GitAction::Unstage { paths } => update_index(&dir, &paths, true)?,
        GitAction::Commit { message } => commit_room_changes(&dir, &message)?,
        GitAction::Pull => checked_git(
            &dir,
            &["pull", "--ff-only", "--no-rebase", "--no-autostash"],
        )?,
        GitAction::Push => push_branch(&dir)?,
        GitAction::Switch { branch, remote } => {
            if bound.is_some() && dir == root {
                return Err(AiRoomError::InvalidInput(
                    "Cannot switch a room's bound worktree branch".into(),
                ));
            }
            let branch = validate_requested_branch(&dir, &branch)?;
            if remote {
                checked_git(
                    &dir,
                    &[
                        "show-ref",
                        "--verify",
                        "--quiet",
                        &format!("refs/remotes/{branch}"),
                    ],
                )?;
                checked_git(&dir, &["switch", "--track", &branch])?
            } else {
                checked_git(&dir, &["switch", "--no-guess", &branch])?
            }
        }
    };
    Ok(GitResult::Output(output))
}

fn checked_git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = run_git(dir, args)?;
    checked_output(args[0], out)
}

fn checked_output(command: &str, out: std::process::Output) -> Result<String> {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        let detail = if stderr.is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        return Err(AiRoomError::Other(format!(
            "git {command} failed: {detail}"
        )));
    }
    Ok(if stdout.is_empty() { stderr } else { stdout }
        .trim()
        .to_string())
}

fn update_index(dir: &Path, paths: &[String], staged: bool) -> Result<String> {
    if paths.is_empty() {
        return Err(AiRoomError::InvalidInput("No files selected".into()));
    }
    // Only accept current status entries. A stale directory path could stage an entire tree.
    let changes = file_changes(dir, false)?;
    let entries: HashMap<_, _> = changes
        .iter()
        .filter(|c| c.staged == staged)
        .map(|c| (c.path.as_str(), c))
        .collect();
    let mut input = tempfile::tempfile()?;
    for path in paths {
        validate_relative_repo_path(path)?;
        let entry = entries.get(path.as_str()).ok_or_else(|| {
            AiRoomError::InvalidInput(format!(
                "Git status changed, refresh before retrying: {path}"
            ))
        })?;
        for name in std::iter::once(path).chain(entry.old_path.iter()) {
            input.write_all(name.as_bytes())?;
            input.write_all(&[0])?;
        }
    }
    input.rewind()?;
    let args: &[&str] = if staged { &["reset", "-q"] } else { &["add"] };
    let out = Command::new("git")
        .current_dir(dir)
        .arg("--literal-pathspecs")
        .args(args)
        .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
        .stdin(Stdio::from(input))
        .output()?;
    checked_output(args[0], out)
}

fn push_branch(dir: &Path) -> Result<String> {
    let branch = checked_git(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    let remote = git_stdout_trimmed(
        dir,
        &["config", "--get", &format!("branch.{branch}.remote")],
    )
    .unwrap_or_else(|| "origin".into());
    if !checked_git(dir, &["remote"])?
        .lines()
        .any(|name| name == remote)
    {
        return Err(AiRoomError::InvalidInput(
            "Configure a remote or upstream before pushing".into(),
        ));
    }
    let target = git_stdout_trimmed(dir, &["config", "--get", &format!("branch.{branch}.merge")])
        .unwrap_or_else(|| format!("refs/heads/{branch}"));
    if !target.starts_with("refs/heads/") {
        return Err(AiRoomError::InvalidInput("Invalid upstream branch".into()));
    }
    checked_git(
        dir,
        &[
            "push",
            "--set-upstream",
            "--",
            &remote,
            &format!("refs/heads/{branch}:{target}"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use GitAction::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        checked_git(dir, args).unwrap()
    }

    fn init(dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        git(dir, &["init", "-b", "main"]);
        git(dir, &["config", "user.name", "Test"]);
        git(dir, &["config", "user.email", "test@example.invalid"]);
    }

    fn commit(dir: &Path, message: &str) {
        execute(
            dir,
            None,
            ".",
            Commit {
                message: message.into(),
            },
        )
        .unwrap();
    }

    #[test]
    fn history_paginates_and_restarts_when_head_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        init(dir);
        let empty = history(dir, 0, None).unwrap();
        assert!(empty.commits.is_empty() && !empty.has_more);
        assert_eq!(empty.branch.as_deref(), Some("main"));

        git(
            dir,
            &["commit", "--allow-empty", "--allow-empty-message", "-m", ""],
        );
        for i in 1..=HISTORY_PAGE_SIZE {
            git(
                dir,
                &[
                    "commit",
                    "--allow-empty",
                    "-m",
                    &format!("修复 {i}\n\nbody\t|\nmore"),
                ],
            );
        }
        let first = history(dir, 0, None).unwrap();
        assert_eq!(first.commits.len(), HISTORY_PAGE_SIZE);
        assert!(first.has_more);
        let latest = &first.commits[0];
        assert_eq!(latest.author, "Test");
        assert_eq!(
            latest.message,
            format!("修复 {HISTORY_PAGE_SIZE}\n\nbody\t|\nmore")
        );
        assert_eq!(latest.hash, git(dir, &["rev-parse", "HEAD"]));
        assert_eq!(
            latest.committed_at,
            git(dir, &["log", "-1", "--format=%cI"])
        );
        let offset = first.commits.len() as u32;
        let second = history(dir, offset, Some(&latest.hash)).unwrap();
        assert_eq!(second.offset, offset);
        assert_eq!(second.commits.len(), 1);
        assert!(second.commits[0].message.is_empty() && !second.has_more);

        git(dir, &["switch", "--detach", "HEAD~1"]);
        let reset = history(dir, offset, Some(&latest.hash)).unwrap();
        assert_eq!(reset.offset, 0);
        assert_eq!(reset.commits[0].hash, first.commits[1].hash);
        assert!(!reset.has_more);
    }

    #[test]
    fn history_is_scoped_to_selected_repo_and_bounds_large_messages() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join("nested");
        init(root);
        init(&dir);
        git(&dir, &["commit", "--allow-empty", "-m", "base"]);
        fs::write(dir.join("message"), "大".repeat(MAX_DIFF_BYTES)).unwrap();
        git(&dir, &["commit", "--allow-empty", "-F", "message"]);
        let action = serde_json::from_str(r#"{"action":"history","offset":0}"#).unwrap();
        let GitResult::History(page) = execute(root, None, "nested", action).unwrap() else {
            panic!("Expected history");
        };
        assert_eq!(page.commits.len(), 1);
        assert!(page.commits[0].message.ends_with('…') && page.has_more);
        assert!(page.commits[0].message.len() <= MAX_DIFF_BYTES);
        let more = history(&dir, 1, Some(&page.commits[0].hash)).unwrap();
        assert_eq!(more.commits[0].message, "base");
        assert!(!more.has_more);
    }

    #[test]
    fn stage_and_unstage_before_first_commit_use_literal_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        init(dir);
        for name in ["a[1]", "a1", "文件 名", "-option"] {
            fs::write(dir.join(name), "first\n").unwrap();
        }
        let paths = vec!["a[1]".into(), "文件 名".into(), "-option".into()];
        update_index(dir, &paths, false).unwrap();
        assert_eq!(git(dir, &["ls-files", "--", "a1"]), "");
        assert_eq!(
            file_changes(dir, false)
                .unwrap()
                .iter()
                .filter(|c| c.staged)
                .count(),
            3
        );
        update_index(dir, &paths, true).unwrap();
        assert!(git(dir, &["ls-files"]).is_empty());
        assert!(dir.join("文件 名").is_file());
        assert!(commit_room_changes(dir, "empty").is_err());
        assert!(update_index(dir, &[], false).is_err());
        assert!(update_index(dir, &[".".into()], false).is_err());
        assert!(update_index(dir, &["../outside".into()], false).is_err());
    }

    #[test]
    fn staged_and_unstaged_diffs_and_commits_are_independent() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        init(dir);
        let file = dir.join("file");
        fs::write(&file, "original\n").unwrap();
        git(dir, &["add", "file"]);
        commit(dir, "base");
        fs::write(&file, "staged\n").unwrap();
        update_index(dir, &["file".into()], false).unwrap();
        fs::write(&file, "working\nextra\n").unwrap();
        fs::write(dir.join("other"), "untouched").unwrap();
        let changes = file_changes(dir, true).unwrap();
        assert_eq!(changes.len(), 3);
        for (staged, added, expected) in [(true, 1, "staged"), (false, 2, "working")] {
            let change = changes
                .iter()
                .find(|c| c.path == "file" && c.staged == staged)
                .unwrap();
            assert_eq!(change.additions, added);
            let diff = diff_file(dir, "file", Some(staged)).unwrap();
            assert!(diff
                .lines
                .iter()
                .any(|l| l.kind == "add" && l.content == expected));
        }
        commit(dir, "only the index");
        assert_eq!(git(dir, &["show", "HEAD:file"]), "staged");
        assert_eq!(git(dir, &["ls-files"]), "file");
        assert_eq!(fs::read_to_string(&file).unwrap(), "working\nextra\n");
        assert_eq!(file_changes(dir, false).unwrap().len(), 2);
    }

    #[test]
    fn bounds_staged_diff_and_reports_large_files_without_loading_them() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        init(dir);
        let image_size = if cfg!(target_os = "linux") {
            80 << 30
        } else {
            2 << 20
        };
        File::create(dir.join("disk.raw"))
            .unwrap()
            .set_len(image_size)
            .unwrap();
        fs::write(dir.join("large"), vec![b'a'; MAX_DIFF_BYTES * 2]).unwrap();
        let changes = file_changes(dir, true).unwrap();
        let image = changes.iter().find(|c| c.path == "disk.raw").unwrap();
        assert_eq!((image.size_bytes, image.additions), (image_size, 0));
        update_index(dir, &["large".into()], false).unwrap();
        let diff = diff_file(dir, "large", Some(true)).unwrap();
        assert!(diff.truncated);
        assert!(diff.lines.iter().all(|l| l.content.len() <= MAX_DIFF_BYTES));
        assert_eq!(git(dir, &["ls-files"]), "large");
    }

    #[test]
    fn unstage_rename_restores_both_index_entries_without_moving_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        init(dir);
        fs::write(dir.join("old"), "one").unwrap();
        git(dir, &["add", "old"]);
        commit(dir, "base");
        git(dir, &["mv", "old", "new"]);
        update_index(dir, &["new".into()], true).unwrap();
        assert_eq!(git(dir, &["ls-files"]), "old");
        assert!(dir.join("new").exists());
        update_index(dir, &["old".into()], false).unwrap();
        assert!(git(dir, &["ls-files"]).is_empty());
    }

    #[test]
    fn discovers_siblings_submodules_and_nested_repositories_in_isolation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let a = root.join("first");
        let b = root.join("second");
        let nested = a.join("deep/nested");
        for dir in [&a, &b, &nested] {
            init(dir);
            fs::write(dir.join("file"), "test").unwrap();
        }
        git(&b, &["add", "file"]);
        commit(&b, "initial");
        git(
            &a,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "../second",
                "module",
            ],
        );
        assert_eq!(
            repositories(&root).unwrap(),
            ["first", "first/deep/nested", "first/module", "second"]
        );
        assert_eq!(repositories(&a).unwrap(), [".", "deep/nested", "module"]);
        assert!(file_changes(&a, false)
            .unwrap()
            .iter()
            .all(|c| !c.path.contains("nested")));
        execute(
            &root,
            None,
            "first/deep/nested",
            Stage {
                paths: vec!["file".into()],
            },
        )
        .unwrap();
        assert_eq!(git(&nested, &["ls-files"]), "file");
        assert!(git(&a, &["ls-files", "file"]).is_empty());
        assert!(execute(&a, None, "../second", Status).is_err());
        assert!(execute(&a, None, "deep", Status).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&b, a.join("link")).unwrap();
            assert!(execute(&a, None, "link", Status).is_err());
        }
    }

    #[test]
    fn push_pull_and_switch_use_local_remote_and_refuse_divergence() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join("repo");
        let peer = root.join("peer");
        init(&dir);
        init(&peer);
        git(root, &["init", "--bare", "-b", "main", "origin.git"]);
        for path in [&dir, &peer] {
            git(path, &["remote", "add", "origin", "../origin.git"]);
        }
        git(&dir, &["commit", "--allow-empty", "-m", "base"]);
        execute(&dir, None, ".", Push).unwrap();
        let status = get_git_status(&dir, None).unwrap();
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        git(&peer, &["pull", "origin", "main"]);
        git(&peer, &["commit", "--allow-empty", "-m", "remote change"]);
        git(&peer, &["push", "origin", "main", "HEAD:refs/heads/topic"]);
        execute(&dir, None, ".", Pull).unwrap();
        let status = get_git_status(&dir, None).unwrap();
        assert!(status.remote_branches.contains(&"origin/topic".into()));
        assert_eq!(git(&dir, &["log", "-1", "--format=%s"]), "remote change");
        for (branch, remote) in [("origin/topic", true), ("main", false)] {
            execute(
                &dir,
                None,
                ".",
                Switch {
                    branch: branch.into(),
                    remote,
                },
            )
            .unwrap();
            assert_eq!(
                current_branch_name(&dir).unwrap(),
                branch.trim_start_matches("origin/")
            );
        }
        git(&dir, &["commit", "--allow-empty", "-m", "local"]);
        git(&peer, &["commit", "--allow-empty", "-m", "other"]);
        git(&peer, &["push", "origin", "main"]);
        assert!(execute(&dir, None, ".", Pull).is_err());
        assert!(execute(&dir, None, ".", Push).is_err());
        assert_eq!(git(&dir, &["log", "-1", "--format=%s"]), "local");
        let status = get_git_status(&dir, None).unwrap();
        assert_eq!((status.ahead, status.behind), (1, 1));
    }
}

#!/usr/bin/env python3
"""Generate categorized GitHub Release notes from git history + Gemini / GitHub Models AI summary."""

from __future__ import annotations

import argparse
import json
import os
import pathlib
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request


COMMIT_RE = re.compile(r"^([a-zA-Z]+)(?:\(([^)]+)\))?!?:\s*(.+)$")
MAX_PROMPT_COMMITS = 80

CATEGORIES = [
    ("feat", "### ✨ Features / 新功能"),
    ("fix", "### 🐛 Bug Fixes / 问题修复"),
    ("perf", "### ⚡ Improvements / 优化与重构"),
    ("refactor", "### ⚡ Improvements / 优化与重构"),
    ("docs", "### 📚 Docs & CI / 文档与构建"),
    ("ci", "### 📚 Docs & CI / 文档与构建"),
    ("build", "### 📚 Docs & CI / 文档与构建"),
    ("chore", "### 📚 Docs & CI / 文档与构建"),
    ("other", "### 🧩 Other Changes / 其他变更"),
]


def run_git(args: list[str]) -> tuple[int, str]:
    proc = subprocess.run(
        ["git", *args],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        check=False,
    )
    return proc.returncode, proc.stdout.strip()


def extract_changelog_section(changelog_path: pathlib.Path, tag: str) -> str:
    if not changelog_path.is_file():
        return ""
    ver = tag.lstrip("vV")
    text = changelog_path.read_text(encoding="utf-8")
    pattern = re.compile(
        rf"^##\s+\[(?:v?{re.escape(ver)}|{re.escape(tag)})\]\s*[^\n]*\n(.*?)(?=^##\s+\[|\Z)",
        re.MULTILINE | re.DOTALL,
    )
    match = pattern.search(text)
    return match.group(1).strip() if match else ""


def resolve_commit_range(tag: str) -> tuple[str | None, str]:
    rc_tag, _ = run_git(["rev-parse", "--verify", "--quiet", f"refs/tags/{tag}"])
    end_ref = tag if rc_tag == 0 else "HEAD"
    rc_prev, prev_tag = run_git(["describe", "--tags", "--abbrev=0", f"{end_ref}^"])
    if rc_prev == 0 and prev_tag:
        return prev_tag, f"{prev_tag}..{end_ref}"
    return None, end_ref


def fetch_raw_commits(commit_range: str) -> list[tuple[str, str]]:
    rc, log_out = run_git(
        ["log", "--no-merges", "--pretty=format:%h%x09%s", commit_range]
    )
    commits: list[tuple[str, str]] = []
    if rc != 0 or not log_out:
        return commits
    for line in log_out.splitlines():
        if "\t" not in line:
            continue
        sha, subject = line.split("\t", 1)
        subject = subject.strip()
        if subject:
            commits.append((sha.strip(), subject))
    return commits


def categorize_commits(commits: list[tuple[str, str]]) -> dict[str, list[str]]:
    grouped: dict[str, list[str]] = {}
    heading_for_type = dict(CATEGORIES)
    for sha, subject in commits:
        match = COMMIT_RE.match(subject)
        if match:
            kind = match.group(1).lower()
            scope = match.group(2)
            summary = match.group(3).strip()
            heading = heading_for_type.get(kind, heading_for_type["other"])
            bullet = (
                f"- **{scope}**: {summary} (`{sha}`)"
                if scope
                else f"- {summary} (`{sha}`)"
            )
        else:
            heading = heading_for_type["other"]
            bullet = f"- {subject} (`{sha}`)"
        grouped.setdefault(heading, []).append(bullet)
    return grouped


def build_ai_prompt(
    tag: str,
    prev_tag: str | None,
    commits: list[tuple[str, str]],
    diff_stat: str,
) -> str:
    commit_lines = "\n".join(
        f"- {sha}: {subject}" for sha, subject in commits[:MAX_PROMPT_COMMITS]
    )
    if len(commits) > MAX_PROMPT_COMMITS:
        commit_lines += f"\n... (+{len(commits) - MAX_PROMPT_COMMITS} more commits)"

    range_desc = f"{prev_tag}..{tag}" if prev_tag else tag
    return (
        f"You are writing concise, accurate release notes for **airoom {tag}** "
        f"(commit range: {range_desc}).\n"
        "Summarize ONLY what actually appears in the git commits below — do not invent features.\n"
        "Output clean Markdown with two short subsections:\n"
        "1. `### 更新亮点 / Highlights` (3-6 concise Chinese + English bullet points summarizing user-facing new features & improvements)\n"
        "2. `### 修复与工程变更 / Fixes & Engineering` (bullet points for bug fixes, CI/docs/refactoring)\n"
        "Keep every bullet crisp and readable inside a desktop/web update dialog.\n\n"
        f"Git diff stat:\n{diff_stat or '(N/A)'}\n\n"
        f"Commits:\n{commit_lines}\n"
    )


def post_json(url: str, payload: dict, headers: dict[str, str]) -> dict:
    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json", **headers},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=30) as resp:
        return json.loads(resp.read().decode("utf-8"))


def summarize_with_gemini(prompt: str) -> str:
    api_key = os.environ.get("GEMINI_API_KEY", "").strip()
    if not api_key:
        return ""

    model = os.environ.get("GEMINI_MODEL", "").strip() or "gemini-2.5-flash"
    url = (
        f"https://generativelanguage.googleapis.com/v1beta/models/"
        f"{urllib.parse.quote(model, safe='')}:generateContent"
        f"?key={urllib.parse.quote(api_key, safe='')}"
    )
    payload = {
        "contents": [{"role": "user", "parts": [{"text": prompt}]}],
        "generationConfig": {"temperature": 0.2, "maxOutputTokens": 1200},
    }
    try:
        data = post_json(url, payload, {})
        candidates = data.get("candidates") or []
        parts = ((candidates[0].get("content") or {}).get("parts") or []) if candidates else []
        text = "".join(p.get("text", "") for p in parts).strip()
        if text:
            print(f"Generated AI release summary via Gemini ({model}).", file=sys.stderr)
        return text
    except (urllib.error.URLError, urllib.error.HTTPError, TimeoutError, ValueError, KeyError) as exc:
        print(
            f"Warning: Gemini summary failed ({exc}); checking GitHub Models fallback.",
            file=sys.stderr,
        )
        return ""


def summarize_with_github_models(prompt: str) -> str:
    token = os.environ.get("GITHUB_TOKEN", "").strip()
    if not token:
        return ""

    model = os.environ.get("GITHUB_MODEL", "").strip() or "openai/gpt-4o-mini"
    url = "https://models.github.ai/inference/chat/completions"
    payload = {
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": 0.2,
        "max_tokens": 1200,
    }
    try:
        data = post_json(
            url,
            payload,
            {
                "Authorization": f"Bearer {token}",
                "Accept": "application/vnd.github+json",
            },
        )
        choices = data.get("choices") or []
        message = (choices[0].get("message") or {}) if choices else {}
        text = (message.get("content") or "").strip()
        if text:
            print(
                f"Generated AI release summary via GitHub Models ({model}).",
                file=sys.stderr,
            )
        return text
    except (urllib.error.URLError, urllib.error.HTTPError, TimeoutError, ValueError, KeyError) as exc:
        print(
            f"Warning: GitHub Models summary failed ({exc}); falling back to rule-based changelog.",
            file=sys.stderr,
        )
        return ""


def build_notes(tag: str, changelog_path: pathlib.Path) -> str:
    sections: list[str] = []
    prev_tag, commit_range = resolve_commit_range(tag)
    commits = fetch_raw_commits(commit_range)

    ai_summary = ""
    if commits:
        _, diff_stat = run_git(["diff", "--shortstat", commit_range])
        prompt = build_ai_prompt(tag, prev_tag, commits, diff_stat)
        ai_summary = summarize_with_gemini(prompt) or summarize_with_github_models(prompt)

    if ai_summary:
        sections.append(ai_summary)
    else:
        curated = extract_changelog_section(changelog_path, tag)
        if curated:
            sections.append(curated)

    grouped = categorize_commits(commits)
    if grouped:
        range_label = f"`{prev_tag}` → `{tag}`" if prev_tag else f"`{tag}`"
        sections.append(f"## Commits ({range_label})")
        seen_headings: set[str] = set()
        for _, heading in CATEGORIES:
            if heading in seen_headings or heading not in grouped:
                continue
            seen_headings.add(heading)
            sections.append(heading + "\n" + "\n".join(grouped[heading]))

    if not sections:
        return f"## Release {tag}\n\nAutomated release build.\n"
    return "\n\n".join(sections).strip() + "\n"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--tag", required=True)
    parser.add_argument("--changelog", default="CHANGELOG.md")
    parser.add_argument("--out", default="release-notes.md")
    args = parser.parse_args()

    notes = build_notes(args.tag, pathlib.Path(args.changelog))
    pathlib.Path(args.out).write_text(notes, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())

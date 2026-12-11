#!/usr/bin/env python3
"""Generate concise, categorized GitHub Release notes via Gemini / GitHub Models AI."""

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
MAX_PROMPT_COMMITS = 60
MAX_FALLBACK_ITEMS = 8

CATEGORIES = [
    ("feat", "### ✨ 新功能 / Features"),
    ("fix", "### 🐛 修复 / Fixes"),
    ("perf", "### ⚡ 优化 / Improvements"),
    ("refactor", "### ⚡ 优化 / Improvements"),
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


def build_ai_prompt(
    tag: str,
    prev_tag: str | None,
    commits: list[tuple[str, str]],
    diff_stat: str,
) -> str:
    commit_lines = "\n".join(
        f"- {subject}" for _, subject in commits[:MAX_PROMPT_COMMITS]
    )
    if len(commits) > MAX_PROMPT_COMMITS:
        commit_lines += f"\n... (+{len(commits) - MAX_PROMPT_COMMITS} more)"

    range_desc = f"{prev_tag} → {tag}" if prev_tag else tag
    return (
        f"Summarize the changes for **airoom {tag}** ({range_desc}) cleanly and concisely.\n"
        "Strict rules:\n"
        "- Base your summary ONLY on the commits below; never invent changes.\n"
        "- Merge related commits (e.g. feature + its polish/docs) into single clear items.\n"
        "- Output clean Markdown with 4 to 7 short bullet points total (each bullet <= 1 line, bilingual Chinese + short English keyword where helpful, NO commit hashes).\n"
        "- Group under `### 更新亮点 / Highlights` and (only if bug fixes exist) `### 问题修复 / Fixes`.\n"
        "- Keep total length under 500 characters so it reads cleanly in a small in-app dialog.\n\n"
        f"Diff stat: {diff_stat or 'N/A'}\n"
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
        "generationConfig": {"temperature": 0.2, "maxOutputTokens": 600},
    }
    try:
        data = post_json(url, payload, {})
        candidates = data.get("candidates") or []
        parts = ((candidates[0].get("content") or {}).get("parts") or []) if candidates else []
        text = "".join(p.get("text", "") for p in parts).strip()
        if text:
            print(f"Generated concise release summary via Gemini ({model}).", file=sys.stderr)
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
        "max_tokens": 600,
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
                f"Generated concise release summary via GitHub Models ({model}).",
                file=sys.stderr,
            )
        return text
    except (urllib.error.URLError, urllib.error.HTTPError, TimeoutError, ValueError, KeyError) as exc:
        print(
            f"Warning: GitHub Models summary failed ({exc}); falling back to compact commit summary.",
            file=sys.stderr,
        )
        return ""


def compact_fallback_summary(commits: list[tuple[str, str]]) -> str:
    grouped: dict[str, list[str]] = {}
    heading_for_type = dict(CATEGORIES)
    shown = 0
    for _, subject in commits:
        match = COMMIT_RE.match(subject)
        if not match:
            continue
        kind = match.group(1).lower()
        if kind not in heading_for_type:
            continue
        heading = heading_for_type[kind]
        scope = match.group(2)
        summary = match.group(3).strip()
        bullet = f"- **{scope}**: {summary}" if scope else f"- {summary}"
        grouped.setdefault(heading, []).append(bullet)
        shown += 1
        if shown >= MAX_FALLBACK_ITEMS:
            break

    blocks: list[str] = []
    seen: set[str] = set()
    for _, heading in CATEGORIES:
        if heading in seen or heading not in grouped:
            continue
        seen.add(heading)
        blocks.append(heading + "\n" + "\n".join(grouped[heading]))

    remaining = len(commits) - shown
    if remaining > 0 and blocks:
        blocks.append(f"_…and {remaining} more maintenance/docs commits._")
    return "\n\n".join(blocks)


def build_notes(tag: str, changelog_path: pathlib.Path) -> str:
    prev_tag, commit_range = resolve_commit_range(tag)
    commits = fetch_raw_commits(commit_range)

    ai_summary = ""
    if commits:
        _, diff_stat = run_git(["diff", "--shortstat", commit_range])
        prompt = build_ai_prompt(tag, prev_tag, commits, diff_stat)
        ai_summary = summarize_with_gemini(prompt) or summarize_with_github_models(prompt)

    body = (
        ai_summary
        or extract_changelog_section(changelog_path, tag)
        or compact_fallback_summary(commits)
    )
    if not body:
        return f"## Release {tag}\n\nMaintenance release.\n"
    return body.strip() + "\n"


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

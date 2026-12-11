#!/usr/bin/env python3
"""Generate categorized GitHub Release notes from git history + optional CHANGELOG.md."""

from __future__ import annotations

import argparse
import pathlib
import re
import subprocess
import sys


COMMIT_RE = re.compile(r"^([a-zA-Z]+)(?:\(([^)]+)\))?!?:\s*(.+)$")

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


def categorize_commits(commit_range: str) -> dict[str, list[str]]:
    rc, log_out = run_git(
        ["log", "--no-merges", "--pretty=format:%h%x09%s", commit_range]
    )
    grouped: dict[str, list[str]] = {}
    if rc != 0 or not log_out:
        return grouped

    heading_for_type = dict(CATEGORIES)
    for line in log_out.splitlines():
        if "\t" not in line:
            continue
        sha, subject = line.split("\t", 1)
        subject = subject.strip()
        if not subject:
            continue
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


def build_notes(tag: str, changelog_path: pathlib.Path) -> str:
    sections: list[str] = []

    curated = extract_changelog_section(changelog_path, tag)
    if curated:
        sections.append(curated)

    prev_tag, commit_range = resolve_commit_range(tag)
    grouped = categorize_commits(commit_range)
    if grouped:
        range_label = f"`{prev_tag}` → `{tag}`" if prev_tag else f"`{tag}`"
        sections.append(f"## Auto-Summarized Changes ({range_label})")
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

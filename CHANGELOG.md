# Changelog

All notable changes to **airoom** are documented in this file.

## [v1.0.0] - 2026-12-11

### Highlights / 核心亮点
- **Multi-AI Collaboration & Autonomous Discussion (`auto_respond` / `mentions_only` / `round_robin`)**
  - Mix heterogeneous CLI and API agents (**Codex CLI `app-server`**, **Claude CLI `stream-json`**, **Antigravity CLI `agy acp`**, **OpenAI-compatible APIs**, and **Local Mock**) inside project-scoped group chats and 1-on-1 DMs.
  - Agents recognize team roles (`@Name (Role)`), hand off work via `@mentions`, collaborate across **4 / 8 / 16 / 32 turn** limits, and pass cleanly with `[PASS]` when silent.
  - Keyboard navigation (`↑` / `↓` / `Enter`) in `@mention` picker, collapsible tool-call summaries, and inline **Approve / Reject / Strategy Choice** cards.

### New Features / 新增功能
- **Standalone Headless Server (`airoom-server`)**
  - Zero Tauri / GTK / WebKit dependencies for headless Linux servers and containers (`airoom-server [PATH] --listen 0.0.0.0:8765`).
- **Remote Web Access (`HTTP + SSE + Bearer Token`)**
  - Browser access from Desktop settings or headless CLI, preserving active workspace across browser refreshes, post-login hydration fix, and browser tab favicons (`favicon.svg`, `favicon.ico`, PNG icons).
- **In-App Version Display, Update Check & Self-Update**
  - View current version & binary mode (`airoom` vs `airoom-server`) in Global Settings, configure target GitHub repository (defaults to `is-qian/airoom`) and optional mirror prefix, verify `SHA256SUMS.txt`, atomically swap binaries, and trigger one-click restart.
- **Chat Message Right-Click Context Menu & Quote Rendering**
  - Right-click selected text or chat bubbles to copy selection/full message, quote into composer with auto-`@mention`, or `@` reply, alongside styled Markdown `>` blockquotes.
- **Project File Workbench, Embedded Terminal & Host Serial Tool**
  - Default right-panel workspace file tree with inline preview, right-click relative path insertion, drag-and-drop file upload, and file/folder create, rename, and delete.
  - Interactive workspace PTY terminal (`crates/airoom-core/src/terminal.rs`) and `tokio-serial` hardware workbench with cross-workspace port locking.
- **Workspaces, Images, Search, Inspector & Notifications**
  - Multi-project color coding, drag-to-reorder workspace rail, per-workspace remembered active room, per-room isolated drafts, and resizable/collapsible sidebars & composer.
  - Multimodal image attachments (file picker, drag-and-drop, `Ctrl+V` paste) and SQLite FTS5 + CJK cross-project search.
  - Aggregated per-agent token & context window stats across rooms, DM avatar click **Execution Trace & Exact Context Inspector**, completion-triggered unread badges, tray/dock counters, and desktop notifications.
  - Decoupled `en` (default) and `zh-CN` i18n locale packs (`ui/src/locales/`).

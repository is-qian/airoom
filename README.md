<div align="center">

<img src="src-tauri/icons/icon.svg" width="96" height="96" alt="airoom icon" />

# airoom

**A local-first desktop multi-AI collaboration chatroom for supervising AI teammates, coordinating group workflows, and debugging host serial hardware.**

Built with **Rust + Tauri 2 + React + SQLite FTS5 + `tokio-serial`**.

[English](README.md) · [中文文档](README_zh.md)

</div>

---

## Live Preview

<p align="center">
  <img src="docs/screenshots/demo.gif" alt="airoom walkthrough" width="960" />
</p>

Run `airoom` inside any local project directory to launch the desktop workspace window. Each project gets its own isolated SQLite database (`.airoom/chat.db`), distinct workspace color, AI team members, group channels, 1-on-1 DMs, and host serial port lock—while sharing global model configs and templates across all projects.

---

## Key Features

* **Multi-Project Workspaces & Color Coding**
  * Distinct auto-assigned palette color per local project on the left workspace rail (hover to cycle colors anytime).
  * Single-instance CLI integration (`tauri-plugin-single-instance`): running `airoom .` in another terminal directory brings the existing desktop window forward and opens/switches to that workspace without spawning duplicate apps.
  * Switching workspaces never interrupts background AI turns or active serial sessions; unread message counts and pending approvals appear as live badges on both project icons and room lists.
* **Group Channels, 1-on-1 DMs & Full-Text Search**
  * **Group Chats**: Create specialized AI groups with configurable routing (`auto_respond` with turn limit & `[PASS]` silence, `mentions_only` via `@Name`, or `round_robin`), pause/resume controls, and live human interruption. New AI members automatically join `#General` (or `#全员大厅` in Chinese workspaces).
  * **Configurable Multi-Language UI**: Defaults to **English**, with one-click switching on the left rail (`EN` / `中`) or in Global Settings (`~/.airoom/config.json` `language` field), backed by decoupled locale packs in `ui/src/locales/`.
  * **1-on-1 Direct Messages**: Click any AI teammate in the sidebar to open a dedicated private dialog window.
  * **Single & Cross-Project Search**: Powered by SQLite FTS5 + substring matching for both English identifiers and CJK text; click any hit to jump straight to that workspace, room, and message.
* **Native Bidirectional CLI Protocols + API Models**
  * **OpenAI-Compatible APIs & Local Mock**: Works with OpenAI, Ollama, DeepSeek, or custom endpoints with built-in workspace filesystem, shell, and serial tools.
  * **Codex CLI (`codex app-server`)**: Native JSON-RPC 2.0 bidirectional streaming, inheriting `~/.codex/` config & keys, supporting sandbox approvals and interactive `requestUserInput` route-choice cards.
  * **Claude CLI (`claude --print --input-format stream-json --output-format stream-json`)**: Bidirectional NDJSON control stream with live text deltas, tool approval cards, and `AskUserQuestion` choice cards, inheriting `~/.claude/`.
  * **Antigravity CLI (`agy acp --stdio`)**: Native Agent Client Protocol (ACP) client with `--model` selection, streaming chunks, and `session/request_permission` interactive cards, inheriting `~/.gemini/antigravity-cli/`.
* **Host Serial Workbench & Human-in-the-Loop Safety**
  * Native `tokio-serial` port scanner, configurable baud rates, DTR/RTS reset toggle, real-time RX/TX/SYS terminal monitor, and manual text/hex sender.
  * Global cross-workspace port lock prevents two projects from opening the same physical serial device concurrently.
  * Risky operations (`write_file`, `run_command`, `serial_write`, `serial_set_control_lines`) pause and render inline **Approve / Reject** cards right inside the chat stream.

---

## UI Views & Screenshots

### 1. Multi-AI Group Collaboration, Approvals & Route Choice Cards
Collaborate with multiple AI agents (API models and native CLI agents together), inspect collapsible tool call results, approve/reject hardware writes inline, and choose between proposed implementation strategies via interactive cards.

![Group Collaboration and Approval Cards](docs/screenshots/01-group-collaboration.png)

### 2. 1-on-1 Direct Messages & Real-Time Unread Badges
Click any AI member to talk privately while other group chats and background projects continue running and accumulate unread count badges across the workspace rail, group list, DM list, and window title.

![1v1 DM and Unread Badges](docs/screenshots/02-dm-and-unread.png)

### 3. Customizable AI Teammates (24 Avatars, 12 Colors & CLI Presets)
Configure each AI member's name, role, avatar emoji, badge color, system prompt, model provider, one-click CLI safety presets, and granular API tool permissions.

![Add or Edit AI Member Modal](docs/screenshots/03-agent-modal.png)

### 4. Cross-Project Full-Text Search
Search past debugging logs, protocol notes, and AI conversations across the active workspace or across all registered local projects at once.

![Cross-Project Search](docs/screenshots/04-cross-search.png)

---

## Supported Providers & Protocols

| Provider | Transport / Protocol | Auth & Config Source | Streaming | Interactive Approval & Choice Cards |
| :--- | :--- | :--- | :---: | :---: |
| **Codex CLI** | `codex app-server` (JSON-RPC 2.0) | `~/.codex/` | ✅ | ✅ (`requestApproval` / `requestUserInput`) |
| **Claude CLI** | `claude --print ... stream-json` | `~/.claude/` | ✅ | ✅ (`can_use_tool` / `AskUserQuestion`) |
| **Antigravity CLI** | `agy acp --stdio` (ACP) | `~/.gemini/antigravity-cli/` | ✅ | ✅ (`session/request_permission`) |
| **OpenAI-Compatible** | HTTP SSE (`/v1/chat/completions`) | Global `~/.airoom/config.json` | ✅ | ✅ (FS / Shell / Serial write gate) |
| **Local Mock** | Built-in offline simulator | None required | ✅ | ✅ (Simulates tool & serial approval) |

---

## Architecture & Data Layout

```text
airoom/
├── crates/
│   └── airoom-core/            # Pure Rust core library (no GUI dependencies)
│       ├── src/
│       │   ├── config.rs       # Global ~/.airoom/ & per-project .airoom/ config + colors
│       │   ├── db.rs           # SQLite + FTS5 persistence & search
│       │   ├── llm.rs          # OpenAI SSE client, Mock engine, CLI binary resolver
│       │   ├── cli_protocols/  # Bidirectional codex app-server, agy acp, claude stream-json
│       │   ├── orchestrator.rs # Group/DM turn scheduler, live interrupts, approval bridge
│       │   ├── runtime.rs      # Multi-workspace background runtime manager
│       │   └── tools/          # Workspace-confined FS, shell runner, and SerialManager
│       └── tests/              # Integration & mock-subprocess protocol tests
├── ui/                         # React + TypeScript + Vite + Tailwind CSS v4 frontend
│   └── src/locales/            # Decoupled i18n language packs (en default, zh-CN, extensible)
├── src-tauri/                  # Tauri 2 desktop shell, SVG/PNG icons & CLI entry point
└── docs/screenshots/           # README walkthrough GIF & PNG screenshots
```

* **Global directory (`~/.airoom/`)**: `config.json` (shared model providers & agent templates) and `workspaces.json` (registered local projects & colors).
* **Project directory (`<project>/.airoom/`)**: `workspace.json` (workspace ID, color, default serial port/baud) and `chat.db` (isolated agents, rooms, messages, approvals, and FTS5 index).

---

## Prerequisites (Linux / Ubuntu / Debian)

```bash
sudo apt update
sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf
```

---

## Build, Test & Run

1. **Run Rust core tests** (covers workspace isolation, CJK/FTS5 search, PTY serial I/O & port locks, and bidirectional CLI protocol round-trips):
   ```bash
   cargo test -p airoom-core
   ```

2. **Build the React frontend**:
   ```bash
   npm --prefix ui install
   npm --prefix ui run build
   ```

3. **Build the standalone desktop binary** (embeds `ui/dist` directly via Tauri `custom-protocol`):
   ```bash
   cargo build -p airoom --release
   ```

4. **Install into `PATH` and launch from any project directory**:
   ```bash
   mkdir -p ~/.local/bin
   cp target/release/airoom ~/.local/bin/

   # Launch in the current directory (or pass any project path)
   cd /path/to/your/project && airoom
   ```

---

## License

MIT

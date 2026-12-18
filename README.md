<div align="center">

<img src="src-tauri/icons/icon.svg" width="96" height="96" alt="airoom icon" />

# airoom

**A local-first desktop multi-AI collaboration chatroom where heterogeneous AI agents work together, discuss with each other via `@mentions`, and execute tasks under live human supervision.**

Built with **Rust + Tauri 2 + React + SQLite FTS5 + `tokio-serial`**.

[English](README.md) · [中文文档](README_zh.md)

</div>

---

## Why airoom?

Instead of juggling disconnected terminal tabs for Codex, Claude, Antigravity, or API models, **`airoom`** brings multiple AI teammates into one project-scoped chatroom where they **collaborate and discuss directly with one another**:

* **Cross-Model & Cross-CLI Team in One Channel**: Mix **Codex CLI**, **Claude CLI**, **Antigravity CLI**, **OpenAI / DeepSeek / Ollama APIs**, and **Local Mock** agents inside the same group chat—each with its own role, system prompt, workspace permissions, avatar, and badge color.
* **Autonomous Multi-AI Discussion & `@Mention` Handoffs**: Agents know every teammate in the room (`@Name (Role)`) and can `@mention` each other to propose architectures, hand off implementation, critique edge cases, or request reviews across multiple autonomous turns.
* **Three Team Collaboration Modes**:
  * **Smart Collaboration (`auto_respond`)**: Teammates evaluate the prompt, discuss back and forth across **4 / 8 / 16 turn** presets (or custom limits up to **32 turns**), hand off work via `@Name`, and stay silent cleanly with `[PASS]` when they have nothing new to add.
  * **Directed Mentions (`mentions_only`)**: Trigger exact specialists on demand via `@Name` (with keyboard `↑` / `↓` / `Enter` autocomplete).
  * **Round-Robin (`round_robin`)**: Step sequentially through every AI member for structured multi-perspective design reviews and debates.
* **Human-in-the-Loop Supervision at Any Moment**: Pause/resume group discussions mid-flow, interrupt with new instructions, open a 1-on-1 DM with any teammate to coach them privately, inspect collapsible tool calls / exact LLM context, and approve or reject sensitive file, shell, or serial writes inline.

---

## Live Preview

<p align="center">
  <img src="docs/screenshots/demo.gif" alt="airoom walkthrough" width="960" />
</p>

Run `airoom` inside any local project directory to launch the desktop workspace window. Each project gets its own isolated SQLite database (`.airoom/chat.db`), distinct workspace color, AI team members, group channels, 1-on-1 DMs, embedded project directory & PTY terminal, and host serial port lock—while sharing global model configs and templates across all projects.

---

## Key Features

* **Multi-AI Group Channels & Inter-Agent Collaboration**
  * Create multiple topic-specific group channels alongside the auto-populated `#General` (`#全员大厅` in Chinese workspaces) room; default agent roles, prompts, and welcome messages follow the selected language, and newly added AI agents automatically join `#General`.
  * Type `@` with keyboard `↑` / `↓` / `Enter` navigation to target teammates; agents can also `@mention` each other to drive multi-step division of labor (e.g., Architect `@Coder` → `@Reviewer` → summary).
  * Collapsible tool-call badges summarize multi-step CLI/tool runs (`completed` / `running` / `error`) without cluttering the discussion stream, while preserving expandable step-by-step details.
* **1-on-1 Direct Messages, Token/Context Tracking & Execution Inspector**
  * Click any AI member to talk privately without interrupting ongoing group threads or other workspaces.
  * DM entries and headers display compact context window occupancy and cumulative token usage across all rooms (`ctx ... · ... tok`), and clicking an AI avatar inside a DM opens the **Execution Trace & Exact Context Inspector** (reasoning steps, tool inputs/outputs, CLI commands/`stderr`, and exact messages sent to the model).
* **Multi-Project Workspaces, Color Coding, Draft Isolation & Notifications**
  * Distinct auto-assigned palette color per local project on the left workspace rail (hover to cycle colors anytime), drag-and-drop workspace reordering, and remembered active room per project.
  * Isolated per-room message drafts, resizable & collapsible left/right sidebars and composer, completion-triggered unread badges on projects/rooms/tray icon, and desktop notifications.
  * Single-instance CLI integration (`tauri-plugin-single-instance`): running `airoom .` in another terminal directory brings the existing desktop window forward and opens/switches to that workspace.
* **Image Attachments & Cross-Project Full-Text Search**
  * Send PNG / JPEG / WEBP / GIF images (up to 15 MB) via picker, drag-and-drop, or `Ctrl+V` clipboard paste with lightbox preview and multimodal forwarding to OpenAI Vision, Codex (`localImage`), Claude (`stream-json`), and Antigravity (`acp`).
  * Powered by SQLite FTS5 + CJK substring matching across the active workspace or all registered projects; click any hit to jump straight to that workspace, room, and message.
* **Project File Tree, Embedded Terminal & Host Serial Workbench**
  * Default right-panel **Project Files** tree confined to the active workspace: preview files inline, right-click to insert relative paths into chat, drag-and-drop files in to upload, and create/rename/delete files and folders.
  * Embedded **Workspace PTY Terminal** running in the active project root alongside the **Host Serial Workbench** (`tokio-serial` scanner, baud config, DTR/RTS toggle, real-time RX/TX/SYS terminal, text/hex sender, and global cross-workspace port lock).
  * Risky operations (`write_file`, `run_command`, `serial_write`, `serial_set_control_lines`) pause and render inline **Approve / Reject** cards inside the chat stream.
* **Remote Web Access (HTTP + SSE + Bearer Token) & Configurable UI Language**
  * Enable Desktop **Settings → Remote Web Access** (`127.0.0.1` or `0.0.0.0` LAN with multi-NIC discovery), run `airoom serve`, or use the standalone **`airoom-server`** binary on desktop-less Linux servers (zero Tauri/GTK/WebKit dependencies), preserving the active workspace across browser refreshes.
  * Decoupled `en` (default) and `zh-CN` locale packs in `ui/src/locales/` with one-click switching on the left rail or in Global Settings.

---

## UI Views & Screenshots

### 1. Multi-AI Group Collaboration, Approvals & Route Choice Cards
Collaborate with multiple AI agents (API models and native CLI agents together), watch them discuss and hand off via `@mentions`, inspect collapsible tool call results, approve/reject writes inline, and choose between proposed strategies via interactive cards.

![Group Collaboration and Approval Cards](docs/screenshots/01-group-collaboration.png)

### 2. 1-on-1 Direct Messages & Real-Time Unread Badges
Click any AI member to talk privately while other group chats and background projects continue running and accumulate completion-time unread badges across the workspace rail, group list, DM list, and tray icon.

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

Desktop launches discover local CLIs through the user's interactive bash/zsh/sh `PATH`, including nvm-managed installations. If `claude --version` and `codex --version` work in a terminal, their default providers can launch them without absolute paths.

---

## Architecture & Data Layout

```text
airoom/
├── crates/
│   ├── airoom-core/            # Pure Rust core library (no GUI dependencies)
│   │   ├── src/
│   │   │   ├── config.rs       # Global ~/.airoom/ & per-project .airoom/ config + colors
│   │   │   ├── db.rs           # SQLite + FTS5 persistence, traces & token usage
│   │   │   ├── llm.rs          # OpenAI SSE client, token estimation, Mock, CLI resolver
│   │   │   ├── media.rs        # Image attachment storage, Base64 codec & path guard
│   │   │   ├── cli_protocols/  # Bidirectional codex app-server, agy acp, claude stream-json
│   │   │   ├── orchestrator.rs # Group/DM multi-AI turn scheduler, @mention routing & approvals
│   │   │   ├── runtime.rs      # Multi-workspace background runtime manager
│   │   │   ├── terminal.rs     # Embedded workspace PTY terminal sessions
│   │   │   ├── web.rs          # Embedded HTTP + SSE remote web server (Bearer token auth)
│   │   │   └── tools/          # Workspace-confined FS, shell runner, and SerialManager
│   │   └── tests/              # Integration & mock-subprocess protocol tests
│   └── airoom-server/          # Standalone headless HTTP + SSE binary (zero Tauri/GTK deps)
├── scripts/
│   └── embed_ui.rs             # Shared static UI asset embedder (`ui/dist` -> Rust)
├── ui/                         # React + TypeScript + Vite + Tailwind CSS v4 frontend
│   ├── src/components/         # WorkspaceRail, Sidebar, ChatArea, RightPanel, Inspector, Modals
│   └── src/locales/            # Decoupled i18n language packs (en default, zh-CN, extensible)
├── src-tauri/                  # Tauri 2 desktop shell, tray notifications, embedded UI & `serve`
└── docs/screenshots/           # README walkthrough GIF & PNG screenshots
```

* **Global directory (`~/.airoom/`)**: `config.json` (shared model providers & agent templates) and `workspaces.json` (registered local projects & colors).
* **Project directory (`<project>/.airoom/`)**: `workspace.json` (workspace ID, color, default serial port/baud) and `chat.db` (isolated agents, rooms, messages, approvals, and FTS5 index).

---

## Prerequisites (Linux / Ubuntu / Debian)

* **Desktop app (`airoom`)** requires GTK / WebKit2GTK runtime libraries:
  ```bash
  sudo apt update
  sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf
  ```
* **Headless server binary (`airoom-server`)** has **zero desktop/Tauri/GTK/WebKit dependencies** (only standard `libc` and `libudev-dev` at build time if building from source on Linux).

---

## Open a project over SSH

1. Verify the Linux host key in a terminal with OpenSSH. The host must allow Unix socket forwarding and provide a POSIX-compatible login shell, `sha256sum` and `nohup`.
2. Click **SSH** in the desktop sidebar. Enter a host alias from `~/.ssh/config` or `user@host`. Leave the port blank to use your SSH settings. Leave the password blank to use a key or agent, or enter a password if the server supports SSH `password` authentication.
3. Choose a remote directory in the new window. Install and sign in to your AI CLIs on the host, then select the corresponding providers for your agents.

Each connection uses its own window. Files, terminals, Git, agent processes and chat history stay on the host. The app installs the service under `~/.airoom/ssh` and uses the remote account’s airoom settings. Only a private Unix socket is required. Closing the window disconnects the tunnel. Tasks can continue if the host allows background processes after logout. Open windows reconnect automatically.

The password stays in session memory until you close the remote window. Recent connections store only the destination and port. If the server rejects the password during reconnection, retries stop. Close the remote window and sign in again from the local window. Jump hosts need their own non-interactive authentication.

Release builds include the Linux x86_64 server. For a source build on Linux, place the matching `airoom-server` next to the desktop executable for a host of the same architecture. For other targets, supply `airoom-server-linux-x86_64` or `airoom-server-linux-aarch64` alongside the desktop executable. Check `~/.airoom/ssh/service.log` on the host for startup errors. For a version mismatch, wait for tasks to finish, close remote windows, stop the remote `airoom-server ssh-serve` process and reconnect.

## Build, Test & Run

1. **Run Rust core tests** (covers multi-AI group orchestration, workspace isolation, CJK/FTS5 search, PTY serial I/O & port locks, and bidirectional CLI protocol round-trips):
   ```bash
   cargo test -p airoom-core
   ```

2. **Build the React frontend**:
   ```bash
   npm --prefix ui install
   npm --prefix ui run build
   ```

3. **Build the desktop binary (`airoom`) and/or standalone headless server (`airoom-server`)**:
   ```bash
   # Desktop + embedded `airoom serve`
   cargo build -p airoom --release

   # Pure headless HTTP + SSE server (no Tauri / GTK / X11 / Wayland required)
   cargo build -p airoom-server --release
   ```

4. **Install into `PATH` and launch**:
   ```bash
   mkdir -p ~/.local/bin
   cp target/release/airoom target/release/airoom-server ~/.local/bin/

   # Launch desktop app in the current directory
   cd /path/to/your/project && airoom

   # Or start pure headless web server on a desktop-less server (LAN / SSH tunnel / Tailscale)
   airoom-server /path/to/your/project --listen 0.0.0.0:8765
   ```

---

## License

MIT

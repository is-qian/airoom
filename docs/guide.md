# Using airoom

[Home](../README.md) · [简体中文](guide_zh.md) · [Downloads](https://github.com/is-qian/airoom/releases/latest) · [Changelog](../CHANGELOG.md)

[First task](#your-first-task) · [Models](#connect-your-models) · [Extensions](#extensions-and-the-sidebar) · [Git](#review-a-patch) · [SSH](#remote-ssh) · [Browser](#browser-access) · [Feishu](#feishu-and-lark) · [Build](#build-from-source)

## Install

Choose a file from the [release assets](https://github.com/is-qian/airoom/releases/latest). Compare its SHA256 digest with the entry in `SHA256SUMS.txt` for the same release.

| Target | Package | How to start |
| --- | --- | --- |
| Linux x86_64 | `.deb`, AppImage or desktop `.tar.gz` | Install the Debian package, make the AppImage executable, or extract the archive and run `./install.sh`. |
| Apple Silicon | `macos-aarch64.dmg` | Open the disk image and copy airoom to Applications. |
| Headless host | `airoom-server-…tar.gz` for your OS and CPU | Extract the archive and [start the server](#browser-access). |

The Linux installer in the desktop archive creates a launcher and installs `airoom` under `~/.local/bin`. With that directory on your shell’s search path, run `airoom .` inside a project. Select your UI language before opening a new folder to initialize the team and group in that language.

## Your first task

Open a new folder and choose **General → BMAD → Feature**. Use the default Mock team to learn the controls without a model account. The screenshots show sample data with CLI agents so you can see how roles map to providers.

1. Set the goal to **Retry webhooks only on HTTP 429 or 5xx**. Give each expected outcome its own line. Try `Stop immediately on 404` and `Make at most three attempts on 503`.
2. Check the assignments. The default team gives Alice analysis and design, Amelia implementation, Bob testing, and Carol review. Development and testing require different agents. Standard tasks allow mixed teams. For each role, BMAD tries eligible group members with real providers first, then Mock candidates. It preserves the recommended order within each group.
3. Select **Create task → Start**. Read the design and click **Approve & continue**. Open the task again to see the latest report and earlier handoffs. Sending a regular chat message to the room interrupts the task.
4. At acceptance, record a result for every criterion, then **Save evidence**. Choose **Finish demo** for an all-Mock team or **Finish with simulated steps** for a mixed team. Real agents run with their assigned permissions. Steps marked Mock only simulate handoffs. They cannot change code, run tests or provide acceptance evidence. For a fully real run, verify the results before choosing **Accept**, or explain what failed and return it to development.

<details>
<summary>Compare the task setup with the acceptance screen</summary>

| Assign the stages | Check the evidence |
| --- | --- |
| ![Feature goal, acceptance criteria and per-stage CLI selection](screenshots/task-en.png) | ![Completed handoffs and evidence for two HTTP retry cases](screenshots/acceptance-en.png) |

</details>

**Other starting points.** Choose **Quick fix** to go straight to implementation, independent testing and review. Use **Review** for a report on the current workspace. In a DM, right-click a message or highlighted text and choose **Hand off to group**. Check the destination, goal and criteria before creating the task. The workflow uses task data and handoffs, so include any essential context in the goal.

**Preview approval.** If the brief requires a preview, keep UI design before Build. After removing the designer, choose **Assign preview to developer**. Approve the preview separately from the technical design. For older tasks missing this stage, edit and save a new revision.

**Task history.** Select a completed or stopped task at the top of BMAD. Choose **Load older tasks** to browse earlier entries. Select an entry to read its reports and acceptance evidence. Archived tasks are read-only.

[Link a KiCad design to BMAD](bmad-hardware.md) to match specialists, require independent checks and approve design copies.

## Connect your models

Hover over a group name in the employee list and click **＋** to add an employee directly to that group.

In the left sidebar, drag a group chat or an employee group heading up or down and release at the blue line. You can also focus the name and press `Alt + ↑` or `Alt + ↓`. The current client saves each list's order separately for each project. Ungrouped employees stay at the bottom.

Install and sign in to each CLI on the machine that will run the project. Open global settings to configure providers, then use the gear beside an agent to select its provider, model, skills and permissions. Choose a model available to your account. Reasoning levels vary by provider and model.

| Provider | Connection | What to check |
| --- | --- | --- |
| Codex CLI | `codex app-server` | Check the sandbox and command approval policy. |
| Claude Code | `claude` with streaming JSON | Check the CLI permission mode. |
| Antigravity CLI | `agy acp --stdio` | Check the CLI sandbox and permission prompts. |
| OpenAI-compatible API, including compatible Ollama endpoints | Streaming chat completions | Configure the base URL and model. Enable only the built-in tools you need. |
| Local Demo (Mock) | Built in | Use it to explore the interface and simulate task handoffs. |

**Check CLI flags before the first run.** Some provider defaults bypass approvals. Built-in API tool permissions and CLI flags are separate. Review both global and agent settings. For a first review, choose a restrictive preset and verify the flags it applies. A Git worktree separates changes but does not sandbox a process.

If a CLI is missing, check its version in a terminal on the execution host. The desktop app reads the interactive shell’s search path. For SSH, check the remote login environment, including any version managers.

### Manage local skills

Open **Global settings → Skill manager**, create a skill with a name, description and Markdown body, then select it in the member’s skill settings. All projects share the library. Changes apply on the next turn. With Web or SSH, folders are on the airoom host.

- **Import folder** copies the entire folder containing `SKILL.md`, including scripts and references. **Export folder** creates a subfolder named after the skill. Export never overwrites existing folders. Neither operation accepts symbolic links. Only import trusted content and review every file before sharing.
- **Link directory** loads read-only skills from folders such as `~/.codex/skills` or `~/.claude/skills`. Each skill needs its own subfolder matching the header’s `name`, plus a `description`. Existing skills take precedence over linked duplicates. Unlinking preserves the files.
- Open a custom skill to edit `SKILL.md` (up to 256 KiB). Change `name` in the header to rename it. Remove member bindings across listed projects before renaming or unlinking.
- Creating or importing a custom skill with the same name prompts for confirmation. Both keep member bindings. Creating replaces only `SKILL.md`. Importing replaces the entire folder and moves the old folder to trash.
- Click **Delete** to review bound members across projects. Check each member or use **Select all**, then click **Unbind and delete**. Canceling leaves bindings unchanged. Reimport the folder from `~/.airoom/skills-trash` to restore the files.
- Built-in and extension skills are read-only. The list shows direct member bindings. Extensions can also match base skills, stages and tool permissions automatically.

### Check account quota and project usage

Click the gauge above the language switcher in the bottom-left corner to open **Account quota**. Select Codex or Antigravity to see the percentage remaining and the reset time for each reported window. Click refresh for a new reading. Times use your device’s time zone. With Web or SSH, the CLI account on the airoom server supplies the quota. Projects using the same account share it.

- Codex requires ChatGPT sign-in. Some accounts only report a weekly limit.
- Antigravity requires a version that supports `agy usage --json`. Limits appear by model group.
- For Claude Code or API key balances, check the provider dashboard. airoom does not estimate balances from local token counts.

Switch to **Project usage**. The default **Today** view starts at local midnight. Select **Last 24h** for a rolling 24-hour window that refreshes every minute while open. Expand an agent or model to see the breakdown for the current project.

Usage is grouped by turn start time and excludes Mock and ongoing turns. Each turn may include several requests. Input includes cache hits. Estimates appear separately. Costs cover only turns with a reported USD amount. Check your provider for account balances and actual charges.

The upgrade imports only the execution traces still available. Clearing traces keeps the usage records in the project database. The usage table stores no message content or API keys.

## Extensions and the sidebar

Open **Extensions** on the right to install the plugins you need. Before upgrading, save your work, update airoom and restart it. Update the workspace server too if you use SSH or a browser. Only panel API 2 is supported. If a plugin is marked **Incompatible**, uninstall it and install the [latest version](https://github.com/is-qian/airoom-plugins/releases/latest) from Extensions.

- **Arrange the sidebar.** Drag a tool or plugin icon up or down and release it at the blue line. The order survives restarts. Drag the left edge to resize the panel up to 700 pixels. Narrow windows leave more room for chat by limiting the panel width.
- **Find a teammate.** [Pixel Office](https://github.com/is-qian/airoom-plugins/blob/main/extensions/pixel-office/README.md) seats the current project's team by group. Members enter a meeting room when a group task starts. A red envelope marks an unread DM. Select the person and click **Chat** to reply.
- **Watch other projects.** Enable **Alerts** in [Desktop Pet](https://github.com/is-qian/airoom-plugins/blob/main/extensions/desktop-pet/README.md) for approvals and unread messages across loaded projects. The plugin requires a Linux x86_64 host with GTK 3. On the local desktop, choose **Show on desktop** to keep the cat visible when you collapse the sidebar. The cat returns on restart while the plugin is enabled and trusted. Choose **Hide pet** to keep it hidden. Browser and SSH clients show the panel only.
- **Save a decision.** Install [Notebook](https://github.com/is-qian/airoom-plugins/blob/main/extensions/notebook/README.md), right-click a message and choose **Add to new note**. Anyone with access to the project can read saved notes.
- **Work with devices.** Run commands in **Terminal** and read device logs in **Serial tools**. **Hardware design** needs [separate runtimes](https://github.com/is-qian/airoom-plugins/blob/main/extensions/hardware/docs/hardware-audit.md#installation-and-verification) for KiCad and CAD features.

[See Pixel Office and Desktop Pet](../README.md#pixel-office-and-desktop-pet)

### Install from GitHub or an archive

Choose the package for the workspace host. A local Apple Silicon Mac uses `macos-aarch64`. A Mac connected to a Linux x86_64 host uses `linux-x86_64`. For offline installation, keep the signed archive's original filename.

Save terminal work and hardware drafts before disabling a plugin. Disabling it ends active sessions and discards unsaved previews.

To install a community extension, enter a public GitHub repository URL or `owner/repo` under **Extensions** and select **Find**. Its latest release must provide a signed airoom catalog and compatible archive. Check the publisher key and plugin ID before confirming. Reopen or refresh Extensions to check the original repository for updates. Changes of repository or signing key block upgrades.

For your own generic extension, choose **Install or upgrade from archive** and confirm the original `.tar.gz` file. This also accepts unsigned local builds after explicit approval. Each new build needs a higher version and fresh approval. Plugins can run native code as the host user and access application data. Only install trusted code. Browser and SSH clients install on the connected host and approve panels locally.

## Review a patch

1. In a Git project, create a group with its own worktree, or open **Diff → Enable Worktree** in an existing room. Check the branch before editing.
2. Open a changed file in **Diff**, click a line and select **Add Note**. Choose an agent, then **Insert to Input** to edit your request or **Send to AI** to send it directly.
3. Review the updated diff, rerun the relevant tests and commit or merge when ready. Check the directory in an existing terminal before running commands. Use **Switch Terminal to Worktree** when needed.

Open **Diff → Commit history** to browse the current branch of the selected repository in the room’s worktree. Expand a commit to read its message, copy the full hash and see the changed files with line counts. Click a file to inspect its diff. Use the arrows at the top right to switch files. Merge commits are compared with their first parent.

Select **Load older commits** to go further back. Switching back to **Working tree** keeps your draft commit message.

In **Project Files**, preview files, upload by dragging, or right-click to insert a relative path into chat. Starting with v1.0.6, right-click and choose **Open in File Manager** to open a folder or reveal a file in its parent directory on the local desktop. It follows the current worktree and is hidden in SSH and browser windows.

## Remote SSH

Use this when the repository and development tools are on a Linux machine. Desktop releases include a **Linux x86_64** server. You do not need to enable web access.

1. Verify the host key in a terminal using OpenSSH. The host needs a POSIX-compatible login shell, `sha256sum`, `nohup` and permission to forward Unix sockets.
2. Click **SSH** in the desktop sidebar. Enter an alias from `~/.ssh/config` or a login and host. A blank port follows OpenSSH settings. A blank password uses your key or agent. Password login requires SSH `password` authentication. Jump hosts need their own non-interactive authentication.
3. Connect and choose a directory in the new window. The app installs the service under `~/.airoom/ssh` and forwards a private Unix socket. The remote account supplies the CLI logins, tools, airoom settings and project history.

<img src="screenshots/ssh-en.png" width="512" alt="Remote SSH dialog with an example alias and optional port and password">

| Symptom | What to check |
| --- | --- |
| Password field missing on v1.0.5 | Download the [reissued v1.0.5](https://github.com/is-qian/airoom/releases/tag/v1.0.5) or a newer build. |
| Disconnected | An open window reconnects automatically. If the password is rejected, retries stop. Close the remote window and sign in again. Only the destination and port go into recent connections. The password stays in session memory until the window closes. |
| Service fails to start | Inspect `~/.airoom/ssh/service.log` on the host. For a version mismatch, let active tasks finish, close remote windows, stop the old `airoom-server ssh-serve` process and reconnect. |

Closing a remote window disconnects the tunnel. Background work can continue if the host allows processes to survive logout.

## Browser access

From a directory containing the extracted server, run `./airoom-server .` to open that directory, or pass the project directory instead of `.`. The default listener uses loopback on port `8765`. Open the printed URL and enter the access token shown in the terminal. For access from another machine, forward that port over SSH.

With the desktop app installed, use **Settings → Remote Web Access** or run `airoom serve`. On Linux and macOS, only one backend runtime runs per account (coordinated via `~/.airoom/run/daemon.sock`): when `airoom-server` is already running as a background service, launching the desktop `airoom` app attaches to it instead of opening a second port or duplicate Feishu connections, and `ssh-serve` reuses the same runtime. Closing the main window hides it to the system tray while keeping the backend running; the tray menu includes a **Start on Boot** checkbox (managing `airoom-server.service` and `airoom-tray.service` when Linux user systemd units are installed, or the OS login-item/XDG autostart entry otherwise), and choosing **Quit** performs a complete shutdown of the desktop shell, attached backend daemon/service, Feishu connectors, and plugin workers. On Linux, pair `airoom-server.service` and `airoom-tray.service` from [scripts/systemd/](../scripts/systemd/) so the headless server starts on boot (even without a desktop session) and the tray icon (`airoom --tray --attach-only`) appears automatically once a graphical session starts. Both browser options use HTTP and server-sent events. Anyone with access to the authenticated session can operate the workspace, including its terminal.

Scripts can call the same `/api/…` endpoints with `Authorization: Bearer <token>`. `GET /api/capabilities` reports the server version and what this caller may do. Errors return `{"error": "…", "code": "…"}`: `401 unauthorized`, `403 permission`, `404 not_found`, `400 invalid_input`, `413 payload_too_large` and `500 internal`. Importing host paths and managing remote access only work in the local desktop window.

## Feishu and Lark

In global settings, add a bot. For a long connection, enable the bot capability and subscribe to `im.message.receive_v1` in the platform console. Select WebSocket mode and test the connection. You can configure multiple bots.

Forwarded messages and cards show the conversation number. For example, if you see `2:9 · Project B / Testing`, send `/room 2:9 Share an update` to post “Share an update” to Testing without binding first. **You can use `/room` and `/rooms` interchangeably in every command.**

| Command | Action |
| --- | --- |
| `/rooms` | List projects and their numbers. |
| `/rooms 2` or `/room Project B` | List a project's group chats and DMs by project number or name. |
| `/rooms 2:9 Share an update` | Post the text once to conversation 9 in project 2. Bindings and subscriptions stay unchanged. |
| `/bind` | Show the current number, project, conversation and binding type (pinned or temporary). If unbound, show the default destination when available without creating a binding. |
| `/bind 2:9` | Pin the main room across restarts. Subsequent plain messages, control commands and approvals go to that room. |

One-time messages accept text only. The bot confirms the destination. AI replies follow your existing bindings, subscriptions and forwarding settings. Numbers reflect the current lists and can change when projects or conversations are added or removed. Before replying to an older notification, check the numbers with `/rooms` and `/rooms 2`.

Additional subscriptions are read-only. **All conversations includes DMs and future conversations** within the selected scope. Review the audience and forwarding options before enabling it.

Before sending attachments, bind the chat or set the bot’s default project and grant [message resource access](https://open.feishu.cn/document/server-docs/im-v1/message-resource/get). Use `/status` to check the target. When group mentions are required, mention the bot in the same message or send the file in a direct chat.

Images, rich text images and files are stored under `.airoom/attachments/feishu/<date>/<message-directory>/` in the target project. Each message gets its own directory to avoid name collisions. Chat previews PNG, JPEG, GIF and WebP images and shows a copyable project-relative path for files. Agents with read access can use this path. Each message accepts up to six images of 15 MiB each or a file of up to 100 MiB. If a download fails or the destination changes during transfer, resend the message after checking the bot’s reply.

## Data and permissions

- **Global** — `~/.airoom/config.json` holds providers, templates and integration settings. `~/.airoom/workspaces.json` tracks registered projects and colors.
- **Project** — `.airoom/workspace.json` stores workspace settings. `.airoom/chat.db` holds rooms, messages, approvals and search data. Keep `.airoom/` out of version control.
- **Agent memory & segmented sessions** — `.airoom/memory/<agent-id>/`, one per agent per project, and is kept out of version control. `MEMORY.md` is a short index the agent maintains, `notes/` holds durable notes, and `episodes/` are timelines airoom writes after roughly 30 new messages or whenever a CLI session segment rotates. Memory entries are clues that cite message ids; agents call `history_search` / `history_read` to check the original messages and can only see rooms they belong to and their own DM. Claude agents write their auto memory into the same folder. Claude, Codex, and Agy agents reuse one resumable CLI session per agent × room and send only delta messages; airoom automatically rotates to a fresh segment (flushing an episode first) when context reaches 80%, after 6 hours idle, or when provider/model/prompt settings change, and falls back to a fresh session if resume fails. When an employee is idle, airoom automatically consolidates pending episodes into synthesized notes and updates `MEMORY.md` (zero-cost rule synthesis by default, or LLM synthesis for OpenAI-compatible providers). Click the brain icon on any employee row, in a 1-on-1 DM header, or inside the Trace Inspector to open the **Agent Memory** panel to browse, search, edit, create, or delete notes, trigger consolidation on demand, and inspect or reset active CLI sessions.
- **Sharing** — Selected providers can receive context, tool results and attachments. Review bot subscriptions and redact execution traces before sharing them.
- **Hardware** — The serial panel shows port ownership and timestamped traffic. Linux and Apple Silicon support virtual port monitoring. On macOS choose the device’s `cu.*` port and point the other client at the virtual port shown in the panel. Set the physical baud rate in airoom. BMAD can grant serial access separately for build and test. Opening a port, transmitting or changing control lines requires individual approval through the built-in serial tools.

## Build from source

Use stable Rust and Node.js with npm. On Apple Silicon install Xcode Command Line Tools and verify that `uname -m` prints `arm64`. On Debian or Ubuntu, install `build-essential pkg-config libudev-dev`. The desktop build also needs `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf`. The standalone server has no Tauri, GTK or WebKit dependency.

From the repository root, build the UI first so the binaries can embed it.

```sh
npm --prefix ui ci
npm --prefix ui run build
npx tsx --test ui/tests/*.test.mjs
cargo test -p airoom-core -p airoom-server
cargo build -p airoom-server --release
cargo build -p airoom --release
```

Skip the final command for a server-only build. Run `./target/release/airoom .` or `./target/release/airoom-server .`. A Linux desktop build can use a matching Linux server beside it for a host of the same architecture. For a different target, supply the matching Linux binary named `airoom-server-linux-x86_64` or `airoom-server-linux-aarch64` next to the desktop executable.

The [Rust core](../crates/airoom-core/) manages projects, agent scheduling and storage. The [desktop shell](../src-tauri/) and [headless server](../crates/airoom-server/) share the [React UI](../ui/src/). Every window uses one API routed by [`airoom_core::api`](../crates/airoom-core/src/api/): the local window calls it in process or over the private `~/.airoom/run/daemon.sock` daemon socket, SSH windows through the tunnel and browsers over HTTP. See the [release workflow](../.github/workflows/release.yml) for packaging.

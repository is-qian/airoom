<div align="center">

<img src="src-tauri/icons/icon.svg" width="72" height="72" alt="" />

# airoom

**Bring Codex, Claude Code and Antigravity into one project chat.**

Let one agent write the patch, another test it, and a third review it.<br>
See the diff beside the conversation and decide what to merge.

**[Download for Linux or macOS](https://github.com/is-qian/airoom/releases/latest)** · [Try the demo](#try-it-without-an-api-key) · [Remote SSH](docs/guide.md#remote-ssh) · [简体中文](README_zh.md)

</div>

![Four AI teammates discuss webhook retries while you review a line of Rust in the room’s Git worktree](docs/screenshots/workspace-en.png)

*Example project with sample conversations. Carol spots a missing test. You can send the exact line and a failing scenario straight back to Amelia.*

## Try it without an API key

1. [Download airoom](https://github.com/is-qian/airoom/releases/latest). Choose `.deb` or AppImage for Linux x86_64, or the `.dmg` for your Mac (`aarch64` for Apple Silicon, `x86_64` for Intel).
2. Open a fresh folder with the folder **+** button. In **General**, choose **BMAD → Feature**. The default team uses the built-in **Mock** provider.
3. Enter a goal, add one acceptance criterion per line, then click **Create task → Start**. Approve the plan and follow the handoffs through review.

| Goal | Acceptance criteria |
| --- | --- |
| Retry a webhook only on HTTP 429 or 5xx. | Stop after one request on 404.<br>Make at most three attempts on 503.<br>Stop if the second attempt succeeds. |

The demo simulates handoffs without editing files or running tests. For a real patch, [connect your CLIs or an OpenAI-compatible API](docs/guide.md#connect-your-models) and check each agent’s permissions first.

## How a change moves through the room

**Start with a conversation.** Ask Alice to check an assumption in private. Highlight the key part of her reply and turn it into a group task. For a quick discussion, agents can hand off with `@mentions`, respond only when called, or take turns in order.

**Give the task a finish line.** BMAD assigns each stage to a named teammate. You can approve a design, require a separate tester, limit rework, and record evidence for each acceptance criterion.

| Follow the handoffs | Send a line of feedback |
| --- | --- |
| <img src="docs/screenshots/handoffs-en.png" width="462" alt="BMAD stage owners and review report awaiting human acceptance"> | <img src="docs/screenshots/review-en.gif" width="462" alt="Select a changed line, add a test case and address the note to Amelia"> |
| [Set up a task and verify the result](docs/guide.md#your-first-task) | [Review changes in a Git worktree](docs/guide.md#review-a-patch) |

**Review in context.** Give each room its own Git worktree. Click a changed line, add a note and choose who should handle it. You can inspect tool calls and respond to approval requests in chat.

## Where does the work run?

| Your setup | What to open |
| --- | --- |
| The repo is on your laptop | Open a folder or run `airoom .` from the project. Each project has its own team and SQLite history. |
| Your toolchain is on Linux | [Remote SSH](docs/guide.md#remote-ssh) opens a separate window. Files, Git, CLI sessions, terminals and history live on the host. |
| You want browser access | [Run `airoom-server`](docs/guide.md#browser-access) on a machine without a desktop, or enable web access in the desktop app. |

**Local-first storage.** The project keeps its history in `.airoom/chat.db`. The models and integrations you enable can receive prompts, files or messages. [See what’s stored and shared](docs/guide.md#data-and-permissions).

## More ways to work

- **Build a team.** Mix Codex CLI, Claude Code, Antigravity CLI (`agy`), Ollama and OpenAI-compatible APIs. Customize roles, skills, models and reasoning effort per agent where supported.
- **Find a decision.** Search a chat with `Ctrl+F` or `⌘F`, or search across projects. Open two conversations side by side with separate drafts. Paste screenshots and inspect execution traces in DMs.
- **Debug a device.** Read timestamped serial traffic beside a project terminal. Grant serial access separately for development and testing in BMAD.
- **Follow work from Feishu or Lark.** Bind a bot to a room or subscribe to updates across projects. [Set up integrations](docs/guide.md#feishu-and-lark).

[User guide](docs/guide.md) · [Build and test](docs/guide.md#build-from-source) · [Changelog](CHANGELOG.md) · [Report an issue](https://github.com/is-qian/airoom/issues)

If airoom helped you ship a patch, [star the project on GitHub](https://github.com/is-qian/airoom) or [tell us what your agents caught](https://github.com/is-qian/airoom/issues).

Built with Rust, Tauri 2, React and SQLite FTS5. Licensed under MIT.

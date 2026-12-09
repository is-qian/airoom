# airoom

本地运行的桌面端多 AI 协作、人类监督与主机串口联调聊天室（**Rust + Tauri 2 + React + SQLite FTS5**）。

在任意本地项目目录执行 `airoom` 即可拉起独立桌面窗口，自动以当前目录为工作区：支持添加多个 AI 成员（独立名称、人设、模型和权限），群聊互相 `@` 协作、点开单个 AI 1v1 私聊、跨项目历史检索、主机串口收发联调，以及双向交互式审批与方案选择卡片。

---

## 核心特性

* **多项目工作区一键切换 & 独立配色**：
  * 左侧工作区栏为不同本地项目自动分配高对比度专属颜色（支持悬停一键换色），避免多项目并行时混淆。
  * 基于 Tauri 单实例机制：在其它终端目录再次执行 `airoom .`，自动聚焦现有桌面窗口并注册/切换到新项目；切换项目时原项目后台对话与串口监听不断线，出现新消息或待审批请求时亮起未读角标。
* **群聊协作 + 1v1 私聊 + 未读角标 + 全文搜索**：
  * **群聊频道**：支持 `智能协作`（自动判断是否补充、支持 `[PASS]` 静默与最大轮次上限）、`仅 @点名`、`轮流接龙` 三种调度模式；支持人类随时插话打断与一键暂停/恢复；新增 AI 成员时自动加入 `#全员大厅` 群组。
  * **1v1 私聊**：点击左侧任意 AI 成员即进入其独立私聊窗口，单独下达指令。
  * **实时未读角标**：左侧项目图标、群聊频道列表、私聊成员列表以及窗口标题均支持未读消息计数与待审批红点提示。
  * **历史查询**：基于 SQLite FTS5 + 中文子串检索，支持当前项目内或跨所有已打开项目搜索历史对话并点击定位。
* **原生双向本地 CLI 协议 + API 模型混编**：
  * **OpenAI 兼容接口 & 本地演示模型（Mock）**：支持 Ollama、OpenAI、DeepSeek 等，自带工作区文件读写、终端命令与串口工具，危险操作默认触发聊天框内联审批卡片。
  * **Codex CLI（`codex app-server`）**：原生 JSON-RPC 2.0 双向流式协议，自动继承 `~/.codex/` 配置与密钥；支持沙箱审批与 `requestUserInput` 可点击方案选择卡片（并兼容绕过缺失 `package.json` 的 `codex.js` 包装脚本）。
  * **Claude CLI（`claude --print --input-format stream-json --output-format stream-json`）**：双向控制流，支持流式输出、工具审批及 `AskUserQuestion` 可点击选项卡片，自动继承 `~/.claude/` 配置。
  * **Antigravity CLI（`agy acp --stdio`）**：原生 ACP 双向协议，支持指定模型、流式输出与 `session/request_permission` 交互确认，自动继承 `~/.gemini/antigravity-cli/` 配置。
* **主机串口工作台**：
  * 基于 `tokio-serial` 原生扫描主机串口、选择波特率、连接/断开、DTR/RTS 复位控制、实时 RX/TX/SYS 终端监视与文本/Hex 发送。
  * 跨工作区物理串口独占锁保护，防止多个项目同时抢占同一串口。

---

## 目录结构

```text
airoom/
├── crates/
│   └── airoom-core/            # 纯 Rust 核心引擎
│       ├── src/
│       │   ├── config.rs       # 全局 ~/.airoom/ 与项目 .airoom/ 配置及项目配色管理
│       │   ├── db.rs           # SQLite + FTS5 持久化与检索
│       │   ├── llm.rs          # OpenAI 兼容流式客户端、Mock 模型与 CLI 路径解析
│       │   ├── cli_protocols/  # 原生双向 CLI 协议（codex app-server / agy acp / claude stream-json）
│       │   ├── orchestrator.rs # 群聊/私聊调度器、打断控制与交互审批桥接
│       │   ├── runtime.rs      # 多项目后台运行时与跨项目检索
│       │   └── tools/          # 工作区文件读写、Shell 命令与主机串口管理器
│       └── tests/              # 集成与端到端模拟协议测试
├── ui/                         # React + Vite + Tailwind CSS 桌面前端
└── src-tauri/                  # Tauri 2 桌面外壳、应用图标与单实例 CLI 入口
```

---

## 数据存储与隔离

* **全局目录 `~/.airoom/`**：保存 `config.json`（全局模型提供商与默认模板）和 `workspaces.json`（本地已注册项目列表与配色）。
* **项目目录 `<project>/.airoom/`**：保存该项目独立的 `workspace.json`（项目 ID、名称、颜色、默认串口）和 `chat.db`（该项目专属 AI 成员、群聊/私聊记录、审批记录与 FTS5 索引）。

---

## Linux 编译前提依赖（Ubuntu / Debian）

```bash
sudo apt update
sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf
```

---

## 构建、测试与运行

1. **运行 Rust 核心测试套件**：
```bash
cargo test -p airoom-core
```

2. **构建前端资源**：
```bash
npm --prefix ui install
npm --prefix ui run build
```

3. **编译并运行正式桌面端（内嵌静态前端单二进制）**：
```bash
cargo build -p airoom --release

# 可选：复制到 PATH 目录以便在任意项目目录直接运行
mkdir -p ~/.local/bin
cp target/release/airoom ~/.local/bin/

# 在任意本地项目目录启动（自动打开或切换到该项目）
cd /path/to/your/project && airoom
```

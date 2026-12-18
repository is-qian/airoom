# airoom

**本地运行的桌面端多 AI 协同工作与相互讨论聊天室** — 让多个不同模型/CLI 的 AI 成员在同一个项目群里互相 `@` 分工协作、展开讨论，并在你的实时监督下编写代码与联调主机硬件（**Rust + Tauri 2 + React + SQLite FTS5**）。

[English](README.md) · [中文文档](README_zh.md)

---

## 核心亮点：让多个 AI 真正协同工作、相互讨论

不同于同时开多个孤立终端分别对话，**`airoom`** 把多个 AI 成员拉进同一个以项目为边界的群聊工作区，让它们彼此可见上下文并**主动相互讨论与接力分工**：

* **多模型 / 多 CLI 混编同台协作**：同一个群聊里可以同时加入 **Codex CLI**、**Claude CLI**、**Antigravity CLI**、**OpenAI / DeepSeek / Ollama API** 以及 **Local Mock** 成员；每个成员拥有独立名称、职位人设、头像、标识色与权限边界。
  桌面端会自动读取交互式 bash/zsh/sh 终端的 `PATH`（包括 nvm 管理的命令）；只要终端里的 `claude --version` 和 `codex --version` 能正常运行，默认提供商即可直接调用，无需填写绝对路径。
* **群内互相 `@` 接力与自主讨论**：每个 AI 都知道群内其他成员的角色分工（`@名字 (职位)`），可以在发言中主动 `@其他AI` 转交任务、请求 Code Review、补充测试或对方案提出异议，形成多轮自主协作。
* **三种群聊讨论调度模式**：
  * **智能协作（`auto_respond`）**：AI 成员围绕主题自动展开多轮接力讨论（支持 **限 4 轮 / 8 轮 / 16 轮** 快捷预设，群设置最高 **32 轮**），需要时互相 `@` 配合，无须补充时自动输出 `[PASS]` 保持安静。
  * **仅 `@点名`（`mentions_only`）**：通过 `@名字` 精准指派特定成员发言或协同（输入框支持键盘 `↑` / `↓` / `Enter` 选择群成员）。
  * **轮流接龙（`round_robin`）**：按顺序让所有群成员逐一发表意见，适合架构评审、多角度排错与方案辩论。
* **全程人类监督与即时介入**：可随时暂停/恢复群内讨论、直接插话调整方向、点开任意 AI 进行 1v1 私聊单独指导，并对文件写入、Shell 命令和串口发送进行内联 **批准 / 拒绝** 或方案选择。

---

## 界面演示

<p align="center">
  <img src="docs/screenshots/demo.gif" alt="airoom 操作演示" width="960" />
</p>

在任意本地项目目录执行 `airoom` 即可拉起独立桌面窗口，自动以当前目录为工作区：每个项目拥有独立的 SQLite 数据库（`.airoom/chat.db`）、项目配色、AI 团队、讨论群聊、1v1 私聊、项目目录树、内置项目终端与主机串口锁定机制，同时全局共享模型配置与员工模板。

* **多 AI 群聊协作、互相讨论 + 内联审批卡片 + 方案选择卡片**
  ![群聊与审批](docs/screenshots/01-group-collaboration.png)
* **1v1 私聊 + 跨项目与群聊未读数字角标**
  ![私聊与未读角标](docs/screenshots/02-dm-and-unread.png)
* **新建/编辑 AI 成员（24 款头像 + 12 色标识色板 + CLI 权限预设）**
  ![成员配置弹窗](docs/screenshots/03-agent-modal.png)
* **跨所有项目全文检索历史记录**
  ![跨项目检索](docs/screenshots/04-cross-search.png)

---

## 核心特性

* **多 AI 群聊分工与工具调用折叠**：
  * 新增 AI 成员默认自动加入 `#全员大厅`（英文环境为 `#General`），也可按专题创建多个协作群；输入框输入 `@` 支持键盘上下键选择成员。
  * 回复下方大量连续的 CLI / 工具调用过程自动折叠为状态汇总（如 `completed` 数量统计），点击即可展开明细，既保留透明度又不打断群内讨论阅读。
* **1v1 私聊 + 全量 Token/上下文统计 + 执行过程透视**：
  * 点击任意 AI 即可 1v1 私聊，后台群聊与其余项目继续运行不中断；**等回答完成后**自动刷新项目图标、群聊、私聊、窗口标题及系统托盘/Dock 未读角标，并支持系统新消息弹窗提醒。
  * 私聊列表与顶栏汇总显示该 AI 在**私聊与所有群聊中累计消耗的 Token 及当前上下文窗口占用**；在私聊中点击 AI 头像可打开「执行过程与上下文透视」弹窗，查看完整推理步骤、工具入参与返回、CLI 启动命令及实际上下文消息。
* **多项目工作区、草稿隔离与可调布局**：
  * 左侧工作区栏自动为不同项目分配区分色（悬停可切换颜色），支持拖拽排序、记忆各项目上次打开的对话房间；每个房间输入草稿独立保存，互不串扰。
  * 左右侧边栏与聊天输入框均支持拖拽调整宽高及收起/展开，支持单实例 CLI 命令行唤起（在不同目录运行 `airoom .` 自动切换/打开工作区）。
* **支持发送图片与跨项目全文检索**：
  * 支持按钮选图、`Ctrl+V` 剪贴板粘贴、拖拽上传（PNG/JPEG/WEBP/GIF，最大 15 MB）及气泡大图预览，并适配 OpenAI Vision、`codex app-server`（`localImage`）、`claude stream-json` 与 `agy acp` 多模态协议。
  * 基于 SQLite FTS5 + 中文子串跨项目检索，点击命中结果直接定位到对应项目、房间与消息。
* **项目目录管理、内置终端与主机串口工作台**：
  * 右侧栏默认展示**项目目录树**（限制在当前工作区内），支持文件预览、右键插入相对路径到输入框、拖拽本地文件上传到目录，以及新建文件/目录、重命名、删除操作。
  * 右侧栏内置**当前项目路径交互终端（PTY）**与**主机串口工具**（`tokio-serial` 端口扫描、波特率配置、DTR/RTS 复位、实时 RX/TX/SYS 监控与跨项目串口独占锁）。
* **网页远程访问（HTTP + SSE + Token 鉴权）与无桌面纯服务端**：
  * 可在桌面端「全局设置」一键启用内置 Web 服务；针对**完全没有桌面环境（无 GTK / WebKit / X11）的 Linux 服务器**，提供零 Tauri 依赖的独立无头二进制 **`airoom-server`**，支持 Bearer Token 鉴权、网页刷新保持工作区、全功能群聊协作/审批/图片上传与串口控制。
  * 内置去耦合多语言包（默认英文，左上角或设置中一键切换中英文）。

---

## 通过 SSH 打开远程项目

1. 在本地终端使用 OpenSSH 连接 Linux 主机，核对并确认主机指纹。远端需允许 Unix 套接字转发，提供兼容 POSIX 的登录 Shell、`sha256sum` 和 `nohup`。
2. 在桌面端左侧点击 **SSH**，输入 `~/.ssh/config` 中的别名或 `用户名@主机`。端口留空时沿用 OpenSSH 配置。密码留空使用密钥或 SSH Agent，填写密码则要求服务器支持 SSH 的 `password` 认证方式。
3. 在新窗口选择远端目录。顶部显示连接目标和登录环境中检测到的工具。在远端安装并登录需要的 AI CLI，再为员工选择对应的服务商。

每个连接有独立窗口。文件、Git、终端、员工执行和聊天记录都位于远端。首次连接会在远端 `~/.airoom/ssh` 下安装并启动服务，使用该账号的 airoom 配置。服务仅监听私有 Unix 套接字，无需开启网页远程访问。关闭窗口会断开隧道，远端服务和任务可继续运行，实际取决于主机的后台进程策略。断线时窗口会自动重连。

密码只保留在当前会话内存中，关闭远程窗口后清除。最近连接仅记录目标和端口。若重连时服务器拒绝密码，自动重连会停止。请关闭远程窗口，从本地主窗口重新登录。跳板机需单独配置免交互认证。

发布包内置 Linux x86_64 服务端。自行编译时，可将同版本同架构的 Linux `airoom-server` 放在 Linux 桌面程序旁，或使用按远端架构命名的 `airoom-server-linux-x86_64` 或 `airoom-server-linux-aarch64`。服务启动失败时查看远端 `~/.airoom/ssh/service.log`。若正在运行的版本不匹配，请等任务完成后关闭远程窗口，停止远端的 `airoom-server ssh-serve` 进程，再重新连接。

## 构建与运行

```bash
# 1. 构建前端资源
npm --prefix ui install && npm --prefix ui run build

# 2. 运行 Rust 核心测试
cargo test -p airoom-core

# 3A. 无桌面纯服务端（无需安装任何 GTK / WebKit / 桌面环境依赖）
cargo build -p airoom-server --release
./target/release/airoom-server /path/to/your/project --listen 0.0.0.0:8765

# 3B. 完整桌面端（Ubuntu / Debian 需先装系统图形依赖）
sudo apt update && sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf
cargo build -p airoom --release
mkdir -p ~/.local/bin && cp target/release/airoom target/release/airoom-server ~/.local/bin/
cd /path/to/your/project && airoom
```

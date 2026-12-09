# airoom

本地运行的桌面端多 AI 协作、人类监督与主机串口联调聊天室（**Rust + Tauri 2 + React + SQLite FTS5**）。

[English](README.md) · [中文文档](README_zh.md)

<p align="center">
  <img src="docs/screenshots/demo.gif" alt="airoom 操作演示" width="960" />
</p>

在任意本地项目目录执行 `airoom` 即可拉起独立桌面窗口，自动以当前目录为工作区：支持添加多个 AI 成员（独立名称、头像、标识色、人设、模型和权限），群聊互相 `@` 协作、点开单个 AI 1v1 私聊、跨项目历史检索、主机串口收发联调，以及双向交互式审批与方案选择卡片。

---

## 界面预览

* **多 AI 群聊协作 + 内联审批卡片 + 方案选择卡片**
  ![群聊与审批](docs/screenshots/01-group-collaboration.png)
* **1v1 私聊 + 跨项目与群聊未读数字角标**
  ![私聊与未读角标](docs/screenshots/02-dm-and-unread.png)
* **新建/编辑 AI 成员（24 款头像 + 12 色标识色板 + CLI 权限预设）**
  ![成员配置弹窗](docs/screenshots/03-agent-modal.png)
* **跨所有项目全文检索历史记录**
  ![跨项目检索](docs/screenshots/04-cross-search.png)

---

## 核心特性

* **多项目工作区一键切换 & 独立配色**：左侧工作区栏为不同本地项目自动分配不重复颜色（悬停可一键切换），支持单实例命令行唤起，后台切换项目不断线。
* **群聊协作 + 1v1 私聊 + 未读角标 + 全文搜索**：支持 `智能协作` / `仅 @点名` / `轮流接龙`；新增 AI 成员默认自动加入 `#全员大厅`；左侧项目图标、群聊频道、私聊成员及窗口标题均有实时未读角标；支持 SQLite FTS5 + 中文子串跨项目检索。
* **原生双向本地 CLI 协议 + API 模型混编**：支持 `codex app-server`、`claude stream-json`、`agy acp`、OpenAI 兼容接口（Ollama / DeepSeek / OpenAI）与本地 Mock 演示模型。
* **主机串口工作台**：基于 `tokio-serial` 原生扫描端口、DTR/RTS 复位、实时 RX/TX/SYS 终端监控、跨项目串口独占锁，以及危险操作内联审批拦截。

---

## 构建与运行

```bash
# 1. Linux 系统依赖（Ubuntu / Debian）
sudo apt update && sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf

# 2. 运行 Rust 核心测试
cargo test -p airoom-core

# 3. 构建前端并编译单二进制桌面端
npm --prefix ui install && npm --prefix ui run build
cargo build -p airoom --release

# 4. 放入 PATH 后在任意目录执行
mkdir -p ~/.local/bin && cp target/release/airoom ~/.local/bin/
cd /path/to/your/project && airoom
```

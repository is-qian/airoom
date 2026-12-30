<div align="center">

<img src="src-tauri/icons/icon.svg" width="72" height="72" alt="" />

# airoom

**把 Codex、Claude Code 和 Antigravity 拉进同一个项目群。**

一个写代码，一个独立测试，一个做审查。<br>
讨论和代码差异并排看，由你决定是否合并。

**[下载桌面版](https://github.com/is-qian/airoom/releases/latest)** · [试用演示](#试用内置演示) · [像素办公室与桌宠](#像素办公室与桌宠) · [扩展与硬件设计](#扩展与硬件设计) · [远程 SSH](docs/guide_zh.md#远程-ssh) · [English](README.md)

</div>

![四位 AI 成员讨论 Webhook 重试策略，右侧显示当前工作树里的 Rust 代码差异和行内批注](docs/screenshots/workspace-zh.png)

*截图使用演示项目和示例对话。Carol 发现测试漏了一种情况，你可以直接在对应代码行写下「先返回 503，再返回 200」，发给 Amelia 补测。*

## 试用内置演示

1. [下载 airoom](https://github.com/is-qian/airoom/releases/latest)。Linux x86_64 选择 `.deb` 或 AppImage。Mac 仅支持 Apple Silicon，选择文件名以 `macos-aarch64.dmg` 结尾的磁盘映像。
2. 左下角切换为中文，用左侧带 **＋** 的文件夹按钮打开一个新目录。在 **全员大厅** 选择 **BMAD → 功能开发**。默认团队使用 **Mock**，无需 API 密钥。
3. 填入任务目标和验收标准，每条标准单独一行。点击 **创建任务 → 开始执行**，确认方案后就能看到各阶段的交接报告。

| 任务目标 | 验收标准 |
| --- | --- |
| Webhook 只在收到 HTTP 429 或 5xx 时重试。 | 收到 404 只发一次。<br>连续收到 503 最多发三次。<br>第二次成功后立即停止。 |

演示只模拟交接，不修改文件或运行测试。准备好处理真实项目时，先[接入 CLI 或兼容 OpenAI 的 API](docs/guide_zh.md#接入模型)，并核对每位成员的执行权限。

## 像素办公室与桌宠

在右侧 **扩展** 中按需安装 **像素办公室** 和 **独立桌宠**。两个插件都能单独使用，无需调用模型。下图使用示例团队和模拟消息。

| 像素办公室 · 当前项目 | 独立桌宠 · 跨项目提醒 |
| --- | --- |
| <img src="docs/screenshots/pixel-office-zh.png" width="462" alt="界面设计和代码审查两场会议同时进行，Ivy 和 Alice 正在发言，红色信封标出未读私聊"> | <img src="docs/screenshots/desktop-pet-zh.png" width="462" alt="橘猫举起审批提示牌，下方可以喂鱼、抛球或将小猫放到桌面"> |

**从会议室进入私聊。** 在[像素办公室](docs/extensions_zh.md#像素办公室)里，员工按分组入座，群聊里有任务开始时会走进会议室。图中 May 旁边的红色信封表示有未读消息。选中 May，点击 **去私聊** 即可回复。

**切到别的项目也能看到进度。** 只要已加载的项目里还有员工在工作，小猫就会敲键盘。开启 **消息提醒** 后，遇到待审批的操作或新消息，它会举牌提醒你。

[独立桌宠](docs/extensions_zh.md#独立桌宠)需要 Linux x86_64 主机和 GTK 3。在本机桌面端点击 **放到桌面**，收起侧栏也能看到小猫。浏览器和 SSH 客户端仅显示桌宠面板。

## 扩展与硬件设计

打开右侧的 **扩展**，按需安装 **终端**、**串口工具** 和 **硬件设计**。你可以在当前工作树运行命令，接上开发板查看串口日志，也可以直接打开 KiCad 工程，和团队一起检查原理图、PCB 和外壳。

| 在扩展中心管理插件 | 在硬件面板展开控制板和外壳 |
| --- | --- |
| <img src="docs/screenshots/extensions-zh.png" width="462" alt="扩展中心显示硬件设计、串口工具和终端的版本及启用状态"> | <img src="docs/screenshots/exploded-zh.png" width="462" alt="硬件插件放大的 3D 爆炸图，显示上盖压柱、STM32G431 控制板和底壳螺丝柱"> |

**USB-C 插头能插到底吗？** 在 **硬件 → 结构 → 爆炸图** 中拖动旋转、滚轮缩放，切换半透明外壳查看接口和支柱位置。把需要复核的尺寸发到群里，讨论时可以随时对照右侧的模型。

![团队在群聊中核对 STM32G431 的安装孔、接口和元件高度，右侧硬件插件显示半透明外壳和 PCB](docs/screenshots/hardware-zh.png)

*截图使用示例对话和 STM32G431 工程。结构视图用简化外形表示器件，实际配合仍需核对插头尺寸和装配公差。*

插件支持在线安装、离线导入签名包和独立升级。工作区主机按 Linux x86_64 或 Apple Silicon 筛选安装包。Mac 需选择提供 `macos-aarch64` 包的插件版本。硬件运行时单独安装，其中 Backplane 原生编辑引擎要求 macOS 26 或更新版本。[安装与升级说明](docs/extensions_zh.md) · [插件源码与开发示例](https://github.com/is-qian/airoom-plugins)

[在 BMAD 中关联 KiCad 工程](docs/bmad-hardware_zh.md)，按技能推荐专业人员，设置独立复验项目并批准另存。

## 从一次讨论到一份可验收的改动

**先把问题聊清楚。** 私聊请 Alice 梳理需求，选中关键内容转成群聊任务。只想快速讨论时，可以让成员互相 `@` 接力、仅在被点名时回复，或按顺序轮流发言。

**让每一步都有负责人。** 在 BMAD 里指定谁设计、谁开发、谁独立测试、谁审查。你可以在开发前确认方案，限制自动返工次数，最后逐条记录验收依据。

| 查看分工和交接报告 | 直接在代码行上提意见 |
| --- | --- |
| <img src="docs/screenshots/handoffs-zh.png" width="462" alt="BMAD 各阶段负责人和审查报告，任务正在等待人工验收"> | <img src="docs/screenshots/review-zh.gif" width="462" alt="点选变更行、写下补测要求，再指定 Amelia 处理"> |
| [创建任务并验收](docs/guide_zh.md#第一个任务) | [在 Git 工作树里审查改动](docs/guide_zh.md#审查代码) |

**对着代码审查。** 每个群聊可以使用独立的 Git 工作树。点选变更行，写下意见，指定成员接手。需要审批时，直接在对话里查看工具调用并决定是否放行。

## 代码在哪里，团队就在哪里工作

| 使用场景 | 打开方式 |
| --- | --- |
| 项目在本机 | 打开目录，或在项目里运行 `airoom .`。每个项目有独立的团队和 SQLite 聊天记录。 |
| 开发环境在 Linux 服务器 | 用 [远程 SSH](docs/guide_zh.md#远程-ssh) 打开独立窗口。文件、Git、CLI、终端和聊天记录都在远端。 |
| 想用浏览器访问 | 在无桌面的服务器上[运行 `airoom-server`](docs/guide_zh.md#浏览器访问)，也可以在桌面端开启网页访问。 |

**聊天记录随项目保存**，数据库位于 `.airoom/chat.db`。你启用的模型和集成服务可能收到提示词、文件或消息。[了解数据存储与权限](docs/guide_zh.md#数据与权限)。

## 还能做什么

- **组建团队。** 混用 Codex CLI、Claude Code、Antigravity CLI（`agy`）、Ollama 和兼容 OpenAI 的 API。按成员分配角色、技能和模型，按模型能力设置推理强度。
- **记录决定。** 安装[笔记本](docs/guide_zh.md#扩展与右侧栏)后，右键点击消息，选择 **加入新笔记**。在笔记下方点击来源可跳回原对话。
- **找回之前的决定。** 用 `Ctrl+F` 或 `⌘F` 搜当前对话，也能跨项目检索。分栏对照两段聊天，各自保留草稿。支持粘贴截图和在私聊里查看执行记录。
- **联调硬件。** 在串口工具中查看带时间戳的收发记录。BMAD 开发、测试阶段可以分别授权串口。
- **在飞书跟进进度。** 订阅多个项目的更新，按转发消息中的编号发送 `/room 2:9 请汇报进度`，即可单次回复对应对话。用 `/bind` 查看当前绑定。[查看飞书配置](docs/guide_zh.md#飞书与-lark)。

[使用指南](docs/guide_zh.md) · [源码构建与测试](docs/guide_zh.md#源码构建) · [更新记录](CHANGELOG.md) · [反馈问题](https://github.com/is-qian/airoom/issues)

如果 airoom 帮你找到了漏测的场景，欢迎[在 GitHub 点一颗 Star](https://github.com/is-qian/airoom)，也欢迎[分享你的 AI 分工方式](https://github.com/is-qian/airoom/issues)。

基于 Rust、Tauri 2、React 和 SQLite FTS5 开发，采用 MIT 许可。

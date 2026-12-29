# 扩展中心

全新安装默认不安装串口、终端和硬件设计。进入右侧 **扩展**，客户端显示本机插件并检查在线目录。点击刷新可重新检查。选择 **安装** 后即可使用。已安装的插件出现更高版本时会显示两个版本号和 **升级**。保存正在编辑的内容，再确认升级、禁用或卸载。更新时保留启用或禁用状态。

| 插件 | 功能 | 禁用的影响 |
| --- | --- | --- |
| 串口工具 | 设备扫描、收发、控制线、监听和员工串口调试 | 释放设备，停止提供员工串口工具 |
| 终端 | 项目和工作树中的交互式 Shell | 关闭终端。员工原有命令权限独立生效 |
| 硬件设计 | KiCad 编辑、检查、机械装配、仿真和 MCP | 未保存的提案失效，基础员工和技能保留 |

安装按运行 airoom 的系统账户生效。浏览器和 SSH 窗口管理连接的服务端。本地 Apple Silicon 选择 `macos-aarch64`，通过 SSH 使用 Linux x86_64 时选择 `linux-x86_64`。插件 v1.2.2 只有 Linux 包，Mac 需使用提供原生包的版本。普通插件和三个专用插件均可运行原生代码，面板共享应用上下文。不要给不可信的代码签名。

## 从 GitHub 安装和更新

1. 在 **扩展 → 从 GitHub 安装** 粘贴公开仓库链接或 `owner/repo`，点击 **获取**。仓库的最新 Release 需要提供 airoom 的签名目录 `catalog.json` 和对应平台的插件包。宿主不会克隆仓库或执行源码构建。
2. 选择插件，核对仓库、插件 ID、版本和发布者公钥，再点击 **信任并安装**。首次信任前建议通过独立渠道向作者核对公钥。签名能校验来源和内容完整性，插件代码仍需自行判断是否可信。
3. 打开扩展中心或刷新时，客户端检查已安装插件的原仓库。发现更高版本时点击 **升级** 并确认。不同仓库或不同公钥不能覆盖原插件。网络失败保留原版。切换来源前先核对发布者、保存工作并卸载旧版。

## 安装自己的插件

用插件仓库的构建脚本生成 API 1 插件包，在 **扩展 → 从本地插件包安装或升级** 选择原名的 `.tar.gz`，核对 ID、版本和摘要，确认后才启动插件。通用插件支持自己编译的未签名包，也支持携带作者公钥的签名包。未签名包只授权当前清单和对应文件，更新需提高版本号并重新选包确认。签名校验失败会停止安装。串口、终端和硬件设计仍只允许官方包。

本地开发包不关联 GitHub。浏览器或 SSH 连接下，插件安装到所连接的服务端。首次从另一客户端使用社区或本地面板时，该客户端还需要确认面板来源。卸载会移除宿主的插件来源记录和当前客户端的面板授权。

## 官方发布源及离线安装

- 默认源为官方主仓库同属的 airoom-plugins 仓库的 GitHub Releases。可通过服务器环境变量 `AIROOM_PLUGIN_RELEASES` 指向 HTTPS 镜像的 releases 目录。使用公开可下载的资产，无需向应用提供 GitHub 凭据。
- 扩展中心请求 `latest/download/catalog.json`，仅保存验签通过的兼容目录。下载按 `download/<tag>/<asset>` 固定到明确版本。失败时仍可使用本地包和已安装插件。缓存目录不包含安装包。
- 在扩展中心顶部选择 **从本地插件包安装或升级**。保留原文件名 `airoom-<id>-<version>-<platform>.tar.gz`。也可以将已签名的解包目录放入 `~/.airoom/plugin-catalog/<id>/`。此操作不会自动安装。在线和本机源都有包时优先选择版本更高的包。
- 安装目录为 `~/.airoom/plugins/<id>/`。解包、文件检查和进程握手在临时目录进行，成功后原子替换，旧版会话随之结束。卸载只移除该插件安装目录。备用旧包可在卸载后手动安装。
- 旧版 1.0.6 离线包仅兼容已登记的文件和脚本摘要。新包由 Ed25519 信任公钥验证，版本独立于 airoom。签名不匹配时应检查发布来源，不要绕过校验。

## 开发与集成

主程序和插件是两个独立 Git 仓库。主仓库忽略 `plugins/`，Cargo 和 npm 构建不读取插件源码。开发时可把 airoom-plugins 克隆到 `plugins/`，也可在其他目录独立工作。插件仓库的 README、`docs/api.md` 和 `docs/release.md` 说明脚手架、面板接口、JSON-RPC、打包和发布。插件仓库提供 `extensions/hardware/scripts/install-hardware-linux.sh` 和 `extensions/hardware/scripts/install-hardware-macos.sh`。在实际运行插件的主机安装运行时。

Apple Silicon 使用原生终端，安装 Xcode 命令行工具和 uv。需要提取 PDF 文本时安装 Poppler。在插件仓库执行 `bash extensions/hardware/scripts/install-hardware-macos.sh`。Backplane KiCad bp.17.3 要求 macOS 26 或更高版本。较早系统可加 `--without-backplane` 安装其他依赖，并用标准 KiCad CLI 读取兼容工程。缺少 Backplane 时无法原生编辑、使用其器件库或运行配套仿真。

主仓库构建与验证

```sh
npm --prefix ui ci
npm --prefix ui run build
cargo test --locked -p airoom-core -p airoom-server
cargo build --locked --release -p airoom-server
AIROOM_SSH_SERVER="$PWD/target/release/airoom-server" cargo build --locked --release -p airoom
```

每个插件在 `extensions/<id>/` 下独立维护。可在插件仓库运行 `./plugin deps desktop-pet` 和 `./plugin pack desktop-pet`，单插件产物保存在 `target/extensions/desktop-pet/dist/`，与全量目录分开。

在兼容的插件源码中先构建本机包。以下联调用临时密钥和隔离宿主测试安装、升级、串口、终端及 BMAD，无需更改两个仓库的信任配置。测试需要完整硬件运行时、Python 3.11 及以上和 OpenSSL 3。

```sh
(cd plugins && npm ci && ./plugin pack --all)
bash scripts/test-macos-extensions.sh plugins
```

提供 `AIROOM_BMAD_FIXTURE` 和 `AIROOM_BMAD_RAIL_FIXTURES` 后可追加工程历史与共享电源参数样板测试。也可以手动运行 [Apple Silicon 工作流](../.github/workflows/apple-silicon.yml)，填写 `plugins_ref` 指向兼容的插件提交。留空时只测试主程序。

宿主的[目录校验与下载](../crates/airoom-core/src/plugins/catalog.rs)、[安装与进程管理](../crates/airoom-core/src/plugins/mod.rs)、[面板验签及扩展中心](../ui/src/extensions.tsx)共享[信任配置](../ui/src/pluginTrust.json)。API 1 的新增通用插件导出 Panel，面板只能通过标准 query 通道调用本插件。员工工具、终端和串口事件由宿主的专用适配器处理。

## Roomies

两个插件可以分别安装、停用和卸载。先更新宿主，再从 GitHub 或本地选择对应包。

- **像素办公室**显示当前房间的成员，每页六人。点击工位摸头，选中成员后点击「去私聊」切换到该员工的私聊。待审批优先于工作中。无成员时不生成模拟员工。
- **独立桌宠**提供奶油软陶、手绘贴纸和极简线稿三种画风。可切换毛色，调整大小（90 至 280 像素）、目光跟随、审批标记和减少动态。设置保存在本机，昼夜背景仅用于面板。浏览器及 SSH 使用面板模式。Linux 本机桌面版点击「放到桌面」后才会打开悬浮窗。左键轻点摸头，按住拖动。右键菜单可以摸摸、喂鱼、抛球、打盹或收回。切换面板后仍跟随当前房间，禁用插件或退出宿主时关闭。透明、拖动和置顶效果受窗口管理器及合成器影响。

宿主给办公室传入当前成员的标识、显示名、角色和活动状态，以及仅能选择当前成员的私聊回调。桌宠只需房间汇总状态。两者均无需模型调用。旧版宿主缺少这些字段，办公室会提示更新，桌宠仅提供面板互动。桌宠插件进程需要 GTK 3 运行库，即使只使用面板也需要安装该库。

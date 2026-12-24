# 扩展中心

全新安装默认不安装串口、终端和硬件设计。进入右侧 **扩展**，客户端显示本机插件并检查在线目录。点击刷新可重新检查。选择 **安装** 后即可使用。已安装的插件出现更高版本时会显示两个版本号和 **升级**。保存正在编辑的内容，再确认升级、禁用或卸载。更新时保留启用或禁用状态。

| 插件 | 功能 | 禁用的影响 |
| --- | --- | --- |
| 串口工具 | 设备扫描、收发、控制线、监听和员工串口调试 | 释放设备，停止提供员工串口工具 |
| 终端 | 项目和工作树中的交互式 Shell | 关闭终端。员工原有命令权限独立生效 |
| 硬件设计 | KiCad 编辑、检查、机械装配、仿真和 MCP | 未保存的提案失效，基础员工和技能保留 |

安装按运行 airoom 的系统账户生效。浏览器和 SSH 窗口管理连接的服务端。当前正式插件面向 Linux x86_64，硬件使用单独安装的 KiCad 和 CAD 运行时。普通插件和三个专用插件均可运行原生代码，面板共享应用上下文。不要给不可信的代码签名。

## 发布源及离线安装

- 默认源为官方主仓库同属的 airoom-plugins 仓库的 GitHub Releases。可通过服务器环境变量 `AIROOM_PLUGIN_RELEASES` 指向 HTTPS 镜像的 releases 目录。使用公开可下载的资产，无需向应用提供 GitHub 凭据。
- 扩展中心请求 `latest/download/catalog.json`，仅保存验签通过的兼容目录。下载按 `download/<tag>/<asset>` 固定到明确版本。失败时仍可使用本地包和已安装插件。缓存目录不包含安装包。
- 在扩展中心顶部选择 **从插件包安装或升级**。保留原文件名 `airoom-<id>-<version>-linux-x86_64.tar.gz`。也可以将已签名的解包目录放入 `~/.airoom/plugin-catalog/<id>/`。此操作不会自动安装。在线和本机源都有包时优先选择版本更高的包。
- 安装目录为 `~/.airoom/plugins/<id>/`。解包、文件检查和进程握手在临时目录进行，成功后原子替换，旧版会话随之结束。卸载只移除该插件安装目录。备用旧包可在卸载后手动安装。
- 旧版 1.0.6 离线包仅兼容已登记的文件和脚本摘要。新包由 Ed25519 信任公钥验证，版本独立于 airoom。签名不匹配时应检查发布来源，不要绕过校验。

## 开发与集成

主程序和插件是两个独立 Git 仓库。主仓库忽略 `plugins/`，Cargo 和 npm 构建不读取插件源码。开发时可把 airoom-plugins 克隆到 `plugins/`，也可在其他目录独立工作。插件仓库的 README、`docs/api.md` 和 `docs/release.md` 说明脚手架、面板接口、JSON-RPC、打包和发布。插件仓库的 `scripts/install-hardware-linux.sh` 可安装硬件所需的外部运行时。

主仓库构建与验证

```sh
npm --prefix ui ci
npm --prefix ui run build
cargo test --locked -p airoom-core -p airoom-server
cargo build --locked --release -p airoom-server
AIROOM_SSH_SERVER="$PWD/target/release/airoom-server" cargo build --locked --release -p airoom
```

跨仓库测试需要三种独立签名产物，使用插件仓库生成的 plugin-catalog 目录。

```sh
AIROOM_TEST_PLUGIN_DIR="$PWD/plugins/target/plugin-catalog" cargo test --locked -p airoom-core -p airoom-server -- --include-ignored
```

宿主的[目录校验与下载](../crates/airoom-core/src/plugins/catalog.rs)、[安装与进程管理](../crates/airoom-core/src/plugins/mod.rs)、[面板验签及扩展中心](../ui/src/extensions.tsx)共享[信任配置](../ui/src/pluginTrust.json)。API 1 的新增通用插件导出 Panel，面板只能通过标准 query 通道调用本插件。员工工具、终端和串口事件由宿主的专用适配器处理。

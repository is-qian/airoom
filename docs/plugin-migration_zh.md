# 插件面板 API 2 迁移与验收

## 顺序与验收

插件包必须在 `plugin.json` 中声明 `api: 1` 和 `panelApi: 2`，分别用于进程协议和面板接口。所有面板导出 `Panel`。资源清单 `packageAssets` 必填，无额外资源时使用空数组。硬件工具和项目审查规则由清单显式声明。

下表的版本号对应 [airoom v1.1.5](https://github.com/is-qian/airoom/releases/tag/v1.1.5) 和[官方插件合集 v1.2.5](https://github.com/is-qian/airoom-plugins/releases/tag/v1.2.5)。先保存工作，更新客户端和工作区服务端，再安装插件。已有旧面板不会运行，在扩展中心卸载后安装新版。卸载保留项目记录与员工设置。

| 顺序 | 交付与责任边界 | 验收操作 |
| --- | --- | --- |
| 1 | 加载器核验来源、版本、面板摘要和入口 | 检查名称、图标和排序。禁用当前面板后返回项目页 |
| 2 | 笔记本 1.1.1 使用消息操作、弹窗和项目记录 | 摘录多条消息，搜索并在侧栏删除。并发修改时拒绝旧版本删除，卸载再安装仍可读取 |
| 3 | 像素办公室 1.0.4 管理会议排位。独立桌宠 1.1.6 计算提醒和情绪 | 跨项目切换并处理审批。收起面板后保持后台同步，禁用后停止。浏览器与 SSH 不启动本地悬浮窗 |
| 4 | 终端 1.1.6 和串口 1.1.3 通过会话控制宿主服务，插件维护显示缓存 | 未打开终端时不启动 Shell。串口恢复期间交错注入日志，切换项目并延迟返回旧请求，检查日志去重和状态隔离 |
| 5 | 硬件设计 1.2.5 提供交付按钮、提示词建议、检查项、工具描述和包资源 | 点击交付跳转到同项目同房间，核对提示词后手动应用。切换工作树、修改版本、缺审批或缺证据时必须拒绝发布 |
| 6 | 仅接受面板 API 2 | 缺少版本、版本为 1 或未知版本时拒绝安装和加载。已安装的不兼容插件仍可卸载 |

## 接口边界

- `ui/src/workspaceExtension.ts` 与独立插件仓库的 `sdk/react/workspace.ts` 定义相同。静态元数据来自插件清单，启用后的交互由 `workspaceExtension(lang)` 提供。
- `panelSessions.ts` 隔离订阅和请求结果。终端和串口事件按插件与项目分发。普通插件通知按插件和安装代次分发，适用于全局状态。会话释放后移除订阅并拒绝过期结果。已发出的后端操作可能已经执行，恢复前先读取状态。
- `panelServices.ts` 将允许的操作映射到现有桌面和 Web 接口。服务端保留设备权限、进程回收、项目工作树、工具审批和证据检查。添加需要新系统权限的服务仍须单独实现并审查后端授权。
- `plugins/contributions.rs` 读取工作流声明。当前只有已授权的硬件服务支持项目审查，KiCad 文件类型、预演、发布与证据规则仍有专用实现。仅声明同名工具或检查项无法获得权限。
- 面板与宿主共享 JavaScript 环境。插件进程使用当前系统账户。只加载可信代码。

## 复测

从宿主仓库根目录执行下列命令，假设两个仓库均已安装依赖，独立插件仓库位于 `plugins`。

```sh
(cd plugins && ./plugin test --all && python3 tooling/test-catalog.py)
(cd ui && npm run build && node --loader ../plugins/tooling/typescript.mjs --test tests/*.test.mjs)
cargo test --locked -p airoom-core
cargo check --locked --workspace
(cd ui && node tests/preparePanels.mjs ../plugins && npm run dev)
```

在本机开发服务器打开 `tests/extensionPanels.html` 和 `tests/serialPanel.html`，等待页面输出 PASS。前者使用实际插件面板和模拟设备服务，后者覆盖串口组件交互与窄栏布局。

发布前用正式签名包验证安装与升级、真实串口、SSH 和 KiCad 工作流。出现回归时先禁用对应插件并保留项目数据。如需回退，保存未完成工作、卸载当前插件，再安装相同来源且支持面板 API 2 的可信包。

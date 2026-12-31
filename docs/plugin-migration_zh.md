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

## 通用插件接口

先更新客户端和工作区服务，再部署声明新方法的插件。进程 API 1 和面板 API 2 保持不变。兼容面板 API 2 的旧包缺少 `host` 时，服务端按原有能力加载。旧服务未返回 `panelProtocol` 时，客户端通过 `legacyPanel.ts` 使用原接口。旧服务无法识别新增的自定义方法，旧客户端也无法接收新版的项目事件。

1. 在独立插件仓库的 `plugin.toml` 中填写 `[host]`，按需声明方法、事件、清理方法和独占资源。打包时声明进入签名清单。宿主按来源核验允许的能力，拒绝未知字段和未授权的声明。
2. 面板通过 `session.request(method, ...args)` 调用插件。支持 `panelProtocol: 1` 的桌面端使用 `panel_request`，Web 使用 `POST /api/plugins/<id>/request`。两者传递 `generation`、`workspaceId`、`roomId`、`method` 和 `args`，由同一个 Rust 入口检查安装代次、调用来源、参数个数和工作区。业务参数的类型和值由插件校验。
3. 使用 `workspace_event` 发送项目事件。面板按插件、安装代次和项目订阅。全局通知使用 `panel_event`。已发出的操作可能在断线前执行，重连后先查询状态。
4. 禁用、升级、卸载后重新获取插件列表并建立新会话。移除工作区时，已绑定的插件进程可通过 `host.release` 释放资源。进程退出后需要重新获取独占资源。

### 面板入口和后台常驻

支持项目扩展的插件可以在 `frontend/src/index.tsx` 的 `workspaceExtension(lang)` 返回值中分别设置入口和生命周期。例如，一个需要在后台接收事件的面板可以这样声明。

```ts
export function workspaceExtension(lang: string) {
  return {
    title: lang.startsWith('zh') ? '提醒' : 'Alerts',
    description: lang.startsWith('zh') ? '管理提醒' : 'Manage alerts',
    sidebar: false,
    resident: true,
  };
}
```

| 选项 | 省略时 | 显式设置 |
| --- | --- | --- |
| `sidebar` | 显示独立标签 | `false` 将控件放到扩展中心对应卡片，原标签跳转会定位到该卡片 |
| `resident` | 隐藏时卸载面板 | `true` 保留面板实例，隐藏时传入 `active=false` |

两个选项都只接受布尔值。只需要卡片入口时可省略 `resident`。常驻面板应在隐藏时停止动画和高频刷新，在卸载时释放订阅。旧客户端忽略 `sidebar`，保留原标签。

## 接口边界

- `ui/src/workspaceExtension.ts` 与独立插件仓库的 `sdk/react/workspace.ts` 提供相同的面板契约。静态元数据来自插件清单，启用后的交互由 `workspaceExtension(lang)` 提供。
- 普通插件可以使用全局查询或声明工作区方法。宿主仅向通过官方签名校验的插件开放工作树、文件选择、员工工具和工程审查等受保护能力。新系统权限需要单独实现并审查授权。
- `plugins/contributions.rs` 按 `project-review` 声明加载工程审查。宿主核验工程范围、版本和证据。KiCad 预演与发布、串口默认设置与员工授权保留专用规则。
- `host.exclusive` 约束同一插件进程内不同项目的访问。跨进程独占仍需设备或插件支持。面板共享宿主 JavaScript 环境，进程使用当前系统账户。只加载可信代码。

## 复测

从宿主仓库根目录执行下列命令，假设两个仓库均已安装依赖，独立插件仓库位于 `plugins`。

```sh
(cd plugins && ./plugin test --all && python3 tooling/test-catalog.py)
(cd ui && npm run build && node --loader ../plugins/tooling/typescript.mjs --test tests/*.test.mjs)
cargo test --locked -p airoom-core
cargo check --locked --workspace
(cd ui && node tests/preparePanels.mjs ../plugins && npm run dev)
```

在本机开发服务器打开 `tests/extensionPanels.html`、`tests/serialPanel.html` 和 `tests/bmadTeam.html`，等待页面输出 PASS。三者分别使用真实面板与模拟服务、检查串口窄栏交互、检查 BMAD 分工。

在安装 Python 3 的 Linux 环境执行 `cargo test --locked -p airoom-core --test plugins`。测试在临时目录生成独立插件，检查 Web 调用、本机访问限制、项目间互斥、异常退出恢复和旧会话失效。删除项目后，即使插件未声明清理方法，事件也应停止转发。

如需在隔离环境验证签名包，先在插件仓库运行 `./plugin pack --all`，再在宿主仓库运行 `bash scripts/test-macos-extensions.sh plugins`。脚本在临时目录中使用测试密钥，仅替换临时宿主的信任配置。需要工程样例的测试按脚本中的环境变量配置。

发布前用正式签名包验证安装与升级、真实串口、SSH 和 KiCad 工作流。出现回归时先禁用对应插件并保留项目数据。如需回退，保存未完成工作、卸载当前插件，再安装相同来源且支持面板 API 2 的可信包。

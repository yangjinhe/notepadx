# 架构说明

```text
notepadx/
├── crates/
│   ├── npx-core/        纯 Rust 领域核心（无 UI/网络依赖）
│   ├── npx-plugin-api/  插件 manifest、权限、HostBridge 协议、RuntimeConfig
│   ├── npx-plugin-js/   rquickjs 运行时 + QuickJsPluginManager + SafeHttpClient
│   ├── npx-ui/          GPUI + gpui-component 工作区、编辑/查找/Diff/Markdown/插件桥
│   └── npx-app/         CLI 解析、便携数据目录探测、GPUI 应用入口
├── plugins-builtin/     内置官方插件（与外部插件走同一套 ctx API）
├── sdk/notepadx.d.ts    插件 TypeScript 类型声明
└── .github/workflows/   CI 与三端发布工作流
```

## 模块划分（npx-ui / npx-core）

- `npx-core/src/language.rs`：`SyntaxId`、语言选项表与扩展名/内容识别、`MarkdownViewMode`。
- `npx-core/src/document.rs`：文档模型、多标签仓库与保存/编码切换；重新导出语言类型，保持原有导入路径兼容。
- `npx-core/src/workbench.rs`、`html_format.rs`：文本工具、结构化格式化、进制转换、哈希与容错 HTML 格式化。
- `npx-core/src/search.rs`：目录内流式搜索（glob 过滤、隐藏文件、二进制/超大跳过、取消与结果定位）。
- `npx-ui/src/workspace.rs`：`Workspace` 状态定义、初始化、标签/文件/编辑事件与顶层 `Render` 编排。
- `npx-ui/src/workspace/features.rs`：目录搜索调度、文件夹工作区、外部文件监控、设置授权、书签/折叠与选区文本工具逻辑。
- `npx-ui/src/workspace/render.rs`：标题栏、菜单工具栏、侧栏（文件夹树/搜索/书签/大纲）、查找栏、编辑器区、Markdown 预览、Diff 与状态栏渲染。
- `npx-ui/src/workspace/overlays.rs`：对比选择、插件设置、全局设置、插件授权、外部修改提示、Prompt/Pick、Inline Diff、命令面板与关闭确认等浮层。
- `npx-ui/src/workspace/settings.rs`：全局设置弹窗渲染。
- `npx-ui/src/workspace/about.rs`：关于弹窗（应用图标、仓库入口、更新状态）。
- `npx-ui/src/workspace/commands.rs`：命令执行、插件桥接请求处理、插件设置与 Inline Diff 写回。
- `npx-ui/src/workspace/helpers.rs`：编辑器右键菜单、命令展示文本、最近文件/文件夹会话/插件授权读写辅助。
- `npx-ui/src/folder.rs`：只读文件夹工作区状态与持久化结构。
- `npx-ui/src/search_panel.rs`：在文件中搜索面板输入与结果状态。
- `npx-ui/src/diff_view.rs`：并排 Diff 渲染、差异跳转与当前差异行高亮。
- `npx-ui/src/updater.rs`：GitHub Release 更新检查、版本比较与 `updater.json` 持久化。
- `npx-ui/src/editor_view.rs`、`bridge.rs`：编辑器状态绑定/选区同词高亮/书签装饰与插件主线程桥接（含 `FailingHostBridge` 兜底实现）。

## 依赖方向

```text
npx-app -> npx-ui -> npx-plugin-js -> npx-plugin-api -> npx-core
              \--------------------------/
```

`npx-core` 不依赖 GPUI / Tokio / QuickJS，因此编码、会话、Diff、文本工作台可在毫秒级单测中覆盖。

## 插件调用时序

```text
用户触发命令
  -> GPUI Workspace 记录活动文档 id + revision
  -> Tokio 线程 QuickJsPluginManager.execute_command()
  -> QuickJS onCommand(ctx)
       ctx.editor.getText()  ---------> BridgeRequest::GetText (无锁队列)
       ctx.ui.prompt(...)    ---------> BridgeRequest::Prompt -> GPUI 渲染弹窗 -> oneshot 回复
       ctx.http.fetch(...)   ---------> manifest 白名单校验 -> UiHostBridge SafeHttpClient
       ctx.editor.proposeDiff -> BridgeRequest::ProposeDiff -> GPUI Inline Diff 弹层
                                         Accept 时 apply_if_revision 校验后写回
  -> 命令完成/错误通过 BridgeRequest::PluginFinished 回主线程显示状态
```

## 关键不变量

1. `Document.content` 始终为 LF 规范化文本；保存时按 `LineEnding` 与 `Encoding` 输出。
2. 每次内容/编码/EOL 变化递增 `revision`；异步写回必须携带调用开始时的 revision。
3. 会话保存先写草稿再原子替换 `manifest.json`，加载时忽略 `.tmp` 残留。
4. 插件 HTTP 只能访问 `permissions.http` 白名单中的 scheme/host/port/path，且客户端禁用重定向。
5. QuickJS 单插件默认 32MB 内存上限、5s 同步执行超时；等待宿主交互期间暂停超时计时。

## 平台依赖

- Linux：GPUI 需要 xkbcommon、Wayland/X11、fontconfig、freetype、ALSA、Vulkan 开发包。
- macOS：使用系统框架；发布工作流生成 `.app` 与 `.dmg`。
- Windows：MSVC 工具链；发布工作流生成便携 `.zip`。

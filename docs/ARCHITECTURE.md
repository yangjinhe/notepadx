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

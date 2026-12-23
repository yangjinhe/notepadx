# 实施计划可行性评估

## 结论

**可以实现，且技术路线成立。** 计划的分层架构（纯 Rust 核心 + 声明式插件协议 + QuickJS 运行时 + GPUI 界面）已经落地为可编译、可测试、可运行的 Cargo Workspace。但原计划是一个 9–12 周规模的完整桌面产品工程，当前仓库交付的是 **M0–M3 主干可运行基线 + 自动化测试 + 三端 CI/发布工作流**，仍有一批真机与打包事项需要在后续里程碑完成。

## 逐项评估

| 计划点 | 可行性判断 | 现状与注意点 |
| :--- | :--- | :--- |
| Rust + GPUI + `gpui-component` | ✅ 可行 | 采用 `gpui-kit 1.0` 统一入口（内含 `gpui 0.3` + `gpui-component 1.0`）。API 迭代很快，已固定版本并封装在 `npx-ui`；Linux 已通过 `xvfb` + lavapipe 软件 Vulkan 启动冒烟。 |
| `rquickjs` 异步插件运行时 | ✅ 可行 | 启用 `futures + parallel`，每插件独立 `AsyncRuntime/AsyncContext`（首次执行命令时按需创建）；已验证异步宿主调用、受控 HTTP、死循环中断（150ms）、4MB 内存上限拦截与热重载。 |
| 编码/换行/会话恢复 | ✅ 可行 | `chardetng + encoding_rs`；UTF-16 编码由我们自己实现（`encoding_rs` 不提供 UTF-16 输出）；会话采用 500ms 防抖后台线程 + `.tmp` 原子替换，已覆盖 GBK/UTF-16/残缺 `.tmp`/外部修改检测测试。 |
| 乐观锁防 AI 覆盖用户输入 | ✅ 可行 | 文档 `revision` 每次内容变化递增；插件上下文记录调用开始时的 revision，宿主写回前校验；测试模拟“弹窗等待期间用户编辑”并返回明确冲突。 |
| 声明式权限与 HTTP 白名单 | ✅ 可行 | `manifest.json` 的 `permissions.http` 支持 `https://*.example.com/path/*` 与端口；运行时禁用重定向，避免跳转绕过白名单；未授权请求在发起前拒绝。 |
| Inline Diff Accept/Reject | ✅ 可行 | 插件只提交建议文本，GPUI 侧展示行/字符级 Diff 弹层，用户接受才写回并再次校验 revision。 |
| 三端中文 IME | ⚠️ 必须真机验证 | GPUI 的 IME 实现依赖平台输入法事件，Linux（Wayland+Fcitx5 / X11+IBus）、macOS 简体拼音、Windows 微软拼音需要按计划手工冒烟验收，CI 无法覆盖。 |
| 列块编辑（Alt+拖选） | ⚠️ 需要局部定制 | `gpui-component` 编辑器目前不提供列块多光标；`npx-ui` 预留 `EditorSlot` 封装，M2 可在该层做最小扩展。 |
| 20–50MB 文件与 `<100ms` 冷启动 | ⚠️ 待基准验证 | 核心文本操作纯 Rust；编辑器基于 `gpui-component`，其文档说明适合约 5 万行级编辑。需要按计划在目标机器测冷启动与内存基线，并决定是否做分块加载。 |
| JS 插件 YAML/TOML 互转 | ✅ 已收归核心 | 核心 Rust `workbench` 的 YAML/TOML 解析/互转与 JSON 压缩、排序、校验已暴露为内置工具命令；原重复的纯 JS `json-yaml-tools` 内置插件已移除，避免两套实现并存。 |
| 单实例、原生菜单/托盘、系统文件关联 | ⏳ 未完成 | 计划 M4 项；`npx-app` 已包含 CLI、便携目录探测和窗口入口，单实例 IPC 与原生菜单待实现。 |
| 安装包 | 🟡 部分完成 | 已配置 GitHub Actions 产出 Linux tar.gz、macOS `.dmg`/`.zip`、Windows `.zip`；AppImage、MSI、macOS 公证/Windows 签名需要额外证书与工具链。 |
| 插件设置页与首次授权弹窗 | ⏳ 未完成 | 权限模型与 `settings.get` 协议已实现；图形化设置/授权确认 UI 待补。当前 AI 插件默认使用内置白名单与 manifest 默认设置。 |

## 与原计划的工程调整

1. **用 `gpui-kit` 作为聚合依赖**：`gpui-component 1.0` 的官方 README 推荐应用直接依赖 `gpui-kit`，它固定匹配版本的 `gpui` / `gpui-component` / 图标资源，减少版本漂移。界面代码仍全部通过 `gpui_component` 组件实现。
2. **Host 桥接采用 `HostBridge` trait + 主线程通道**：计划里的 Channel 双向 RPC 在实现中拆成可测试的 `HostBridge` 抽象（核心/插件测试用 MockHost）与 `npx-ui::bridge::UiHostBridge`（Tokio → GPUI `oneshot` 请求），避免了 UI 实体跨线程访问。
3. **超时只统计 JS 同步执行**：等待用户输入/HTTP 期间暂停 interrupt deadline，避免用户思考超过 5 秒被误判为死循环。
4. **打包先保证可靠**：发布工作流当前只做可重复的压缩包/macOS dmg，不引入易失败的 FUSE/AppImage 与签名步骤；后续可在 M4 按平台补齐。

## 验证结果（本地）

- `cargo fmt --all -- --check` ✅
- `cargo clippy --workspace --all-targets -- -D warnings` ✅
- `cargo test --workspace`：核心 22 + 插件 API 4 + 插件集成 13 + UI 1 + CLI 3 全部通过 ✅
- Linux 无头环境 `xvfb-run` + lavapipe 软件 Vulkan 启动 `notepadx --portable` 保持运行 15s 无 panic（timeout 正常终止）✅

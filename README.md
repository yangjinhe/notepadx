# NotepadX

<p align="center"><img src="assets/icons/app-icon.png" width="128" alt="NotepadX icon"></p>

面向 AI 时代的现代跨平台轻量级文本工作台（Notepad++ 灵魂 + GPUI 现代界面 + QuickJS 插件体系）。

- 技术栈：**Rust + GPUI (`gpui-component`) + `rquickjs`**
- 目标平台：Windows 10/11、macOS（Apple Silicon / Intel）、Linux（Wayland / X11）
- 许可证：MITNC-1.0（MIT + NO CLAUDE，详见 [LICENSE](LICENSE)）

> 对原实施计划的可行性评估与当前实现范围，见 [`docs/FEASIBILITY.md`](docs/FEASIBILITY.md)；后续计划见 [`docs/ROADMAP.md`](docs/ROADMAP.md)；阶段 0 基线见 [`docs/BASELINE.md`](docs/BASELINE.md)；架构说明见 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)；插件开发见 [`docs/PLUGIN_DEV.md`](docs/PLUGIN_DEV.md)。

## 已实现能力（当前代码）

| 模块 | 状态 |
| :--- | :--- |
| Cargo Workspace 分层（core / plugin-api / plugin-js / ui / app） | ✅ |
| 文档模型：多标签、脏状态、`revision` 乐观锁 | ✅ |
| 文件打开：原生文件选择器（可多选）、拖拽文件到窗口打开、macOS 右键“打开方式”、`文件 → 最近打开` 子菜单、`--diff`/命令行参数 | ✅ |
| 标签页：拖动排序、双击标签栏空白处新建、单独关闭，关闭未保存标签页前弹出保存/不保存/取消确认 | ✅ |
| 文件类型默认自动检测（扩展名 + shebang/内容），支持 39 种语言语法高亮；语言菜单按首字母字母序分组到二级菜单 | ✅ |
| 编码探测与转换：UTF-8(BOM)、UTF-16 LE/BE、GBK/GB18030、Shift-JIS、Big5、Windows-1252 等 | ✅ |
| 换行符探测、LF/CRLF/CR 切换、保存时按编码/EOL 写回 | ✅ |
| Session 草稿自动持久化：500ms 防抖 + 原子 `rename` + 崩溃残余 `.tmp` 容错 + 外部修改检测 | ✅ |
| 行列级 + 字符级 Diff，支持两个未命名标签页/任意文本文档 | ✅ |
| 文本工作台：排序/去重/空行/行尾空白、正则查找替换、JSON/XML/HTML/YAML/TOML 格式化（含 JSON 压缩/排序/校验）、Base64/URL/Hex/JWT、UUID v4、MD5/SHA-1/SHA-256、进制转换、JSON/YAML/TOML 互转 | ✅ |
| 插件协议：`manifest.json`、声明式权限、HTTP 域名白名单（禁用重定向）、`HostBridge` | ✅ |
| QuickJS 运行时：每插件独立运行时/上下文、32MB 内存上限、死循环超时中断、沙箱测试 | ✅ |
| 插件热重载、内置 1 款插件（`ai-transform`） | ✅ |
| GPUI 工作区：标签栏、代码编辑器（自定义右键菜单、选中同内容高亮、书签与折叠）、按需展示的侧栏（文档、只读文件夹工作区、在文件中搜索、书签、Markdown 大纲）、Markdown 源码/预览/可拖动分栏三模式、查找替换条、命令面板、并排 Diff（差异跳转）、Inline Diff Accept/Reject、全局设置、插件首次授权、外部文件修改监控、关于弹窗与版本更新检查、状态栏 | ✅ |
| 便携模式（`--portable` 或可执行文件旁存在 `portable/`）与 CLI（`--diff a b`、`--goto L[,C]`、`--find TEXT`、`--encoding NAME`、`--eol STYLE`、多文件） | ✅ |
| GitHub Actions：三端 CI（fmt/clippy/test/check）与 tag 发布（Linux tar.gz、macOS dmg/zip、Windows zip） | ✅ |
| 批量替换、三端真机 IME 验证、列块编辑/多光标、单实例、原生菜单/托盘、安装包签名、AppImage/MSI | ⏳ 见 [`docs/ROADMAP.md`](docs/ROADMAP.md) |

## 快速开始

环境要求：Rust 1.87+（仓库通过 `rust-toolchain.toml` 固定为 1.100.1）；Linux 需安装 GPUI 构建依赖（见下）。

```bash
# 运行核心与插件测试（无需 GUI）
cargo test -p npx-core -p npx-plugin-api -p npx-plugin-js

# 全量检查
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 启动桌面应用
cargo run -p npx-app -- --portable
cargo run -p npx-app -- --diff a.txt b.txt
```

Linux 构建依赖（Debian/Ubuntu）：

```bash
sudo apt-get install -y \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxcb-xkb-dev libxcb-xinput-dev libfontconfig1-dev libfreetype6-dev \
  libasound2-dev libvulkan-dev libssl-dev
```

## 常用快捷键

| 快捷键 | 功能 |
| :--- | :--- |
| `Ctrl/Cmd + N` | 新建标签页 |
| `Ctrl/Cmd + O` / `S` / `Shift+S` | 打开 / 保存 / 另存为 |
| `Ctrl/Cmd + W` | 关闭当前标签页 |
| `Cmd/Ctrl + Q` | 退出应用 |
| `Ctrl/Cmd + F` | 查找/替换条 |
| `Ctrl/Cmd + Shift + F` | 在文件中搜索 |
| `Ctrl/Cmd + Shift + P` | 命令面板（内置命令 + 插件命令） |
| `Ctrl/Cmd + Shift + B` | 显示/隐藏侧边栏（标签、Markdown 大纲、插件） |
| `Ctrl + Shift + D` | 对比两个标签页 |
| `Ctrl + Shift + M` | Markdown 循环切换源码/分栏/预览模式 |
| `Ctrl + Tab` / `Ctrl + Shift + Tab` | 切换标签页 |
| `F3` | 查找下一个 |

## 数据目录与便携模式

- 便携模式：传入 `--portable`，或可执行文件同目录下存在 `portable/` 文件夹时，数据写入 `<可执行文件目录>/portable/`。
- 标准模式：
  - Linux：`$XDG_CONFIG_HOME/notepadx` 或 `~/.config/notepadx`
  - macOS：`~/Library/Application Support/NotepadX`
  - Windows：`%APPDATA%/notepadx`
- 目录结构：
  - `session/manifest.json` + `session/drafts/<doc-id>.txt`：自动恢复的草稿与标签状态
  - `updater.json`：自动检查更新开关（默认开启）
  - `recent_files.json`：最近打开文件列表
  - `settings.json`：插件级设置（AI 插件 `baseUrl` / `apiKey` / `model` 等）
  - `authorized_plugins.json`：已通过首次权限确认的插件 ID
  - `folder_state.json`：最近打开的文件夹工作区与展开目录
  - `app_settings.json`：应用级偏好（自动换行等）
  - `plugins/<plugin-id>/manifest.json` + 入口 JS：外部插件目录，启动或“重载插件”时加载

## 文件打开与文件类型

- 点击工具栏“打开”或菜单 `文件 → 打开...`，使用系统原生文件选择对话框（支持一次选择多个文件）。
- 直接把文件从 Finder / 资源管理器 / 文件管理器拖到 NotepadX 窗口中即可打开；拖入多个文件会依次打开为新标签页。
- 文件类型默认自动检测：优先按扩展名识别；未知扩展名/纯文本会继续按 shebang 与内容特征（JSON、HTML、XML 等）推断，并在输入时持续更新。
- 通过菜单 `语言`、编辑器右键菜单的 `文件类型` 子菜单或命令面板可手动指定当前标签页的文件类型，支持 39 种语言/格式（C、C++、C#、Go、Java、Kotlin、Lua、PHP、Ruby、Swift、Scala、Zig、Astro、Svelte、Elixir、CMake、Makefile、Diff、GraphQL、Protocol Buffers、Markdown、JSON、YAML、TOML、XML、CSV、HTML、CSS、SQL、INI 等）；菜单按显示名字母序排序，同首字母有多个语言时收进二级菜单，仅有单个语言的首字母直接作为一级项显示；选择“自动检测”可恢复自动模式。
- Markdown 文档支持源码、预览、分栏三种视图模式：可通过工具栏模式按钮、`视图` 菜单或命令面板切换；分栏模式拖动中间分隔条可调整左右宽度。每个标签页独立保存视图模式与分栏比例，切换或并排对比其他标签页互不影响，状态随会话持久化。
- 关闭有未保存修改的标签页时会弹出确认框，可保存、不保存或取消。
- `文件 → 最近打开` 子菜单保留最近 12 个打开/另存的文件（最新在前、自动去重），支持一键重新打开与清除记录，持久化到 `<data_dir>/recent_files.json`。
- `文件 → 另存为...` 使用系统原生保存对话框，默认定位到当前文件目录或用户主目录。
- `工具 → 对比两个标签页` 会弹出选择框，可任选左右两个标签页进行对比，Diff 视图内也可点击“重新选择”。
- `插件` 菜单按插件分组（每个插件一个子菜单），插件命令与 `设置...` 放在同一组；设置保存到 `<data_dir>/settings.json` 并立即生效。
- `帮助 → 关于 NotepadX` 显示应用图标、当前版本、GitHub 仓库地址，并提供版本更新检查：默认勾选“自动检查更新”，启动时后台请求 GitHub Releases 最新版本；也可随时点击“检查更新”，发现新版本后可跳转发布页面或下载对应平台产物；标题栏版本号旁会显示绿色下载图标提示。

## 插件开发（30 行示例）

把下面目录放入 `<data_dir>/plugins/hello/`，点击工具栏“重载插件”或命令面板 `plugins.reload`：

```json
{
  "id": "hello",
  "name": "Hello Plugin",
  "version": "0.1.0",
  "entry": "index.js",
  "contributes": {
    "commands": [{ "id": "hello.upper", "title": "Hello: 选区转大写" }]
  }
}
```

```js
globalThis.onCommand = async function (ctx) {
  const sel = await ctx.editor.getSelection();
  if (!sel.text) {
    await ctx.ui.toast("请先选中文本", "warn");
    return;
  }
  const accepted = await ctx.editor.proposeDiff(sel.text.toUpperCase(), {
    title: "转为大写",
    scope: "selection",
  });
  await ctx.ui.toast(accepted ? "已应用" : "已放弃", "info");
};
```

完整类型声明与快捷键/权限说明见 [`sdk/notepadx.d.ts`](sdk/notepadx.d.ts) 与 [`docs/PLUGIN_DEV.md`](docs/PLUGIN_DEV.md)。

## AI 插件配置

内置 `ai-transform` 默认访问本地 Ollama OpenAI 兼容接口：

1. 启动 Ollama（例如 `ollama serve` 并拉取 `qwen2.5:14b`）。
2. 在编辑器中选中文本，命令面板执行 `AI: 改写选中文本...`。
3. 在弹出框中输入改写要求，插件会生成建议并以 Inline Diff 展示，按 Accept/Reject 决定是否写回。

若要使用 OpenAI/DeepSeek 或其他兼容服务，需要编辑 [plugins-builtin/ai-transform/manifest.json](plugins-builtin/ai-transform/manifest.json) 的 `permissions.http` 白名单并在宿主设置中配置 `baseUrl` / `apiKey` / `model`（设置持久化页面仍在路线图中，当前宿主设置读取接口已预留）。

## 发布流程

推送 `v*` 标签（或在 Actions 页面手动触发 `Release`）：

```bash
git tag v0.1.0
git push origin v0.1.0
```

发布工作流会构建并上传：

- Linux：`notepadx-<version>-linux-x86_64.tar.gz`（在 Debian 12 容器内构建，要求 glibc ≥ 2.36，兼容 Debian 12/13、Ubuntu 22.04+）
- macOS：`NotepadX.app` 打包的 `.dmg` 与 `.zip`（arm64 / x86_64）
- Windows：`notepadx-<version>-windows-x86_64.zip`

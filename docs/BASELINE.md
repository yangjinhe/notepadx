# 阶段 0.1 基线与阶段 0.2/0.3 验证记录

记录日期：2026-12-22。以下数据均为本地 Linux 环境实测，macOS / Windows 需在对应平台补测。

## 发布体积与性能基线（阶段 0.1）

### 构建环境

- 构建配置：release（`opt-level = 3`、`lto = "thin"`、`codegen-units = 1`、`strip = "symbols"`）
- 运行环境：无头 Wayland（sway headless）+ 软件渲染（pixman），1400×860 窗口
- 二进制：`target/release/notepadx`
- 启动耗时测量口径：从进程启动到 sway 窗口树出现 `con` 节点（窗口映射），不是完整首帧渲染耗时

### 体积

| 项目 | 大小 |
| :--- | :--- |
| `target/release/notepadx`（Linux，未压缩） | 约 94 MB |
| 单文件 tar.gz 压缩后 | 约 23 MB |

### 启动与内存

| 场景 | 窗口出现耗时 | 启动后 RSS |
| :--- | :--- | :--- |
| 空会话启动 | 约 232 ms | 约 202 MB |
| 打开约 20 MB 文本 | 约 534 ms | 约 341 MB |
| 打开约 50 MB 文本 | 约 990 ms | 约 501 MB |

说明：

- 内存包含软件渲染与 GPUI/字体栈占用，后续需在真实 GPU 与三端平台复测。
- 20–50MB 文件打开后进程内存增长明显，50MB 文件占用接近 500 MB RSS；原 `<100ms` 冷启动目标在当前测量口径下仅空会话接近，大文件场景未达标。若后续对超大文件有明确内存/响应要求，应按路线图将“大文件模式（分块/虚拟化加载）”单独立项，不阻塞普通编辑路径。
- 新增功能（目录搜索、文件夹树、书签、哈希/进制/结构化转换等）未引入新的大型资源文件或额外脚本/渲染引擎。

## 编辑器能力 spike（阶段 0.2）

- **代码折叠**：`gpui-base` 已内置 tree-sitter 折叠候选与 `fold_all` / `unfold_all` / `fold_at_level`，已接入“视图 → 代码折叠”菜单与命令面板；不修改编辑器内核。
- **书签**：通过 `LineDecorationCollection` 实现 gutter 星标与整行淡色背景，侧栏提供书签行列表；每个标签页（`EditorSlot`）独立维护。
- **自动缩进与成对输入**：`gpui-component` 默认 `LanguageConfig` 已提供括号/引号自动闭合与结构缩进，纯文本禁用；复用现有能力，不重复实现。
- **多光标 / 列块编辑**：底层存在 `AddCursorAbove`/`AddCursorBelow` 与选区集合能力，但列块拖选、列编辑对话框和完整多光标工作流未接入；继续保留在 P2，不在 P0 硬承诺。

## 批量替换安全基线（阶段 0.3）

已输出 [`BATCH_REPLACE_DESIGN.md`](BATCH_REPLACE_DESIGN.md)：明确范围限制、只读预览、逐文件原子写入、`.notepadx.bak` 备份、编码/EOL 保留、取消与失败汇总策略。批量替换写回尚未实现。

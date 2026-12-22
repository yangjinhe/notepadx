# NotepadX 路线图

本文档记录 v0.1.8 之后的候选方向，重点整理从 NotepadNext、Notepad3、Notepad4、notepad-- 四个项目借鉴的值得落地的能力。

- 优先级：**P0** 近期优先；**P1** 高性价比增强；**P2** 按需或远期；**暂缓** 已明确不做或刻意不照搬。
- 状态：☐ 未开始 / ◐ 进行中 / ☑ 已完成。完成项请同步更新 `README.md` 与 `CHANGELOG.md`。
- 原则：只借鉴交互与设计思路，不复制第三方代码；NotepadNext 为 GPLv3，NotepadX 保持 MIT。

## P0：近期重点

### 1. 在文件中搜索 / 批量替换

- [ ] 搜索范围：当前文件夹或指定目录；支持包含 / 排除 glob、隐藏文件开关。
- [ ] 匹配选项：正则、大小写、全词、多行；复用现有文本查找体验。
- [ ] 结果面板：按文件分组、命中数统计、点击跳转到对应行列。
- [ ] 批量替换：先预览再应用、进度显示、可取消；结果面板支持重新搜索。
- [ ] 与“文件夹作为工作区”打通，可直接右键目录发起搜索。
- 借鉴来源：NotepadNext `SearchResultsDock`、Notepad3 grepWin、notepad-- 批量查找替换 / 目录查找。

### 2. 文件夹作为工作区 / 文件树侧栏

- [ ] 打开文件夹作为工作区，侧栏新增文件树视图（与现有标签、Markdown 大纲、插件视图并列）。
- [ ] 支持展开 / 折叠、刷新、外部变更同步、文件类型图标。
- [ ] 右键菜单：打开、在文件管理器中显示、新建文件 / 文件夹、重命名、删除（危险操作确认）。
- [ ] 记住最近打开的工作区，并随会话恢复展开状态。
- 借鉴来源：NotepadNext `FolderAsWorkspaceDock` / `FileListDock`、Notepad4 matepath、Notepad3 MiniPath、notepad-- 文件列表。

### 3. 编辑器内核补齐

- [ ] **列块编辑 / 多光标**：Alt+拖选矩形区域、列编辑对话框、多选区同时输入 / 删除 / 复制粘贴。
- [ ] **代码折叠**：按语法折叠区块，支持全部折叠 / 展开、按层级折叠（Alt+数字）、折叠当前块（Alt+C）。
- [ ] **书签**：切换 / 上下跳转 / 清除全部，并在侧栏或滚动条显示标记。
- [ ] **自动缩进与括号 / 引号自动补全**：按语言配置缩进规则，成对输入与包围选区。
- [ ] **CJK 输入法与 IME**：Linux（Wayland+Fcitx5 / X11+IBus）、macOS 简体拼音、Windows 微软拼音三端真机冒烟验收。
- [ ] **大文件策略**：明确普通 / 大文件两条加载路径，保留行号显示，先做 20–50MB 文件与 `<100ms` 冷启动基准。
- 借鉴来源：NotepadNext `ColumnEditorDialog` / `BetterMultiSelection` / `BookMarkDecorator`、Notepad3 虚拟空间矩形选择、Notepad4 折叠与自动补全、notepad-- 列编辑与大文本分级打开。

## P1：高性价比增强

### 4. 实时文件监控与 tail 模式

- [ ] 检测磁盘文件被其他程序修改时提示重新加载 / 忽略。
- [ ] 支持自动刷新与追加 tail 显示，适合跟踪日志文件。
- [ ] 与现有会话外部修改检测区分：前者面向已打开文件实时变化，后者面向崩溃恢复。
- 借鉴来源：Notepad3 文件变更监控、notepad-- 自动刷新 / tailf、Notepad4 文件监控。

### 5. 设置页与配置能力

- [ ] 图形化设置页，收纳现有插件设置、更新检查开关与新增偏好。
- [ ] 首次授权弹窗：插件权限可视化确认。
- [ ] 快捷键管理：查看、修改、取消冲突快捷键（替换现有硬编码快捷键表）。
- [ ] 自定义语言：扩展名映射、关键字与样式覆盖。
- [ ] `.editorconfig`：打开文件时自动应用缩进、编码、换行等规则。
- [ ] 可定制状态栏字段：行列、编码、换行、选区字符 / 行数、光标位置等开关与排序。
- 借鉴来源：notepad-- 快捷键管理 / 自定义语言、NotepadNext `EditorConfigAppDecorator`、Notepad3 16 项可定制状态栏。

### 6. 文本工作台继续扩充

> 已具备：排序 / 去重 / 空行 / 行尾空白、正则查找替换、JSON/XML/HTML/YAML/TOML/CSV 格式化、Base64/URL/Hex/JWT、选中同词高亮。以下为增量项，不重复实现。

- [ ] 哈希计算：MD5 / SHA-1 / SHA-256（选区或整个文档）。
- [ ] 进制转换：十进制 / 十六进制 / 八进制 / 二进制互转。
- [ ] 代码压缩与格式化扩展：JSON5 / CSS / JavaScript 的压缩与美化。
- [ ] 复制为 RTF / HTML，便于粘贴到文档。
- [ ] 可点击 URL 打开；选区路径支持“打开文件 / 打开所在目录”。
- 借鉴来源：notepad-- MD5/SHA、Notepad4 进制转换与 CSS/JS/JSON5 压缩美化、NotepadNext/Notepad4 复制为 RTF、Notepad3/Notepad4 URL 高亮与路径处理。

### 7. 宏录制与回放

- [ ] 录制编辑操作序列，支持命名、保存、回放、删除与编辑步骤。
- [ ] 既能录制键盘操作，也能执行插件 / 命令序列；与命令面板、QuickJS 插件体系衔接。
- 借鉴来源：NotepadNext `MacroRecorder` / `MacroEditorDialog`。

### 8. Diff 与对比增强

- [ ] 目录对比：递归比较两个文件夹，列出新增 / 修改 / 删除文件。
- [ ] 十六进制 / 二进制查看与对比，显示偏移、字节差异与文本对照。
- [ ] Diff 视图支持差异跳转与差异概览。
- 借鉴来源：notepad-- 目录对比 / 十六进制查看与二进制对比 / 对比差异图。

### 9. CLI 增强

- [ ] 打开并定位：`/g 行,列`、`/m 关键词`（或等价长参数）。
- [ ] 指定编码与换行打开：`/utf8sig`、`/crlf` 等。
- [ ] 文件监控打开参数，便于外部工具调用。
- 借鉴来源：Notepad3 命令行参数、Notepad4 命令体验。

## P2：按需或远期

### 10. Focused View（聚焦视图）

- [ ] 按当前词或选区过滤显示匹配行，支持折叠、书签与高亮模式。
- 借鉴来源：Notepad3 Focused View。

### 11. 行内表达式与颜色预览

- [ ] 选中 `表达式=?` 形式文本可就地求值（80+ 函数可按需取舍）。
- [ ] 悬停 / 内联预览 `#RRGGBB`、`rgb()` 等颜色并点击取色。
- 借鉴来源：Notepad3 TinyExpr++、Notepad4 颜色预览 CallTip。

### 12. 迁移、翻译与分发

- [ ] 导入 Notepad++ 配置 / 主题 / 快捷键的迁移入口。
- [ ] 引入翻译框架，逐步补充多语言界面。
- [ ] 分发渠道扩展：winget、Homebrew、Flatpak、AppImage、deb/PPA。
- [ ] 系统集成：单实例、原生菜单 / 托盘、文件关联与右键菜单、安装包签名（延续原路线图）。
- 借鉴来源：NotepadNext `NppImporter` 与 Crowdin、Notepad3 26 种翻译、Notepad4 多平台构建、notepad-- 安装包与文件关联。

### 13. 主题与语言样式自定义

- [ ] 自定义主题导入 / 导出，以及自定义语言样式方案。
- 借鉴来源：Notepad3 Customize Schemes、notepad-- 主题与语言风格设置。

## 暂缓 / 不列入

- **已明确暂缓**：数学公式、Mermaid、Minimap、Ctrl+滚轮缩放。
- **当前更新策略保持不变**：检查更新 + 通知 + 打开下载 / 发布页面；不做后台静默下载并自动替换安装。
- **不建议照搬的 Windows 特色或小众功能**：AES 文件加密、`.LOG` 自动时间戳、Emacs modelines、剪贴板监控模式、透明窗口、NFO / ANSI Art、文字转写、RTL 布局等。除非出现明确用户诉求，否则不占用路线图资源。

## 参考项目

| 项目 | 主要借鉴方向 |
| :--- | :--- |
| [NotepadNext](https://github.com/dail8859/NotepadNext) | 产品形态与模块化：宏录制、Lua 扩展、`.editorconfig`、书签 / 折叠 / 自动缩进 / 多选区、搜索结果 Dock、文件夹工作区、配置迁移 |
| [Notepad3](https://github.com/rizonesoft/Notepad3) | 文本深度与文件监控：Focused View、grepWin、PCRE2、实时文件监控、可定制状态栏、表达式求值、路径 / URL 处理 |
| [Notepad4](https://github.com/zufuliu/notepad4) | 细节体验与小工具：颜色预览、进制转换、CSS/JS/JSON5 压缩美化、复制为 RTF、CJK 编辑优化、自动补全、文件浏览器 |
| [notepad--](https://github.com/cxasm/notepad--) | 工程化查找 / 对比与本土化：批量查找替换、目录查找、大文件分级打开、列编辑、快捷键管理、自定义语言、十六进制与目录对比、MD5/SHA |

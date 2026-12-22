//! 主工作区视图：标签栏、编辑器、查找替换、侧边栏、命令面板、Diff 与插件桥接。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{
    Copy, Cut, Editor, EditorState, GutterStyle, Input, InputEvent, InputState, Paste, Position,
    Redo, SelectAll, Undo,
};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, ResizableState};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, RopeExt as _, Selectable as _, Sizable as _, TitleBar,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, px, relative, rgba, AnyElement, App, AppContext as _, ClickEvent, Context, Entity,
    ExternalPaths, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _,
    PathPromptOptions, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use npx_core::document::write_atomic;
use npx_core::{
    diff_texts, encoding_by_name, format_html, format_json, format_xml, sort_lines,
    CommandRegistry, CommandSource, CursorState, DocumentId, DocumentStore, LineEnding,
    MarkdownViewMode, SessionStore, SortOptions, SyntaxId,
};
use npx_plugin_api::{
    DiffOptions, DiffScope, HostBridge, HostError, NewTabOptions, PickOptions, PluginRuntime as _,
    PromptOptions, RuntimeConfig, Selection, SideBySideDiffOptions, ToastLevel,
};
use npx_plugin_js::QuickJsPluginManager;
use serde::Deserialize;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use url::Url;

use crate::bridge::{BridgeRequest, PluginSettingsMap, UiHostBridge};
use crate::builtins::BUILTIN_PLUGINS;
use crate::command_palette::CommandPaletteState;
use crate::diff_view::{render_diff_rows, stats_text, SideBySideDiffView};
use crate::editor_view::EditorSlot;
use crate::find_bar::FindState;
use crate::markdown_view::{extract_outline, outline_label, preview_element};
use crate::menus;
use crate::plugin_modal::{PendingDiffProposal, PendingPick, PendingPrompt, StatusMessage};
use crate::updater::{self, UpdateState};

gpui_kit::actions!(
    notepadx,
    [
        NewTabAction,
        OpenFileAction,
        SaveFileAction,
        SaveFileAsAction,
        CloseTabAction,
        ToggleFindAction,
        TogglePaletteAction,
        ToggleSidebarAction,
        ToggleMarkdownPreviewAction,
        CompareTabsAction,
        ReloadPluginsAction,
        NextTabAction,
        PrevTabAction,
        FindNextAction,
        ReplaceAllAction,
        ShowAboutAction,
        QuitAction,
        NoopAction
    ]
);

/// 执行命令注册表中任意命令 ID 的通用 Action（用于菜单/编码/插件命令）。
#[derive(Clone, PartialEq, Eq, gpui_kit::Action, Deserialize)]
#[action(namespace = notepadx, no_json)]
pub struct RunCommand {
    pub id: String,
}

/// 从“最近打开”菜单打开指定路径的 Action。
#[derive(Clone, PartialEq, Eq, gpui_kit::Action, Deserialize)]
#[action(namespace = notepadx, no_json)]
pub struct OpenRecentFile {
    pub path: String,
}

/// 最近打开文件列表最大保留数量。
const MAX_RECENT_FILES: usize = 12;

/// 对比标签页选择弹窗状态。
struct CompareDialogState {
    left: DocumentId,
    right: DocumentId,
}

/// 关闭未保存标签页前的确认弹窗状态。
struct PendingTabClose {
    id: DocumentId,
    title: String,
}

/// 插件设置弹窗中的单个字段。
struct SettingFieldState {
    key: String,
    label: String,
    description: Option<String>,
    kind: String,
    input: Option<Entity<InputState>>,
    bool_value: bool,
}

/// 渲染插件设置表单时使用的字段快照，避免在渲染循环中借用 self。
type SettingsFieldSnapshot = (
    usize,
    String,
    String,
    Option<String>,
    Option<Entity<InputState>>,
    bool,
);

/// 插件设置弹窗状态。
struct PluginSettingsDialog {
    plugin_id: String,
    plugin_name: String,
    fields: Vec<SettingFieldState>,
}

/// 应用启动参数，由 `npx-app` 根据命令行与便携模式探测结果构造。
#[derive(Debug, Clone)]
pub struct BootConfig {
    pub data_dir: PathBuf,
    pub initial_files: Vec<PathBuf>,
    pub initial_diff: Option<(PathBuf, PathBuf)>,
    pub portable: bool,
    /// 平台通过“打开方式/右键打开”传入的文件 URL 队列，由 Workspace 轮询消费。
    pub open_urls: Arc<Mutex<Vec<String>>>,
}

/// 标签拖拽排序的载荷。
#[derive(Clone)]
struct TabDrag {
    id: DocumentId,
    title: String,
}

/// 拖动标签时跟随鼠标的预览块。
struct TabDragPreview {
    title: String,
}

impl Render for TabDragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded(px(6.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().tab_active)
            .text_color(cx.theme().tab_active_foreground)
            .shadow_md()
            .opacity(0.9)
            .child(Label::new(self.title.clone()).text_sm())
    }
}

/// 后台更新检查完成后发回主线程的消息。
struct UpdateCheckMessage {
    manual: bool,
    result: Result<updater::UpdateCheckOutcome, String>,
}

/// 工作区根视图。
pub struct Workspace {
    documents: DocumentStore,
    editors: HashMap<DocumentId, EditorSlot>,
    restored_cursors: HashMap<DocumentId, CursorState>,
    session: SessionStore,
    data_dir: PathBuf,
    portable: bool,

    // 输入框与弹窗状态
    find: FindState,
    palette: CommandPaletteState,
    prompt_input: Entity<InputState>,
    pending_prompt: Option<PendingPrompt>,
    pending_pick: Option<PendingPick>,
    pending_diff: Option<PendingDiffProposal>,
    show_sidebar: bool,
    /// 按标签页保存的分栏面板状态，使每个 Markdown 标签拥有独立的拖动比例。
    markdown_split_states: HashMap<DocumentId, Entity<ResizableState>>,
    show_about: bool,
    side_by_side_diff: Option<SideBySideDiffView>,
    status: StatusMessage,
    _subscriptions: Vec<Subscription>,

    // 命令与插件
    commands: CommandRegistry,
    plugins: Arc<QuickJsPluginManager>,
    runtime: Arc<tokio::runtime::Runtime>,
    request_tx: UnboundedSender<BridgeRequest>,
    bridge_rx: Option<UnboundedReceiver<BridgeRequest>>,
    pending_requests: VecDeque<BridgeRequest>,

    // 会话自动保存防抖
    autosave_epoch: u64,
    // 外部“打开方式”传入的文件 URL 队列
    external_open_urls: Arc<Mutex<Vec<String>>>,
    // 插件分组设置（持久化到 data_dir/settings.json）
    settings: Arc<Mutex<PluginSettingsMap>>,
    // 最近打开文件列表（持久化到 data_dir/recent_files.json，最新在前）
    recent_files: Vec<PathBuf>,
    // 版本更新检查通道与状态（自动检查开关持久化到 data_dir/updater.json）
    update_tx: UnboundedSender<UpdateCheckMessage>,
    update_rx: Option<UnboundedReceiver<UpdateCheckMessage>>,
    update_state: UpdateState,
    updater_auto_check: bool,
    // 弹窗状态
    compare_dialog: Option<CompareDialogState>,
    plugin_settings_dialog: Option<PluginSettingsDialog>,
    pending_tab_close: Option<PendingTabClose>,
}

impl Workspace {
    /// 恢复会话、加载内置/外部插件并创建主视图。
    pub fn new(window: &mut Window, cx: &mut Context<Self>, boot: BootConfig) -> Self {
        // 每个工作区独立的多线程 Tokio runtime 承载 QuickJS 插件任务与异步会话写入。
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .thread_name("notepadx-worker")
                .build()
                .expect("创建插件运行时失败"),
        );
        let (request_tx, bridge_rx) = tokio::sync::mpsc::unbounded_channel();
        let plugin_config = RuntimeConfig::default();
        let settings = Arc::new(Mutex::new(load_plugin_settings(&boot.data_dir)));
        let bridge: Arc<dyn HostBridge> =
            match UiHostBridge::new(request_tx.clone(), plugin_config.clone(), settings.clone()) {
                Ok(bridge) => Arc::new(bridge),
                Err(err) => {
                    // 极端情况下 HTTP 客户端初始化失败也不阻塞编辑器启动：包装一个仅返回错误的桥。
                    Arc::new(FailingHostBridge {
                        message: format!("HTTP 客户端不可用: {err}"),
                    })
                }
            };
        let plugins = Arc::new(QuickJsPluginManager::new(bridge, plugin_config));
        let mut status = StatusMessage::info("NotepadX 就绪");

        // 加载内置插件；失败只提示不阻塞。
        for (manifest_text, source) in BUILTIN_PLUGINS {
            match npx_plugin_api::PluginManifest::from_json_str(manifest_text) {
                Ok(manifest) => {
                    if let Err(err) =
                        runtime.block_on(plugins.load_inline(manifest, source.to_string()))
                    {
                        status = StatusMessage::warn(format!("加载内置插件失败: {err}"));
                    }
                }
                Err(err) => status = StatusMessage::warn(format!("内置插件清单错误: {err}")),
            }
        }
        let external_plugins_dir = boot.data_dir.join("plugins");
        if external_plugins_dir.is_dir() {
            if let Err(err) = runtime.block_on(plugins.load_plugins_dir(&external_plugins_dir)) {
                status = StatusMessage::warn(format!("加载外部插件失败: {err}"));
            }
        }

        let mut commands = CommandRegistry::new();
        commands.register_builtin_defaults();
        for descriptor in plugins.command_descriptors() {
            commands.register(descriptor);
        }

        // 输入控件需要在窗口上下文中预创建，确保弹窗/查找栏复用同一实体。
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("查找..."));
        let replace_input = cx.new(|cx| InputState::new(window, cx).placeholder("替换为..."));
        let palette_input = cx.new(|cx| InputState::new(window, cx).placeholder("输入命令名称..."));
        let prompt_input = cx.new(|cx| InputState::new(window, cx).placeholder("请输入..."));

        // 会话恢复；失败时保留错误提示并使用空白草稿。
        let session = SessionStore::new(boot.data_dir.join("session"));
        let mut documents = DocumentStore::new();
        let mut restored_cursors = HashMap::new();
        match session.load() {
            Ok(Some(restored)) => {
                if !restored.external_changes.is_empty() {
                    status = StatusMessage::warn(format!(
                        "检测到 {} 个文件在外部被修改，草稿已恢复，请手动保存覆盖",
                        restored.external_changes.len()
                    ));
                }
                restored_cursors = restored.cursors;
                for doc in restored.documents {
                    documents.insert(doc);
                }
                documents.set_untitled_counter(restored.next_untitled);
                if let Some(active) = restored.active {
                    documents.set_active(active);
                }
            }
            Ok(None) => {}
            Err(err) => status = StatusMessage::warn(format!("会话恢复失败: {err}")),
        }

        let mut opened_initial_paths = Vec::new();
        for path in &boot.initial_files {
            match documents.open(path) {
                Ok(id) => {
                    if let Some(opened) = documents.get(id).and_then(|doc| doc.path()) {
                        opened_initial_paths.push(opened.to_path_buf());
                    }
                }
                Err(err) => {
                    status = StatusMessage::error(format!("打开 {} 失败: {err}", path.display()))
                }
            }
        }
        let mut side_by_side_diff = None;
        if let Some((left, right)) = &boot.initial_diff {
            match (
                std::fs::read_to_string(left),
                std::fs::read_to_string(right),
            ) {
                (Ok(l), Ok(r)) => {
                    let left_title = left
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| left.display().to_string());
                    let right_title = right
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| right.display().to_string());
                    side_by_side_diff =
                        Some(SideBySideDiffView::new(left_title, right_title, &l, &r));
                }
                (Err(err), _) | (_, Err(err)) => {
                    status = StatusMessage::error(format!("读取 Diff 文件失败: {err}"));
                }
            }
        }
        if documents.is_empty() {
            documents.new_untitled();
        }
        let initial_open_urls: Vec<String> = {
            let mut guard = boot
                .open_urls
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *guard)
        };

        cx.bind_keys([
            KeyBinding::new("ctrl-n", NewTabAction, Some("NotePadX")),
            KeyBinding::new("cmd-n", NewTabAction, Some("NotePadX")),
            KeyBinding::new("ctrl-o", OpenFileAction, Some("NotePadX")),
            KeyBinding::new("cmd-o", OpenFileAction, Some("NotePadX")),
            KeyBinding::new("ctrl-s", SaveFileAction, Some("NotePadX")),
            KeyBinding::new("cmd-s", SaveFileAction, Some("NotePadX")),
            KeyBinding::new("ctrl-shift-s", SaveFileAsAction, Some("NotePadX")),
            KeyBinding::new("cmd-shift-s", SaveFileAsAction, Some("NotePadX")),
            KeyBinding::new("ctrl-w", CloseTabAction, Some("NotePadX")),
            KeyBinding::new("cmd-w", CloseTabAction, Some("NotePadX")),
            KeyBinding::new("ctrl-f", ToggleFindAction, Some("NotePadX")),
            KeyBinding::new("cmd-f", ToggleFindAction, Some("NotePadX")),
            KeyBinding::new("ctrl-shift-p", TogglePaletteAction, Some("NotePadX")),
            KeyBinding::new("cmd-shift-p", TogglePaletteAction, Some("NotePadX")),
            KeyBinding::new("ctrl-shift-b", ToggleSidebarAction, Some("NotePadX")),
            KeyBinding::new("cmd-shift-b", ToggleSidebarAction, Some("NotePadX")),
            KeyBinding::new(
                "ctrl-shift-m",
                ToggleMarkdownPreviewAction,
                Some("NotePadX"),
            ),
            KeyBinding::new("ctrl-shift-d", CompareTabsAction, Some("NotePadX")),
            KeyBinding::new("ctrl-tab", NextTabAction, Some("NotePadX")),
            KeyBinding::new("ctrl-shift-tab", PrevTabAction, Some("NotePadX")),
            KeyBinding::new("f3", FindNextAction, Some("NotePadX")),
            KeyBinding::new("cmd-q", QuitAction, Some("NotePadX")),
            KeyBinding::new("ctrl-q", QuitAction, Some("NotePadX")),
        ]);

        let find = FindState::new(search_input, replace_input);
        let palette = CommandPaletteState::new(palette_input);

        // 订阅输入框事件：Enter 提交、查询变化实时刷新匹配统计。
        let prompt_sub = cx.subscribe(
            &prompt_input,
            |this: &mut Workspace, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.finish_prompt(true, cx);
                }
            },
        );
        let palette_sub = cx.subscribe(
            &palette.input,
            |this: &mut Workspace, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let query = this.palette.input.read(cx).value().to_string();
                    let ids = this.palette.filtered_ids(&this.commands, &query);
                    if let Some(id) = ids
                        .get(this.palette.selected.min(ids.len().saturating_sub(1)))
                        .cloned()
                    {
                        this.palette.visible = false;
                        this.execute_command_by_id(&id, None, cx);
                    }
                }
            },
        );
        let search_input_entity = find.search_input.clone();
        let search_sub = cx.subscribe(
            &search_input_entity,
            |this: &mut Workspace, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refresh_find_status(cx);
                }
            },
        );

        let recent_files = load_recent_files(&boot.data_dir);
        let updater_config = updater::load_updater_config(&boot.data_dir);
        let (update_tx, update_rx) = tokio::sync::mpsc::unbounded_channel();
        // 恢复的标签若此前处于分栏模式，为其准备独立的面板状态。
        let markdown_split_states: HashMap<DocumentId, Entity<ResizableState>> = documents
            .iter()
            .filter(|doc| doc.markdown_view_mode() == MarkdownViewMode::Split)
            .map(|doc| (doc.id(), cx.new(|_| ResizableState::default())))
            .collect();
        let mut workspace = Self {
            documents,
            editors: HashMap::new(),
            restored_cursors,
            session,
            data_dir: boot.data_dir,
            portable: boot.portable,
            find,
            palette,
            prompt_input,
            pending_prompt: None,
            pending_pick: None,
            pending_diff: None,
            show_sidebar: false,
            markdown_split_states,
            show_about: false,
            side_by_side_diff,
            status,
            _subscriptions: vec![prompt_sub, palette_sub, search_sub],
            commands,
            plugins,
            runtime,
            request_tx,
            bridge_rx: Some(bridge_rx),
            pending_requests: VecDeque::new(),
            autosave_epoch: 0,
            external_open_urls: boot.open_urls,
            settings,
            recent_files,
            update_tx,
            update_rx: Some(update_rx),
            update_state: UpdateState::Idle,
            updater_auto_check: updater_config.auto_check,
            compare_dialog: None,
            plugin_settings_dialog: None,
            pending_tab_close: None,
        };
        workspace.ensure_active_editor(window, cx);
        for path in &opened_initial_paths {
            workspace.record_recent_file(path, cx);
        }
        if !initial_open_urls.is_empty() {
            workspace.open_urls(&initial_open_urls, cx);
        }
        workspace.refresh_native_menus(cx);
        workspace
    }

    /// 刷新系统原生菜单（macOS 顶部菜单栏）以包含最新插件命令。
    fn refresh_native_menus(&self, cx: &mut Context<Self>) {
        cx.set_menus(menus::native_menus(
            &self.plugins.plugins(),
            &self.recent_files,
        ));
    }

    /// 把路径加入最近打开列表（去重并前移），持久化后刷新原生菜单。
    fn record_recent_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        push_recent_file(&mut self.recent_files, path);
        if let Err(err) = self.persist_recent_files() {
            eprintln!("[notepadx] 最近文件保存失败: {err}");
        }
        self.refresh_native_menus(cx);
    }

    /// 持久化最近打开文件列表。
    fn persist_recent_files(&self) -> Result<(), String> {
        save_recent_files(&self.data_dir, &self.recent_files)
    }

    /// 清除全部最近打开记录。
    fn clear_recent_files(&mut self, cx: &mut Context<Self>) {
        self.recent_files.clear();
        match self.persist_recent_files() {
            Ok(()) => self.status = StatusMessage::success("已清除最近打开记录"),
            Err(err) => self.status = StatusMessage::error(format!("清除最近记录失败: {err}")),
        }
        self.refresh_native_menus(cx);
        cx.notify();
    }

    /// 打开最近文件；路径已不存在时给出提示并从列表移除。
    fn open_recent_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !path.is_file() {
            self.status = StatusMessage::error(format!("最近文件不存在: {}", path.display()));
            self.recent_files.retain(|item| item != &path);
            if let Err(err) = self.persist_recent_files() {
                eprintln!("[notepadx] 最近文件保存失败: {err}");
            }
            self.refresh_native_menus(cx);
            cx.notify();
            return;
        }
        self.open_file_path(path, None, cx);
    }

    /// 启动后台桥接接收任务；必须在视图插入窗口后调用一次（由 `npx-app` 负责）。
    pub fn start_background_tasks(&mut self, cx: &mut Context<Self>) {
        let Some(mut rx) = self.bridge_rx.take() else {
            return;
        };
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let mut batch = Vec::new();
            while let Ok(req) = rx.try_recv() {
                batch.push(req);
            }
            if batch.is_empty() {
                continue;
            }
            let pushed = weak.update(cx, |this, cx| {
                this.pending_requests.extend(batch);
                cx.notify();
            });
            if pushed.is_err() {
                break;
            }
        })
        .detach();

        // 轮询平台“打开方式/右键打开”回调投递的文件 URL，并作为新标签页打开。
        let open_urls = self.external_open_urls.clone();
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let pending: Vec<String> = {
                let mut guard = open_urls
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                std::mem::take(&mut *guard)
            };
            if pending.is_empty() {
                continue;
            }
            if weak
                .update(cx, |this, cx| this.open_urls(&pending, cx))
                .is_err()
            {
                break;
            }
        })
        .detach();

        // 接收后台更新检查结果；若开启“自动检查更新”，启动后自动检查一次。
        let Some(mut update_rx) = self.update_rx.take() else {
            return;
        };
        cx.spawn(async move |weak, cx| {
            while let Some(message) = update_rx.recv().await {
                if weak
                    .update(cx, |this, cx| this.handle_update_check_message(message, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        if self.updater_auto_check {
            self.trigger_update_check(false, cx);
        }
    }

    /// 处理平台传来的文件 URL / 路径并打开为标签页。
    pub fn open_urls(&mut self, urls: &[String], cx: &mut Context<Self>) {
        let mut opened = 0usize;
        for raw in urls {
            if let Some(path) = file_url_to_path(raw) {
                if path.is_file() {
                    self.open_file_path(path, None, cx);
                    opened += 1;
                }
            }
        }
        if opened > 1 {
            self.status = StatusMessage::success(format!("已打开 {opened} 个文件"));
            cx.notify();
        }
    }

    /// 把拖动中的标签移动到目标标签所在位置。
    fn move_tab(&mut self, dragged: DocumentId, target: DocumentId, cx: &mut Context<Self>) {
        if dragged == target {
            return;
        }
        let order = self.documents.order().to_vec();
        let Some(target_index) = order.iter().position(|id| *id == target) else {
            return;
        };
        if self.documents.move_document(dragged, target_index) {
            self.schedule_autosave(cx);
            cx.notify();
        }
    }

    // ---------------------------------------------------------------------
    // 文档/编辑器管理
    // ---------------------------------------------------------------------

    fn ensure_active_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active_id) = self.documents.active_id() else {
            return;
        };
        if self.editors.contains_key(&active_id) {
            return;
        }
        let Some(doc) = self.documents.get(active_id).cloned() else {
            return;
        };
        let slot = EditorSlot::new(&doc, window, cx);
        if let Some(cursor) = self.restored_cursors.remove(&active_id) {
            if cursor.line > 0 || cursor.column > 0 {
                slot.state.update(cx, |state, cx| {
                    state.set_cursor_position(
                        Position::new(cursor.line, cursor.column),
                        window,
                        cx,
                    );
                });
            } else {
                slot.state.update(cx, |state, cx| state.focus(window, cx));
            }
        } else if !self.has_modal_open() {
            slot.state.update(cx, |state, cx| state.focus(window, cx));
        }
        self.editors.insert(active_id, slot);
    }

    fn has_modal_open(&self) -> bool {
        self.pending_prompt.is_some()
            || self.pending_pick.is_some()
            || self.pending_diff.is_some()
            || self.compare_dialog.is_some()
            || self.plugin_settings_dialog.is_some()
            || self.pending_tab_close.is_some()
            || self.palette.visible
    }

    fn sync_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<DocumentId> = self.editors.keys().copied().collect();
        for id in ids {
            let Some(doc) = self.documents.get(id).cloned() else {
                self.editors.remove(&id);
                self.markdown_split_states.remove(&id);
                continue;
            };
            if let Some(slot) = self.editors.get_mut(&id) {
                slot.sync_from_doc(&doc, window, cx);
            }
        }
    }

    /// 刷新指定编辑器槽中与当前选区相同内容的背景高亮。
    pub(crate) fn refresh_editor_match_highlights(
        &mut self,
        doc_id: DocumentId,
        cx: &mut Context<Self>,
    ) {
        if let Some(slot) = self.editors.get_mut(&doc_id) {
            slot.refresh_match_highlights(cx);
        }
    }

    /// 编辑器文本变化后回写核心文档、标记脏状态并触发防抖自动保存。
    pub fn on_editor_changed(&mut self, doc_id: DocumentId, cx: &mut Context<Self>) {
        let Some(slot) = self.editors.get(&doc_id) else {
            return;
        };
        let value = slot.state.read(cx).value().to_string();
        let mut changed = false;
        let mut syntax_changed: Option<SyntaxId> = None;
        if let Some(doc) = self.documents.get_mut(doc_id) {
            let old_syntax = doc.syntax().clone();
            let old_rev = doc.revision();
            let new_rev = doc.set_content(value);
            changed = new_rev != old_rev;
            if doc.syntax() != &old_syntax {
                syntax_changed = Some(doc.syntax().clone());
            }
            if let Some(slot_mut) = self.editors.get_mut(&doc_id) {
                slot_mut.applied_revision = new_rev;
            }
        }
        if let Some(syntax) = syntax_changed {
            // 自动检测语言随内容变化时同步刷新编辑器高亮器。
            if let Some(slot) = self.editors.get(&doc_id) {
                let language = syntax.highlighter_language().to_string();
                slot.state
                    .update(cx, |state, cx| state.set_highlighter(language, cx));
            }
        }
        if changed {
            self.schedule_autosave(cx);
            if self.find.visible {
                self.refresh_find_status(cx);
            }
        }
    }

    fn collect_cursors(&self, cx: &App) -> HashMap<DocumentId, CursorState> {
        let mut cursors = HashMap::new();
        for (id, slot) in &self.editors {
            let pos = slot.state.read(cx).cursor_position();
            cursors.insert(
                *id,
                CursorState {
                    line: pos.line,
                    column: pos.character,
                    scroll_top: 0.0,
                },
            );
        }
        cursors
    }

    /// 500ms 防抖后把会话快照交给后台阻塞线程原子写入。
    fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        self.autosave_epoch = self.autosave_epoch.wrapping_add(1);
        let epoch = self.autosave_epoch;
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.autosave_epoch != epoch {
                    return;
                }
                let store = this.documents.clone();
                let cursors = this.collect_cursors(cx);
                let session = this.session.clone();
                this.runtime.spawn_blocking(move || {
                    if let Err(err) = session.save(&store, &cursors) {
                        eprintln!("[notepadx] 会话保存失败: {err}");
                    }
                });
            });
        })
        .detach();
    }

    fn save_active(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.documents.active_id() else {
            return;
        };
        let needs_path = self
            .documents
            .get(id)
            .map(|d| d.path().is_none())
            .unwrap_or(true);
        if needs_path {
            self.save_as_dialog(cx);
            return;
        }
        let result = self.documents.get_mut(id).map(|doc| doc.save());
        match result {
            Some(Ok(())) => {
                self.status = StatusMessage::success("已保存");
                self.schedule_autosave(cx);
            }
            Some(Err(err)) => self.status = StatusMessage::error(format!("保存失败: {err}")),
            None => {}
        }
        cx.notify();
    }

    /// 把指定文档另存到路径；`close_after` 为真时保存成功后关闭标签页。
    fn save_as_path_for(
        &mut self,
        id: DocumentId,
        path: PathBuf,
        close_after: bool,
        cx: &mut Context<Self>,
    ) {
        let result = self
            .documents
            .get_mut(id)
            .map(|doc| doc.save_as(path.clone()));
        match result {
            Some(Ok(())) => {
                self.status = StatusMessage::success(format!("已另存为 {}", path.display()));
                let saved_path = self
                    .documents
                    .get(id)
                    .and_then(|doc| doc.path())
                    .map(Path::to_path_buf)
                    .unwrap_or(path);
                self.record_recent_file(&saved_path, cx);
                self.schedule_autosave(cx);
                if close_after {
                    self.force_close_tab(id, cx);
                    return;
                }
            }
            Some(Err(err)) => self.status = StatusMessage::error(format!("另存为失败: {err}")),
            None => {}
        }
        cx.notify();
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.documents.new_untitled();
        self.side_by_side_diff = None;
        self.ensure_active_editor(window, cx);
        self.schedule_autosave(cx);
        cx.notify();
    }

    fn open_file_path(
        &mut self,
        path: PathBuf,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match self.documents.open(&path) {
            Ok(id) => {
                self.documents.set_active(id);
                self.side_by_side_diff = None;
                if let Some(window) = window {
                    self.ensure_active_editor(window, cx);
                    if let Some(slot) = self.editors.get(&id) {
                        slot.state.update(cx, |state, cx| state.focus(window, cx));
                    }
                }
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.status = StatusMessage::success(format!("已打开 {name}"));
                let opened_path = self
                    .documents
                    .get(id)
                    .and_then(|doc| doc.path())
                    .map(Path::to_path_buf)
                    .unwrap_or(path);
                self.record_recent_file(&opened_path, cx);
                self.schedule_autosave(cx);
            }
            Err(err) => {
                self.status = StatusMessage::error(format!("打开失败: {err}"));
            }
        }
        cx.notify();
    }

    fn close_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.documents.active_id() else {
            return;
        };
        self.close_tab_by_id(id, cx);
    }

    /// 关闭标签页；若存在未保存修改则先弹出确认框。
    fn close_tab_by_id(&mut self, id: DocumentId, cx: &mut Context<Self>) {
        if let Some(doc) = self.documents.get(id) {
            if doc.is_dirty() {
                self.pending_tab_close = Some(PendingTabClose {
                    id,
                    title: doc.title().to_string(),
                });
                cx.notify();
                return;
            }
        }
        self.force_close_tab(id, cx);
    }

    /// 跳过确认直接关闭标签页并清理关联编辑器状态。
    fn force_close_tab(&mut self, id: DocumentId, cx: &mut Context<Self>) {
        self.documents.close(id);
        self.editors.remove(&id);
        self.markdown_split_states.remove(&id);
        if self
            .pending_tab_close
            .as_ref()
            .is_some_and(|pending| pending.id == id)
        {
            self.pending_tab_close = None;
        }
        if self.documents.is_empty() {
            self.documents.new_untitled();
        }
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// 取消关闭未保存标签页，保留当前编辑内容。
    fn cancel_pending_tab_close(&mut self, cx: &mut Context<Self>) {
        self.pending_tab_close = None;
        cx.notify();
    }

    /// 放弃未保存修改并关闭对应标签页。
    fn discard_pending_tab_close(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending_tab_close.take() {
            self.force_close_tab(pending.id, cx);
        }
    }

    /// 保存未保存标签页后关闭；未命名文档先进入另存为流程。
    fn save_and_close_pending(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_tab_close.take() else {
            return;
        };
        let id = pending.id;
        let Some(has_path) = self.documents.get(id).map(|doc| doc.path().is_some()) else {
            return;
        };
        if !has_path {
            self.save_as_dialog_for(id, true, cx);
            return;
        }
        let result = self.documents.get_mut(id).map(|doc| doc.save());
        match result {
            Some(Ok(())) => {
                self.status = StatusMessage::success("已保存");
                self.force_close_tab(id, cx);
            }
            Some(Err(err)) => {
                self.status = StatusMessage::error(format!("保存失败: {err}"));
                self.pending_tab_close = Some(pending);
                cx.notify();
            }
            None => {}
        }
    }

    fn activate_tab_index(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.documents.order().get(index).copied() else {
            return;
        };
        self.documents.set_active(id);
        self.side_by_side_diff = None;
        self.ensure_active_editor(window, cx);
        if let Some(slot) = self.editors.get(&id) {
            slot.state.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.documents.order();
        if order.len() <= 1 {
            return;
        }
        let active = self.documents.active_id();
        let idx = active
            .and_then(|id| order.iter().position(|x| *x == id))
            .unwrap_or(0);
        let next = if forward {
            (idx + 1) % order.len()
        } else {
            (idx + order.len() - 1) % order.len()
        };
        self.activate_tab_index(next, window, cx);
    }

    // ---------------------------------------------------------------------
    // 查找替换 / 视图切换 / 工具命令
    // ---------------------------------------------------------------------

    fn focus_input(&self, input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        input.update(cx, |state, cx| state.focus(window, cx));
    }

    fn toggle_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.visible = !self.find.visible;
        if self.find.visible {
            self.focus_input(&self.find.search_input.clone(), window, cx);
            self.refresh_find_status(cx);
        }
        cx.notify();
    }

    fn refresh_find_status(&mut self, cx: &mut Context<Self>) {
        let pattern = self.find.search_input.read(cx).value().to_string();
        let content = self
            .documents
            .active()
            .map(|d| d.content().to_string())
            .unwrap_or_default();
        self.find.compute_matches(&content, &pattern);
        cx.notify();
    }

    fn find_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pattern = self.find.search_input.read(cx).value().to_string();
        let Some(doc) = self.documents.active() else {
            return;
        };
        let matches = self.find.compute_matches(doc.content(), &pattern);
        if matches.is_empty() {
            cx.notify();
            return;
        }
        let idx = self.find.current_index % matches.len();
        let m = &matches[idx];
        self.find.current_index = (idx + 1) % matches.len();
        self.find.status = Some(format!("第 {}/{} 处", idx + 1, matches.len()));
        let doc_id = doc.id();
        if let Some(slot) = self.editors.get(&doc_id) {
            let position = slot.state.read(cx).text().offset_to_position(m.start);
            slot.state.update(cx, |state, cx| {
                state.set_cursor_position(position, window, cx);
            });
        }
        cx.notify();
    }

    fn replace_all_in_active(&mut self, cx: &mut Context<Self>) {
        let pattern = self.find.search_input.read(cx).value().to_string();
        let replacement = self.find.replace_input.read(cx).value().to_string();
        let Some(doc) = self.documents.active() else {
            return;
        };
        let current = doc.content().to_string();
        if let Some(outcome) = self.find.do_replace_all(&current, &pattern, &replacement) {
            if outcome.count > 0 {
                if let Some(doc) = self.documents.active_mut() {
                    doc.set_content(outcome.text);
                }
                self.schedule_autosave(cx);
            }
            self.status = StatusMessage::success(format!("已替换 {} 处", outcome.count));
        }
        cx.notify();
    }

    /// 快捷键循环切换当前标签页的 Markdown 视图模式（源码 → 分栏 → 预览 → 源码）。
    fn toggle_markdown_preview(&mut self, cx: &mut Context<Self>) {
        let current = self
            .documents
            .active()
            .map(|doc| doc.markdown_view_mode())
            .unwrap_or_default();
        self.set_markdown_view_mode(current.next(), cx);
    }

    /// 设置当前活动标签页的 Markdown 视图模式；不影响其他标签页。
    fn set_markdown_view_mode(&mut self, mode: MarkdownViewMode, cx: &mut Context<Self>) {
        let Some(doc_id) = self.documents.active_id() else {
            return;
        };
        let is_markdown = self
            .documents
            .get(doc_id)
            .map(|d| matches!(d.syntax(), SyntaxId::Markdown))
            .unwrap_or(false);
        if !is_markdown {
            self.status = StatusMessage::info("当前文档不是 Markdown，无法切换预览模式");
            cx.notify();
            return;
        }
        if let Some(doc) = self.documents.get_mut(doc_id) {
            doc.set_markdown_view_mode(mode);
        }
        if mode == MarkdownViewMode::Split {
            self.markdown_split_states
                .entry(doc_id)
                .or_insert_with(|| cx.new(|_| ResizableState::default()));
        }
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// 打开对比选择弹窗，让用户选择左右两侧要对比的标签页。
    fn compare_tabs(&mut self, cx: &mut Context<Self>) {
        let order = self.documents.order().to_vec();
        if order.len() < 2 {
            self.status = StatusMessage::warn("至少需要两个标签页才能对比");
            cx.notify();
            return;
        }
        let active = self.documents.active_id().unwrap_or(order[0]);
        let other = order
            .iter()
            .copied()
            .find(|id| *id != active)
            .unwrap_or(order[0]);
        self.compare_dialog = Some(CompareDialogState {
            left: active,
            right: other,
        });
        cx.notify();
    }

    /// 按用户选择生成并排 Diff 视图。
    fn apply_compare(&mut self, left_id: DocumentId, right_id: DocumentId, cx: &mut Context<Self>) {
        let left = self.documents.get(left_id).cloned();
        let right = self.documents.get(right_id).cloned();
        if let (Some(a), Some(b)) = (left, right) {
            self.side_by_side_diff = Some(SideBySideDiffView::new(
                a.title().to_string(),
                b.title().to_string(),
                a.content(),
                b.content(),
            ));
            self.status = StatusMessage::info(format!("正在对比: {} ↔ {}", a.title(), b.title()));
            cx.notify();
        } else {
            self.status = StatusMessage::error("选择的标签页已不存在");
            cx.notify();
        }
    }

    /// 调起插件设置弹窗，按 manifest.settings 生成表单字段。
    fn open_plugin_settings(
        &mut self,
        plugin_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(manifest) = self
            .plugins
            .plugins()
            .into_iter()
            .find(|manifest| manifest.id == plugin_id)
        else {
            self.status = StatusMessage::error(format!("未找到插件: {plugin_id}"));
            cx.notify();
            return;
        };
        let stored = self
            .settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(plugin_id)
            .cloned()
            .unwrap_or_default();
        let mut fields = Vec::new();
        for setting in &manifest.contributes.settings {
            let current = stored
                .get(&setting.key)
                .cloned()
                .unwrap_or_else(|| setting.default.clone());
            let label = setting.label.clone().unwrap_or_else(|| setting.key.clone());
            let kind = setting.kind.clone();
            let is_bool = kind == "boolean" || current.is_boolean();
            if is_bool {
                fields.push(SettingFieldState {
                    key: setting.key.clone(),
                    label,
                    description: setting.description.clone(),
                    kind: "boolean".into(),
                    input: None,
                    bool_value: current.as_bool().unwrap_or(false),
                });
            } else {
                let text = match &current {
                    serde_json::Value::String(value) => value.clone(),
                    other => other.to_string(),
                };
                let secret = kind == "secret";
                let input = cx.new(|cx| {
                    let state = InputState::new(window, cx).default_value(text);
                    if secret {
                        state.masked(true)
                    } else {
                        state
                    }
                });
                fields.push(SettingFieldState {
                    key: setting.key.clone(),
                    label,
                    description: setting.description.clone(),
                    kind,
                    input: Some(input),
                    bool_value: false,
                });
            }
        }
        self.plugin_settings_dialog = Some(PluginSettingsDialog {
            plugin_id: manifest.id.clone(),
            plugin_name: manifest.name.clone(),
            fields,
        });
        cx.notify();
    }

    /// 保存插件设置：校验字段类型、更新内存映射并原子写入 settings.json。
    fn save_plugin_settings(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.plugin_settings_dialog.take() else {
            return;
        };
        let mut values = HashMap::new();
        for field in &dialog.fields {
            let value = if field.kind == "boolean" || field.input.is_none() {
                serde_json::Value::Bool(field.bool_value)
            } else {
                let text = field
                    .input
                    .as_ref()
                    .map(|input| input.read(cx).value().to_string())
                    .unwrap_or_default();
                match field.kind.as_str() {
                    "number" | "integer" => {
                        let trimmed = text.trim();
                        if let Ok(int_value) = trimmed.parse::<i64>() {
                            serde_json::json!(int_value)
                        } else if let Ok(float_value) = trimmed.parse::<f64>() {
                            serde_json::json!(float_value)
                        } else {
                            self.status =
                                StatusMessage::error(format!("设置项 `{}` 需要是数字", field.key));
                            self.plugin_settings_dialog = Some(dialog);
                            cx.notify();
                            return;
                        }
                    }
                    _ => serde_json::Value::String(text),
                }
            };
            values.insert(field.key.clone(), value);
        }
        {
            let mut guard = self
                .settings
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.insert(dialog.plugin_id.clone(), values);
        }
        match self.persist_plugin_settings() {
            Ok(()) => {
                self.status =
                    StatusMessage::success(format!("已保存 {} 的设置", dialog.plugin_name));
            }
            Err(err) => {
                self.status = StatusMessage::error(format!("保存插件设置失败: {err}"));
            }
        }
        cx.notify();
    }

    fn persist_plugin_settings(&self) -> Result<(), String> {
        let map = self
            .settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let bytes = serde_json::to_vec_pretty(&map).map_err(|e| e.to_string())?;
        write_atomic(&self.data_dir.join("settings.json"), &bytes).map_err(|e| e.to_string())
    }

    fn cycle_line_ending(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.documents.active_mut() else {
            return;
        };
        let next = match doc.line_ending() {
            LineEnding::Lf => LineEnding::CrLf,
            LineEnding::CrLf => LineEnding::Cr,
            LineEnding::Cr => LineEnding::Lf,
        };
        doc.set_line_ending(next);
        self.status = StatusMessage::info(format!("换行符已切换为 {}", next.label()));
        self.schedule_autosave(cx);
        cx.notify();
    }

    fn set_active_eol(&mut self, eol: LineEnding, cx: &mut Context<Self>) {
        let Some(doc) = self.documents.active_mut() else {
            return;
        };
        doc.set_line_ending(eol);
        self.status = StatusMessage::info(format!("换行符已切换为 {}", eol.label()));
        self.schedule_autosave(cx);
        cx.notify();
    }

    fn convert_active_encoding(&mut self, name: &str, bom: bool, cx: &mut Context<Self>) {
        let Some(encoding) = encoding_by_name(name) else {
            self.status = StatusMessage::error(format!("未知编码: {name}"));
            cx.notify();
            return;
        };
        let Some(doc) = self.documents.active_mut() else {
            return;
        };
        doc.convert_to_encoding(encoding, bom);
        self.status = StatusMessage::success(format!("保存编码已转换为 {}", encoding.name()));
        self.schedule_autosave(cx);
        cx.notify();
    }

    fn reopen_active_encoding(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(encoding) = encoding_by_name(name) else {
            self.status = StatusMessage::error(format!("未知编码: {name}"));
            cx.notify();
            return;
        };
        let Some(doc) = self.documents.active_mut() else {
            return;
        };
        match doc.reopen_with_encoding(encoding) {
            Ok(()) => {
                self.status = StatusMessage::success(format!("已以 {} 重新解码", encoding.name()));
                self.schedule_autosave(cx);
            }
            Err(err) => self.status = StatusMessage::error(format!("重新打开失败: {err}")),
        }
        cx.notify();
    }

    /// 手动切换当前标签页的语法/文件类型，并同步刷新编辑器高亮。
    fn set_active_syntax(&mut self, syntax: SyntaxId, cx: &mut Context<Self>) {
        let Some(id) = self.documents.active_id() else {
            return;
        };
        let label = syntax.label();
        if let Some(doc) = self.documents.get_mut(id) {
            doc.set_syntax(syntax.clone());
        }
        if let Some(slot) = self.editors.get(&id) {
            let language = syntax.highlighter_language().to_string();
            slot.state
                .update(cx, |state, cx| state.set_highlighter(language, cx));
        }
        self.status = StatusMessage::success(format!("文件类型已切换为 {label}（手动）"));
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// 重新开启自动检测并按当前路径/内容推断文件类型。
    fn auto_detect_syntax(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.documents.active_id() else {
            return;
        };
        let Some(doc) = self.documents.get_mut(id) else {
            return;
        };
        let detected = doc.enable_auto_syntax();
        let label = detected.label();
        if let Some(slot) = self.editors.get(&id) {
            let language = detected.highlighter_language().to_string();
            slot.state
                .update(cx, |state, cx| state.set_highlighter(language, cx));
        }
        self.status = StatusMessage::success(format!("文件类型已自动检测为 {label}"));
        self.schedule_autosave(cx);
        cx.notify();
    }

    fn apply_text_tool(&mut self, tool: &str, cx: &mut Context<Self>) {
        let Some(doc) = self.documents.active() else {
            return;
        };
        let input = doc.content().to_string();
        let (label, result) = match tool {
            "json_format" => ("格式化 JSON", format_json(&input, true, false)),
            "xml_format" => ("格式化 XML", format_xml(&input)),
            "html_format" => ("格式化 HTML", format_html(&input)),
            "sort_lines" => ("排序行", Ok(sort_lines(&input, &SortOptions::default()))),
            "dedupe_lines" => ("行去重", Ok(npx_core::dedupe_lines(&input, true))),
            _ => ("处理文本", Ok(input.clone())),
        };
        match result {
            Ok(output) => {
                if output != input {
                    if let Some(doc) = self.documents.active_mut() {
                        doc.set_content(output);
                    }
                    self.schedule_autosave(cx);
                    self.status = StatusMessage::success(format!("已{label}"));
                } else {
                    self.status = StatusMessage::info("文本无变化");
                }
            }
            Err(err) => self.status = StatusMessage::error(format!("{label}失败: {err}")),
        }
        cx.notify();
    }

    fn reload_plugins(&mut self, cx: &mut Context<Self>) {
        let mut errors = Vec::new();
        for (manifest_text, source) in BUILTIN_PLUGINS {
            match npx_plugin_api::PluginManifest::from_json_str(manifest_text) {
                Ok(manifest) => {
                    if let Err(err) = self
                        .runtime
                        .block_on(self.plugins.load_inline(manifest, source.to_string()))
                    {
                        errors.push(err.to_string());
                    }
                }
                Err(err) => errors.push(err.to_string()),
            }
        }
        let external_plugins_dir = self.data_dir.join("plugins");
        if external_plugins_dir.is_dir() {
            if let Err(err) = self
                .runtime
                .block_on(self.plugins.load_plugins_dir(&external_plugins_dir))
            {
                errors.push(err.to_string());
            }
        }
        self.commands = CommandRegistry::new();
        self.commands.register_builtin_defaults();
        for descriptor in self.plugins.command_descriptors() {
            self.commands.register(descriptor);
        }
        if errors.is_empty() {
            self.status =
                StatusMessage::success(format!("已重载 {} 个插件", self.plugins.plugins().len()));
        } else {
            self.status = StatusMessage::warn(format!("部分插件重载失败: {}", errors.join("; ")));
        }
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 路径对话框 / 插件弹窗 / 命令执行
    // ---------------------------------------------------------------------

    /// 调起平台原生“打开文件”对话框（支持多选），替代手输路径。
    fn open_file_dialog(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("打开文件".into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = receiver.await;
            let _ = weak.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    let count = paths.len();
                    for path in paths {
                        this.open_file_path(path, None, cx);
                    }
                    if count > 1 {
                        this.status = StatusMessage::success(format!("已打开 {count} 个文件"));
                        cx.notify();
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(err)) => {
                    this.status = StatusMessage::error(format!("打开文件对话框失败: {err}"));
                    cx.notify();
                }
                Err(_) => {}
            });
        })
        .detach();
    }

    /// 调起平台原生“另存为”对话框，从当前文档路径或主目录开始。
    fn save_as_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.documents.active_id() {
            self.save_as_dialog_for(id, false, cx);
        }
    }

    /// 为指定文档打开另存为对话框；`close_after` 为真时保存成功后关闭该标签页。
    fn save_as_dialog_for(
        &mut self,
        doc_id: DocumentId,
        close_after: bool,
        cx: &mut Context<Self>,
    ) {
        let (directory, suggested_name) = match self.documents.get(doc_id) {
            Some(doc) => {
                let dir = doc
                    .path()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
                    .or_else(home_dir)
                    .unwrap_or_else(|| PathBuf::from("."));
                let name = doc
                    .path()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("{}.txt", doc.title()));
                (dir, name)
            }
            None => (
                home_dir().unwrap_or_else(|| PathBuf::from(".")),
                "Untitled.txt".into(),
            ),
        };
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested_name));
        cx.spawn(async move |weak, cx| match receiver.await {
            Ok(Ok(Some(path))) => {
                let _ = weak.update(cx, |this, cx| {
                    this.save_as_path_for(doc_id, path, close_after, cx);
                });
            }
            Ok(Ok(None)) => {}
            Ok(Err(err)) => {
                let _ = weak.update(cx, |this, cx| {
                    this.status = StatusMessage::error(format!("另存为对话框失败: {err}"));
                    cx.notify();
                });
            }
            Err(_) => {}
        })
        .detach();
    }

    fn finish_prompt(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_prompt.take() else {
            return;
        };
        let value = if accept {
            Some(self.prompt_input.read(cx).value().to_string())
        } else {
            None
        };
        let _ = pending.reply.send(Ok(value));
        cx.notify();
    }

    fn finish_pick(&mut self, value: Option<String>, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_pick.take() else {
            return;
        };
        let _ = pending.reply.send(Ok(value));
        cx.notify();
    }

    fn resolve_pending_diff(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(proposal) = self.pending_diff.take() else {
            return;
        };
        if !accept {
            let _ = proposal.reply.send(Ok(false));
            cx.notify();
            return;
        }
        let Some(doc) = self.documents.get(proposal.doc_id).cloned() else {
            let _ = proposal.reply.send(Err(HostError::DocumentNotFound(
                proposal.doc_id.to_string(),
            )));
            return;
        };
        if doc.revision() != proposal.expected_revision {
            let _ = proposal.reply.send(Err(HostError::RevisionConflict {
                expected: proposal.expected_revision,
                actual: doc.revision(),
            }));
            self.status = StatusMessage::error("文档已被修改，AI 建议失效");
            cx.notify();
            return;
        }
        let new_content = match proposal.options.scope {
            DiffScope::Document => proposal.new_text.clone(),
            DiffScope::Selection => {
                let Some(selection) = &proposal.selection else {
                    let _ = proposal
                        .reply
                        .send(Err(HostError::InvalidArgument("缺少选区范围".into())));
                    return;
                };
                let mut content = doc.content().to_string();
                if selection.start > selection.end || selection.end > content.len() {
                    let _ = proposal
                        .reply
                        .send(Err(HostError::InvalidArgument("选区范围越界".into())));
                    return;
                }
                if !content.is_char_boundary(selection.start)
                    || !content.is_char_boundary(selection.end)
                {
                    let _ = proposal
                        .reply
                        .send(Err(HostError::InvalidArgument("选区不在字符边界".into())));
                    return;
                }
                content.replace_range(selection.start..selection.end, &proposal.new_text);
                content
            }
        };
        let outcome = self
            .documents
            .get_mut(proposal.doc_id)
            .map(|doc| doc.apply_if_revision(proposal.expected_revision, new_content));
        match outcome {
            Some(Ok(_rev)) => {
                let _ = proposal.reply.send(Ok(true));
                self.status = StatusMessage::success("已应用 Inline Diff 建议");
                self.sync_editors(window, cx);
                self.schedule_autosave(cx);
            }
            Some(Err(err)) => {
                let _ = proposal.reply.send(Err(HostError::RevisionConflict {
                    expected: proposal.expected_revision,
                    actual: doc.revision(),
                }));
                self.status = StatusMessage::error(format!("应用失败: {err}"));
            }
            None => {
                let _ = proposal.reply.send(Err(HostError::DocumentNotFound(
                    proposal.doc_id.to_string(),
                )));
            }
        }
        cx.notify();
    }

    fn execute_command_by_id(
        &mut self,
        id: &str,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let descriptor = self.commands.find(id).cloned();
        let source = descriptor
            .as_ref()
            .map(|d| d.source.clone())
            .unwrap_or(CommandSource::Builtin);
        if let CommandSource::Plugin { plugin_id } = source {
            self.run_plugin_command(&plugin_id, id, cx);
            return;
        }
        if let Some(plugin_id) = id.strip_prefix("plugin.settings.") {
            if let Some(window) = window.as_deref_mut() {
                let plugin_id = plugin_id.to_string();
                self.open_plugin_settings(&plugin_id, window, cx);
            } else {
                self.status = StatusMessage::warn("请从插件菜单打开设置");
                cx.notify();
            }
            return;
        }
        if let Some(key) = id.strip_prefix("syntax.") {
            if key == "auto" {
                self.auto_detect_syntax(cx);
            } else {
                self.set_active_syntax(syntax_from_label(key), cx);
            }
            return;
        }
        match id {
            "file.new" => {
                if let Some(window) = window.as_deref_mut() {
                    self.new_tab(window, cx);
                } else {
                    self.documents.new_untitled();
                    cx.notify();
                }
            }
            "file.open" => self.open_file_dialog(cx),
            "file.clear_recent" => self.clear_recent_files(cx),
            "file.save" => {
                if let Some(window) = window.as_deref_mut() {
                    self.save_active(window, cx);
                }
            }
            "file.save_as" => self.save_as_dialog(cx),
            "tab.close" => self.close_active_tab(cx),
            "edit.find" => {
                if let Some(window) = window.as_deref_mut() {
                    self.toggle_find(window, cx);
                } else {
                    self.find.visible = !self.find.visible;
                    cx.notify();
                }
            }
            "edit.command_palette" => {
                self.palette.visible = !self.palette.visible;
                if self.palette.visible {
                    if let Some(window) = window {
                        self.palette.input.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        });
                    }
                }
                cx.notify();
            }
            "edit.line_ending" => self.cycle_line_ending(cx),
            "edit.find_next" => {
                if let Some(window) = window {
                    self.find_next(window, cx);
                }
            }
            "edit.replace_all" => self.replace_all_in_active(cx),
            "edit.eol_lf" => self.set_active_eol(LineEnding::Lf, cx),
            "edit.eol_crlf" => self.set_active_eol(LineEnding::CrLf, cx),
            "edit.eol_cr" => self.set_active_eol(LineEnding::Cr, cx),
            "edit.convert_utf8" => self.convert_active_encoding("utf-8", false, cx),
            "edit.convert_gbk" => self.convert_active_encoding("gbk", false, cx),
            "edit.convert_utf16le" => self.convert_active_encoding("utf-16le", true, cx),
            "edit.reopen_utf8" => self.reopen_active_encoding("utf-8", cx),
            "edit.reopen_gbk" => self.reopen_active_encoding("gbk", cx),
            "edit.reopen_utf16le" => self.reopen_active_encoding("utf-16le", cx),
            "tools.json_format" => self.apply_text_tool("json_format", cx),
            "tools.xml_format" => self.apply_text_tool("xml_format", cx),
            "tools.html_format" => self.apply_text_tool("html_format", cx),
            "tools.sort_lines" => self.apply_text_tool("sort_lines", cx),
            "tools.dedupe_lines" => self.apply_text_tool("dedupe_lines", cx),
            "view.markdown_source" => self.set_markdown_view_mode(MarkdownViewMode::Source, cx),
            "view.markdown_preview" => self.set_markdown_view_mode(MarkdownViewMode::Preview, cx),
            "view.markdown_split" => self.set_markdown_view_mode(MarkdownViewMode::Split, cx),
            "diff.compare_tabs" => self.compare_tabs(cx),
            "plugins.reload" => self.reload_plugins(cx),
            other => {
                self.status = StatusMessage::warn(format!("未知命令: {other}"));
                cx.notify();
            }
        }
    }

    fn run_plugin_command(&mut self, plugin_id: &str, command_id: &str, cx: &mut Context<Self>) {
        let Some(doc_id) = self.documents.active_id() else {
            self.status = StatusMessage::warn("没有活动文档");
            cx.notify();
            return;
        };
        let revision = self
            .documents
            .get(doc_id)
            .map(|d| d.revision())
            .unwrap_or(0);
        let title = self
            .commands
            .find(command_id)
            .map(|d| d.title.clone())
            .unwrap_or_else(|| command_id.to_string());
        let manager = self.plugins.clone();
        let tx = self.request_tx.clone();
        let command_id_owned = command_id.to_string();
        let plugin_id_owned = plugin_id.to_string();
        self.status = StatusMessage::info(format!("正在执行插件命令: {title}"));
        self.runtime.spawn(async move {
            let result = manager
                .execute_command(&plugin_id_owned, &command_id_owned, doc_id, revision)
                .await;
            let (message, level, is_error) = match result {
                Ok(()) => (format!("完成: {title}"), ToastLevel::Info, false),
                Err(err) => (format!("插件错误: {err}"), ToastLevel::Error, true),
            };
            let _ = tx.send(BridgeRequest::PluginFinished {
                message,
                level,
                is_error,
            });
        });
        cx.notify();
    }

    /// 处理来自插件运行时的桥接请求（仅在 GPUI 主线程的 render 中调用）。
    fn drain_bridge_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(req) = self.pending_requests.pop_front() {
            match req {
                BridgeRequest::GetText { doc_id, reply } => {
                    let result = self
                        .documents
                        .get(doc_id)
                        .map(|d| d.content().to_string())
                        .ok_or_else(|| HostError::DocumentNotFound(doc_id.to_string()));
                    let _ = reply.send(result);
                }
                BridgeRequest::GetSelection { doc_id, reply } => {
                    let selection = self.selection_for_doc(doc_id, cx);
                    let _ = reply.send(Ok(selection));
                }
                BridgeRequest::ReplaceSelection {
                    doc_id,
                    expected_revision,
                    text,
                    reply,
                } => {
                    let content = match self.documents.get(doc_id) {
                        Some(doc) => doc.content().to_string(),
                        None => {
                            let _ =
                                reply.send(Err(HostError::DocumentNotFound(doc_id.to_string())));
                            continue;
                        }
                    };
                    let Some(doc) = self.documents.get(doc_id) else {
                        let _ = reply.send(Err(HostError::DocumentNotFound(doc_id.to_string())));
                        continue;
                    };
                    let actual_revision = doc.revision();
                    if actual_revision != expected_revision {
                        let _ = reply.send(Err(HostError::RevisionConflict {
                            expected: expected_revision,
                            actual: actual_revision,
                        }));
                        continue;
                    }
                    let range = self.selection_range_for_doc(doc_id, cx);
                    if range.start > range.end
                        || range.end > content.len()
                        || !content.is_char_boundary(range.start)
                        || !content.is_char_boundary(range.end)
                    {
                        let _ = reply.send(Err(HostError::InvalidArgument("选区范围非法".into())));
                        continue;
                    }
                    let mut next = content;
                    next.replace_range(range, &text);
                    let new_rev = self
                        .documents
                        .get_mut(doc_id)
                        .unwrap()
                        .apply_if_revision(expected_revision, next);
                    match new_rev {
                        Ok(rev) => {
                            let _ = reply.send(Ok(rev));
                            self.schedule_autosave(cx);
                        }
                        Err(err) => {
                            let actual = match err {
                                npx_core::CoreError::RevisionConflict { actual, .. } => actual,
                                _ => actual_revision,
                            };
                            let _ = reply.send(Err(HostError::RevisionConflict {
                                expected: expected_revision,
                                actual,
                            }));
                        }
                    }
                }
                BridgeRequest::ReplaceAll {
                    doc_id,
                    expected_revision,
                    text,
                    reply,
                } => {
                    let outcome = self
                        .documents
                        .get_mut(doc_id)
                        .ok_or_else(|| HostError::DocumentNotFound(doc_id.to_string()))
                        .and_then(|doc| {
                            doc.apply_if_revision(expected_revision, text).map_err(
                                |err| match err {
                                    npx_core::CoreError::RevisionConflict { expected, actual } => {
                                        HostError::RevisionConflict { expected, actual }
                                    }
                                    other => HostError::Internal(other.to_string()),
                                },
                            )
                        });
                    if outcome.is_ok() {
                        self.schedule_autosave(cx);
                    }
                    let _ = reply.send(outcome);
                }
                BridgeRequest::ProposeDiff {
                    doc_id,
                    expected_revision,
                    new_text,
                    options,
                    reply,
                } => {
                    if self.has_modal_open() {
                        self.pending_requests
                            .push_front(BridgeRequest::ProposeDiff {
                                doc_id,
                                expected_revision,
                                new_text,
                                options,
                                reply,
                            });
                        break;
                    }
                    let Some(doc) = self.documents.get(doc_id).cloned() else {
                        let _ = reply.send(Err(HostError::DocumentNotFound(doc_id.to_string())));
                        continue;
                    };
                    if doc.revision() != expected_revision {
                        let _ = reply.send(Err(HostError::RevisionConflict {
                            expected: expected_revision,
                            actual: doc.revision(),
                        }));
                        continue;
                    }
                    let selection = self.selection_for_doc(doc_id, cx);
                    let preview = match options.scope {
                        DiffScope::Document => diff_texts(doc.content(), &new_text),
                        DiffScope::Selection => {
                            let old = doc
                                .content()
                                .get(selection.start..selection.end)
                                .unwrap_or("");
                            diff_texts(old, &new_text)
                        }
                    };
                    self.pending_diff = Some(PendingDiffProposal {
                        doc_id,
                        expected_revision,
                        new_text,
                        options,
                        selection: Some(selection),
                        preview,
                        reply,
                    });
                }
                BridgeRequest::OpenNewTab {
                    content,
                    options,
                    reply,
                } => {
                    let id = self.documents.new_untitled();
                    if let Some(doc) = self.documents.get_mut(id) {
                        if let Some(title) = options.title.clone() {
                            doc.set_title(title);
                        }
                        if let Some(syntax) = options.syntax.as_deref() {
                            doc.set_syntax(syntax_from_label(syntax));
                        }
                        doc.set_content(content);
                    }
                    self.side_by_side_diff = None;
                    let _ = reply.send(Ok(id.to_string()));
                    self.schedule_autosave(cx);
                }
                BridgeRequest::OpenSideBySideDiff {
                    left,
                    right,
                    options,
                    reply,
                } => {
                    self.side_by_side_diff = Some(SideBySideDiffView::new(
                        options.left_title.unwrap_or_else(|| "左侧".into()),
                        options.right_title.unwrap_or_else(|| "右侧".into()),
                        &left,
                        &right,
                    ));
                    let _ = reply.send(Ok(()));
                }
                BridgeRequest::Prompt { options, reply } => {
                    if self.has_modal_open() {
                        self.pending_requests
                            .push_front(BridgeRequest::Prompt { options, reply });
                        break;
                    }
                    let default_value = options.default_value.clone().unwrap_or_default();
                    self.prompt_input.update(cx, |input, cx| {
                        input.set_value(default_value, window, cx);
                        input.focus(window, cx);
                    });
                    self.pending_prompt = Some(PendingPrompt { options, reply });
                }
                BridgeRequest::Pick { options, reply } => {
                    if self.has_modal_open() {
                        self.pending_requests
                            .push_front(BridgeRequest::Pick { options, reply });
                        break;
                    }
                    self.pending_pick = Some(PendingPick { options, reply });
                }
                BridgeRequest::Toast { message, level } => {
                    self.status = StatusMessage {
                        text: message,
                        level,
                    };
                }
                BridgeRequest::PluginFinished {
                    message,
                    level,
                    is_error: _,
                } => {
                    self.status = StatusMessage {
                        text: message,
                        level,
                    };
                }
            }
        }
    }

    fn selection_range_for_doc(&self, doc_id: DocumentId, cx: &App) -> std::ops::Range<usize> {
        self.editors
            .get(&doc_id)
            .map(|slot| slot.state.read(cx).selected_range())
            .unwrap_or(0..0)
    }

    fn selection_for_doc(&self, doc_id: DocumentId, cx: &App) -> Selection {
        let range = self.selection_range_for_doc(doc_id, cx);
        let text = self
            .documents
            .get(doc_id)
            .and_then(|doc| doc.content().get(range.clone()).map(str::to_string))
            .unwrap_or_default();
        Selection {
            text,
            start: range.start,
            end: range.end,
        }
    }

    // ---------------------------------------------------------------------
    // Action handlers
    // ---------------------------------------------------------------------

    fn on_new_tab(&mut self, _: &NewTabAction, window: &mut Window, cx: &mut Context<Self>) {
        self.new_tab(window, cx);
    }

    fn on_open_file(&mut self, _: &OpenFileAction, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_file_dialog(cx);
    }

    fn on_save_file(&mut self, _: &SaveFileAction, window: &mut Window, cx: &mut Context<Self>) {
        self.save_active(window, cx);
    }

    fn on_save_file_as(
        &mut self,
        _: &SaveFileAsAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_as_dialog(cx);
    }

    fn on_close_tab(&mut self, _: &CloseTabAction, _window: &mut Window, cx: &mut Context<Self>) {
        self.close_active_tab(cx);
    }

    fn on_toggle_find(
        &mut self,
        _: &ToggleFindAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_find(window, cx);
    }

    fn on_toggle_palette(
        &mut self,
        _: &TogglePaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette.visible = !self.palette.visible;
        if self.palette.visible {
            self.palette.input.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn on_toggle_sidebar(
        &mut self,
        _: &ToggleSidebarAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_sidebar = !self.show_sidebar;
        cx.notify();
    }

    fn on_toggle_markdown(
        &mut self,
        _: &ToggleMarkdownPreviewAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_markdown_preview(cx);
    }

    fn on_compare_tabs(
        &mut self,
        _: &CompareTabsAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.compare_tabs(cx);
    }

    fn on_reload_plugins(
        &mut self,
        _: &ReloadPluginsAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_plugins(cx);
    }

    fn on_next_tab(&mut self, _: &NextTabAction, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(true, window, cx);
    }

    fn on_prev_tab(&mut self, _: &PrevTabAction, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(false, window, cx);
    }

    fn on_find_next(&mut self, _: &FindNextAction, window: &mut Window, cx: &mut Context<Self>) {
        self.find_next(window, cx);
    }

    fn on_replace_all(
        &mut self,
        _: &ReplaceAllAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_all_in_active(cx);
    }

    fn on_show_about(&mut self, _: &ShowAboutAction, _window: &mut Window, cx: &mut Context<Self>) {
        self.show_about = true;
        cx.notify();
    }

    /// 持久化“自动检查更新”开关。
    fn persist_updater_config(&mut self) {
        let config = updater::UpdaterConfig {
            auto_check: self.updater_auto_check,
        };
        if let Err(err) = updater::save_updater_config(&self.data_dir, &config) {
            self.status = StatusMessage::error(format!("保存更新设置失败: {err}"));
        }
    }

    /// 触发一次异步更新检查；正在检查时忽略重复请求。
    fn trigger_update_check(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(self.update_state, UpdateState::Checking) {
            return;
        }
        self.update_state = UpdateState::Checking;
        let tx = self.update_tx.clone();
        let current = env!("CARGO_PKG_VERSION").to_string();
        self.runtime.spawn(async move {
            let result = updater::check_for_update(&current).await;
            let _ = tx.send(UpdateCheckMessage { manual, result });
        });
        cx.notify();
    }

    /// 处理后台更新检查结果并更新状态栏与关于弹窗状态。
    fn handle_update_check_message(&mut self, message: UpdateCheckMessage, cx: &mut Context<Self>) {
        match message.result {
            Ok(updater::UpdateCheckOutcome::Available(info)) => {
                let version = info.version.clone();
                self.status = StatusMessage::info(format!(
                    "发现新版本 v{version}，可在“帮助 → 关于 NotepadX”中查看并下载"
                ));
                self.update_state = UpdateState::Available(info);
            }
            Ok(updater::UpdateCheckOutcome::UpToDate { latest }) => {
                if message.manual {
                    self.status = StatusMessage::info(format!("当前已是最新版本 (v{latest})"));
                }
                self.update_state = UpdateState::UpToDate { latest };
            }
            Err(err) => {
                if message.manual {
                    self.status = StatusMessage::error(format!("检查更新失败: {err}"));
                }
                self.update_state = UpdateState::Failed(err);
            }
        }
        cx.notify();
    }

    fn on_run_command(&mut self, action: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        let id = action.id.clone();
        self.execute_command_by_id(&id, Some(window), cx);
    }

    fn on_open_recent_file(
        &mut self,
        action: &OpenRecentFile,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_recent_file(PathBuf::from(&action.path), cx);
    }

    fn on_quit(&mut self, _: &QuitAction, _window: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    // ---------------------------------------------------------------------
    // Render helpers
    // ---------------------------------------------------------------------

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_title = self
            .documents
            .active()
            .map(|d| format!("{}{}", d.title(), if d.is_dirty() { " ●" } else { "" }))
            .unwrap_or_else(|| "NotepadX".into());
        let available_update = match &self.update_state {
            UpdateState::Available(info) => Some((
                info.version.clone(),
                info.download_url.clone(),
                info.release_url.clone(),
            )),
            _ => None,
        };
        TitleBar::new().child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .px_2()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(img("icons/app-logo.png").size(px(18.)).rounded(px(4.)))
                        .child(
                            Label::new("NotePadX")
                                .text_sm()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD),
                        )
                        .child(div().w(px(1.)).h(px(14.)).bg(cx.theme().border))
                        .child(
                            Label::new(active_title)
                                .text_sm()
                                .text_color(cx.theme().foreground),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .when(self.portable, |this| {
                            this.child(
                                Label::new("Portable")
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                        })
                        .when_some(
                            available_update,
                            |this, (version, download_url, release_url)| {
                                let target = if download_url.is_empty() {
                                    release_url
                                } else {
                                    download_url
                                };
                                this.child(
                                    Button::new("titlebar-update")
                                        .ghost()
                                        .compact()
                                        .icon(IconName::Download)
                                        .text_color(cx.theme().success)
                                        .tooltip(format!("发现新版本 v{version}，点击下载"))
                                        .on_click(cx.listener(move |_this, _, _window, cx| {
                                            cx.open_url(&target);
                                        })),
                                )
                            },
                        )
                        .child(
                            Label::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                ),
        )
    }

    fn render_menu_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // macOS 使用系统顶部菜单栏（App::set_menus），窗口内不再重复绘制菜单行。
        let specs = if cfg!(target_os = "macos") {
            Vec::new()
        } else {
            menus::menu_specs(&self.plugins.plugins(), &self.recent_files)
        };
        let has_menu_buttons = !specs.is_empty();
        let active_is_markdown = self
            .documents
            .active()
            .map(|doc| matches!(doc.syntax(), SyntaxId::Markdown))
            .unwrap_or(false);
        let active_markdown_mode = self
            .documents
            .active()
            .map(|doc| doc.markdown_view_mode())
            .unwrap_or_default();
        let menu_buttons: Vec<AnyElement> = specs
            .into_iter()
            .map(|spec| {
                let label = spec.label;
                let entries = spec.entries;
                Button::new(format!("menubar-{label}"))
                    .ghost()
                    .compact()
                    .label(label)
                    .dropdown_menu(move |menu, window, cx| {
                        menus::apply_popup_menu(menu, &entries, window, cx)
                    })
                    .into_any_element()
            })
            .collect();

        let icon_btn = |id: &'static str, icon: IconName, tip: &'static str| {
            Button::new(id).ghost().compact().icon(icon).tooltip(tip)
        };
        let divider = || {
            div()
                .w(px(1.))
                .h(px(16.))
                .flex_none()
                .mx_1()
                .bg(cx.theme().border)
        };

        h_flex()
            .w_full()
            .h(px(34.))
            .flex_none()
            .items_center()
            .px_2()
            .gap_0p5()
            .bg(cx.theme().background)
            .border_b_1()
            .border_color(cx.theme().border)
            .children(menu_buttons)
            .when(has_menu_buttons, |this| this.child(divider()))
            .child(
                icon_btn("tb-new", IconName::FilePlus, "新建 (Ctrl/Cmd+N)")
                    .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
            )
            .child(
                icon_btn("tb-open", IconName::FolderOpen, "打开 (Ctrl/Cmd+O)")
                    .on_click(cx.listener(|this, _, _window, cx| this.open_file_dialog(cx))),
            )
            .child(
                icon_btn("tb-save", IconName::Save, "保存 (Ctrl/Cmd+S)")
                    .on_click(cx.listener(|this, _, window, cx| this.save_active(window, cx))),
            )
            .child(divider())
            .child(
                icon_btn("tb-find", IconName::Search, "查找/替换 (Ctrl/Cmd+F)")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_find(window, cx))),
            )
            .child(
                icon_btn(
                    "tb-palette",
                    IconName::Command,
                    "命令面板 (Ctrl/Cmd+Shift+P)",
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.palette.visible = !this.palette.visible;
                    if this.palette.visible {
                        this.palette.input.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        });
                    }
                    cx.notify();
                })),
            )
            .child(divider())
            .child(
                icon_btn("tb-diff", IconName::FileDiff, "对比两个标签页")
                    .on_click(cx.listener(|this, _, _window, cx| this.compare_tabs(cx))),
            )
            .when(active_is_markdown, |this| {
                this.child(
                    icon_btn("tb-md-source", IconName::Code, "Markdown: 源码模式")
                        .selected(active_markdown_mode == MarkdownViewMode::Source)
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.set_markdown_view_mode(MarkdownViewMode::Source, cx)
                        })),
                )
                .child(
                    icon_btn("tb-md-preview", IconName::Eye, "Markdown: 预览模式")
                        .selected(active_markdown_mode == MarkdownViewMode::Preview)
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.set_markdown_view_mode(MarkdownViewMode::Preview, cx)
                        })),
                )
                .child(
                    icon_btn(
                        "tb-md-split",
                        IconName::Columns2,
                        "Markdown: 分栏模式（可拖动分隔条）",
                    )
                    .selected(active_markdown_mode == MarkdownViewMode::Split)
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.set_markdown_view_mode(MarkdownViewMode::Split, cx)
                    })),
                )
            })
            .child(
                icon_btn("tb-sidebar", IconName::PanelLeft, "显示/隐藏侧边栏")
                    .selected(self.show_sidebar)
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.show_sidebar = !this.show_sidebar;
                        cx.notify();
                    })),
            )
            .child(divider())
            .child(
                icon_btn("tb-reload", IconName::RefreshCw, "重载插件")
                    .on_click(cx.listener(|this, _, _window, cx| this.reload_plugins(cx))),
            )
            .child(div().flex_1())
            .child(
                Label::new(format!("{} 个插件", self.plugins.plugins().len()))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_id = self.documents.active_id();
        let mut doc_buttons = Vec::new();
        for id in self.documents.order().to_vec() {
            if let Some(doc) = self.documents.get(id) {
                let is_active = Some(id) == active_id;
                let label = format!("{}{}", doc.title(), if doc.is_dirty() { "  ●" } else { "" });
                doc_buttons.push(
                    div()
                        .w_full()
                        .rounded(px(6.))
                        .when(is_active, |this| this.bg(cx.theme().list_active))
                        .child(
                            Button::new(format!("side-tab-{}", id.0))
                                .ghost()
                                .compact()
                                .w_full()
                                .justify_start()
                                .icon(IconName::FileText)
                                .label(label)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let idx = this
                                        .documents
                                        .order()
                                        .iter()
                                        .position(|x| *x == id)
                                        .unwrap_or(0);
                                    this.activate_tab_index(idx, window, cx);
                                })),
                        )
                        .into_any_element(),
                );
            }
        }

        let outline = self
            .documents
            .active()
            .filter(|d| matches!(d.syntax(), SyntaxId::Markdown))
            .map(|d| extract_outline(d.content()))
            .unwrap_or_default();
        let outline_elements: Vec<AnyElement> = outline
            .iter()
            .map(|heading| {
                let line = heading.line.saturating_sub(1) as u32;
                Button::new(format!("outline-{}", heading.line))
                    .ghost()
                    .compact()
                    .w_full()
                    .justify_start()
                    .label(outline_label(heading))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let Some(id) = this.documents.active_id() else {
                            return;
                        };
                        if let Some(slot) = this.editors.get(&id) {
                            slot.state.update(cx, |state, cx| {
                                state.set_cursor_position(Position::new(line, 0), window, cx);
                            });
                        }
                    }))
                    .into_any_element()
            })
            .collect();

        let plugin_elements: Vec<AnyElement> = self
            .plugins
            .plugins()
            .into_iter()
            .map(|manifest| {
                Label::new(format!("• {}  {}", manifest.name, manifest.version))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .into_any_element()
            })
            .collect();

        v_flex()
            .id("sidebar-scroll")
            .w(px(240.))
            .h_full()
            .flex_none()
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .bg(cx.theme().sidebar)
            .overflow_y_scroll()
            .child(
                Label::new("文档")
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .mt_3()
                    .mx_3()
                    .mb_1(),
            )
            .child(v_flex().w_full().px_2().gap(px(2.)).children(doc_buttons))
            .when(!outline_elements.is_empty(), |this| {
                this.child(
                    Label::new("大纲")
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground)
                        .mt_4()
                        .mx_3()
                        .mb_1(),
                )
                .child(
                    v_flex()
                        .w_full()
                        .px_2()
                        .gap(px(1.))
                        .children(outline_elements),
                )
            })
            .child(
                Label::new("插件")
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .mt_4()
                    .mx_3()
                    .mb_1(),
            )
            .child(
                v_flex()
                    .w_full()
                    .px_3()
                    .pb_4()
                    .gap_1()
                    .children(plugin_elements),
            )
    }

    fn render_find_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.find.status.clone().unwrap_or_default();
        h_flex()
            .w_full()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                Input::new(&self.find.search_input)
                    .w(px(240.))
                    .small()
                    .cleanable(true)
                    .prefix(IconName::Search),
            )
            .child(
                Input::new(&self.find.replace_input)
                    .w(px(210.))
                    .small()
                    .cleanable(true),
            )
            .child(
                Checkbox::new("find-case")
                    .label("Aa")
                    .checked(self.find.case_sensitive)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.find.case_sensitive = *checked;
                        this.refresh_find_status(cx);
                    })),
            )
            .child(
                Checkbox::new("find-word")
                    .label("全词")
                    .checked(self.find.whole_word)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.find.whole_word = *checked;
                        this.refresh_find_status(cx);
                    })),
            )
            .child(
                Checkbox::new("find-regex")
                    .label(".*")
                    .checked(self.find.regex)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.find.regex = *checked;
                        this.refresh_find_status(cx);
                    })),
            )
            .child(
                Button::new("find-next")
                    .ghost()
                    .compact()
                    .label("下一个")
                    .on_click(cx.listener(|this, _, window, cx| this.find_next(window, cx))),
            )
            .child(
                Button::new("find-replace-all")
                    .ghost()
                    .compact()
                    .label("全部替换")
                    .on_click(cx.listener(|this, _, _window, cx| this.replace_all_in_active(cx))),
            )
            .when(!status.is_empty(), |this| {
                this.child(
                    Label::new(status)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("find-close")
                    .ghost()
                    .compact()
                    .icon(IconName::X)
                    .tooltip("关闭查找")
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.find.visible = false;
                        cx.notify();
                    })),
            )
    }

    fn render_editor_area(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(doc_id) = self.documents.active_id() else {
            return div().size_full().child("没有打开的文档").into_any_element();
        };
        let Some(doc) = self.documents.get(doc_id) else {
            return div().size_full().child("没有打开的文档").into_any_element();
        };
        // 非 Markdown 文档始终只渲染源码编辑器；Markdown 模式来自当前标签自身。
        let mode = if matches!(doc.syntax(), SyntaxId::Markdown) {
            doc.markdown_view_mode()
        } else {
            MarkdownViewMode::Source
        };
        let content = doc.content().to_string();
        let Some(slot) = self.editors.get(&doc_id) else {
            return div()
                .size_full()
                .p_4()
                .child("正在初始化编辑器...")
                .into_any_element();
        };
        let editor_pane = div()
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_hidden()
            .bg(cx.theme().background)
            .child({
                let menu_state = slot.state.clone();
                Editor::new(&slot.state)
                    .bordered(false)
                    .size_full()
                    .gutter_style(
                        GutterStyle::default()
                            .with_line_number_color(cx.theme().muted_foreground)
                            .with_active_line_number_color(cx.theme().foreground)
                            .with_line_number_font_size(px(12.)),
                    )
                    .context_menu(move |menu, _window, cx| {
                        build_editor_context_menu(&menu_state, menu, cx)
                    })
            });

        let outer = h_flex()
            .w_full()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .items_stretch()
            .overflow_hidden();
        match mode {
            MarkdownViewMode::Source => outer
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .min_w(px(0.))
                        .min_h(px(0.))
                        .child(editor_pane),
                )
                .into_any_element(),
            MarkdownViewMode::Preview => outer
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .min_w(px(0.))
                        .min_h(px(0.))
                        .child(self.render_markdown_preview_pane(doc_id, &content, false, cx)),
                )
                .into_any_element(),
            MarkdownViewMode::Split => {
                let split_state = self.markdown_split_states.get(&doc_id);
                match split_state {
                    Some(split_state) => outer
                        .child(
                            div().flex_1().h_full().min_w(px(0.)).min_h(px(0.)).child(
                                // 使用 gpui-component 的可拖动分隔条；每个标签页各自记录拖动比例。
                                h_resizable("markdown-split")
                                    .with_state(split_state)
                                    .child(
                                        resizable_panel()
                                            .size(px(550.))
                                            .size_range(px(240.)..px(4000.))
                                            .child(
                                                div()
                                                    .size_full()
                                                    .min_w(px(0.))
                                                    .min_h(px(0.))
                                                    .overflow_hidden()
                                                    .child(editor_pane),
                                            ),
                                    )
                                    .child(
                                        resizable_panel()
                                            .size(px(450.))
                                            .size_range(px(200.)..px(4000.))
                                            .child(self.render_markdown_preview_pane(
                                                doc_id, &content, true, cx,
                                            )),
                                    ),
                            ),
                        )
                        .into_any_element(),
                    None => outer
                        .child(
                            div()
                                .flex_1()
                                .h_full()
                                .min_w(px(0.))
                                .min_h(px(0.))
                                .child(editor_pane),
                        )
                        .into_any_element(),
                }
            }
        }
    }

    /// 渲染只读的 Markdown 预览窗格；`bordered` 在分栏时绘制左侧分隔线。
    fn render_markdown_preview_pane(
        &self,
        doc_id: DocumentId,
        content: &str,
        bordered: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        v_flex()
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_hidden()
            .bg(cx.theme().sidebar)
            .when(bordered, |this| {
                this.border_l_1().border_color(cx.theme().border)
            })
            .child(
                div()
                    .id("markdown-preview-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .px(px(24.))
                    .py(px(16.))
                    .child(preview_element(format!("md-preview-{doc_id}"), content)),
            )
            .into_any_element()
    }

    fn render_diff_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(diff) = &self.side_by_side_diff else {
            return div().into_any_element();
        };
        v_flex()
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Label::new(format!(
                            "并排 Diff: {} ↔ {}   {}",
                            diff.left_title,
                            diff.right_title,
                            stats_text(&diff.result)
                        ))
                        .text_sm(),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("reselect-diff")
                                    .ghost()
                                    .compact()
                                    .label("重新选择")
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.compare_tabs(cx);
                                    })),
                            )
                            .child(
                                Button::new("close-diff")
                                    .ghost()
                                    .compact()
                                    .icon(IconName::X)
                                    .tooltip("关闭对比")
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.side_by_side_diff = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("side-diff-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_scroll()
                    .p_2()
                    .child(
                        v_flex()
                            .w_full()
                            .child(
                                h_flex()
                                    .w_full()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(div().w(px(40.)).child("#"))
                                    .child(div().flex_1().px_1().child(diff.left_title.clone()))
                                    .child(div().w(px(40.)).child("#"))
                                    .child(div().flex_1().px_1().child(diff.right_title.clone())),
                            )
                            .child(render_diff_rows(&diff.result, cx)),
                    ),
            )
            .into_any_element()
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_id = self.documents.active_id();
        let cursor = active_id
            .and_then(|id| self.editors.get(&id))
            .map(|slot| slot.state.read(cx).cursor_position())
            .map(|p| format!("Ln {}, Col {}", p.line + 1, p.character + 1))
            .unwrap_or_else(|| "Ln -, Col -".into());
        let (encoding, bom, eol, syntax, dirty) = self
            .documents
            .active()
            .map(|d| {
                let syntax_label = if d.is_auto_syntax() {
                    format!("{} · 自动", d.syntax().label())
                } else {
                    d.syntax().label()
                };
                (
                    d.encoding().name().to_string(),
                    if d.bom() { "BOM" } else { "无 BOM" },
                    d.line_ending().label(),
                    syntax_label,
                    if d.is_dirty() {
                        "已修改"
                    } else {
                        "已保存"
                    },
                )
            })
            .unwrap_or_else(|| {
                (
                    "UTF-8".into(),
                    "无 BOM",
                    "LF",
                    "Plain Text · 自动".into(),
                    "已保存",
                )
            });
        let status_text = self.status.text.clone();
        let status_color = match self.status.level {
            ToastLevel::Error => cx.theme().danger,
            ToastLevel::Warn => cx.theme().warning,
            ToastLevel::Success => cx.theme().success,
            ToastLevel::Info => cx.theme().muted_foreground,
        };
        StatusBar::new()
            .left(Label::new(cursor).text_xs())
            .left(Label::new("·").text_xs().text_color(cx.theme().border))
            .left(Label::new(syntax).text_xs())
            .child(Label::new(status_text).text_xs().text_color(status_color))
            .right(Label::new(format!("{encoding} ({bom})")).text_xs())
            .right(Label::new(eol).text_xs())
            .right(Label::new(dirty).text_xs())
            .right(Label::new(format!("插件 {}", self.plugins.plugins().len())).text_xs())
            .when(self.portable, |this| {
                this.right(Label::new("Portable").text_xs())
            })
    }

    fn render_overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut layers = Vec::new();
        let backdrop = || {
            h_flex()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000066))
                .occlude()
        };
        let modal_panel = |cx: &mut Context<Self>, width: f32| {
            v_flex()
                .w(px(width))
                .gap_4()
                .p_5()
                .rounded(px(12.))
                .bg(cx.theme().popover)
                .text_color(cx.theme().popover_foreground)
                .border_1()
                .border_color(cx.theme().border)
                .shadow_lg()
        };

        if let Some(dialog) = &self.compare_dialog {
            let left_sel = dialog.left;
            let right_sel = dialog.right;
            let docs: Vec<(DocumentId, String)> = self
                .documents
                .iter()
                .map(|doc| {
                    (
                        doc.id(),
                        format!("{}{}", doc.title(), if doc.is_dirty() { " ●" } else { "" }),
                    )
                })
                .collect();
            let mut left_col = v_flex().w_full().gap(px(2.));
            let mut right_col = v_flex().w_full().gap(px(2.));
            for (id, label) in &docs {
                let id_copy = *id;
                let left_selected = id_copy == left_sel;
                left_col = left_col.child(
                    h_flex()
                        .id(format!("cmp-left-{}", id_copy.0))
                        .w_full()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .when(left_selected, |this| this.bg(cx.theme().list_active))
                        .child(Label::new(label.clone()).text_sm())
                        .when(left_selected, |this| {
                            this.child(
                                Label::new("左侧")
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                        })
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            if let Some(dialog) = this.compare_dialog.as_mut() {
                                if dialog.right == id_copy && dialog.left != id_copy {
                                    dialog.right = dialog.left;
                                }
                                dialog.left = id_copy;
                                cx.notify();
                            }
                        })),
                );
                let right_selected = id_copy == right_sel;
                right_col = right_col.child(
                    h_flex()
                        .id(format!("cmp-right-{}", id_copy.0))
                        .w_full()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .when(right_selected, |this| this.bg(cx.theme().list_active))
                        .child(Label::new(label.clone()).text_sm())
                        .when(right_selected, |this| {
                            this.child(
                                Label::new("右侧")
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                        })
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            if let Some(dialog) = this.compare_dialog.as_mut() {
                                if dialog.left == id_copy && dialog.right != id_copy {
                                    dialog.left = dialog.right;
                                }
                                dialog.right = id_copy;
                                cx.notify();
                            }
                        })),
                );
            }
            let panel = modal_panel(cx, 720.)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(Label::new("选择要对比的标签页").text_lg())
                        .child(
                            Button::new("cmp-close")
                                .ghost()
                                .compact()
                                .icon(IconName::X)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.compare_dialog = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap_4()
                        .items_start()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap_1()
                                .child(
                                    Label::new("左侧")
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                )
                                .child(
                                    div()
                                        .id("cmp-left-list")
                                        .w_full()
                                        .max_h(px(300.))
                                        .overflow_y_scroll()
                                        .child(left_col),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap_1()
                                .child(
                                    Label::new("右侧")
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                )
                                .child(
                                    div()
                                        .id("cmp-right-list")
                                        .w_full()
                                        .max_h(px(300.))
                                        .overflow_y_scroll()
                                        .child(right_col),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(Button::new("cmp-swap").ghost().label("交换左右").on_click(
                            cx.listener(|this, _, _window, cx| {
                                if let Some(dialog) = this.compare_dialog.as_mut() {
                                    std::mem::swap(&mut dialog.left, &mut dialog.right);
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(Button::new("cmp-cancel").ghost().label("取消").on_click(
                                    cx.listener(|this, _, _window, cx| {
                                        this.compare_dialog = None;
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    Button::new("cmp-start")
                                        .primary()
                                        .label("开始对比")
                                        .on_click(cx.listener(|this, _, _window, cx| {
                                            if let Some(dialog) = this.compare_dialog.take() {
                                                this.apply_compare(dialog.left, dialog.right, cx);
                                            }
                                        })),
                                ),
                        ),
                );
            layers.push(backdrop().child(panel).into_any_element());
        }

        if let Some(dialog) = &self.plugin_settings_dialog {
            let plugin_name = dialog.plugin_name.clone();
            let fields: Vec<SettingsFieldSnapshot> = dialog
                .fields
                .iter()
                .enumerate()
                .map(|(idx, field)| {
                    (
                        idx,
                        field.key.clone(),
                        field.label.clone(),
                        field.description.clone(),
                        field.input.clone(),
                        field.bool_value,
                    )
                })
                .collect();
            let mut panel = modal_panel(cx, 580.).child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(Label::new(format!("{plugin_name} 设置")).text_lg())
                    .child(
                        Button::new("plugin-settings-close")
                            .ghost()
                            .compact()
                            .icon(IconName::X)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.plugin_settings_dialog = None;
                                cx.notify();
                            })),
                    ),
            );
            if fields.is_empty() {
                panel = panel.child(
                    Label::new("此插件没有可配置项")
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                );
            }
            for (idx, key, label, description, input, bool_value) in fields {
                let mut field_ui = v_flex().w_full().gap_1().child(Label::new(label).text_sm());
                if let Some(description) = description {
                    if !description.is_empty() {
                        field_ui = field_ui.child(
                            Label::new(description)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        );
                    }
                }
                if let Some(input) = input {
                    field_ui = field_ui.child(Input::new(&input).w_full());
                } else {
                    field_ui = field_ui.child(
                        Checkbox::new(format!("setting-bool-{key}"))
                            .label("启用")
                            .checked(bool_value)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if let Some(dialog) = this.plugin_settings_dialog.as_mut() {
                                    if let Some(field) = dialog.fields.get_mut(idx) {
                                        field.bool_value = *checked;
                                    }
                                }
                                cx.notify();
                            })),
                    );
                }
                panel = panel.child(field_ui);
            }
            panel = panel.child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("plugin-settings-cancel")
                            .ghost()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.plugin_settings_dialog = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("plugin-settings-save")
                            .primary()
                            .label("保存")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.save_plugin_settings(cx);
                            })),
                    ),
            );
            layers.push(backdrop().child(panel).into_any_element());
        }

        if let Some(pending) = &self.pending_tab_close {
            let title = pending.title.clone();
            let panel = modal_panel(cx, 460.)
                .child(Label::new("未保存的更改").text_lg())
                .child(
                    Label::new(format!("“{title}” 有未保存的更改。\n关闭前是否保存？")).text_sm(),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("close-tab-cancel")
                                .ghost()
                                .label("取消")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.cancel_pending_tab_close(cx);
                                })),
                        )
                        .child(
                            Button::new("close-tab-discard")
                                .ghost()
                                .label("不保存")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.discard_pending_tab_close(cx);
                                })),
                        )
                        .child(
                            Button::new("close-tab-save")
                                .primary()
                                .label("保存")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.save_and_close_pending(cx);
                                })),
                        ),
                );
            layers.push(backdrop().child(panel).into_any_element());
        }

        if let Some(pending) = &self.pending_prompt {
            let title = pending.options.title.clone();
            let placeholder = pending.options.placeholder.clone().unwrap_or_default();
            let panel = modal_panel(cx, 560.)
                .child(Label::new(title).text_lg())
                .when(!placeholder.is_empty(), |this| {
                    this.child(
                        Label::new(placeholder)
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                })
                .child(Input::new(&self.prompt_input).w_full())
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("prompt-cancel").ghost().label("取消").on_click(
                            cx.listener(|this, _, _window, cx| {
                                this.finish_prompt(false, cx);
                            }),
                        ))
                        .child(Button::new("prompt-ok").primary().label("确定").on_click(
                            cx.listener(|this, _, _window, cx| {
                                this.finish_prompt(true, cx);
                            }),
                        )),
                );
            layers.push(backdrop().child(panel).into_any_element());
        }

        if let Some(pending) = &self.pending_pick {
            let title = pending.options.title.clone();
            let items = pending.options.items.clone();
            let mut panel = modal_panel(cx, 520.).child(Label::new(title).text_lg());
            for item in items {
                let label = match &item.detail {
                    Some(detail) if !detail.is_empty() => format!("{} — {}", item.label, detail),
                    _ => item.label.clone(),
                };
                let value = item.value.clone();
                panel = panel.child(
                    Button::new(format!("pick-{}", value))
                        .ghost()
                        .w_full()
                        .justify_start()
                        .label(label)
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.finish_pick(Some(value.clone()), cx);
                        })),
                );
            }
            panel = panel.child(
                h_flex().w_full().justify_end().child(
                    Button::new("pick-cancel")
                        .ghost()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _window, cx| this.finish_pick(None, cx))),
                ),
            );
            layers.push(backdrop().child(panel).into_any_element());
        }

        if let Some(proposal) = &self.pending_diff {
            let title = proposal
                .options
                .title
                .clone()
                .unwrap_or_else(|| "Inline Diff 建议".into());
            let scope_label = match proposal.options.scope {
                DiffScope::Selection => "替换选区",
                DiffScope::Document => "替换整篇文档",
            };
            let panel = v_flex()
                .w(px(920.))
                .max_h(relative(0.84))
                .gap_3()
                .p_5()
                .rounded(px(12.))
                .bg(cx.theme().popover)
                .text_color(cx.theme().popover_foreground)
                .border_1()
                .border_color(cx.theme().border)
                .shadow_lg()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(Label::new(title).text_lg())
                        .child(
                            Label::new(format!("{scope_label}  {}", stats_text(&proposal.preview)))
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .child(
                    div()
                        .id("inline-diff-scroll")
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .max_h(px(460.))
                        .overflow_y_scroll()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(render_diff_rows(&proposal.preview, cx)),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("diff-reject").ghost().label("Reject").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.resolve_pending_diff(false, window, cx);
                            }),
                        ))
                        .child(
                            Button::new("diff-accept")
                                .primary()
                                .label("Accept")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.resolve_pending_diff(true, window, cx);
                                })),
                        ),
                );
            layers.push(backdrop().child(panel).into_any_element());
        }

        if self.show_about {
            let version = env!("CARGO_PKG_VERSION");
            let checking = matches!(self.update_state, UpdateState::Checking);
            let mut panel = modal_panel(cx, 540.)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(Label::new("关于 NotepadX").text_lg())
                        .child(
                            Button::new("about-close")
                                .ghost()
                                .compact()
                                .icon(IconName::X)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.show_about = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap_4()
                        .child(img("icons/app-logo.png").size(px(72.)).rounded(px(16.)))
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    Label::new("NotepadX")
                                        .text_lg()
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD),
                                )
                                .child(
                                    Label::new(format!("版本 {version}"))
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground),
                                ),
                        ),
                )
                .child(
                    Label::new(
                        "面向 AI 时代的轻量跨平台文本工作台。\n支持多编码、自动草稿恢复、Diff、Markdown 预览与 QuickJS 插件。",
                    )
                    .text_sm(),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .child(
                            Label::new("GitHub 仓库")
                                .text_sm()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            Button::new("about-github")
                                .ghost()
                                .compact()
                                .icon(IconName::Github)
                                .label(updater::REPO_URL)
                                .on_click(cx.listener(|_this, _, _window, cx| {
                                    cx.open_url(updater::REPO_URL);
                                })),
                        ),
                )
                .child(div().w_full().h(px(1.)).bg(cx.theme().border))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            Checkbox::new("about-auto-update")
                                .label("自动检查更新")
                                .checked(self.updater_auto_check)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.updater_auto_check = *checked;
                                    this.persist_updater_config();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("about-check-update")
                                .ghost()
                                .compact()
                                .icon(IconName::RefreshCw)
                                .label(if checking { "检查中..." } else { "检查更新" })
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.trigger_update_check(true, cx);
                                })),
                        ),
                );
            match &self.update_state {
                UpdateState::Idle => {}
                UpdateState::Checking => {
                    panel = panel.child(
                        Label::new("正在检查更新...")
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    );
                }
                UpdateState::UpToDate { latest } => {
                    panel = panel.child(
                        Label::new(format!("已是最新版本（最新：v{latest}）"))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    );
                }
                UpdateState::Available(info) => {
                    let download_url = info.download_url.clone();
                    let release_url = info.release_url.clone();
                    let mut available_box = v_flex()
                        .w_full()
                        .gap_1()
                        .p_3()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .child(
                                    Label::new(format!(
                                        "发现新版本 v{}（当前 v{version}）",
                                        info.version
                                    ))
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            Button::new("about-release-page")
                                                .ghost()
                                                .compact()
                                                .label("发布页面")
                                                .on_click(cx.listener(
                                                    move |_this, _, _window, cx| {
                                                        cx.open_url(&release_url);
                                                    },
                                                )),
                                        )
                                        .child(
                                            Button::new("about-download-update")
                                                .primary()
                                                .compact()
                                                .icon(IconName::Download)
                                                .label("下载新版本")
                                                .on_click(cx.listener(
                                                    move |_this, _, _window, cx| {
                                                        cx.open_url(&download_url);
                                                    },
                                                )),
                                        ),
                                ),
                        );
                    if let Some(notes) = info
                        .notes
                        .as_deref()
                        .map(first_lines_preview)
                        .filter(|text| !text.is_empty())
                    {
                        available_box = available_box.child(
                            Label::new(notes)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        );
                    }
                    panel = panel.child(available_box);
                }
                UpdateState::Failed(err) => {
                    panel = panel.child(
                        Label::new(format!("检查更新失败：{err}"))
                            .text_xs()
                            .text_color(cx.theme().danger),
                    );
                }
            }
            panel = panel.child(
                h_flex().w_full().justify_end().child(
                    Button::new("about-ok")
                        .primary()
                        .label("关闭")
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.show_about = false;
                            cx.notify();
                        })),
                ),
            );
            layers.push(backdrop().child(panel).into_any_element());
        }

        if self.palette.visible {
            let query = self.palette.input.read(cx).value().to_string();
            let items: Vec<npx_core::CommandDescriptor> = self
                .commands
                .filter(&query)
                .into_iter()
                .take(12)
                .cloned()
                .collect();
            let mut list = v_flex()
                .id("palette-list")
                .w_full()
                .max_h(px(340.))
                .overflow_y_scroll()
                .gap(px(2.));
            for (idx, cmd) in items.iter().enumerate() {
                let id = cmd.id.clone();
                let category = display_category(cmd.category.as_deref().unwrap_or(""));
                let shortcut = cmd
                    .shortcut
                    .as_deref()
                    .map(display_shortcut)
                    .unwrap_or_default();
                let meta = if shortcut.is_empty() {
                    category.to_string()
                } else {
                    format!("{category}  {shortcut}")
                };
                list = list.child(
                    h_flex()
                        .id(format!("palette-item-{}", cmd.id))
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .when(idx == self.palette.selected, |this| {
                            this.bg(cx.theme().list_active)
                        })
                        .child(Label::new(cmd.title.clone()).text_sm())
                        .child(
                            Label::new(meta)
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            this.palette.visible = false;
                            this.execute_command_by_id(&id, None, cx);
                        })),
                );
            }
            let panel = v_flex()
                .w(px(620.))
                .max_h(px(440.))
                .p_2()
                .gap_2()
                .rounded(px(12.))
                .bg(cx.theme().popover)
                .text_color(cx.theme().popover_foreground)
                .border_1()
                .border_color(cx.theme().border)
                .shadow_lg()
                .child(
                    Input::new(&self.palette.input)
                        .w_full()
                        .cleanable(true)
                        .prefix(IconName::Search),
                )
                .child(list);
            layers.push(
                h_flex()
                    .absolute()
                    .top(px(82.))
                    .left_0()
                    .w_full()
                    .justify_center()
                    .child(panel)
                    .into_any_element(),
            );
        }

        layers
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 在渲染前处理插件桥接请求、同步编辑器与活动标签，确保本轮元素反映最新状态。
        self.drain_bridge_requests(window, cx);
        self.sync_editors(window, cx);
        self.ensure_active_editor(window, cx);

        let active_tab_id = self.documents.active_id();
        let tab_elements: Vec<AnyElement> = self
            .documents
            .iter()
            .map(|doc| {
                let id = doc.id();
                let is_active = Some(id) == active_tab_id;
                let title = doc.title().to_string();
                let dirty = doc.is_dirty();
                h_flex()
                    .id(format!("tab-{}", id.0))
                    .relative()
                    .h_full()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .pl_3()
                    .pr_1()
                    .border_r_1()
                    .border_color(cx.theme().border)
                    .when(is_active, |this| this.bg(cx.theme().background))
                    .when(is_active, |this| {
                        this.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(2.))
                                .bg(cx.theme().primary),
                        )
                    })
                    .child(
                        Label::new(title.clone())
                            .text_sm()
                            .when(is_active, |label| {
                                label
                                    .text_color(cx.theme().tab_active_foreground)
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            })
                            .when(!is_active, |label| {
                                label.text_color(cx.theme().tab_foreground)
                            }),
                    )
                    .when(dirty, |this| {
                        this.child(
                            div()
                                .w(px(7.))
                                .h(px(7.))
                                .flex_none()
                                .rounded(px(4.))
                                .bg(cx.theme().primary),
                        )
                    })
                    .child(
                        Button::new(format!("tab-close-{}", id.0))
                            .ghost()
                            .compact()
                            .icon(IconName::X)
                            .tooltip("关闭标签页")
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.close_tab_by_id(id, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let idx = this
                            .documents
                            .order()
                            .iter()
                            .position(|x| *x == id)
                            .unwrap_or(0);
                        this.activate_tab_index(idx, window, cx);
                    }))
                    .on_drag(
                        TabDrag {
                            id,
                            title: title.clone(),
                        },
                        |drag: &TabDrag, _offset, _window, cx| {
                            cx.new(|_| TabDragPreview {
                                title: drag.title.clone(),
                            })
                        },
                    )
                    .drag_over::<TabDrag>(|style, _, _, _| style)
                    .on_drop::<TabDrag>(cx.listener(move |this, drag: &TabDrag, _window, cx| {
                        this.move_tab(drag.id, id, cx);
                    }))
                    .into_any_element()
            })
            .collect();

        let overlay_layers = self.render_overlays(cx);

        v_flex()
            .id("workspace-root")
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .key_context("NotePadX")
            .can_drop(|payload, _, _| payload.is::<ExternalPaths>())
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                let files: Vec<PathBuf> = paths
                    .paths()
                    .iter()
                    .filter(|p| p.is_file())
                    .cloned()
                    .collect();
                if files.is_empty() {
                    this.status = StatusMessage::warn("仅支持拖入文件，不支持文件夹");
                    cx.notify();
                    return;
                }
                let count = files.len();
                for path in files {
                    this.open_file_path(path, None, cx);
                }
                if count > 1 {
                    this.status = StatusMessage::success(format!("已拖入打开 {count} 个文件"));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(Self::on_new_tab))
            .on_action(cx.listener(Self::on_open_file))
            .on_action(cx.listener(Self::on_save_file))
            .on_action(cx.listener(Self::on_save_file_as))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_toggle_find))
            .on_action(cx.listener(Self::on_toggle_palette))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_toggle_markdown))
            .on_action(cx.listener(Self::on_compare_tabs))
            .on_action(cx.listener(Self::on_reload_plugins))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_prev_tab))
            .on_action(cx.listener(Self::on_find_next))
            .on_action(cx.listener(Self::on_replace_all))
            .on_action(cx.listener(Self::on_show_about))
            .on_action(cx.listener(Self::on_run_command))
            .on_action(cx.listener(Self::on_open_recent_file))
            .on_action(cx.listener(Self::on_quit))
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .w_full()
                    .h(px(36.))
                    .flex_none()
                    .items_stretch()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().tab_bar)
                    .child(
                        h_flex()
                            .id("doc-tab-strip")
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .items_stretch()
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .h_full()
                                    .flex_none()
                                    .items_stretch()
                                    .children(tab_elements),
                            )
                            .child(
                                div()
                                    .id("tab-strip-empty")
                                    .flex_1()
                                    .min_w(px(36.))
                                    .h_full()
                                    .on_click(cx.listener(
                                        |this, event: &ClickEvent, window, cx| {
                                            if event.click_count() >= 2 {
                                                this.new_tab(window, cx);
                                            }
                                        },
                                    )),
                            ),
                    )
                    .child(
                        h_flex().flex_none().items_center().px_2().child(
                            Button::new("tab-new")
                                .ghost()
                                .compact()
                                .icon(IconName::Plus)
                                .tooltip("新建标签页")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.new_tab(window, cx)),
                                ),
                        ),
                    ),
            )
            .child(self.render_menu_toolbar(cx))
            .child(
                h_flex()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .items_stretch()
                    .overflow_hidden()
                    .when(self.show_sidebar, |this| {
                        this.child(self.render_sidebar(cx))
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w(px(0.))
                            .min_h(px(0.))
                            .overflow_hidden()
                            .when(self.find.visible, |this| {
                                this.child(self.render_find_bar(cx))
                            })
                            .child(if self.side_by_side_diff.is_some() {
                                self.render_diff_area(cx).into_any_element()
                            } else {
                                self.render_editor_area(window, cx).into_any_element()
                            }),
                    ),
            )
            .child(self.render_status_bar(cx))
            .children(overlay_layers)
    }
}

/// 为编辑器右键菜单构造一个触发命令注册表项的动作。
fn context_menu_command(id: &str) -> Box<dyn gpui_kit::Action> {
    Box::new(RunCommand { id: id.to_string() })
}

/// 构造编辑器自定义右键菜单：保留撤销/剪切/复制/粘贴/全选，并补充查找、保存与文本工具。
fn build_editor_context_menu(
    state: &Entity<EditorState>,
    menu: NativeMenu,
    cx: &mut App,
) -> NativeMenu {
    let (capabilities, is_empty) = {
        let state = state.read(cx);
        (state.context_menu_capabilities(), state.value().is_empty())
    };
    let editable = capabilities.is_editable();
    let copyable = capabilities.is_copyable();

    let mut language_menu = NativeMenu::new().menu("自动检测", context_menu_command("syntax.auto"));
    language_menu = language_menu.separator();
    for (initial, languages) in menus::language_menu_groups() {
        if languages.len() == 1 {
            // 与主菜单保持一致：同首字母仅一项时直接平铺，不创建二级菜单。
            let (id, label) = languages[0];
            language_menu = language_menu.menu(label, context_menu_command(id));
        } else {
            let mut group_menu = NativeMenu::new();
            for (id, label) in languages {
                group_menu = group_menu.menu(label, context_menu_command(id));
            }
            language_menu = language_menu.submenu(initial.to_string(), group_menu);
        }
    }

    menu.menu_with_disabled("撤销", !editable, Box::new(Undo))
        .menu_with_disabled("重做", !editable, Box::new(Redo))
        .separator()
        .menu_with_disabled("剪切", !(editable && copyable), Box::new(Cut))
        .menu_with_disabled("复制", !copyable, Box::new(Copy))
        .menu_with_disabled("粘贴", !editable, Box::new(Paste))
        .menu_with_disabled("全选", is_empty, Box::new(SelectAll))
        .separator()
        .menu("查找/替换...", context_menu_command("edit.find"))
        .menu("保存", context_menu_command("file.save"))
        .menu("另存为...", context_menu_command("file.save_as"))
        .separator()
        .submenu(
            "文本工具",
            NativeMenu::new()
                .menu("格式化 JSON", context_menu_command("tools.json_format"))
                .menu("格式化 XML", context_menu_command("tools.xml_format"))
                .menu("格式化 HTML", context_menu_command("tools.html_format"))
                .menu("排序行", context_menu_command("tools.sort_lines"))
                .menu("行去重", context_menu_command("tools.dedupe_lines")),
        )
        .submenu("文件类型", language_menu)
        .separator()
        .menu("关闭标签页", context_menu_command("tab.close"))
}

/// 把命令注册表中的分类名转换为界面语言。
fn display_category(category: &str) -> &str {
    match category.to_ascii_lowercase().as_str() {
        "file" => "文件",
        "edit" => "编辑",
        "view" => "视图",
        "tools" => "工具",
        "plugins" => "插件",
        "language" => "语言",
        _ => category,
    }
}

/// 根据平台格式化快捷键显示（macOS 使用符号，其它平台使用 Ctrl+Shift+N 风格）。
fn display_shortcut(raw: &str) -> String {
    let parts: Vec<String> = raw
        .split('-')
        .map(|part| {
            let lower = part.to_ascii_lowercase();
            if cfg!(target_os = "macos") {
                match lower.as_str() {
                    "ctrl" | "cmd" | "command" => "⌘".to_string(),
                    "shift" => "⇧".to_string(),
                    "alt" | "option" => "⌥".to_string(),
                    other => other.to_ascii_uppercase(),
                }
            } else {
                match lower.as_str() {
                    "ctrl" | "cmd" | "command" => "Ctrl".to_string(),
                    "shift" => "Shift".to_string(),
                    "alt" | "option" => "Alt".to_string(),
                    other => other.to_ascii_uppercase(),
                }
            }
        })
        .collect();
    if cfg!(target_os = "macos") {
        parts.join("")
    } else {
        parts.join("+")
    }
}

/// 截取发布说明前两行非空内容并限制长度，避免关于弹窗被长文本撑开。
fn first_lines_preview(notes: &str) -> String {
    let mut text = String::new();
    for line in notes
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(2)
    {
        if !text.is_empty() {
            text.push_str(" / ");
        }
        text.push_str(line);
    }
    const MAX_CHARS: usize = 120;
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > MAX_CHARS {
        let mut truncated: String = chars[..MAX_CHARS].iter().collect();
        truncated.push('…');
        truncated
    } else {
        text
    }
}

/// 解析插件新建标签页传入的语法名。
fn syntax_from_label(label: &str) -> SyntaxId {
    SyntaxId::from_label(label)
}

/// 最近打开记录文件路径。
fn recent_files_path(data_dir: &Path) -> PathBuf {
    data_dir.join("recent_files.json")
}

/// 读取最近打开记录；文件不存在或损坏时回退空列表。
fn load_recent_files(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(bytes) = std::fs::read(recent_files_path(data_dir)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = serde_json::from_slice(&bytes).unwrap_or_default();
    files.truncate(MAX_RECENT_FILES);
    files
}

/// 原子写入最近打开记录。
fn save_recent_files(data_dir: &Path, files: &[PathBuf]) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(files).map_err(|err| err.to_string())?;
    write_atomic(&recent_files_path(data_dir), &bytes).map_err(|err| err.to_string())
}

/// 把路径插入最近列表头部：规范化路径、去重并截断到上限。
fn push_recent_file(list: &mut Vec<PathBuf>, path: &Path) {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    list.retain(|item| item != &canonical);
    list.insert(0, canonical);
    list.truncate(MAX_RECENT_FILES);
}

/// 将平台“打开方式”回调传入的 file:// URL 或普通路径解析为本地路径。
fn file_url_to_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with("file://") {
        let url = Url::parse(raw).ok()?;
        url.to_file_path().ok()
    } else {
        Some(PathBuf::from(raw))
    }
}

/// 从 data_dir/settings.json 加载插件设置；不存在或损坏时回退空映射。
fn load_plugin_settings(data_dir: &Path) -> PluginSettingsMap {
    let path = data_dir.join("settings.json");
    let Ok(bytes) = std::fs::read(&path) else {
        return HashMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// HTTP 客户端初始化失败时的兜底桥接器，仅用于保证应用可启动。
struct FailingHostBridge {
    message: String,
}

#[async_trait::async_trait]
impl HostBridge for FailingHostBridge {
    async fn get_document_text(&self, _doc_id: DocumentId) -> Result<String, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn get_selection(&self, _doc_id: DocumentId) -> Result<Selection, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn replace_selection(
        &self,
        _doc_id: DocumentId,
        _expected_revision: u64,
        _text: String,
    ) -> Result<u64, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn replace_all(
        &self,
        _doc_id: DocumentId,
        _expected_revision: u64,
        _text: String,
    ) -> Result<u64, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn propose_diff(
        &self,
        _doc_id: DocumentId,
        _expected_revision: u64,
        _new_text: String,
        _options: DiffOptions,
    ) -> Result<bool, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn open_new_tab(
        &self,
        _content: String,
        _options: NewTabOptions,
    ) -> Result<String, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn open_side_by_side_diff(
        &self,
        _left: String,
        _right: String,
        _options: SideBySideDiffOptions,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn prompt(&self, _options: PromptOptions) -> Result<Option<String>, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn pick(&self, _options: PickOptions) -> Result<Option<String>, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn toast(&self, _message: String, _level: ToastLevel) -> Result<(), HostError> {
        Ok(())
    }
    async fn http_fetch(
        &self,
        _request: npx_plugin_api::HttpRequest,
    ) -> Result<npx_plugin_api::HttpResponse, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn settings_get(
        &self,
        _plugin_id: &str,
        _key: &str,
    ) -> Result<Option<serde_json::Value>, HostError> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_view_mode_cycles_through_all_modes() {
        assert_eq!(MarkdownViewMode::default(), MarkdownViewMode::Source);
        assert_eq!(MarkdownViewMode::Source.next(), MarkdownViewMode::Split);
        assert_eq!(MarkdownViewMode::Split.next(), MarkdownViewMode::Preview);
        assert_eq!(MarkdownViewMode::Preview.next(), MarkdownViewMode::Source);
    }

    #[test]
    fn maps_file_type_keys() {
        assert_eq!(syntax_from_label("json"), SyntaxId::Json);
        assert_eq!(syntax_from_label("Markdown"), SyntaxId::Markdown);
        assert_eq!(syntax_from_label("ts"), SyntaxId::TypeScript);
        assert_eq!(syntax_from_label("plaintext"), SyntaxId::PlainText);
        assert_eq!(syntax_from_label("cpp"), SyntaxId::Cpp);
        assert_eq!(syntax_from_label("csharp"), SyntaxId::CSharp);
        assert_eq!(syntax_from_label("graphql"), SyntaxId::GraphQl);
        assert_eq!(syntax_from_label("kotlin"), SyntaxId::Kotlin);
        assert_eq!(syntax_from_label("unknown"), SyntaxId::PlainText);
    }

    #[test]
    fn maps_command_categories() {
        assert_eq!(display_category("Language"), "语言");
        assert_eq!(display_category("file"), "文件");
        assert_eq!(display_category("custom"), "custom");
    }

    #[test]
    fn parses_file_urls_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a b.txt");
        let url = format!("file://{}", path.display().to_string().replace(' ', "%20"));
        assert_eq!(file_url_to_path(&url), Some(path.clone()));
        assert_eq!(
            file_url_to_path("/tmp/plain.txt"),
            Some(PathBuf::from("/tmp/plain.txt"))
        );
        assert_eq!(file_url_to_path("   "), None);
    }

    #[test]
    fn loads_plugin_settings_and_tolerates_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let settings = serde_json::json!({
            "ai-transform": { "model": "qwen2.5:14b", "baseUrl": "http://localhost:11434/v1" }
        });
        std::fs::write(
            dir.path().join("settings.json"),
            serde_json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        let loaded = load_plugin_settings(dir.path());
        assert_eq!(
            loaded
                .get("ai-transform")
                .and_then(|m| m.get("model"))
                .and_then(|v| v.as_str()),
            Some("qwen2.5:14b")
        );
        std::fs::write(dir.path().join("settings.json"), b"{broken").unwrap();
        assert!(load_plugin_settings(dir.path()).is_empty());
    }

    #[test]
    fn recent_files_dedupe_truncate_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let mut list = Vec::new();
        for idx in 0..(MAX_RECENT_FILES + 3) {
            let path = dir.path().join(format!("file-{idx}.txt"));
            std::fs::write(&path, "x").unwrap();
            push_recent_file(&mut list, &path);
        }
        assert_eq!(list.len(), MAX_RECENT_FILES);
        assert!(list[0].ends_with("file-14.txt"));

        // 再次打开旧文件应去重并移动到最前。
        let old = dir.path().join("file-7.txt");
        push_recent_file(&mut list, &old);
        assert_eq!(list.len(), MAX_RECENT_FILES);
        assert!(list[0].ends_with("file-7.txt"));
        assert_eq!(list.iter().filter(|p| p.ends_with("file-7.txt")).count(), 1);

        save_recent_files(dir.path(), &list).unwrap();
        assert_eq!(load_recent_files(dir.path()), list);

        std::fs::write(recent_files_path(dir.path()), b"{broken").unwrap();
        assert!(load_recent_files(dir.path()).is_empty());
    }
}

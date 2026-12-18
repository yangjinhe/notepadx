//! 主工作区视图：标签栏、编辑器、查找替换、侧边栏、命令面板、Diff 与插件桥接。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Editor, Input, InputEvent, InputState, Position};
use gpui_kit::component::label::Label;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, RopeExt as _, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, rgba, AnyElement, App, AppContext as _, Context, Entity,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use npx_core::{
    diff_texts, encoding_by_name, format_json, sort_lines, CommandRegistry, CommandSource,
    CursorState, DocumentId, DocumentStore, LineEnding, SessionStore, SortOptions, SyntaxId,
};
use npx_plugin_api::{
    DiffOptions, DiffScope, HostBridge, HostError, NewTabOptions, PickOptions, PluginRuntime as _,
    PromptOptions, RuntimeConfig, Selection, SideBySideDiffOptions, ToastLevel,
};
use npx_plugin_js::QuickJsPluginManager;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::bridge::{BridgeRequest, UiHostBridge};
use crate::builtins::BUILTIN_PLUGINS;
use crate::command_palette::CommandPaletteState;
use crate::diff_view::{render_diff_rows, stats_text, SideBySideDiffView};
use crate::editor_view::EditorSlot;
use crate::find_bar::FindState;
use crate::markdown_view::{extract_outline, outline_label, preview_element};
use crate::plugin_modal::{PendingDiffProposal, PendingPick, PendingPrompt, StatusMessage};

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
        QuitAction
    ]
);

/// 应用启动参数，由 `npx-app` 根据命令行与便携模式探测结果构造。
#[derive(Debug, Clone)]
pub struct BootConfig {
    pub data_dir: PathBuf,
    pub initial_files: Vec<PathBuf>,
    pub initial_diff: Option<(PathBuf, PathBuf)>,
    pub portable: bool,
}

/// 打开/另存为路径对话框模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathDialogMode {
    Open,
    SaveAs,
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
    path_input: Entity<InputState>,
    path_dialog: Option<PathDialogMode>,
    prompt_input: Entity<InputState>,
    pending_prompt: Option<PendingPrompt>,
    pending_pick: Option<PendingPick>,
    pending_diff: Option<PendingDiffProposal>,
    show_sidebar: bool,
    show_markdown_preview: bool,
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
        let bridge: Arc<dyn HostBridge> =
            match UiHostBridge::new(request_tx.clone(), plugin_config.clone()) {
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
        let path_input = cx.new(|cx| InputState::new(window, cx).placeholder("输入文件路径..."));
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

        for path in &boot.initial_files {
            match documents.open(path) {
                Ok(_) => {}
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
            KeyBinding::new("ctrl-b", ToggleSidebarAction, Some("NotePadX")),
            KeyBinding::new("cmd-b", ToggleSidebarAction, Some("NotePadX")),
            KeyBinding::new(
                "ctrl-shift-m",
                ToggleMarkdownPreviewAction,
                Some("NotePadX"),
            ),
            KeyBinding::new("ctrl-shift-d", CompareTabsAction, Some("NotePadX")),
            KeyBinding::new("ctrl-tab", NextTabAction, Some("NotePadX")),
            KeyBinding::new("ctrl-shift-tab", PrevTabAction, Some("NotePadX")),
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
        let path_sub = cx.subscribe(
            &path_input,
            |this: &mut Workspace, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_path_dialog(cx);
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

        let mut workspace = Self {
            documents,
            editors: HashMap::new(),
            restored_cursors,
            session,
            data_dir: boot.data_dir,
            portable: boot.portable,
            find,
            palette,
            path_input,
            path_dialog: None,
            prompt_input,
            pending_prompt: None,
            pending_pick: None,
            pending_diff: None,
            show_sidebar: true,
            show_markdown_preview: false,
            side_by_side_diff,
            status,
            _subscriptions: vec![prompt_sub, path_sub, palette_sub, search_sub],
            commands,
            plugins,
            runtime,
            request_tx,
            bridge_rx: Some(bridge_rx),
            pending_requests: VecDeque::new(),
            autosave_epoch: 0,
        };
        workspace.ensure_active_editor(window, cx);
        workspace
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
            || self.path_dialog.is_some()
            || self.palette.visible
    }

    fn sync_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<DocumentId> = self.editors.keys().copied().collect();
        for id in ids {
            let Some(doc) = self.documents.get(id).cloned() else {
                self.editors.remove(&id);
                continue;
            };
            if let Some(slot) = self.editors.get_mut(&id) {
                slot.sync_from_doc(&doc, window, cx);
            }
        }
    }

    /// 编辑器文本变化后回写核心文档、标记脏状态并触发防抖自动保存。
    pub fn on_editor_changed(&mut self, doc_id: DocumentId, cx: &mut Context<Self>) {
        let Some(slot) = self.editors.get(&doc_id) else {
            return;
        };
        let value = slot.state.read(cx).value().to_string();
        let mut changed = false;
        if let Some(doc) = self.documents.get_mut(doc_id) {
            let old_rev = doc.revision();
            let new_rev = doc.set_content(value);
            changed = new_rev != old_rev;
            if let Some(slot_mut) = self.editors.get_mut(&doc_id) {
                slot_mut.applied_revision = new_rev;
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

    fn save_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.documents.active_id() else {
            return;
        };
        let needs_path = self
            .documents
            .get(id)
            .map(|d| d.path().is_none())
            .unwrap_or(true);
        if needs_path {
            self.open_path_dialog(PathDialogMode::SaveAs, Some(window), cx);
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

    fn save_as_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(id) = self.documents.active_id() else {
            return;
        };
        let result = self
            .documents
            .get_mut(id)
            .map(|doc| doc.save_as(path.clone()));
        match result {
            Some(Ok(())) => {
                self.status = StatusMessage::success(format!("已另存为 {}", path.display()));
                self.schedule_autosave(cx);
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
                self.status = StatusMessage::success(format!("已打开 {}", path.display()));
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
        self.documents.close(id);
        self.editors.remove(&id);
        if self.documents.is_empty() {
            self.documents.new_untitled();
        }
        self.schedule_autosave(cx);
        cx.notify();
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

    fn toggle_markdown_preview(&mut self, cx: &mut Context<Self>) {
        let is_markdown = self
            .documents
            .active()
            .map(|d| matches!(d.syntax(), SyntaxId::Markdown))
            .unwrap_or(false);
        if !is_markdown {
            self.status = StatusMessage::info("当前文档不是 Markdown，无法分屏预览");
            cx.notify();
            return;
        }
        self.show_markdown_preview = !self.show_markdown_preview;
        cx.notify();
    }

    fn compare_tabs(&mut self, cx: &mut Context<Self>) {
        let order = self.documents.order().to_vec();
        if order.len() < 2 {
            self.status = StatusMessage::warn("至少需要两个标签页才能对比");
            cx.notify();
            return;
        }
        let active = self.documents.active_id().unwrap_or(order[0]);
        let active_idx = order.iter().position(|id| *id == active).unwrap_or(0);
        let other_id = order[if active_idx == 0 { 1 } else { 0 }];
        let left = self.documents.get(order[0]).cloned();
        let right = self.documents.get(other_id).cloned();
        if let (Some(a), Some(b)) = (left, right) {
            self.side_by_side_diff = Some(SideBySideDiffView::new(
                a.title().to_string(),
                b.title().to_string(),
                a.content(),
                b.content(),
            ));
            self.show_markdown_preview = false;
            cx.notify();
        }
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

    fn apply_text_tool(&mut self, tool: &str, cx: &mut Context<Self>) {
        let Some(doc) = self.documents.active() else {
            return;
        };
        let input = doc.content().to_string();
        let result = match tool {
            "json_format" => format_json(&input, true, false),
            "sort_lines" => Ok(sort_lines(&input, &SortOptions::default())),
            "dedupe_lines" => Ok(npx_core::dedupe_lines(&input, true)),
            _ => Ok(input.clone()),
        };
        match result {
            Ok(output) => {
                if output != input {
                    if let Some(doc) = self.documents.active_mut() {
                        doc.set_content(output);
                    }
                    self.schedule_autosave(cx);
                    self.status = StatusMessage::success(format!("已执行 {tool}"));
                } else {
                    self.status = StatusMessage::info("文本无变化");
                }
            }
            Err(err) => self.status = StatusMessage::error(format!("处理失败: {err}")),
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

    fn open_path_dialog(
        &mut self,
        mode: PathDialogMode,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let default_value = match mode {
            PathDialogMode::Open => String::new(),
            PathDialogMode::SaveAs => self
                .documents
                .active()
                .and_then(|d| d.path())
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        };
        self.path_dialog = Some(mode);
        if let Some(window) = window {
            self.path_input.update(cx, |input, cx| {
                input.set_value(default_value, window, cx);
                input.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn submit_path_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(mode) = self.path_dialog.take() else {
            return;
        };
        let raw = self.path_input.read(cx).value().to_string();
        let path = expand_tilde(raw.trim());
        if path.as_os_str().is_empty() {
            self.status = StatusMessage::warn("路径不能为空");
            cx.notify();
            return;
        }
        match mode {
            PathDialogMode::Open => {
                // 这里没有窗口引用，先打开文档；下一帧 render 会创建 Editor 并聚焦。
                self.open_file_path(path, None, cx);
            }
            PathDialogMode::SaveAs => self.save_as_path(path, cx),
        }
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
        match id {
            "file.new" => {
                if let Some(window) = window.as_deref_mut() {
                    self.new_tab(window, cx);
                } else {
                    self.documents.new_untitled();
                    cx.notify();
                }
            }
            "file.open" => self.open_path_dialog(PathDialogMode::Open, window.as_deref_mut(), cx),
            "file.save" => {
                if let Some(window) = window.as_deref_mut() {
                    self.save_active(window, cx);
                }
            }
            "file.save_as" => {
                self.open_path_dialog(PathDialogMode::SaveAs, window.as_deref_mut(), cx)
            }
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
            "tools.sort_lines" => self.apply_text_tool("sort_lines", cx),
            "tools.dedupe_lines" => self.apply_text_tool("dedupe_lines", cx),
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
                    self.show_markdown_preview = false;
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

    fn on_open_file(&mut self, _: &OpenFileAction, window: &mut Window, cx: &mut Context<Self>) {
        self.open_path_dialog(PathDialogMode::Open, Some(window), cx);
    }

    fn on_save_file(&mut self, _: &SaveFileAction, window: &mut Window, cx: &mut Context<Self>) {
        self.save_active(window, cx);
    }

    fn on_save_file_as(
        &mut self,
        _: &SaveFileAsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path_dialog(PathDialogMode::SaveAs, Some(window), cx);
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
        TitleBar::new().child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("NotePadX"))
                        .child(
                            Label::new(format!("— {active_title}"))
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .child(
                    Label::new(if self.portable {
                        "便携模式"
                    } else {
                        "AI 文本工作台"
                    })
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
                ),
        )
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .w_full()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                Button::new("tb-new")
                    .ghost()
                    .compact()
                    .label("新建")
                    .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
            )
            .child(
                Button::new("tb-open")
                    .ghost()
                    .compact()
                    .label("打开")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_path_dialog(PathDialogMode::Open, Some(window), cx);
                    })),
            )
            .child(
                Button::new("tb-save")
                    .ghost()
                    .compact()
                    .label("保存")
                    .on_click(cx.listener(|this, _, window, cx| this.save_active(window, cx))),
            )
            .child(
                Button::new("tb-save-as")
                    .ghost()
                    .compact()
                    .label("另存为")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_path_dialog(PathDialogMode::SaveAs, Some(window), cx);
                    })),
            )
            .child(
                Button::new("tb-close")
                    .ghost()
                    .compact()
                    .label("关闭")
                    .on_click(cx.listener(|this, _, _window, cx| this.close_active_tab(cx))),
            )
            .child(
                Button::new("tb-find")
                    .ghost()
                    .compact()
                    .label("查找")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_find(window, cx))),
            )
            .child(
                Button::new("tb-palette")
                    .ghost()
                    .compact()
                    .label("命令面板")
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
            .child(
                Button::new("tb-diff")
                    .ghost()
                    .compact()
                    .label("对比标签")
                    .on_click(cx.listener(|this, _, _window, cx| this.compare_tabs(cx))),
            )
            .child(
                Button::new("tb-md")
                    .ghost()
                    .compact()
                    .label("MD 预览")
                    .on_click(cx.listener(|this, _, _window, cx| this.toggle_markdown_preview(cx))),
            )
            .child(
                Button::new("tb-sidebar")
                    .ghost()
                    .compact()
                    .label("侧栏")
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.show_sidebar = !this.show_sidebar;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("tb-reload")
                    .ghost()
                    .compact()
                    .label("重载插件")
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
                let label = format!(
                    "{}{} {}",
                    if Some(id) == active_id { "▸ " } else { "  " },
                    doc.title(),
                    if doc.is_dirty() { "●" } else { "" }
                );
                doc_buttons.push(
                    Button::new(format!("side-tab-{}", id.0))
                        .ghost()
                        .compact()
                        .label(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let idx = this
                                .documents
                                .order()
                                .iter()
                                .position(|x| *x == id)
                                .unwrap_or(0);
                            this.activate_tab_index(idx, window, cx);
                        }))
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
                Label::new(format!("• {} ({})", manifest.name, manifest.version))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .into_any_element()
            })
            .collect();

        v_flex()
            .id("sidebar-scroll")
            .w(px(230.))
            .h_full()
            .flex_none()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .p_2()
            .gap_1()
            .overflow_y_scroll()
            .child(
                Label::new("标签页")
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
            .children(doc_buttons)
            .child(div().h(px(8.)))
            .child(
                Label::new("Markdown 大纲")
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
            .when(outline_elements.is_empty(), |this| {
                this.child(
                    Label::new("（仅 Markdown 文档显示）")
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .children(outline_elements)
            .child(div().h(px(8.)))
            .child(
                Label::new("插件")
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
            .children(plugin_elements)
    }

    fn render_find_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.find.status.clone().unwrap_or_default();
        h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(Input::new(&self.find.search_input).w(px(220.)).small())
            .child(Input::new(&self.find.replace_input).w(px(220.)).small())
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
                    .label("正则")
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
            .child(
                Label::new(status)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(div().flex_1())
            .child(
                Button::new("find-close")
                    .ghost()
                    .compact()
                    .label("关闭")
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
        let preview = self.show_markdown_preview && matches!(doc.syntax(), SyntaxId::Markdown);
        let Some(slot) = self.editors.get(&doc_id) else {
            return div()
                .size_full()
                .p_4()
                .child("正在初始化编辑器...")
                .into_any_element();
        };
        let editor_view = div()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_hidden()
            .child(Editor::new(&slot.state).size_full());

        if preview {
            let content = doc.content().to_string();
            h_flex()
                .flex_1()
                .min_h(px(0.))
                .overflow_hidden()
                .child(editor_view)
                .child(
                    v_flex()
                        .w(relative(0.5))
                        .h_full()
                        .border_l_1()
                        .border_color(cx.theme().border)
                        .overflow_hidden()
                        .child(
                            div()
                                .id("markdown-preview-scroll")
                                .size_full()
                                .overflow_y_scroll()
                                .p_4()
                                .child(preview_element(format!("md-preview-{doc_id}"), &content)),
                        ),
                )
        } else {
            h_flex()
                .flex_1()
                .min_h(px(0.))
                .overflow_hidden()
                .child(editor_view)
        }
        .into_any_element()
    }

    fn render_diff_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(diff) = &self.side_by_side_diff else {
            return div().into_any_element();
        };
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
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
                        Button::new("close-diff")
                            .ghost()
                            .compact()
                            .label("关闭对比")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.side_by_side_diff = None;
                                cx.notify();
                            })),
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
                (
                    d.encoding().name().to_string(),
                    if d.bom() { "BOM" } else { "无 BOM" },
                    d.line_ending().label(),
                    d.syntax().label(),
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
                    "Plain Text".into(),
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
            .left(Label::new(format!("{cursor}  |  {syntax}  |  {dirty}")))
            .child(Label::new(status_text).text_color(status_color))
            .right(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new(format!("{encoding} ({bom})")))
                    .child(Label::new(eol))
                    .when(self.portable, |this| this.child(Label::new("Portable"))),
            )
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
                .bg(rgba(0x00000099))
                .occlude()
        };

        if self.path_dialog.is_some() {
            let title = match self.path_dialog {
                Some(PathDialogMode::Open) => "打开文件",
                Some(PathDialogMode::SaveAs) => "另存为",
                None => "",
            };
            let panel = v_flex()
                .w(px(560.))
                .gap_3()
                .p_4()
                .rounded(cx.theme().radius_lg)
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .child(Label::new(title).text_lg())
                .child(Input::new(&self.path_input).w_full())
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("path-cancel").ghost().label("取消").on_click(
                            cx.listener(|this, _, _window, cx| {
                                this.path_dialog = None;
                                cx.notify();
                            }),
                        ))
                        .child(Button::new("path-ok").primary().label("确定").on_click(
                            cx.listener(|this, _, _window, cx| {
                                this.submit_path_dialog(cx);
                            }),
                        )),
                );
            layers.push(backdrop().child(panel).into_any_element());
        }

        if let Some(pending) = &self.pending_prompt {
            let title = pending.options.title.clone();
            let placeholder = pending.options.placeholder.clone().unwrap_or_default();
            let panel = v_flex()
                .w(px(560.))
                .gap_3()
                .p_4()
                .rounded(cx.theme().radius_lg)
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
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
            let mut panel = v_flex()
                .w(px(520.))
                .gap_2()
                .p_4()
                .rounded(cx.theme().radius_lg)
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .child(Label::new(title).text_lg());
            for item in items {
                let label = match &item.detail {
                    Some(detail) if !detail.is_empty() => format!("{} — {}", item.label, detail),
                    _ => item.label.clone(),
                };
                let value = item.value.clone();
                panel = panel.child(
                    Button::new(format!("pick-{}", value))
                        .ghost()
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
                .w(px(900.))
                .max_h(relative(0.82))
                .gap_2()
                .p_4()
                .rounded(cx.theme().radius_lg)
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .child(Label::new(title).text_lg())
                        .child(Label::new(format!(
                            "{scope_label}  {}",
                            stats_text(&proposal.preview)
                        ))),
                )
                .child(
                    div()
                        .id("inline-diff-scroll")
                        .w_full()
                        .max_h(px(460.))
                        .overflow_y_scroll()
                        .child(render_diff_rows(&proposal.preview, cx)),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("diff-reject")
                                .ghost()
                                .label("Reject (Esc)")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.resolve_pending_diff(false, window, cx);
                                })),
                        )
                        .child(
                            Button::new("diff-accept")
                                .primary()
                                .label("Accept (Enter)")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.resolve_pending_diff(true, window, cx);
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
                .max_h(px(320.))
                .overflow_y_scroll()
                .gap_1();
            for (idx, cmd) in items.iter().enumerate() {
                let id = cmd.id.clone();
                let shortcut = cmd.shortcut.clone().unwrap_or_default();
                let label = if shortcut.is_empty() {
                    format!(
                        "{}  ·  {}",
                        cmd.title,
                        cmd.category.clone().unwrap_or_default()
                    )
                } else {
                    format!(
                        "{}  ·  {}  [{}]",
                        cmd.title,
                        cmd.category.clone().unwrap_or_default(),
                        shortcut
                    )
                };
                let button = Button::new(format!("palette-item-{}", cmd.id))
                    .ghost()
                    .compact()
                    .label(label)
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.palette.visible = false;
                        this.execute_command_by_id(&id, None, cx);
                    }));
                list = list.child(
                    div()
                        .w_full()
                        .when(idx == self.palette.selected, |this| {
                            this.bg(cx.theme().accent)
                        })
                        .child(button),
                );
            }
            let panel = v_flex()
                .absolute()
                .top(px(86.))
                .left(px(250.))
                .w(px(640.))
                .p_3()
                .gap_2()
                .rounded(cx.theme().radius_lg)
                .bg(cx.theme().background)
                .border_1()
                .border_color(cx.theme().border)
                .child(Input::new(&self.palette.input).w_full())
                .child(list);
            layers.push(panel.into_any_element());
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

        let active_idx = self
            .documents
            .active_id()
            .and_then(|id| self.documents.order().iter().position(|x| *x == id))
            .unwrap_or(0);
        let tabs: Vec<Tab> = self
            .documents
            .iter()
            .map(|doc| {
                let label = format!("{}{}", doc.title(), if doc.is_dirty() { " ●" } else { "" });
                Tab::new().label(label)
            })
            .collect();

        let overlay_layers = self.render_overlays(cx);

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .key_context("NotePadX")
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
            .on_action(cx.listener(Self::on_quit))
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(
                        div().flex_1().min_w(px(0.)).child(
                            TabBar::new("doc-tabs")
                                .selected_index(active_idx)
                                .children(tabs)
                                .on_click(cx.listener(|this, ix: &usize, window, cx| {
                                    this.activate_tab_index(*ix, window, cx);
                                })),
                        ),
                    )
                    .child(
                        Button::new("tab-new")
                            .ghost()
                            .compact()
                            .label("+")
                            .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
                    ),
            )
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .relative()
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .size_full()
                            .min_h(px(0.))
                            .child(
                                v_flex()
                                    .flex_1()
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
                            )
                            .when(self.show_sidebar, |this| {
                                this.child(self.render_sidebar(cx))
                            }),
                    ),
            )
            .child(self.render_status_bar(cx))
            .children(overlay_layers)
    }
}

/// 解析插件新建标签页传入的语法名。
fn syntax_from_label(label: &str) -> SyntaxId {
    match label.trim().to_ascii_lowercase().as_str() {
        "json" => SyntaxId::Json,
        "yaml" | "yml" => SyntaxId::Yaml,
        "toml" => SyntaxId::Toml,
        "xml" => SyntaxId::Xml,
        "csv" => SyntaxId::Csv,
        "markdown" | "md" => SyntaxId::Markdown,
        "rust" => SyntaxId::Rust,
        "javascript" | "js" => SyntaxId::JavaScript,
        "typescript" | "ts" => SyntaxId::TypeScript,
        "python" | "py" => SyntaxId::Python,
        "shell" | "bash" | "sh" => SyntaxId::Shell,
        "html" => SyntaxId::Html,
        "css" => SyntaxId::Css,
        "sql" => SyntaxId::Sql,
        "ini" => SyntaxId::Ini,
        _ => SyntaxId::PlainText,
    }
}

/// 展开路径开头的 `~` 到用户主目录；不做通配符展开。
fn expand_tilde(input: &str) -> PathBuf {
    if input == "~" {
        if let Some(home) = home_dir() {
            return home;
        }
    }
    if let Some(rest) = input
        .strip_prefix("~/")
        .or_else(|| input.strip_prefix("~\\"))
    {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    }
    Path::new(input).to_path_buf()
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

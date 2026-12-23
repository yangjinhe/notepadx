//! 主工作区视图：标签栏、编辑器、查找替换、侧边栏、命令面板、Diff 与插件桥接。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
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
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, ResizableState};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Icon, RopeExt as _, Selectable as _, Sizable as _, TitleBar,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, px, relative, rgba, AnyElement, App, AppContext as _, ClickEvent, Context, Entity,
    ExternalPaths, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _,
    PathPromptOptions, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use npx_core::document::{disk_fingerprint, write_atomic, DiskFingerprint};
use npx_core::{
    base64_decode, base64_encode, convert_radix, decode_jwt, diff_texts, encoding_by_name,
    format_html, format_json, format_xml, generate_uuid_v4, hash_text, hex_decode, hex_encode,
    json_to_toml, json_to_yaml, parse_glob_list, remove_empty_lines, search_files, sort_lines,
    toml_to_json, trim_trailing_whitespace, url_decode, url_encode, validate_json, yaml_to_json,
    CommandRegistry, CommandSource, CursorState, DocumentId, DocumentStore, FileSearchOptions,
    FileSearchReport, HashAlgorithm, LineEnding, MarkdownViewMode, SessionStore, SortOptions,
    SyntaxId,
};
use npx_plugin_api::{
    DiffScope, HostBridge, HostError, PluginRuntime as _, RuntimeConfig, Selection, ToastLevel,
};
use npx_plugin_js::QuickJsPluginManager;
use serde::Deserialize;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::Notify;
use url::Url;

use crate::app_settings::AppSettings;
use crate::bridge::{BridgeRequest, PluginSettingsMap, UiHostBridge};
use crate::builtins::BUILTIN_PLUGINS;
use crate::command_palette::CommandPaletteState;
use crate::diff_view::{
    render_diff_rows, render_diff_rows_with_current, stats_text, SideBySideDiffView,
};
use crate::editor_view::EditorSlot;
use crate::find_bar::FindState;
use crate::folder::{FolderSession, FolderState};
use crate::markdown_view::{extract_outline, preview_element};
use crate::menus;
use crate::plugin_modal::{PendingDiffProposal, PendingPick, PendingPrompt, StatusMessage};
use crate::search_panel::FileSearchState;
use crate::updater::{self, UpdateState};

mod about;
mod commands;
mod features;
mod helpers;
mod overlays;
mod render;
mod settings;

use helpers::*;

gpui_kit::actions!(
    notepadx,
    [
        NewTabAction,
        OpenFileAction,
        SaveFileAction,
        SaveFileAsAction,
        CloseTabAction,
        ToggleFindAction,
        SearchInFilesAction,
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

/// 在指定目录发起文件内搜索的 Action（文件夹树右键菜单使用）。
#[derive(Clone, PartialEq, Eq, gpui_kit::Action, Deserialize)]
#[action(namespace = notepadx, no_json)]
pub struct SearchInFolder {
    pub path: String,
}

/// 在系统文件管理器中显示路径的 Action（文件夹树右键菜单使用）。
#[derive(Clone, PartialEq, Eq, gpui_kit::Action, Deserialize)]
#[action(namespace = notepadx, no_json)]
pub struct RevealPath {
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

/// 文件内搜索后台任务返回主线程的消息。
struct SearchMessage {
    epoch: u64,
    result: Result<FileSearchReport, String>,
}

/// 后台文件监控发现的一项外部修改。
struct ExternalWatchChange {
    doc_id: DocumentId,
    title: String,
    expected: Option<DiskFingerprint>,
    current: Option<DiskFingerprint>,
}

/// 插件首次请求受权限能力时的确认弹窗状态。
struct PluginAuthRequest {
    plugin_id: String,
    plugin_name: String,
    command_id: String,
    permissions: Vec<String>,
}

/// 外部文件变更提示弹窗状态。
struct ExternalChangeDialog {
    doc_id: DocumentId,
    title: String,
}

/// 最近文件夹工作区持久化文件名。
const FOLDER_SESSION_FILE: &str = "folder_state.json";
/// 已授权插件列表持久化文件名。
const AUTHORIZED_PLUGINS_FILE: &str = "authorized_plugins.json";
/// 应用级偏好设置持久化文件名。
const APP_SETTINGS_FILE: &str = "app_settings.json";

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
    /// 命令行指定的打开后跳转位置（1 起始行/列）。
    pub initial_goto: Option<(u32, u32)>,
    /// 命令行指定的打开后查找关键词。
    pub initial_find: Option<String>,
    /// 命令行强制用于打开首个文件的编码名。
    pub initial_encoding: Option<String>,
    /// 命令行强制用于打开首个文件的换行符（lf/crlf/cr）。
    pub initial_eol: Option<String>,
    /// 平台通过“打开方式/右键打开”传入的文件 URL 队列，由 Workspace 消费。
    pub open_urls: Arc<Mutex<Vec<String>>>,
    /// 队列写入后的唤醒通知，替代固定周期轮询。
    pub open_urls_notify: Arc<Notify>,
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
    // 外部“打开方式”传入的文件 URL 队列与唤醒通知
    external_open_urls: Arc<Mutex<Vec<String>>>,
    external_open_notify: Arc<Notify>,
    // 后台外部文件监控通道与任务占用标记
    external_watch_tx: UnboundedSender<Vec<ExternalWatchChange>>,
    external_watch_rx: Option<UnboundedReceiver<Vec<ExternalWatchChange>>>,
    external_watch_busy: bool,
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
    show_settings: bool,
    pending_plugin_auth: Option<PluginAuthRequest>,
    pending_external_change: Option<ExternalChangeDialog>,

    // 文件夹工作区与目录内搜索
    folder: Option<FolderState>,
    search: FileSearchState,
    search_tx: UnboundedSender<SearchMessage>,
    search_rx: Option<UnboundedReceiver<SearchMessage>>,
    search_epoch: u64,

    // 插件授权与外部变更忽略记录
    authorized_plugins: HashSet<String>,
    external_ignored: HashMap<DocumentId, Option<DiskFingerprint>>,
    app_settings: AppSettings,
}

impl Workspace {
    /// 恢复会话、加载内置/外部插件并创建主视图。
    pub fn new(window: &mut Window, cx: &mut Context<Self>, boot: BootConfig) -> Self {
        let initial_goto = boot.initial_goto;
        let initial_find = boot.initial_find.clone();
        let initial_encoding = boot.initial_encoding.clone();
        let initial_eol = boot.initial_eol.clone();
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
        let bridge: Arc<dyn HostBridge> = Arc::new(UiHostBridge::new(
            request_tx.clone(),
            plugin_config.clone(),
            settings.clone(),
        ));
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
        let search_query_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("在文件中搜索..."));
        let search_include_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("包含 e.g. *.rs"));
        let search_exclude_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("排除 e.g. target/**"));
        let search = FileSearchState::new(
            search_query_input,
            search_include_input,
            search_exclude_input,
        );

        // 会话恢复；失败时保留错误提示并使用空白草稿。
        let session = SessionStore::new(boot.data_dir.join("session"));
        let mut documents = DocumentStore::new();
        let mut restored_cursors = HashMap::new();
        let mut restored_external_changes = Vec::new();
        match session.load() {
            Ok(Some(restored)) => {
                if !restored.external_changes.is_empty() {
                    status = StatusMessage::warn(format!(
                        "检测到 {} 个文件在外部被修改，草稿已恢复，请手动保存覆盖",
                        restored.external_changes.len()
                    ));
                }
                restored_external_changes = restored.external_changes.clone();
                restored_cursors = restored.cursors;
                for doc in restored.documents {
                    documents.insert(doc);
                }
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
        // 命令行强制编码/EOL 仅作用于打开完成后的活动文档，避免影响会话中其他标签。
        if let Some(encoding_name) = &initial_encoding {
            match encoding_by_name(encoding_name) {
                Some(encoding) => {
                    if let Some(doc) = documents.active_mut() {
                        if doc.path().is_some() {
                            if let Err(err) = doc.reopen_with_encoding(encoding) {
                                status =
                                    StatusMessage::error(format!("以指定编码重新打开失败: {err}"));
                            }
                        } else {
                            doc.convert_to_encoding(encoding, false);
                        }
                    }
                }
                None => status = StatusMessage::error(format!("未知编码: {encoding_name}")),
            }
        }
        if let Some(eol_name) = &initial_eol {
            match LineEnding::from_label(eol_name) {
                Some(eol) => {
                    if let Some(doc) = documents.active_mut() {
                        doc.set_initial_line_ending(eol);
                    }
                }
                None => status = StatusMessage::error(format!("未知换行符: {eol_name}")),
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
            KeyBinding::new("ctrl-shift-f", SearchInFilesAction, Some("NotePadX")),
            KeyBinding::new("cmd-shift-f", SearchInFilesAction, Some("NotePadX")),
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
        let folder_search_input = search.query_input.clone();
        let folder_search_sub = cx.subscribe(
            &folder_search_input,
            |this: &mut Workspace, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.start_folder_search(cx);
                }
            },
        );

        let recent_files = load_recent_files(&boot.data_dir);
        let folder = load_folder_session(&boot.data_dir)
            .ok()
            .and_then(|session: FolderSession| {
                let root = session.root?;
                root.is_dir()
                    .then(|| FolderState::open(root, session.expanded, session.root_expanded))
            });
        let authorized_plugins = load_authorized_plugins(&boot.data_dir);
        let app_settings = load_app_settings(&boot.data_dir);
        let mut external_ignored = HashMap::new();
        for id in restored_external_changes {
            let current = documents
                .get(id)
                .and_then(|doc| doc.path())
                .and_then(disk_fingerprint);
            external_ignored.insert(id, current);
        }
        let (search_tx, search_rx) = tokio::sync::mpsc::unbounded_channel();
        let (external_watch_tx, external_watch_rx) = tokio::sync::mpsc::unbounded_channel();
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
            _subscriptions: vec![prompt_sub, palette_sub, search_sub, folder_search_sub],
            commands,
            plugins,
            runtime,
            request_tx,
            bridge_rx: Some(bridge_rx),
            pending_requests: VecDeque::new(),
            autosave_epoch: 0,
            external_open_urls: boot.open_urls,
            external_open_notify: boot.open_urls_notify,
            external_watch_tx,
            external_watch_rx: Some(external_watch_rx),
            external_watch_busy: false,
            settings,
            recent_files,
            update_tx,
            update_rx: Some(update_rx),
            update_state: UpdateState::Idle,
            updater_auto_check: updater_config.auto_check,
            compare_dialog: None,
            plugin_settings_dialog: None,
            pending_tab_close: None,
            show_settings: false,
            pending_plugin_auth: None,
            pending_external_change: None,
            folder,
            search,
            search_tx,
            search_rx: Some(search_rx),
            search_epoch: 0,
            authorized_plugins,
            external_ignored,
            app_settings,
        };
        workspace.ensure_active_editor(window, cx);
        workspace.apply_cli_editor_options(initial_goto, initial_find, window, cx);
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
        cx.spawn(async move |weak, cx| {
            while let Some(first) = rx.recv().await {
                let mut batch = Vec::new();
                batch.push(first);
                while let Ok(req) = rx.try_recv() {
                    batch.push(req);
                }
                let pushed = weak.update(cx, |this, cx| {
                    this.pending_requests.extend(batch);
                    cx.notify();
                });
                if pushed.is_err() {
                    break;
                }
            }
        })
        .detach();

        // 等待平台“打开方式/右键打开”回调的唤醒通知，并作为新标签页打开。
        let open_urls = self.external_open_urls.clone();
        let open_urls_notify = self.external_open_notify.clone();
        cx.spawn(async move |weak, cx| loop {
            let pending: Vec<String> = {
                let mut guard = open_urls
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                std::mem::take(&mut *guard)
            };
            if pending.is_empty() {
                open_urls_notify.notified().await;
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

        // 接收目录搜索后台结果并更新面板。
        if let Some(mut search_rx) = self.search_rx.take() {
            cx.spawn(async move |weak, cx| {
                while let Some(message) = search_rx.recv().await {
                    if weak
                        .update(cx, |this, cx| this.handle_search_message(message, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }

        // 接收后台文件指纹扫描结果。
        if let Some(mut watch_rx) = self.external_watch_rx.take() {
            cx.spawn(async move |weak, cx| {
                while let Some(changes) = watch_rx.recv().await {
                    if weak
                        .update(cx, |this, cx| {
                            this.handle_external_watch_changes(changes, cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }

        // 每秒触发一次后台指纹扫描（文件元数据读取不占用主线程）。
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(1000))
                .await;
            if weak
                .update(cx, |this, cx| this.poll_external_changes(cx))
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
        let slot = EditorSlot::new(&doc, window, self.app_settings.word_wrap, cx);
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
            || self.show_settings
            || self.pending_plugin_auth.is_some()
            || self.pending_external_change.is_some()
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
        if let Some(doc) = self.documents.get(doc_id).cloned() {
            if let Some(slot) = self.editors.get_mut(&doc_id) {
                slot.sync_preview(&doc, cx);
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
                self.external_ignored.remove(&id);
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
                self.external_ignored.remove(&id);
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
        self.external_ignored.remove(&id);
        if self
            .pending_external_change
            .as_ref()
            .is_some_and(|pending| pending.doc_id == id)
        {
            self.pending_external_change = None;
        }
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
        // 从源码切到预览/分栏时补一次预览同步，源码模式下不提前解析。
        if let Some(doc) = self.documents.get(doc_id).cloned() {
            if let Some(slot) = self.editors.get_mut(&doc_id) {
                slot.sync_preview(&doc, cx);
            }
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
        if let Some(doc) = self.documents.get(id).cloned() {
            if let Some(slot) = self.editors.get_mut(&id) {
                slot.sync_preview(&doc, cx);
            }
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
        if let Some(doc) = self.documents.get(id).cloned() {
            if let Some(slot) = self.editors.get_mut(&id) {
                slot.sync_preview(&doc, cx);
            }
        }
        self.status = StatusMessage::success(format!("文件类型已自动检测为 {label}"));
        self.schedule_autosave(cx);
        cx.notify();
    }

    fn apply_text_tool(&mut self, tool: &str, cx: &mut Context<Self>) {
        if self.apply_selection_text_tool(tool, cx) {
            return;
        }
        let Some(doc) = self.documents.active() else {
            return;
        };
        let input = doc.content().to_string();
        if tool == "json_validate" {
            match validate_json(&input) {
                Ok(()) => self.status = StatusMessage::success("JSON 格式有效"),
                Err(err) => self.status = StatusMessage::error(format!("JSON 校验失败: {err}")),
            }
            cx.notify();
            return;
        }
        let (label, result) = match tool {
            "json_format" => ("格式化 JSON", format_json(&input, true, false)),
            "json_minify" => ("压缩 JSON", format_json(&input, false, false)),
            "json_sort_keys" => ("按 key 排序并格式化 JSON", format_json(&input, true, true)),
            "xml_format" => ("格式化 XML", format_xml(&input)),
            "html_format" => ("格式化 HTML", format_html(&input)),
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

    fn on_search_in_files(
        &mut self,
        _: &SearchInFilesAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_search_panel(Some(window), cx);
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

    fn on_search_in_folder(
        &mut self,
        action: &SearchInFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = PathBuf::from(&action.path);
        self.set_search_root(path, cx);
        let input = self.search.query_input.clone();
        self.focus_input(&input, window, cx);
        cx.notify();
    }

    fn on_reveal_path(
        &mut self,
        action: &RevealPath,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reveal_path_in_file_manager(Path::new(&action.path), cx);
    }

    fn on_quit(&mut self, _: &QuitAction, _window: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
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
            .on_action(cx.listener(Self::on_search_in_files))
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
            .on_action(cx.listener(Self::on_search_in_folder))
            .on_action(cx.listener(Self::on_reveal_path))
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
    #[test]
    fn persists_folder_authorization_and_app_settings() {
        let dir = tempfile::tempdir().unwrap();
        let session = FolderSession {
            root: Some(PathBuf::from("/tmp/project")),
            expanded: vec![PathBuf::from("/tmp/project/src")],
            root_expanded: true,
        };
        save_folder_session(dir.path(), &session).unwrap();
        let restored = load_folder_session(dir.path()).unwrap();
        assert_eq!(restored.root, session.root);
        assert_eq!(restored.expanded, session.expanded);
        assert!(load_folder_session(&dir.path().join("missing")).is_err());

        let mut authorized = HashSet::new();
        authorized.insert("ai-transform".to_string());
        save_authorized_plugins(dir.path(), &authorized).unwrap();
        assert_eq!(load_authorized_plugins(dir.path()), authorized);

        let settings = AppSettings { word_wrap: true };
        save_app_settings(dir.path(), &settings).unwrap();
        assert!(load_app_settings(dir.path()).word_wrap);
        std::fs::write(dir.path().join(APP_SETTINGS_FILE), b"{broken").unwrap();
        assert!(!load_app_settings(dir.path()).word_wrap);
    }
}

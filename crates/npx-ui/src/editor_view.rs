//! 编辑器视图槽：把 gpui-component `EditorState` 与核心 `Document` 绑定并处理输入同步。

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{
    EditorState, InputEvent, LineDecoration, LineDecorationCollection, LineDecorationProvider,
    TextDecoration, TextDecorationCollection,
};
use gpui_kit::component::text::TextViewState;
use gpui_kit::{
    component::ActiveTheme as _, rgba, App, AppContext as _, Context, Entity, HighlightStyle,
    ScrollHandle, Subscription, Window,
};
use npx_core::{Document, MarkdownViewMode, SyntaxId};

use crate::workspace::Workspace;

/// 每个标签页对应一个 EditorState，避免切换标签时丢失撤销栈。
pub struct EditorSlot {
    pub state: Entity<EditorState>,
    /// 上次同步到编辑器 UI 的文档 revision，用于检测插件/外部改动。
    pub applied_revision: u64,
    /// 保持订阅存活；Drop 时自动取消。
    pub subscription: Subscription,
    /// 选中相同内容高亮集合；首次出现选区时延迟创建。
    match_highlights: Option<TextDecorationCollection>,
    /// 监听编辑器状态变化（选区移动、输入等）并刷新高亮；仅用于保持订阅存活。
    _highlight_subscription: Subscription,
    /// 书签所在零起始行号；与行装饰 provider 共享，便于切换时立即重绘。
    pub bookmarks: Rc<RefCell<BTreeSet<usize>>>,
    /// 书签行装饰集合；仅用于保持集合句柄存活。
    _bookmark_collection: LineDecorationCollection,
    /// Markdown 预览滚动位置；每个标签页独立保存，切换标签后恢复原位置。
    pub preview_scroll: ScrollHandle,
    /// 持久化 Markdown 预览解析状态，避免切换标签时重建并丢失高度/位置。
    pub preview_state: Option<Entity<TextViewState>>,
    /// 最近同步到预览状态的文档 revision。
    preview_revision: u64,
}

/// 书签行装饰提供者：在 gutter 显示星标并给整行淡色背景。
struct BookmarkLineProvider {
    lines: Rc<RefCell<BTreeSet<usize>>>,
}

impl LineDecorationProvider for BookmarkLineProvider {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let color = cx.theme().primary;
        let background = cx.theme().primary.opacity(0.08);
        self.lines
            .borrow()
            .range(rows)
            .map(|&row| {
                LineDecoration::new(row)
                    .with_background(background)
                    .with_gutter_icon("icons/star.svg", color)
            })
            .collect()
    }

    fn has_gutter_icons(&self) -> bool {
        true
    }
}

impl EditorSlot {
    /// 根据文档内容与语法创建编辑器，并订阅文本变化回写核心文档。
    pub fn new(
        doc: &Document,
        window: &mut Window,
        word_wrap: bool,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let doc_id = doc.id();
        let content = doc.content().to_string();
        let language = doc.syntax().highlighter_language().to_string();
        let state: Entity<EditorState> = cx.new(|cx| {
            EditorState::new(window, cx)
                .default_value(content)
                .language(language)
        });
        if word_wrap {
            state.update(cx, |state, cx| state.set_soft_wrap(true, window, cx));
        }
        let subscription = cx.subscribe(
            &state,
            move |this: &mut Workspace, _state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_editor_changed(doc_id, cx);
                }
            },
        );
        // 编辑器没有单独的“选区变化”事件，通过观察实体通知捕获光标/选区移动。
        let highlight_subscription = cx.observe(&state, move |this: &mut Workspace, _state, cx| {
            this.refresh_editor_match_highlights(doc_id, cx);
        });
        let bookmarks = Rc::new(RefCell::new(BTreeSet::new()));
        let bookmark_collection = state.update(cx, |state, cx| {
            state.create_line_decorations_collection(
                Rc::new(BookmarkLineProvider {
                    lines: bookmarks.clone(),
                }),
                cx,
            )
        });
        let mut slot = Self {
            state,
            applied_revision: doc.revision(),
            subscription,
            match_highlights: None,
            _highlight_subscription: highlight_subscription,
            bookmarks,
            _bookmark_collection: bookmark_collection,
            preview_scroll: ScrollHandle::new(),
            preview_state: None,
            preview_revision: 0,
        };
        slot.sync_preview(doc, cx);
        slot
    }

    /// 同步 Markdown 预览状态：首次创建 `TextViewState`，内容变化时更新文本。
    ///
    /// 预览状态按标签页持久化，切换标签不会重建解析器或把内容高度瞬间清空；
    /// 源码模式下预览不可见，跳过全文拷贝与 Markdown 解析。
    pub fn sync_preview(&mut self, doc: &Document, cx: &mut Context<Workspace>) {
        if !matches!(doc.syntax(), SyntaxId::Markdown)
            || !matches!(
                doc.markdown_view_mode(),
                MarkdownViewMode::Preview | MarkdownViewMode::Split
            )
        {
            return;
        }
        let revision = doc.revision();
        if self
            .preview_state
            .as_ref()
            .is_some_and(|_| self.preview_revision == revision)
        {
            return;
        }
        let content = doc.content().to_string();
        if let Some(state) = &self.preview_state {
            let state = state.clone();
            state.update(cx, |state, cx| state.set_text(&content, cx));
        } else {
            let state = cx.new(|cx| TextViewState::markdown(&content, cx));
            self.preview_state = Some(state);
        }
        self.preview_revision = revision;
    }

    /// 切换当前行书签并返回切换后的状态（true 表示添加）。
    pub fn toggle_bookmark(&self, cx: &mut Context<Workspace>) -> Option<(usize, bool)> {
        let line = self.state.read(cx).cursor_position().line as usize;
        let inserted = {
            let mut bookmarks = self.bookmarks.borrow_mut();
            if bookmarks.remove(&line) {
                false
            } else {
                bookmarks.insert(line);
                true
            }
        };
        self.state.update(cx, |_, cx| cx.notify());
        Some((line, inserted))
    }

    /// 清空当前标签页全部书签，返回清除数量。
    pub fn clear_bookmarks(&self, cx: &mut Context<Workspace>) -> usize {
        let removed = {
            let mut bookmarks = self.bookmarks.borrow_mut();
            let count = bookmarks.len();
            bookmarks.clear();
            count
        };
        if removed > 0 {
            self.state.update(cx, |_, cx| cx.notify());
        }
        removed
    }

    /// 返回排序后的书签行号列表。
    pub fn bookmark_lines(&self) -> Vec<usize> {
        self.bookmarks.borrow().iter().copied().collect()
    }

    /// 查找下一处书签（循环），当前行为可选排除项。
    pub fn next_bookmark_line(&self, current_line: usize) -> Option<usize> {
        let bookmarks = self.bookmarks.borrow();
        if bookmarks.is_empty() {
            return None;
        }
        bookmarks
            .range((current_line + 1)..)
            .next()
            .copied()
            .or_else(|| bookmarks.iter().next().copied())
    }

    /// 查找上一处书签（循环）。
    pub fn prev_bookmark_line(&self, current_line: usize) -> Option<usize> {
        let bookmarks = self.bookmarks.borrow();
        if bookmarks.is_empty() {
            return None;
        }
        bookmarks
            .range(..current_line)
            .next_back()
            .copied()
            .or_else(|| bookmarks.iter().next_back().copied())
    }

    /// 根据当前选区刷新同内容高亮：选中单个单词或单行内容时，
    /// 在编辑器内高亮其他相同片段（跳过当前选区本身）。
    pub fn refresh_match_highlights(&mut self, cx: &mut Context<Workspace>) {
        let (selection, document_bytes) = {
            let state = self.state.read(cx);
            (state.selected_range(), state.text().len())
        };
        let too_large = document_bytes > MAX_HIGHLIGHT_DOC_BYTES
            || selection.end.saturating_sub(selection.start) > MAX_HIGHLIGHT_NEEDLE_BYTES;
        // 空选区、超长选区或超大文档直接清空已有高亮，避免每次光标移动都拷贝整篇文本。
        if selection.is_empty() || too_large {
            self.clear_match_highlights(cx);
            return;
        }
        let content = self.state.read(cx).value().to_string();
        let ranges = find_selection_matches(&content, &selection);
        if let Some(collection) = &self.match_highlights {
            if collection.get_ranges(cx) == ranges {
                return;
            }
            let decorations = highlight_decorations(ranges);
            collection.set(decorations, cx);
        } else if !ranges.is_empty() {
            let decorations = highlight_decorations(ranges);
            let collection = self.state.update(cx, |state, cx| {
                state.create_decorations_collection(decorations, cx)
            });
            self.match_highlights = Some(collection);
        }
    }

    /// 清空同词高亮集合，保留句柄以便下次选区变化时复用。
    fn clear_match_highlights(&mut self, cx: &mut Context<Workspace>) {
        if let Some(collection) = &self.match_highlights {
            if !collection.get_ranges(cx).is_empty() {
                collection.set(Vec::new(), cx);
            }
        }
    }

    /// 当核心文档 revision 更新（如插件写回、Diff 接受、格式化）后刷新编辑器内容。
    ///
    /// `EditorState::set_value` 不会触发 `InputEvent::Change`，所以不会反向改写文档。
    pub fn sync_from_doc(
        &mut self,
        doc: &Document,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        if self.applied_revision != doc.revision() {
            let current = self.state.read(cx).value().to_string();
            if current != doc.content() {
                let text = doc.content().to_string();
                self.state.update(cx, |state, cx| {
                    state.set_value(text, window, cx);
                });
            }
            self.applied_revision = doc.revision();
        }
        self.sync_preview(doc, cx);
    }
}

/// 选中内容高亮允许的最大字符数，避免选中大段文本时生成大量装饰。
const MAX_HIGHLIGHT_NEEDLE_CHARS: usize = 200;
/// 单次最多高亮的命中数量，防止超大文件产生过多装饰拖慢绘制。
const MAX_HIGHLIGHT_MATCHES: usize = 500;
/// 选区高亮允许的最大 UTF-8 字节数（200 字符按 4 字节上界估算）。
const MAX_HIGHLIGHT_NEEDLE_BYTES: usize = MAX_HIGHLIGHT_NEEDLE_CHARS * 4;
/// 文档超过该体积时跳过全篇同词查找，避免大文件选中单词触发 O(n) 拷贝与扫描。
const MAX_HIGHLIGHT_DOC_BYTES: usize = 2 * 1024 * 1024;

/// 计算编辑器中与当前选区内容相同的所有位置（UTF-8 字节范围）。
///
/// 空白选区、跨行选区或过长选区不触发高亮；当前选区自身不重复绘制背景，
/// 以保留系统选区颜色。
fn find_selection_matches(content: &str, selection: &Range<usize>) -> Vec<Range<usize>> {
    if selection.is_empty()
        || selection.end > content.len()
        || !content.is_char_boundary(selection.start)
        || !content.is_char_boundary(selection.end)
    {
        return Vec::new();
    }
    let needle = &content[selection.clone()];
    if needle.trim().is_empty()
        || needle.contains(['\n', '\r'])
        || needle.chars().count() > MAX_HIGHLIGHT_NEEDLE_CHARS
    {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut from = 0;
    while ranges.len() < MAX_HIGHLIGHT_MATCHES {
        let Some(pos) = content[from..].find(needle) else {
            break;
        };
        let start = from + pos;
        let end = start + needle.len();
        if start != selection.start || end != selection.end {
            ranges.push(start..end);
        }
        from = end;
    }
    ranges
}

/// 把匹配范围转换为半透明黄色背景的文本装饰，浅色/深色主题下都清晰可见。
fn highlight_decorations(ranges: Vec<Range<usize>>) -> Vec<TextDecoration> {
    let style = HighlightStyle {
        background_color: Some(rgba(0xffd54f66).into()),
        ..Default::default()
    };
    ranges
        .into_iter()
        .map(|range| TextDecoration::new(range, style))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_all_occurrences_except_active_selection() {
        let content = "foo bar foo baz foo";
        let selection = 0..3;
        let matches = find_selection_matches(content, &selection);
        assert_eq!(matches, vec![8..11, 16..19]);

        // 选区位于中间时也不重复高亮自身。
        let matches = find_selection_matches(content, &(8..11));
        assert_eq!(matches, vec![0..3, 16..19]);
    }

    #[test]
    fn supports_unicode_selection_and_ignores_invalid_ranges() {
        let content = "你好 世界 你好";
        let first = content.find("你好").unwrap();
        let selection = first..first + "你好".len();
        let expected_start = content.rfind("你好").unwrap();
        let matches = find_selection_matches(content, &selection);
        assert_eq!(matches, vec![expected_start..expected_start + "你好".len()]);

        assert!(find_selection_matches(content, &(0..0)).is_empty());
        assert!(find_selection_matches("abc", &(0..1)).is_empty());
        assert!(find_selection_matches("a\nb a\nb", &(0..3)).is_empty());
    }

    #[test]
    fn ignores_whitespace_and_overlong_selections() {
        assert!(find_selection_matches("a   b a   b", &(1..4)).is_empty());
        let long = "x".repeat(MAX_HIGHLIGHT_NEEDLE_CHARS + 1);
        let content = format!("{long} {long}");
        assert!(find_selection_matches(&content, &(0..long.len())).is_empty());
    }
}

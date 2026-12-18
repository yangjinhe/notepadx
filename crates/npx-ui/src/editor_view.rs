//! 编辑器视图槽：把 gpui-component `EditorState` 与核心 `Document` 绑定并处理输入同步。

use gpui_kit::component::input::{EditorState, InputEvent};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};
use npx_core::Document;

use crate::workspace::Workspace;

/// 每个标签页对应一个 EditorState，避免切换标签时丢失撤销栈。
pub struct EditorSlot {
    pub state: Entity<EditorState>,
    /// 上次同步到编辑器 UI 的文档 revision，用于检测插件/外部改动。
    pub applied_revision: u64,
    /// 保持订阅存活；Drop 时自动取消。
    pub subscription: Subscription,
}

impl EditorSlot {
    /// 根据文档内容与语法创建编辑器，并订阅文本变化回写核心文档。
    pub fn new(doc: &Document, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let doc_id = doc.id();
        let content = doc.content().to_string();
        let language = doc.syntax().highlighter_language().to_string();
        let state: Entity<EditorState> = cx.new(|cx| {
            EditorState::new(window, cx)
                .default_value(content)
                .language(language)
        });
        let subscription = cx.subscribe(
            &state,
            move |this: &mut Workspace, _state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_editor_changed(doc_id, cx);
                }
            },
        );
        Self {
            state,
            applied_revision: doc.revision(),
            subscription,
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
    }
}

//! Diff 视图渲染辅助：并排 Diff 与 Inline Diff 建议共用同一套行/片段模型。

use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, App, Div, ElementId, Hsla, IntoElement, ParentElement as _,
    ScrollHandle, Styled as _,
};
use npx_core::{diff_texts, DiffResult, DiffRow, InlineSegment, LineChange, SegmentKind};

/// 差异跳转时使用的估算行高（像素），与渲染字号保持一致。
const DIFF_ROW_ESTIMATE_HEIGHT: f32 = 24.0;

/// 并排 Diff 视图状态。
pub struct SideBySideDiffView {
    pub left_title: String,
    pub right_title: String,
    pub result: DiffResult,
    /// 当前选中的差异行索引（`result.rows` 下标）。
    pub current_row: Option<usize>,
    /// 差异滚动视图句柄，用于跳转到上一处/下一处差异。
    pub scroll_handle: ScrollHandle,
}

impl SideBySideDiffView {
    /// 从左右文本构造 Diff 状态。
    pub fn new(
        left_title: impl Into<String>,
        right_title: impl Into<String>,
        left: &str,
        right: &str,
    ) -> Self {
        Self {
            left_title: left_title.into(),
            right_title: right_title.into(),
            result: diff_texts(left, right),
            current_row: None,
            scroll_handle: ScrollHandle::new(),
        }
    }

    /// 跳转到下一处或上一处差异，返回 `(当前位置, 总差异数)`；无差异时返回 None。
    pub fn jump_change(&mut self, forward: bool) -> Option<(usize, usize)> {
        let changes = self.result.change_rows();
        if changes.is_empty() {
            self.current_row = None;
            return None;
        }
        let current_pos = self
            .current_row
            .and_then(|row| changes.iter().position(|candidate| *candidate == row));
        let next_pos = match (current_pos, forward) {
            (Some(index), true) => (index + 1) % changes.len(),
            (Some(index), false) => (index + changes.len() - 1) % changes.len(),
            (None, true) => 0,
            (None, false) => changes.len() - 1,
        };
        let row = changes[next_pos];
        self.current_row = Some(row);
        // 简化实现：按估算行高设置滚动偏移，避免为每行维护虚拟列表状态。
        self.scroll_handle
            .set_offset(point(px(0.), px(row as f32 * DIFF_ROW_ESTIMATE_HEIGHT)));
        Some((next_pos + 1, changes.len()))
    }
}

/// 行背景色（旧侧红、新侧绿），低透明度以免盖过文本。
fn row_bg(change: LineChange, is_old: bool, app: &App) -> Option<Hsla> {
    let theme = app.theme();
    match (change, is_old) {
        (LineChange::Delete, true) | (LineChange::Replace, true) => {
            Some(theme.danger.opacity(0.14))
        }
        (LineChange::Insert, false) | (LineChange::Replace, false) => {
            Some(theme.success.opacity(0.14))
        }
        _ => None,
    }
}

/// 根据行内片段与行变更生成带高亮着色的文本元素。
fn render_cell_text(
    row_idx: usize,
    side: &str,
    text: &str,
    inline: &[InlineSegment],
    change: LineChange,
    is_old: bool,
    app: &App,
) -> AnyElement {
    let plain_id = ElementId::Name(format!("diff-{row_idx}-{side}").into());
    if inline.is_empty() || !matches!(change, LineChange::Replace) {
        return Label::new(text.to_string()).id(plain_id).into_any_element();
    }
    let theme = app.theme();
    let mut spans = Vec::new();
    for (seg_idx, seg) in inline.iter().enumerate() {
        let highlight = match (seg.kind, is_old) {
            (SegmentKind::Equal, _) => None,
            (SegmentKind::Delete, true) => Some(theme.danger.opacity(0.35)),
            (SegmentKind::Insert, false) => Some(theme.success.opacity(0.35)),
            _ => None,
        };
        let label = Label::new(seg.text.clone()).id(ElementId::Name(
            format!("diff-{row_idx}-{side}-{seg_idx}").into(),
        ));
        spans.push(
            div()
                .when_some(highlight, |this, bg| this.bg(bg))
                .child(label)
                .into_any_element(),
        );
    }
    h_flex().items_center().children(spans).into_any_element()
}

/// 渲染单行并排 Diff。
fn render_row(row_idx: usize, row: &DiffRow, is_current: bool, app: &App) -> AnyElement {
    let line_no = |n: Option<usize>| n.map(|v| v.to_string()).unwrap_or_default();
    let old_bg = row_bg(row.change, true, app).unwrap_or_else(|| app.theme().transparent);
    let new_bg = row_bg(row.change, false, app).unwrap_or_else(|| app.theme().transparent);
    let text_color = app.theme().foreground;
    let muted = app.theme().muted_foreground;
    h_flex()
        .w_full()
        .items_start()
        .text_xs()
        .when(is_current, |this| this.bg(app.theme().list_active))
        .child(
            div()
                .w(px(40.))
                .flex_none()
                .pr_2()
                .text_color(muted)
                .child(Label::new(line_no(row.old_line)).id(format!("diff-{row_idx}-oldno"))),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .px_1()
                .bg(old_bg)
                .text_color(text_color)
                .child(render_cell_text(
                    row_idx,
                    "old",
                    row.old_text.as_deref().unwrap_or(""),
                    &row.old_inline,
                    row.change,
                    true,
                    app,
                )),
        )
        .child(
            div()
                .w(px(40.))
                .flex_none()
                .pr_2()
                .text_color(muted)
                .child(Label::new(line_no(row.new_line)).id(format!("diff-{row_idx}-newno"))),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .px_1()
                .bg(new_bg)
                .text_color(text_color)
                .child(render_cell_text(
                    row_idx,
                    "new",
                    row.new_text.as_deref().unwrap_or(""),
                    &row.new_inline,
                    row.change,
                    false,
                    app,
                )),
        )
        .into_any_element()
}

/// 渲染 Diff 行列表（供 Inline Diff 等不需要当前差异高亮的场景复用）。
pub fn render_diff_rows(result: &DiffResult, app: &App) -> Div {
    render_diff_rows_with_current(result, None, app)
}

/// 渲染 Diff 行列表，并可选高亮当前用于差异跳转的行。
pub fn render_diff_rows_with_current(
    result: &DiffResult,
    current_row: Option<usize>,
    app: &App,
) -> Div {
    let rows: Vec<AnyElement> = result
        .rows
        .iter()
        .enumerate()
        .map(|(idx, row)| render_row(idx, row, current_row == Some(idx), app))
        .collect();
    v_flex().w_full().gap(px(1.)).children(rows)
}

/// 说明标签，显示增删统计。
pub fn stats_text(result: &DiffResult) -> String {
    format!(
        "+{}  -{}  ={} 行",
        result.stats.additions, result.stats.deletions, result.stats.unchanged
    )
}

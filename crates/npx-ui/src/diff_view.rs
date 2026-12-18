//! Diff 视图渲染辅助：并排 Diff 与 Inline Diff 建议共用同一套行/片段模型。

use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, Div, ElementId, Hsla, IntoElement, ParentElement as _, Styled as _,
};
use npx_core::{diff_texts, DiffResult, DiffRow, InlineSegment, LineChange, SegmentKind};

/// 并排 Diff 视图状态。
pub struct SideBySideDiffView {
    pub left_title: String,
    pub right_title: String,
    pub result: DiffResult,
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
        }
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
fn render_row(row_idx: usize, row: &DiffRow, app: &App) -> AnyElement {
    let line_no = |n: Option<usize>| n.map(|v| v.to_string()).unwrap_or_default();
    let old_bg = row_bg(row.change, true, app).unwrap_or_else(|| app.theme().transparent);
    let new_bg = row_bg(row.change, false, app).unwrap_or_else(|| app.theme().transparent);
    let text_color = app.theme().foreground;
    let muted = app.theme().muted_foreground;
    h_flex()
        .w_full()
        .items_start()
        .text_xs()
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

/// 渲染 Diff 行列表（供并排 Diff 与 Inline Diff 面板复用）。
pub fn render_diff_rows(result: &DiffResult, app: &App) -> Div {
    let rows: Vec<AnyElement> = result
        .rows
        .iter()
        .enumerate()
        .map(|(idx, row)| render_row(idx, row, app))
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

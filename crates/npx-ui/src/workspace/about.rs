//! 关于 NotepadX 弹窗：应用图标、版本号、GitHub 仓库入口与更新检查状态。

use super::*;

impl Workspace {
    /// 渲染关于弹窗主体面板（外层遮罩由 `render_overlays` 统一提供）。
    pub(super) fn render_about_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let version = env!("CARGO_PKG_VERSION");
        let checking = matches!(self.update_state, UpdateState::Checking);
        let mut panel = v_flex()
        .w(px(540.))
        .gap_4()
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
                                            .on_click(cx.listener(move |_this, _, _window, cx| {
                                                cx.open_url(&release_url);
                                            })),
                                    )
                                    .child(
                                        Button::new("about-download-update")
                                            .primary()
                                            .compact()
                                            .icon(IconName::Download)
                                            .label("下载新版本")
                                            .on_click(cx.listener(move |_this, _, _window, cx| {
                                                cx.open_url(&download_url);
                                            })),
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

        panel.into_any_element()
    }
}

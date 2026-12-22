//! 全局设置弹窗：宿主偏好、更新检查开关、插件设置入口与数据目录信息。

use super::*;

impl Workspace {
    /// 渲染全局设置弹窗主体面板（外层遮罩由 `render_overlays` 统一提供）。
    pub(super) fn render_settings_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = v_flex()
            .w(px(640.))
            .max_h(relative(0.82))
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
                    .child(Label::new("设置").text_lg())
                    .child(
                        Button::new("settings-close")
                            .ghost()
                            .compact()
                            .icon(IconName::X)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.show_settings = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        Label::new("更新")
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        Checkbox::new("settings-auto-update")
                            .label("启动时自动检查更新")
                            .checked(self.updater_auto_check)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.updater_auto_check = *checked;
                                this.persist_updater_config();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        Label::new("编辑器")
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        Checkbox::new("settings-word-wrap")
                            .label("自动换行")
                            .checked(self.app_settings.word_wrap)
                            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                                this.set_word_wrap(*checked, window, cx);
                            })),
                    ),
            );

        let plugin_rows: Vec<(String, String, bool)> = self
            .plugins
            .plugins()
            .into_iter()
            .map(|manifest| {
                (
                    manifest.id.clone(),
                    manifest.name.clone(),
                    !manifest.contributes.settings.is_empty(),
                )
            })
            .collect();
        let mut plugin_section = v_flex().w_full().gap_1().child(
            Label::new("插件设置")
                .text_xs()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground),
        );
        if plugin_rows.is_empty() {
            plugin_section = plugin_section.child(
                Label::new("暂无已加载插件")
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            );
        }
        for (id, name, has_settings) in plugin_rows {
            let command_id = format!("plugin.settings.{id}");
            plugin_section = plugin_section.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .child(Label::new(name).text_sm())
                    .when(has_settings, |this| {
                        this.child(
                            Button::new(format!("settings-plugin-{id}"))
                                .ghost()
                                .compact()
                                .label("打开设置...")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.show_settings = false;
                                    this.execute_command_by_id(&command_id, Some(window), cx);
                                })),
                        )
                    })
                    .when(!has_settings, |this| {
                        this.child(
                            Label::new("无可配置项")
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        )
                    }),
            );
        }
        panel = panel.child(plugin_section).child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    Label::new("数据目录")
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground),
                )
                .child(
                    Label::new(self.data_dir.display().to_string())
                        .text_sm()
                        .text_color(cx.theme().foreground),
                )
                .when(self.portable, |this| {
                    this.child(
                        Label::new("当前为便携模式（Portable）")
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                }),
        );
        panel = panel.child(
            h_flex().w_full().justify_end().child(
                Button::new("settings-done")
                    .primary()
                    .label("关闭")
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.show_settings = false;
                        cx.notify();
                    })),
            ),
        );
        panel.into_any_element()
    }
}

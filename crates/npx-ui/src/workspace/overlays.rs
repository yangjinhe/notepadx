//! 工作区浮层与弹窗渲染：对比选择、插件设置、提示/选择/Inline Diff、关于、命令面板与关闭确认。

use super::*;

impl Workspace {
    pub(super) fn render_overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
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

        if self.show_settings {
            layers.push(
                backdrop()
                    .child(self.render_settings_dialog(cx))
                    .into_any_element(),
            );
        }

        if let Some(request) = &self.pending_plugin_auth {
            let plugin_name = request.plugin_name.clone();
            let permissions = request.permissions.clone();
            let mut panel = modal_panel(cx, 520.)
                .child(Label::new(format!("插件 {plugin_name} 请求权限")).text_lg())
                .child(
                    Label::new("该插件首次使用受保护能力，确认后才会执行当前命令：")
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                );
            for permission in permissions {
                panel = panel.child(
                    Label::new(format!("• {permission}"))
                        .text_sm()
                        .text_color(cx.theme().foreground),
                );
            }
            panel = panel.child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("plugin-auth-deny")
                            .ghost()
                            .label("拒绝")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.deny_pending_plugin_auth(cx);
                            })),
                    )
                    .child(
                        Button::new("plugin-auth-allow")
                            .primary()
                            .label("允许并继续")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.allow_pending_plugin_auth(cx);
                            })),
                    ),
            );
            layers.push(backdrop().child(panel).into_any_element());
        }

        if let Some(change) = &self.pending_external_change {
            let title = change.title.clone();
            let panel = modal_panel(cx, 480.)
                .child(Label::new("文件已被外部修改").text_lg())
                .child(
                    Label::new(format!(
                        "“{title}”在磁盘上已被其他程序修改。\n重新加载会丢弃当前未保存的更改。"
                    ))
                    .text_sm(),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("external-change-ignore")
                                .ghost()
                                .label("忽略")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.ignore_pending_external_change(cx);
                                })),
                        )
                        .child(
                            Button::new("external-change-reload")
                                .primary()
                                .label("重新加载")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reload_pending_external_change(window, cx);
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
            layers.push(
                backdrop()
                    .child(self.render_about_dialog(cx))
                    .into_any_element(),
            );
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

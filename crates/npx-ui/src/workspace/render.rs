//! 工作区界面渲染：标题栏、工具栏、侧边栏、查找栏、编辑区、Diff 与状态栏。

use super::*;

impl Workspace {
    pub(super) fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_menu_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_find_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

    pub(super) fn render_editor_area(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
    pub(super) fn render_markdown_preview_pane(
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

    pub(super) fn render_diff_area(&self, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
}

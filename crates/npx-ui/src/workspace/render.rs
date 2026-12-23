//! 工作区界面渲染：标题栏、工具栏、侧边栏、查找栏、编辑区、Diff 与状态栏。

use super::*;

/// 渲染侧栏区块标题，统一左边距、字号与颜色。
fn sidebar_section_title(title: &'static str, muted: gpui_kit::Hsla) -> impl IntoElement {
    h_flex().w_full().items_center().px_3().pt_3().pb_1().child(
        Label::new(title)
            .text_xs()
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(muted),
    )
}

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
        let muted = cx.theme().muted_foreground;
        let foreground = cx.theme().foreground;
        let primary = cx.theme().primary;
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let border = cx.theme().border;
        let active_id = self.documents.active_id();
        let mut sections: Vec<AnyElement> = Vec::new();

        // 顶部导航栏：仅保留快速入口，避免无内容时侧栏被固定区块占满。
        let sidebar_header = h_flex()
            .w_full()
            .flex_none()
            .items_center()
            .justify_between()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(border)
            .child(
                Label::new("导航")
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(muted),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_0p5()
                    .child(
                        Button::new("sidebar-open-folder")
                            .ghost()
                            .compact()
                            .icon(IconName::FolderOpen)
                            .tooltip("打开 / 切换文件夹")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.open_folder_dialog(cx);
                            })),
                    )
                    .child(
                        Button::new("sidebar-search-files")
                            .ghost()
                            .compact()
                            .icon(IconName::Search)
                            .selected(self.search.visible)
                            .tooltip("在文件中搜索 (Ctrl/Cmd+Shift+F)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_search_panel(Some(window), cx);
                            })),
                    ),
            );

        // 文档列表：仅在存在多个标签页时展示，单文件时隐藏以节省空间。
        if self.documents.len() > 1 {
            let mut doc_rows = v_flex().w_full().px_2().gap(px(1.));
            for id in self.documents.order().to_vec() {
                let Some(doc) = self.documents.get(id) else {
                    continue;
                };
                let is_active = Some(id) == active_id;
                let title = doc.title().to_string();
                let icon_color = if is_active { foreground } else { muted };
                let row = h_flex()
                    .id(format!("side-tab-{}", id.0))
                    .w_full()
                    .h(px(26.))
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(is_active, |this| this.bg(active_bg))
                    .hover(move |style| style.bg(hover_bg))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let idx = this
                            .documents
                            .order()
                            .iter()
                            .position(|x| *x == id)
                            .unwrap_or(0);
                        this.activate_tab_index(idx, window, cx);
                    }))
                    .child(
                        Icon::new(IconName::FileText)
                            .xsmall()
                            .text_color(icon_color),
                    )
                    .child(
                        div().flex_1().min_w(px(0.)).overflow_hidden().child(
                            Label::new(title)
                                .text_sm()
                                .truncate()
                                .when(is_active, |label| {
                                    label
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(foreground)
                                }),
                        ),
                    )
                    .when(doc.is_dirty(), |this| {
                        this.child(
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .flex_none()
                                .rounded(px(3.))
                                .bg(primary),
                        )
                    });
                doc_rows = doc_rows.child(row);
            }
            sections.push(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(sidebar_section_title("文档", muted))
                    .child(doc_rows)
                    .into_any_element(),
            );
        }

        // 文件夹工作区：仅在打开文件夹时展示，采用紧凑左对齐树形布局。
        if let Some(folder) = &self.folder {
            let rows = folder.visible_rows();
            let total_rows = rows.len();
            let active_path = self
                .documents
                .active()
                .and_then(|doc| doc.path())
                .map(Path::to_path_buf);
            let mut tree = v_flex().w_full().px_2().gap(px(1.));
            for row in rows.into_iter().take(300) {
                let depth = row.depth;
                let path = row.path.clone();
                let name = row.name.clone();
                let path_for_ctx = path.to_string_lossy().into_owned();
                let indent = 6. + depth as f32 * 14.;
                if row.is_dir {
                    let expanded = folder.is_expanded(&row.path);
                    let path_for_toggle = path.clone();
                    let path_ctx_search = path_for_ctx.clone();
                    let path_ctx_reveal = path_for_ctx;
                    let chevron = if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    };
                    tree = tree.child(
                        h_flex()
                            .id(format!("folder-dir-{}", path.display()))
                            .w_full()
                            .h(px(24.))
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .pl(px(indent))
                            .pr_2()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.toggle_folder_dir(&path_for_toggle, cx);
                            }))
                            .context_menu(move |menu, _window, _cx| {
                                menu.item(PopupMenuItem::new("在文件夹中搜索").action(Box::new(
                                    SearchInFolder {
                                        path: path_ctx_search.clone(),
                                    },
                                )))
                                .item(
                                    PopupMenuItem::new("在文件管理器中显示").action(Box::new(
                                        RevealPath {
                                            path: path_ctx_reveal.clone(),
                                        },
                                    )),
                                )
                            })
                            .child(
                                div()
                                    .w(px(14.))
                                    .flex_none()
                                    .flex()
                                    .justify_center()
                                    .child(Icon::new(chevron).xsmall().text_color(muted)),
                            )
                            .child(
                                div().w(px(14.)).flex_none().flex().justify_center().child(
                                    Icon::new(if expanded {
                                        IconName::FolderOpen
                                    } else {
                                        IconName::Folder
                                    })
                                    .xsmall()
                                    .text_color(muted),
                                ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .child(Label::new(name).text_sm().truncate()),
                            ),
                    );
                } else {
                    let path_for_open = path.clone();
                    let is_active = active_path.as_deref() == Some(path.as_path());
                    let icon_color = if is_active { primary } else { muted };
                    tree = tree.child(
                        h_flex()
                            .id(format!("folder-file-{}", path.display()))
                            .w_full()
                            .h(px(24.))
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .pl(px(indent))
                            .pr_2()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .when(is_active, |this| this.bg(active_bg))
                            .hover(move |style| style.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_file_path(path_for_open.clone(), Some(window), cx);
                            }))
                            .child(div().w(px(14.)).flex_none())
                            .child(
                                div().w(px(14.)).flex_none().flex().justify_center().child(
                                    Icon::new(IconName::FileText)
                                        .xsmall()
                                        .text_color(icon_color),
                                ),
                            )
                            .child(
                                div().flex_1().min_w(px(0.)).overflow_hidden().child(
                                    Label::new(name)
                                        .text_sm()
                                        .truncate()
                                        .when(is_active, |label| {
                                            label.font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        }),
                                ),
                            ),
                    );
                }
            }
            if total_rows > 300 {
                tree = tree.child(
                    Label::new(format!("仅显示前 300 项，共 {total_rows} 项"))
                        .text_xs()
                        .text_color(muted)
                        .px_2(),
                );
            }
            let root_name = folder
                .root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| folder.root.display().to_string());
            let root_for_search = folder.root.clone();
            sections.push(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .pt_3()
                            .pb_1()
                            .child(
                                Label::new("工作区")
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(muted),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_0p5()
                                    .child(
                                        Button::new("folder-search-root")
                                            .ghost()
                                            .compact()
                                            .icon(IconName::Search)
                                            .tooltip("在文件夹中搜索")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_search_root(root_for_search.clone(), cx);
                                                let input = this.search.query_input.clone();
                                                this.focus_input(&input, window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("folder-refresh")
                                            .ghost()
                                            .compact()
                                            .icon(IconName::RefreshCw)
                                            .tooltip("刷新文件夹")
                                            .on_click(cx.listener(|this, _, _window, cx| {
                                                this.refresh_folder(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("folder-close")
                                            .ghost()
                                            .compact()
                                            .icon(IconName::FolderX)
                                            .tooltip("关闭工作区")
                                            .on_click(cx.listener(|this, _, _window, cx| {
                                                this.close_folder(cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div().w_full().px_2().child(
                            h_flex()
                                .id("folder-root-row")
                                .h(px(26.))
                                .flex_none()
                                .items_center()
                                .gap_1()
                                .px_1()
                                .rounded(px(4.))
                                .cursor_pointer()
                                .hover(move |style| style.bg(hover_bg))
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.toggle_folder_root(cx);
                                }))
                                .child(
                                    div().w(px(14.)).flex_none().flex().justify_center().child(
                                        Icon::new(if folder.is_root_expanded() {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        })
                                        .xsmall()
                                        .text_color(muted),
                                    ),
                                )
                                .child(
                                    div().w(px(14.)).flex_none().flex().justify_center().child(
                                        Icon::new(if folder.is_root_expanded() {
                                            IconName::FolderOpen
                                        } else {
                                            IconName::Folder
                                        })
                                        .xsmall()
                                        .text_color(muted),
                                    ),
                                )
                                .child(
                                    div().flex_1().min_w(px(0.)).overflow_hidden().child(
                                        Label::new(root_name)
                                            .text_sm()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .truncate(),
                                    ),
                                ),
                        ),
                    )
                    .child(tree)
                    .into_any_element(),
            );
        }

        // 在文件中搜索：仅在用户主动打开搜索面板时展示。
        if self.search.visible {
            let search_root_text = self
                .search
                .root
                .clone()
                .or_else(|| self.folder.as_ref().map(|folder| folder.root.clone()))
                .map(|path| format!("范围: {}", path.display()))
                .unwrap_or_else(|| "范围: 当前文件所在目录".into());
            let mut search_section = v_flex()
                .w_full()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .pt_3()
                        .pb_1()
                        .child(
                            Label::new("在文件中搜索")
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(muted),
                        )
                        .child(
                            Button::new("search-panel-close")
                                .ghost()
                                .compact()
                                .icon(IconName::X)
                                .tooltip("关闭搜索面板")
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.close_search_panel(cx);
                                })),
                        ),
                )
                .child(
                    div().w_full().px_3().overflow_hidden().child(
                        Label::new(search_root_text)
                            .text_xs()
                            .text_color(muted)
                            .truncate(),
                    ),
                )
                .child(
                    div().px_2().child(
                        Input::new(&self.search.query_input)
                            .w_full()
                            .small()
                            .cleanable(true)
                            .prefix(IconName::Search),
                    ),
                )
                .child(
                    v_flex()
                        .px_2()
                        .gap_1()
                        .child(Input::new(&self.search.include_input).w_full().small())
                        .child(Input::new(&self.search.exclude_input).w_full().small()),
                )
                .child(
                    h_flex()
                        .px_2()
                        .gap_1()
                        .items_center()
                        .child(
                            Checkbox::new("search-case")
                                .label("Aa")
                                .checked(self.search.case_sensitive)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.search.case_sensitive = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("search-word")
                                .label("全词")
                                .checked(self.search.whole_word)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.search.whole_word = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("search-regex")
                                .label(".*")
                                .checked(self.search.regex)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.search.regex = *checked;
                                    cx.notify();
                                })),
                        ),
                )
                .child({
                    let action_button: AnyElement = if self.search.running {
                        Button::new("search-cancel")
                            .ghost()
                            .compact()
                            .w_full()
                            .label("取消搜索")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.cancel_folder_search(cx);
                            }))
                            .into_any_element()
                    } else {
                        Button::new("search-run")
                            .primary()
                            .compact()
                            .w_full()
                            .label("搜索")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.start_folder_search(cx);
                            }))
                            .into_any_element()
                    };
                    h_flex().w_full().px_2().child(action_button)
                });
            if let Some(status) = &self.search.status {
                search_section = search_section.child(
                    div().w_full().px_3().child(
                        Label::new(status.clone())
                            .text_xs()
                            .text_color(muted)
                            .truncate(),
                    ),
                );
            }
            if let Some(report) = &self.search.report {
                let mut counts: HashMap<&Path, usize> = HashMap::new();
                for item in &report.matches {
                    *counts.entry(item.path.as_path()).or_insert(0) += 1;
                }
                let mut results = v_flex().w_full().px_2().gap(px(1.));
                let mut last_path: Option<&Path> = None;
                for item in report.matches.iter().take(200) {
                    if last_path != Some(item.path.as_path()) {
                        last_path = Some(item.path.as_path());
                        let file_label = item
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| item.path.display().to_string());
                        let count = counts.get(item.path.as_path()).copied().unwrap_or(0);
                        results = results.child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .pt_2()
                                .pb_1()
                                .child(Icon::new(IconName::FileText).xsmall().text_color(muted))
                                .child(
                                    div().flex_1().min_w(px(0.)).overflow_hidden().child(
                                        Label::new(file_label)
                                            .text_xs()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(foreground)
                                            .truncate(),
                                    ),
                                )
                                .child(
                                    Label::new(format!("{count} 处"))
                                        .text_xs()
                                        .flex_none()
                                        .text_color(muted),
                                ),
                        );
                    }
                    let path = item.path.clone();
                    let line = item.line;
                    let column = item.column;
                    let preview = item.line_text.trim().to_string();
                    results = results.child(
                        h_flex()
                            .id(format!(
                                "search-hit-{}:{}:{}",
                                item.path.display(),
                                item.line,
                                item.column
                            ))
                            .w_full()
                            .h(px(24.))
                            .flex_none()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.jump_to_search_match(path.clone(), line, column, window, cx);
                            }))
                            .child(
                                Label::new(format!("{line}:{column}"))
                                    .text_xs()
                                    .text_color(muted)
                                    .flex_none(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .child(Label::new(preview).text_sm().truncate()),
                            ),
                    );
                }
                if report.matches.len() > 200 {
                    results = results.child(
                        Label::new(format!("仅显示前 200 条，共 {} 条", report.matches.len()))
                            .text_xs()
                            .text_color(muted)
                            .px_2(),
                    );
                }
                search_section = search_section.child(results);
            }
            sections.push(search_section.into_any_element());
        }

        // 书签列表：仅当前文档有书签时展示。
        let bookmarks = self.active_bookmark_lines(cx);
        if !bookmarks.is_empty() {
            let mut list = v_flex().w_full().px_2().gap(px(1.));
            for line in bookmarks {
                list = list.child(
                    h_flex()
                        .id(format!("sidebar-bookmark-{line}"))
                        .w_full()
                        .h(px(24.))
                        .flex_none()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover_bg))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.jump_to_line(line, window, cx);
                        }))
                        .child(Icon::new(IconName::Star).xsmall().text_color(primary))
                        .child(Label::new(format!("第 {} 行", line + 1)).text_sm()),
                );
            }
            sections.push(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(sidebar_section_title("书签", muted))
                    .child(list)
                    .into_any_element(),
            );
        }

        // Markdown 大纲：仅在当前标签是 Markdown 且存在标题时展示。
        let outline = self
            .documents
            .active()
            .filter(|d| matches!(d.syntax(), SyntaxId::Markdown))
            .map(|d| extract_outline(d.content()))
            .unwrap_or_default();
        if !outline.is_empty() {
            let mut list = v_flex().w_full().px_2().gap(px(1.));
            for heading in &outline {
                let line = heading.line.saturating_sub(1) as u32;
                list = list.child(
                    h_flex()
                        .id(format!("outline-{}", heading.line))
                        .w_full()
                        .h(px(24.))
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .pl(px(6. + (heading.level.saturating_sub(1)) as f32 * 12.))
                        .pr_2()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover_bg))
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
                        .child(
                            Label::new(heading.title.clone())
                                .text_sm()
                                .truncate()
                                .when(heading.level <= 2, |label| {
                                    label.font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                }),
                        ),
                );
            }
            sections.push(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(sidebar_section_title("大纲", muted))
                    .child(list)
                    .into_any_element(),
            );
        }

        let has_sections = !sections.is_empty();
        let mut sidebar = v_flex()
            .id("sidebar-scroll")
            .w(px(280.))
            .h_full()
            .flex_none()
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .bg(cx.theme().sidebar)
            .overflow_y_scroll()
            .child(sidebar_header)
            .children(sections);
        if !has_sections {
            sidebar = sidebar.child(
                v_flex()
                    .w_full()
                    .px_3()
                    .pt_5()
                    .gap_2()
                    .items_start()
                    .child(
                        Label::new("没有打开的文件夹或搜索结果")
                            .text_sm()
                            .text_color(muted),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("sidebar-empty-open-folder")
                                    .ghost()
                                    .compact()
                                    .icon(IconName::FolderOpen)
                                    .label("打开文件夹")
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.open_folder_dialog(cx);
                                    })),
                            )
                            .child(
                                Button::new("sidebar-empty-search")
                                    .ghost()
                                    .compact()
                                    .icon(IconName::Search)
                                    .label("在文件中搜索")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_search_panel(Some(window), cx);
                                    })),
                            ),
                    ),
            );
        }
        sidebar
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
    ///
    /// 滚动位置通过每个标签页（`EditorSlot`）独有的 `ScrollHandle` 跟踪，
    /// 避免多个 Markdown 标签共用同一个滚动偏移，切换标签时被迫重置到顶部。
    pub(super) fn render_markdown_preview_pane(
        &self,
        doc_id: DocumentId,
        content: &str,
        bordered: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let preview_scroll = self
            .editors
            .get(&doc_id)
            .map(|slot| slot.preview_scroll.clone());
        let preview_state = self
            .editors
            .get(&doc_id)
            .and_then(|slot| slot.preview_state.clone());
        let preview_body: AnyElement = match preview_state {
            Some(state) => preview_element(&state).into_any_element(),
            None => Label::new("正在准备 Markdown 预览...")
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .into_any_element(),
        };
        let _ = content;
        let scroll_container = div()
            .id(format!("markdown-preview-scroll-{doc_id}"))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .px(px(24.))
            .py(px(16.))
            .when_some(preview_scroll, |this, handle| this.track_scroll(&handle))
            .child(preview_body);
        v_flex()
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_hidden()
            .bg(cx.theme().sidebar)
            .when(bordered, |this| {
                this.border_l_1().border_color(cx.theme().border)
            })
            .child(scroll_container)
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
                                Button::new("diff-prev-change")
                                    .ghost()
                                    .compact()
                                    .label("上一处差异")
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        if let Some((index, total)) = this
                                            .side_by_side_diff
                                            .as_mut()
                                            .and_then(|diff| diff.jump_change(false))
                                        {
                                            this.status = StatusMessage::info(format!(
                                                "差异 {index}/{total}"
                                            ));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("diff-next-change")
                                    .ghost()
                                    .compact()
                                    .label("下一处差异")
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        if let Some((index, total)) = this
                                            .side_by_side_diff
                                            .as_mut()
                                            .and_then(|diff| diff.jump_change(true))
                                        {
                                            this.status = StatusMessage::info(format!(
                                                "差异 {index}/{total}"
                                            ));
                                        }
                                        cx.notify();
                                    })),
                            )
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
                    .track_scroll(&diff.scroll_handle)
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
                            .child(render_diff_rows_with_current(
                                &diff.result,
                                diff.current_row,
                                cx,
                            )),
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

//! 插件桥接、命令执行与插件/Inline Diff 设置相关逻辑。

use super::*;

impl Workspace {
    /// 调起插件设置弹窗，按 manifest.settings 生成表单字段。
    pub(super) fn open_plugin_settings(
        &mut self,
        plugin_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(manifest) = self
            .plugins
            .plugins()
            .into_iter()
            .find(|manifest| manifest.id == plugin_id)
        else {
            self.status = StatusMessage::error(format!("未找到插件: {plugin_id}"));
            cx.notify();
            return;
        };
        let stored = self
            .settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(plugin_id)
            .cloned()
            .unwrap_or_default();
        let mut fields = Vec::new();
        for setting in &manifest.contributes.settings {
            let current = stored
                .get(&setting.key)
                .cloned()
                .unwrap_or_else(|| setting.default.clone());
            let label = setting.label.clone().unwrap_or_else(|| setting.key.clone());
            let kind = setting.kind.clone();
            let is_bool = kind == "boolean" || current.is_boolean();
            if is_bool {
                fields.push(SettingFieldState {
                    key: setting.key.clone(),
                    label,
                    description: setting.description.clone(),
                    kind: "boolean".into(),
                    input: None,
                    bool_value: current.as_bool().unwrap_or(false),
                });
            } else {
                let text = match &current {
                    serde_json::Value::String(value) => value.clone(),
                    other => other.to_string(),
                };
                let secret = kind == "secret";
                let input = cx.new(|cx| {
                    let state = InputState::new(window, cx).default_value(text);
                    if secret {
                        state.masked(true)
                    } else {
                        state
                    }
                });
                fields.push(SettingFieldState {
                    key: setting.key.clone(),
                    label,
                    description: setting.description.clone(),
                    kind,
                    input: Some(input),
                    bool_value: false,
                });
            }
        }
        self.plugin_settings_dialog = Some(PluginSettingsDialog {
            plugin_id: manifest.id.clone(),
            plugin_name: manifest.name.clone(),
            fields,
        });
        cx.notify();
    }

    /// 保存插件设置：校验字段类型、更新内存映射并原子写入 settings.json。
    pub(super) fn save_plugin_settings(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.plugin_settings_dialog.take() else {
            return;
        };
        let mut values = HashMap::new();
        for field in &dialog.fields {
            let value = if field.kind == "boolean" || field.input.is_none() {
                serde_json::Value::Bool(field.bool_value)
            } else {
                let text = field
                    .input
                    .as_ref()
                    .map(|input| input.read(cx).value().to_string())
                    .unwrap_or_default();
                match field.kind.as_str() {
                    "number" | "integer" => {
                        let trimmed = text.trim();
                        if let Ok(int_value) = trimmed.parse::<i64>() {
                            serde_json::json!(int_value)
                        } else if let Ok(float_value) = trimmed.parse::<f64>() {
                            serde_json::json!(float_value)
                        } else {
                            self.status =
                                StatusMessage::error(format!("设置项 `{}` 需要是数字", field.key));
                            self.plugin_settings_dialog = Some(dialog);
                            cx.notify();
                            return;
                        }
                    }
                    _ => serde_json::Value::String(text),
                }
            };
            values.insert(field.key.clone(), value);
        }
        {
            let mut guard = self
                .settings
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.insert(dialog.plugin_id.clone(), values);
        }
        match self.persist_plugin_settings() {
            Ok(()) => {
                self.status =
                    StatusMessage::success(format!("已保存 {} 的设置", dialog.plugin_name));
            }
            Err(err) => {
                self.status = StatusMessage::error(format!("保存插件设置失败: {err}"));
            }
        }
        cx.notify();
    }

    pub(super) fn persist_plugin_settings(&self) -> Result<(), String> {
        let map = self
            .settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let bytes = serde_json::to_vec_pretty(&map).map_err(|e| e.to_string())?;
        write_atomic(&self.data_dir.join("settings.json"), &bytes).map_err(|e| e.to_string())
    }
    pub(super) fn finish_prompt(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_prompt.take() else {
            return;
        };
        let value = if accept {
            Some(self.prompt_input.read(cx).value().to_string())
        } else {
            None
        };
        let _ = pending.reply.send(Ok(value));
        cx.notify();
    }

    pub(super) fn finish_pick(&mut self, value: Option<String>, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_pick.take() else {
            return;
        };
        let _ = pending.reply.send(Ok(value));
        cx.notify();
    }

    pub(super) fn resolve_pending_diff(
        &mut self,
        accept: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(proposal) = self.pending_diff.take() else {
            return;
        };
        if !accept {
            let _ = proposal.reply.send(Ok(false));
            cx.notify();
            return;
        }
        let Some(doc) = self.documents.get(proposal.doc_id).cloned() else {
            let _ = proposal.reply.send(Err(HostError::DocumentNotFound(
                proposal.doc_id.to_string(),
            )));
            return;
        };
        if doc.revision() != proposal.expected_revision {
            let _ = proposal.reply.send(Err(HostError::RevisionConflict {
                expected: proposal.expected_revision,
                actual: doc.revision(),
            }));
            self.status = StatusMessage::error("文档已被修改，AI 建议失效");
            cx.notify();
            return;
        }
        let new_content = match proposal.options.scope {
            DiffScope::Document => proposal.new_text.clone(),
            DiffScope::Selection => {
                let Some(selection) = &proposal.selection else {
                    let _ = proposal
                        .reply
                        .send(Err(HostError::InvalidArgument("缺少选区范围".into())));
                    return;
                };
                let mut content = doc.content().to_string();
                if selection.start > selection.end || selection.end > content.len() {
                    let _ = proposal
                        .reply
                        .send(Err(HostError::InvalidArgument("选区范围越界".into())));
                    return;
                }
                if !content.is_char_boundary(selection.start)
                    || !content.is_char_boundary(selection.end)
                {
                    let _ = proposal
                        .reply
                        .send(Err(HostError::InvalidArgument("选区不在字符边界".into())));
                    return;
                }
                content.replace_range(selection.start..selection.end, &proposal.new_text);
                content
            }
        };
        let outcome = self
            .documents
            .get_mut(proposal.doc_id)
            .map(|doc| doc.apply_if_revision(proposal.expected_revision, new_content));
        match outcome {
            Some(Ok(_rev)) => {
                let _ = proposal.reply.send(Ok(true));
                self.status = StatusMessage::success("已应用 Inline Diff 建议");
                self.sync_editors(window, cx);
                self.schedule_autosave(cx);
            }
            Some(Err(err)) => {
                let _ = proposal.reply.send(Err(HostError::RevisionConflict {
                    expected: proposal.expected_revision,
                    actual: doc.revision(),
                }));
                self.status = StatusMessage::error(format!("应用失败: {err}"));
            }
            None => {
                let _ = proposal.reply.send(Err(HostError::DocumentNotFound(
                    proposal.doc_id.to_string(),
                )));
            }
        }
        cx.notify();
    }

    pub(super) fn execute_command_by_id(
        &mut self,
        id: &str,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let descriptor = self.commands.find(id).cloned();
        let source = descriptor
            .as_ref()
            .map(|d| d.source.clone())
            .unwrap_or(CommandSource::Builtin);
        if let CommandSource::Plugin { plugin_id } = source {
            self.run_plugin_command(&plugin_id, id, cx);
            return;
        }
        if let Some(plugin_id) = id.strip_prefix("plugin.settings.") {
            if let Some(window) = window.as_deref_mut() {
                let plugin_id = plugin_id.to_string();
                self.open_plugin_settings(&plugin_id, window, cx);
            } else {
                self.status = StatusMessage::warn("请从插件菜单打开设置");
                cx.notify();
            }
            return;
        }
        if let Some(key) = id.strip_prefix("syntax.") {
            if key == "auto" {
                self.auto_detect_syntax(cx);
            } else {
                self.set_active_syntax(syntax_from_label(key), cx);
            }
            return;
        }
        match id {
            "file.open_folder" => self.open_folder_dialog(cx),
            "search.in_files" => {
                self.open_search_panel(window.as_deref_mut(), cx);
            }
            "app.settings" => self.open_settings(cx),
            "edit.toggle_bookmark" => self.toggle_bookmark(cx),
            "edit.clear_bookmarks" => self.clear_bookmarks(cx),
            "edit.next_bookmark" => {
                if let Some(window) = window.as_deref_mut() {
                    self.jump_to_bookmark(true, window, cx);
                }
            }
            "edit.prev_bookmark" => {
                if let Some(window) = window.as_deref_mut() {
                    self.jump_to_bookmark(false, window, cx);
                }
            }
            "view.fold_all" => self.fold_all(cx),
            "view.unfold_all" => self.unfold_all(cx),
            "view.fold_level_1" => self.fold_at_level(1, cx),
            "view.fold_level_2" => self.fold_at_level(2, cx),
            "tools.hash_md5" => self.apply_text_tool("hash_md5", cx),
            "tools.hash_sha1" => self.apply_text_tool("hash_sha1", cx),
            "tools.hash_sha256" => self.apply_text_tool("hash_sha256", cx),
            "tools.radix_dec_hex" => self.apply_text_tool("radix_dec_hex", cx),
            "tools.radix_hex_dec" => self.apply_text_tool("radix_hex_dec", cx),
            "tools.radix_dec_bin" => self.apply_text_tool("radix_dec_bin", cx),
            "tools.radix_bin_dec" => self.apply_text_tool("radix_bin_dec", cx),
            "tools.radix_dec_oct" => self.apply_text_tool("radix_dec_oct", cx),
            "tools.radix_oct_dec" => self.apply_text_tool("radix_oct_dec", cx),
            "tools.json_to_yaml" => self.apply_text_tool("json_to_yaml", cx),
            "tools.yaml_to_json" => self.apply_text_tool("yaml_to_json", cx),
            "tools.json_to_toml" => self.apply_text_tool("json_to_toml", cx),
            "tools.toml_to_json" => self.apply_text_tool("toml_to_json", cx),
            "tools.base64_encode" => self.apply_text_tool("base64_encode", cx),
            "tools.base64_decode" => self.apply_text_tool("base64_decode", cx),
            "tools.url_encode" => self.apply_text_tool("url_encode", cx),
            "tools.url_decode" => self.apply_text_tool("url_decode", cx),
            "tools.hex_encode" => self.apply_text_tool("hex_encode", cx),
            "tools.hex_decode" => self.apply_text_tool("hex_decode", cx),
            "tools.jwt_decode" => self.apply_text_tool("jwt_decode", cx),
            "tools.uuid_generate" => self.apply_text_tool("uuid_generate", cx),
            "tools.remove_empty_lines" => self.apply_text_tool("remove_empty_lines", cx),
            "tools.trim_trailing" => self.apply_text_tool("trim_trailing", cx),
            "file.new" => {
                if let Some(window) = window.as_deref_mut() {
                    self.new_tab(window, cx);
                } else {
                    self.documents.new_untitled();
                    cx.notify();
                }
            }
            "file.open" => self.open_file_dialog(cx),
            "file.clear_recent" => self.clear_recent_files(cx),
            "file.save" => {
                if let Some(window) = window.as_deref_mut() {
                    self.save_active(window, cx);
                }
            }
            "file.save_as" => self.save_as_dialog(cx),
            "tab.close" => self.close_active_tab(cx),
            "edit.find" => {
                if let Some(window) = window.as_deref_mut() {
                    self.toggle_find(window, cx);
                } else {
                    self.find.visible = !self.find.visible;
                    cx.notify();
                }
            }
            "edit.command_palette" => {
                self.palette.visible = !self.palette.visible;
                if self.palette.visible {
                    if let Some(window) = window {
                        self.palette.input.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        });
                    }
                }
                cx.notify();
            }
            "edit.line_ending" => self.cycle_line_ending(cx),
            "edit.find_next" => {
                if let Some(window) = window {
                    self.find_next(window, cx);
                }
            }
            "edit.replace_all" => self.replace_all_in_active(cx),
            "edit.eol_lf" => self.set_active_eol(LineEnding::Lf, cx),
            "edit.eol_crlf" => self.set_active_eol(LineEnding::CrLf, cx),
            "edit.eol_cr" => self.set_active_eol(LineEnding::Cr, cx),
            "edit.convert_utf8" => self.convert_active_encoding("utf-8", false, cx),
            "edit.convert_gbk" => self.convert_active_encoding("gbk", false, cx),
            "edit.convert_utf16le" => self.convert_active_encoding("utf-16le", true, cx),
            "edit.reopen_utf8" => self.reopen_active_encoding("utf-8", cx),
            "edit.reopen_gbk" => self.reopen_active_encoding("gbk", cx),
            "edit.reopen_utf16le" => self.reopen_active_encoding("utf-16le", cx),
            "tools.json_format" => self.apply_text_tool("json_format", cx),
            "tools.json_minify" => self.apply_text_tool("json_minify", cx),
            "tools.json_sort_keys" => self.apply_text_tool("json_sort_keys", cx),
            "tools.json_validate" => self.apply_text_tool("json_validate", cx),
            "tools.xml_format" => self.apply_text_tool("xml_format", cx),
            "tools.html_format" => self.apply_text_tool("html_format", cx),
            "tools.sort_lines" => self.apply_text_tool("sort_lines", cx),
            "tools.dedupe_lines" => self.apply_text_tool("dedupe_lines", cx),
            "view.markdown_source" => self.set_markdown_view_mode(MarkdownViewMode::Source, cx),
            "view.markdown_preview" => self.set_markdown_view_mode(MarkdownViewMode::Preview, cx),
            "view.markdown_split" => self.set_markdown_view_mode(MarkdownViewMode::Split, cx),
            "diff.compare_tabs" => self.compare_tabs(cx),
            "plugins.reload" => self.reload_plugins(cx),
            other => {
                self.status = StatusMessage::warn(format!("未知命令: {other}"));
                cx.notify();
            }
        }
    }

    /// 插件命令入口：先经过首次权限确认，再执行实际命令。
    pub(super) fn run_plugin_command(
        &mut self,
        plugin_id: &str,
        command_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.request_plugin_command(plugin_id, command_id, cx);
    }

    /// 已通过授权检查后，在后台运行时中执行插件命令。
    pub(super) fn execute_plugin_command_authorized(
        &mut self,
        plugin_id: &str,
        command_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(doc_id) = self.documents.active_id() else {
            self.status = StatusMessage::warn("没有活动文档");
            cx.notify();
            return;
        };
        let revision = self
            .documents
            .get(doc_id)
            .map(|d| d.revision())
            .unwrap_or(0);
        let title = self
            .commands
            .find(command_id)
            .map(|d| d.title.clone())
            .unwrap_or_else(|| command_id.to_string());
        let manager = self.plugins.clone();
        let tx = self.request_tx.clone();
        let command_id_owned = command_id.to_string();
        let plugin_id_owned = plugin_id.to_string();
        self.status = StatusMessage::info(format!("正在执行插件命令: {title}"));
        self.runtime.spawn(async move {
            let result = manager
                .execute_command(&plugin_id_owned, &command_id_owned, doc_id, revision)
                .await;
            let (message, level, is_error) = match result {
                Ok(()) => (format!("完成: {title}"), ToastLevel::Info, false),
                Err(err) => (format!("插件错误: {err}"), ToastLevel::Error, true),
            };
            let _ = tx.send(BridgeRequest::PluginFinished {
                message,
                level,
                is_error,
            });
        });
        cx.notify();
    }

    /// 处理来自插件运行时的桥接请求（仅在 GPUI 主线程的 render 中调用）。
    pub(super) fn drain_bridge_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(req) = self.pending_requests.pop_front() {
            match req {
                BridgeRequest::GetText { doc_id, reply } => {
                    let result = self
                        .documents
                        .get(doc_id)
                        .map(|d| d.content().to_string())
                        .ok_or_else(|| HostError::DocumentNotFound(doc_id.to_string()));
                    let _ = reply.send(result);
                }
                BridgeRequest::GetSelection { doc_id, reply } => {
                    let selection = self.selection_for_doc(doc_id, cx);
                    let _ = reply.send(Ok(selection));
                }
                BridgeRequest::ReplaceSelection {
                    doc_id,
                    expected_revision,
                    text,
                    reply,
                } => {
                    let content = match self.documents.get(doc_id) {
                        Some(doc) => doc.content().to_string(),
                        None => {
                            let _ =
                                reply.send(Err(HostError::DocumentNotFound(doc_id.to_string())));
                            continue;
                        }
                    };
                    let Some(doc) = self.documents.get(doc_id) else {
                        let _ = reply.send(Err(HostError::DocumentNotFound(doc_id.to_string())));
                        continue;
                    };
                    let actual_revision = doc.revision();
                    if actual_revision != expected_revision {
                        let _ = reply.send(Err(HostError::RevisionConflict {
                            expected: expected_revision,
                            actual: actual_revision,
                        }));
                        continue;
                    }
                    let range = self.selection_range_for_doc(doc_id, cx);
                    if range.start > range.end
                        || range.end > content.len()
                        || !content.is_char_boundary(range.start)
                        || !content.is_char_boundary(range.end)
                    {
                        let _ = reply.send(Err(HostError::InvalidArgument("选区范围非法".into())));
                        continue;
                    }
                    let mut next = content;
                    next.replace_range(range, &text);
                    let new_rev = self
                        .documents
                        .get_mut(doc_id)
                        .unwrap()
                        .apply_if_revision(expected_revision, next);
                    match new_rev {
                        Ok(rev) => {
                            let _ = reply.send(Ok(rev));
                            self.schedule_autosave(cx);
                        }
                        Err(err) => {
                            let actual = match err {
                                npx_core::CoreError::RevisionConflict { actual, .. } => actual,
                                _ => actual_revision,
                            };
                            let _ = reply.send(Err(HostError::RevisionConflict {
                                expected: expected_revision,
                                actual,
                            }));
                        }
                    }
                }
                BridgeRequest::ReplaceAll {
                    doc_id,
                    expected_revision,
                    text,
                    reply,
                } => {
                    let outcome = self
                        .documents
                        .get_mut(doc_id)
                        .ok_or_else(|| HostError::DocumentNotFound(doc_id.to_string()))
                        .and_then(|doc| {
                            doc.apply_if_revision(expected_revision, text).map_err(
                                |err| match err {
                                    npx_core::CoreError::RevisionConflict { expected, actual } => {
                                        HostError::RevisionConflict { expected, actual }
                                    }
                                    other => HostError::Internal(other.to_string()),
                                },
                            )
                        });
                    if outcome.is_ok() {
                        self.schedule_autosave(cx);
                    }
                    let _ = reply.send(outcome);
                }
                BridgeRequest::ProposeDiff {
                    doc_id,
                    expected_revision,
                    new_text,
                    options,
                    reply,
                } => {
                    if self.has_modal_open() {
                        self.pending_requests
                            .push_front(BridgeRequest::ProposeDiff {
                                doc_id,
                                expected_revision,
                                new_text,
                                options,
                                reply,
                            });
                        break;
                    }
                    let Some(doc) = self.documents.get(doc_id).cloned() else {
                        let _ = reply.send(Err(HostError::DocumentNotFound(doc_id.to_string())));
                        continue;
                    };
                    if doc.revision() != expected_revision {
                        let _ = reply.send(Err(HostError::RevisionConflict {
                            expected: expected_revision,
                            actual: doc.revision(),
                        }));
                        continue;
                    }
                    let selection = self.selection_for_doc(doc_id, cx);
                    let preview = match options.scope {
                        DiffScope::Document => diff_texts(doc.content(), &new_text),
                        DiffScope::Selection => {
                            let old = doc
                                .content()
                                .get(selection.start..selection.end)
                                .unwrap_or("");
                            diff_texts(old, &new_text)
                        }
                    };
                    self.pending_diff = Some(PendingDiffProposal {
                        doc_id,
                        expected_revision,
                        new_text,
                        options,
                        selection: Some(selection),
                        preview,
                        reply,
                    });
                }
                BridgeRequest::OpenNewTab {
                    content,
                    options,
                    reply,
                } => {
                    let id = self.documents.new_untitled();
                    if let Some(doc) = self.documents.get_mut(id) {
                        if let Some(title) = options.title.clone() {
                            doc.set_title(title);
                        }
                        if let Some(syntax) = options.syntax.as_deref() {
                            doc.set_syntax(syntax_from_label(syntax));
                        }
                        doc.set_content(content);
                    }
                    self.side_by_side_diff = None;
                    let _ = reply.send(Ok(id.to_string()));
                    self.schedule_autosave(cx);
                }
                BridgeRequest::OpenSideBySideDiff {
                    left,
                    right,
                    options,
                    reply,
                } => {
                    self.side_by_side_diff = Some(SideBySideDiffView::new(
                        options.left_title.unwrap_or_else(|| "左侧".into()),
                        options.right_title.unwrap_or_else(|| "右侧".into()),
                        &left,
                        &right,
                    ));
                    let _ = reply.send(Ok(()));
                }
                BridgeRequest::Prompt { options, reply } => {
                    if self.has_modal_open() {
                        self.pending_requests
                            .push_front(BridgeRequest::Prompt { options, reply });
                        break;
                    }
                    let default_value = options.default_value.clone().unwrap_or_default();
                    self.prompt_input.update(cx, |input, cx| {
                        input.set_value(default_value, window, cx);
                        input.focus(window, cx);
                    });
                    self.pending_prompt = Some(PendingPrompt { options, reply });
                }
                BridgeRequest::Pick { options, reply } => {
                    if self.has_modal_open() {
                        self.pending_requests
                            .push_front(BridgeRequest::Pick { options, reply });
                        break;
                    }
                    self.pending_pick = Some(PendingPick { options, reply });
                }
                BridgeRequest::Toast { message, level } => {
                    self.status = StatusMessage {
                        text: message,
                        level,
                    };
                }
                BridgeRequest::PluginFinished {
                    message,
                    level,
                    is_error: _,
                } => {
                    self.status = StatusMessage {
                        text: message,
                        level,
                    };
                }
            }
        }
    }

    pub(super) fn selection_range_for_doc(
        &self,
        doc_id: DocumentId,
        cx: &App,
    ) -> std::ops::Range<usize> {
        self.editors
            .get(&doc_id)
            .map(|slot| slot.state.read(cx).selected_range())
            .unwrap_or(0..0)
    }

    pub(super) fn selection_for_doc(&self, doc_id: DocumentId, cx: &App) -> Selection {
        let range = self.selection_range_for_doc(doc_id, cx);
        let text = self
            .documents
            .get(doc_id)
            .and_then(|doc| doc.content().get(range.clone()).map(str::to_string))
            .unwrap_or_default();
        Selection {
            text,
            start: range.start,
            end: range.end,
        }
    }
    pub(super) fn reload_plugins(&mut self, cx: &mut Context<Self>) {
        let mut errors = Vec::new();
        for (manifest_text, source) in BUILTIN_PLUGINS {
            match npx_plugin_api::PluginManifest::from_json_str(manifest_text) {
                Ok(manifest) => {
                    if let Err(err) = self
                        .runtime
                        .block_on(self.plugins.load_inline(manifest, source.to_string()))
                    {
                        errors.push(err.to_string());
                    }
                }
                Err(err) => errors.push(err.to_string()),
            }
        }
        let external_plugins_dir = self.data_dir.join("plugins");
        if external_plugins_dir.is_dir() {
            if let Err(err) = self
                .runtime
                .block_on(self.plugins.load_plugins_dir(&external_plugins_dir))
            {
                errors.push(err.to_string());
            }
        }
        self.commands = CommandRegistry::new();
        self.commands.register_builtin_defaults();
        for descriptor in self.plugins.command_descriptors() {
            self.commands.register(descriptor);
        }
        if errors.is_empty() {
            self.status =
                StatusMessage::success(format!("已重载 {} 个插件", self.plugins.plugins().len()));
        } else {
            self.status = StatusMessage::warn(format!("部分插件重载失败: {}", errors.join("; ")));
        }
        cx.notify();
    }
}

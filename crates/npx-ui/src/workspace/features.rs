//! 工作区功能逻辑：目录搜索、文件夹工作区、外部文件监控、设置授权、书签与文本工具。

use super::*;

impl Workspace {
    // ---------------------------------------------------------------------
    // 命令行打开选项
    // ---------------------------------------------------------------------

    /// 应用命令行指定的跳转位置与初始查找关键词。
    pub(super) fn apply_cli_editor_options(
        &mut self,
        goto: Option<(u32, u32)>,
        find: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((line, column)) = goto {
            if let Some(doc_id) = self.documents.active_id() {
                self.ensure_active_editor(window, cx);
                if let Some(slot) = self.editors.get(&doc_id) {
                    slot.state.update(cx, |state, cx| {
                        state.set_cursor_position(
                            Position::new(line.saturating_sub(1), column.saturating_sub(1)),
                            window,
                            cx,
                        );
                        state.focus(window, cx);
                    });
                    self.status = StatusMessage::success(format!("定位到行 {line} 列 {column}"));
                }
            }
        }
        if let Some(pattern) = find {
            self.find.search_input.update(cx, |input, cx| {
                input.set_value(pattern, window, cx);
            });
            self.find.visible = true;
            self.refresh_find_status(cx);
            let input = self.find.search_input.clone();
            self.focus_input(&input, window, cx);
        }
    }

    // ---------------------------------------------------------------------
    // 文件夹工作区
    // ---------------------------------------------------------------------

    /// 弹出系统目录选择器并把选中文档作为工作区根目录。
    pub(super) fn open_folder_dialog(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("打开文件夹".into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = receiver.await;
            let _ = weak.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.open_folder_path(path, cx);
                    }
                }
                Ok(Ok(None)) => {}
                Ok(Err(err)) => {
                    this.status = StatusMessage::error(format!("打开文件夹对话框失败: {err}"));
                    cx.notify();
                }
                Err(_) => {}
            });
        })
        .detach();
    }

    /// 打开指定目录作为只读工作区，并持久化最近目录。
    pub(super) fn open_folder_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !path.is_dir() {
            self.status = StatusMessage::error(format!("不是有效目录: {}", path.display()));
            cx.notify();
            return;
        }
        let canonical = std::fs::canonicalize(&path).unwrap_or(path);
        let name = canonical
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| canonical.display().to_string());
        self.folder = Some(FolderState::open(canonical, Vec::new(), true));
        self.persist_folder_session();
        self.status = StatusMessage::success(format!("已打开文件夹 {name}"));
        self.show_sidebar = true;
        cx.notify();
    }

    /// 切换文件树中某个目录的展开状态并保存。
    pub(super) fn toggle_folder_dir(&mut self, dir: &Path, cx: &mut Context<Self>) {
        if let Some(folder) = self.folder.as_mut() {
            folder.toggle_dir(dir);
            self.persist_folder_session();
            cx.notify();
        }
    }

    /// 切换顶层工作区根节点的展开/折叠状态并持久化。
    pub(super) fn toggle_folder_root(&mut self, cx: &mut Context<Self>) {
        if let Some(folder) = self.folder.as_mut() {
            folder.toggle_root();
            self.persist_folder_session();
            cx.notify();
        }
    }

    /// 关闭当前文件树工作区并清除持久化的最近工作区状态。
    pub(super) fn close_folder(&mut self, cx: &mut Context<Self>) {
        if self.folder.take().is_some() {
            if let Err(err) = save_folder_session(&self.data_dir, &FolderSession::default()) {
                self.status = StatusMessage::error(format!("保存文件夹状态失败: {err}"));
            } else {
                self.status = StatusMessage::success("已关闭工作区");
            }
            cx.notify();
        }
    }

    /// 刷新当前文件树目录缓存。
    pub(super) fn refresh_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(folder) = self.folder.as_mut() {
            folder.refresh();
            self.status = StatusMessage::info("已刷新文件夹");
            cx.notify();
        }
    }

    /// 持久化最近打开文件夹与展开目录。
    fn persist_folder_session(&self) {
        let Some(folder) = &self.folder else {
            return;
        };
        if let Err(err) = save_folder_session(&self.data_dir, &folder.session()) {
            eprintln!("[notepadx] 保存文件夹状态失败: {err}");
        }
    }

    /// 在系统文件管理器中打开指定路径（只读定位辅助）。
    pub(super) fn reveal_path_in_file_manager(&mut self, path: &Path, cx: &mut Context<Self>) {
        let target = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| path.to_path_buf())
        };
        #[cfg(target_os = "windows")]
        let spawned = std::process::Command::new("explorer").arg(&target).spawn();
        #[cfg(target_os = "macos")]
        let spawned = std::process::Command::new("open").arg(&target).spawn();
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let spawned = std::process::Command::new("xdg-open").arg(&target).spawn();
        if let Err(err) = spawned {
            self.status = StatusMessage::error(format!("无法打开文件管理器: {err}"));
        }
        cx.notify();
    }

    /// 把搜索范围设置为指定目录（用于文件夹右键/按钮发起搜索）。
    pub(super) fn set_search_root(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.search.root = Some(dir);
        self.search.visible = true;
        self.show_sidebar = true;
        cx.notify();
    }

    /// 展开侧栏搜索面板并聚焦查询输入框。
    pub(super) fn open_search_panel(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.search.visible = true;
        self.show_sidebar = true;
        if let Some(window) = window {
            let input = self.search.query_input.clone();
            self.focus_input(&input, window, cx);
        }
        cx.notify();
    }

    /// 收起侧栏搜索面板；若正在搜索则取消后台任务。
    pub(super) fn close_search_panel(&mut self, cx: &mut Context<Self>) {
        if self.search.running {
            if let Some(cancel) = self.search.cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            self.search_epoch = self.search_epoch.wrapping_add(1);
            self.search.running = false;
        }
        self.search.visible = false;
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 在文件中搜索
    // ---------------------------------------------------------------------

    /// 搜索根目录：优先使用显式设置，其次当前工作区、活动文件目录、主目录。
    fn search_root_or_fallback(&self) -> Option<PathBuf> {
        if let Some(root) = &self.search.root {
            if root.is_dir() {
                return Some(root.clone());
            }
        }
        if let Some(folder) = &self.folder {
            if folder.root.is_dir() {
                return Some(folder.root.clone());
            }
        }
        if let Some(dir) = self
            .documents
            .active()
            .and_then(|doc| doc.path())
            .and_then(|path| path.parent())
            .filter(|dir| dir.is_dir())
        {
            return Some(dir.to_path_buf());
        }
        home_dir().filter(|dir| dir.is_dir())
    }

    /// 启动一次异步目录搜索；重复调用会取消上一轮任务。
    pub(super) fn start_folder_search(&mut self, cx: &mut Context<Self>) {
        let pattern = self.search.query_input.read(cx).value().to_string();
        if pattern.trim().is_empty() {
            self.search.status = Some("请输入搜索内容".into());
            cx.notify();
            return;
        }
        let Some(root) = self.search_root_or_fallback() else {
            self.search.status = Some("请先打开文件夹或文件".into());
            cx.notify();
            return;
        };
        if let Some(previous) = self.search.cancel.take() {
            previous.store(true, Ordering::Relaxed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.search.cancel = Some(cancel.clone());
        self.search_epoch = self.search_epoch.wrapping_add(1);
        let epoch = self.search_epoch;
        self.search.visible = true;
        self.search.running = true;
        self.search.report = None;
        self.search.status = Some(format!("正在搜索 {} ...", root.display()));
        self.search.root = Some(root.clone());

        let include_raw = self.search.include_input.read(cx).value().to_string();
        let exclude_raw = self.search.exclude_input.read(cx).value().to_string();
        let options = FileSearchOptions {
            search: self.search.options(),
            include_globs: parse_glob_list(&include_raw),
            exclude_globs: parse_glob_list(&exclude_raw),
            ..Default::default()
        };
        let tx = self.search_tx.clone();
        self.runtime.spawn_blocking(move || {
            let result =
                search_files(&root, &pattern, &options, &cancel).map_err(|e| e.to_string());
            let _ = tx.send(SearchMessage { epoch, result });
        });
        cx.notify();
    }

    /// 取消正在进行的目录搜索并忽略过期结果。
    pub(super) fn cancel_folder_search(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.search.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.search_epoch = self.search_epoch.wrapping_add(1);
        self.search.running = false;
        self.search.status = Some("已取消搜索".into());
        cx.notify();
    }

    /// 处理后台搜索返回结果；仅接受当前 epoch 的结果。
    pub(super) fn handle_search_message(&mut self, message: SearchMessage, cx: &mut Context<Self>) {
        if message.epoch != self.search_epoch {
            return;
        }
        self.search.running = false;
        self.search.cancel = None;
        match message.result {
            Ok(report) => {
                let mut summary = format!(
                    "{} 处匹配 / {} 个文件（扫描 {}，跳过二进制 {}，超大 {}）",
                    report.matches.len(),
                    report.files_matched,
                    report.files_scanned,
                    report.skipped_binary,
                    report.skipped_large
                );
                if report.truncated {
                    summary.push_str(" · 已达上限");
                }
                if report.cancelled {
                    summary.push_str(" · 已取消");
                }
                self.search.status = Some(summary.clone());
                self.status = StatusMessage::info(summary);
                self.search.report = Some(report);
            }
            Err(err) => {
                self.search.status = Some(format!("搜索失败: {err}"));
                self.status = StatusMessage::error(format!("搜索失败: {err}"));
            }
        }
        cx.notify();
    }

    /// 点击搜索结果：打开文件并把光标定位到对应行列。
    pub(super) fn jump_to_search_match(
        &mut self,
        path: PathBuf,
        line: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file_path(path.clone(), Some(window), cx);
        let Some(doc_id) = self.documents.active_id() else {
            return;
        };
        self.ensure_active_editor(window, cx);
        if let Some(slot) = self.editors.get(&doc_id) {
            slot.state.update(cx, |state, cx| {
                state.set_cursor_position(
                    Position::new(
                        line.saturating_sub(1) as u32,
                        column.saturating_sub(1) as u32,
                    ),
                    window,
                    cx,
                );
                state.focus(window, cx);
            });
        }
        self.status = StatusMessage::info(format!(
            "已定位 {}:{}:{}",
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            line,
            column
        ));
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 设置与插件首次授权
    // ---------------------------------------------------------------------

    /// 更新并持久化编辑器自动换行偏好，同时应用到所有已打开编辑器。
    pub(super) fn set_word_wrap(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.app_settings.word_wrap = enabled;
        if let Err(err) = save_app_settings(&self.data_dir, &self.app_settings) {
            self.status = StatusMessage::error(format!("保存设置失败: {err}"));
        } else {
            self.status = StatusMessage::info(if enabled {
                "已开启自动换行"
            } else {
                "已关闭自动换行"
            });
        }
        for slot in self.editors.values() {
            slot.state.update(cx, |state, cx| {
                state.set_soft_wrap(enabled, window, cx);
            });
        }
        cx.notify();
    }

    /// 打开全局设置弹窗。
    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.show_settings = true;
        cx.notify();
    }

    /// 收集插件声明的受保护权限摘要，用于首次授权提示。
    fn plugin_permission_summary(manifest: &npx_plugin_api::PluginManifest) -> Vec<String> {
        let mut permissions = Vec::new();
        for pattern in &manifest.permissions.http {
            permissions.push(format!("HTTP 访问: {pattern}"));
        }
        if manifest.permissions.clipboard {
            permissions.push("剪贴板访问".into());
        }
        permissions
    }

    /// 请求执行插件命令；有受保护权限且尚未授权时先弹窗确认。
    pub(super) fn request_plugin_command(
        &mut self,
        plugin_id: &str,
        command_id: &str,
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
        let permissions = Self::plugin_permission_summary(&manifest);
        if !permissions.is_empty() && !self.authorized_plugins.contains(plugin_id) {
            self.pending_plugin_auth = Some(PluginAuthRequest {
                plugin_id: plugin_id.to_string(),
                plugin_name: manifest.name.clone(),
                command_id: command_id.to_string(),
                permissions,
            });
            cx.notify();
            return;
        }
        self.execute_plugin_command_authorized(plugin_id, command_id, cx);
    }

    /// 批准待处理的插件首次授权并继续执行原命令。
    pub(super) fn allow_pending_plugin_auth(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.pending_plugin_auth.take() else {
            return;
        };
        self.authorized_plugins.insert(request.plugin_id.clone());
        if let Err(err) = save_authorized_plugins(&self.data_dir, &self.authorized_plugins) {
            self.status = StatusMessage::error(format!("保存插件授权失败: {err}"));
        } else {
            self.status = StatusMessage::success(format!("已授权插件 {}", request.plugin_name));
        }
        self.execute_plugin_command_authorized(&request.plugin_id, &request.command_id, cx);
    }

    /// 拒绝插件授权并取消当前命令。
    pub(super) fn deny_pending_plugin_auth(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.pending_plugin_auth.take() {
            self.status =
                StatusMessage::warn(format!("已拒绝插件 {} 的权限请求", request.plugin_name));
        }
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 外部文件监控
    // ---------------------------------------------------------------------

    /// 在主线程收集已打开磁盘文件快照，把文件元数据读取交给后台线程。
    pub(super) fn poll_external_changes(&mut self, cx: &mut Context<Self>) {
        if self.external_watch_busy
            || self.pending_external_change.is_some()
            || self.has_modal_open()
        {
            return;
        }
        let snapshot: Vec<(DocumentId, String, PathBuf, Option<DiskFingerprint>)> = self
            .documents
            .iter()
            .filter_map(|doc| {
                let path = doc.path()?.to_path_buf();
                Some((
                    doc.id(),
                    doc.title().to_string(),
                    path,
                    doc.disk_fingerprint(),
                ))
            })
            .collect();
        if snapshot.is_empty() {
            return;
        }
        self.external_watch_busy = true;
        let tx = self.external_watch_tx.clone();
        self.runtime.spawn_blocking(move || {
            let changes: Vec<ExternalWatchChange> = snapshot
                .into_iter()
                .filter_map(|(doc_id, title, path, expected)| {
                    let current = disk_fingerprint(&path);
                    (current != expected).then_some(ExternalWatchChange {
                        doc_id,
                        title,
                        expected,
                        current,
                    })
                })
                .collect();
            let _ = tx.send(changes);
        });
        let _ = cx;
    }

    /// 处理后台文件指纹扫描结果，仅对仍然有效且未被忽略的变更弹窗提示。
    pub(super) fn handle_external_watch_changes(
        &mut self,
        changes: Vec<ExternalWatchChange>,
        cx: &mut Context<Self>,
    ) {
        self.external_watch_busy = false;
        if self.pending_external_change.is_some() {
            return;
        }
        for change in changes {
            let Some(doc) = self.documents.get(change.doc_id) else {
                continue;
            };
            // 扫描期间文档可能已被保存或关闭，忽略过期的指纹比较结果。
            if doc.disk_fingerprint() != change.expected {
                continue;
            }
            if self
                .external_ignored
                .get(&change.doc_id)
                .is_some_and(|ignored| *ignored == change.current)
            {
                continue;
            }
            self.pending_external_change = Some(ExternalChangeDialog {
                doc_id: change.doc_id,
                title: change.title.clone(),
            });
            self.status = StatusMessage::warn(format!(
                "文件 {} 已被外部修改，请选择重新加载或忽略",
                change.title
            ));
            cx.notify();
            return;
        }
    }

    /// 重新加载被外部修改的文档，丢弃未保存更改。
    pub(super) fn reload_pending_external_change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_external_change.take() else {
            return;
        };
        let doc_id = pending.doc_id;
        let result = self
            .documents
            .get_mut(doc_id)
            .map(|doc| doc.reload_from_disk());
        match result {
            Some(Ok(())) => {
                self.external_ignored.remove(&doc_id);
                self.sync_editors(window, cx);
                self.schedule_autosave(cx);
                self.status = StatusMessage::success(format!("已重新加载 {}", pending.title));
            }
            Some(Err(err)) => {
                self.status = StatusMessage::error(format!("重新加载失败: {err}"));
            }
            None => {
                self.status = StatusMessage::warn("文档已关闭，取消重新加载");
            }
        }
        cx.notify();
    }

    /// 忽略本次外部修改，直到文件指纹再次变化才重新提示。
    pub(super) fn ignore_pending_external_change(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_external_change.take() else {
            return;
        };
        let current = self
            .documents
            .get(pending.doc_id)
            .and_then(|doc| doc.path())
            .and_then(disk_fingerprint);
        self.external_ignored.insert(pending.doc_id, current);
        self.status = StatusMessage::info("已忽略本次外部修改");
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 书签与折叠
    // ---------------------------------------------------------------------

    /// 切换当前行书签。
    pub(super) fn toggle_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some(doc_id) = self.documents.active_id() else {
            return;
        };
        if let Some(slot) = self.editors.get(&doc_id) {
            if let Some((line, inserted)) = slot.toggle_bookmark(cx) {
                self.status = StatusMessage::info(format!(
                    "{}第 {} 行书签",
                    if inserted { "已添加" } else { "已移除" },
                    line + 1
                ));
            }
        }
        cx.notify();
    }

    /// 清空当前标签页全部书签。
    pub(super) fn clear_bookmarks(&mut self, cx: &mut Context<Self>) {
        let Some(doc_id) = self.documents.active_id() else {
            return;
        };
        if let Some(slot) = self.editors.get(&doc_id) {
            let removed = slot.clear_bookmarks(cx);
            self.status = StatusMessage::info(format!("已清除 {removed} 个书签"));
        }
        cx.notify();
    }

    /// 跳转到下一处书签（循环）。
    pub(super) fn jump_to_bookmark(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc_id) = self.documents.active_id() else {
            return;
        };
        let Some(slot) = self.editors.get(&doc_id) else {
            return;
        };
        let current_line = slot.state.read(cx).cursor_position().line as usize;
        let target = if forward {
            slot.next_bookmark_line(current_line)
        } else {
            slot.prev_bookmark_line(current_line)
        };
        if let Some(line) = target {
            slot.state.update(cx, |state, cx| {
                state.set_cursor_position(Position::new(line as u32, 0), window, cx);
                state.focus(window, cx);
            });
            self.status = StatusMessage::info(format!("跳转到行 {} 的书签", line + 1));
        } else {
            self.status = StatusMessage::info("当前文档没有书签");
        }
        cx.notify();
    }

    /// 获取当前活动文档的书签行号（供侧栏显示）。
    pub(super) fn active_bookmark_lines(&self, cx: &App) -> Vec<usize> {
        let Some(doc_id) = self.documents.active_id() else {
            return Vec::new();
        };
        let Some(slot) = self.editors.get(&doc_id) else {
            return Vec::new();
        };
        let _ = cx;
        let mut lines = slot.bookmark_lines();
        lines.sort_unstable();
        lines
    }

    /// 跳转到指定行（侧栏书签点击使用）。
    pub(super) fn jump_to_line(
        &mut self,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc_id) = self.documents.active_id() else {
            return;
        };
        if let Some(slot) = self.editors.get(&doc_id) {
            slot.state.update(cx, |state, cx| {
                state.set_cursor_position(Position::new(line as u32, 0), window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// 折叠全部可折叠区块。
    pub(super) fn fold_all(&mut self, cx: &mut Context<Self>) {
        if let Some(doc_id) = self.documents.active_id() {
            if let Some(slot) = self.editors.get(&doc_id) {
                slot.state.update(cx, |state, cx| state.fold_all(cx));
                self.status = StatusMessage::info("已折叠全部代码块");
            }
        }
        cx.notify();
    }

    /// 展开全部折叠区块。
    pub(super) fn unfold_all(&mut self, cx: &mut Context<Self>) {
        if let Some(doc_id) = self.documents.active_id() {
            if let Some(slot) = self.editors.get(&doc_id) {
                slot.state.update(cx, |state, cx| state.unfold_all(cx));
                self.status = StatusMessage::info("已展开全部代码块");
            }
        }
        cx.notify();
    }

    /// 按嵌套层级折叠代码块。
    pub(super) fn fold_at_level(&mut self, level: usize, cx: &mut Context<Self>) {
        if let Some(doc_id) = self.documents.active_id() {
            if let Some(slot) = self.editors.get(&doc_id) {
                slot.state
                    .update(cx, |state, cx| state.fold_at_level(level, cx));
                self.status = StatusMessage::info(format!("已按第 {level} 层折叠代码块"));
            }
        }
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // 文本工具（选区优先）
    // ---------------------------------------------------------------------

    /// 处理新增文本工具：优先转换选区，无选区时处理整篇文档并替换。
    ///
    /// 返回 false 表示该工具名不属于新增工具集合。
    pub(super) fn apply_selection_text_tool(&mut self, tool: &str, cx: &mut Context<Self>) -> bool {
        let Some(doc) = self.documents.active() else {
            return false;
        };
        let doc_id = doc.id();
        let content = doc.content().to_string();
        let range = self.selection_range_for_doc(doc_id, cx);
        let valid_range = range.end <= content.len()
            && content.is_char_boundary(range.start)
            && content.is_char_boundary(range.end);
        let has_selection =
            valid_range && !range.is_empty() && content.get(range.clone()).is_some();
        let target = if has_selection {
            content[range.clone()].to_string()
        } else {
            content.clone()
        };

        // UUID 插入需要保留光标位置：空选区时在光标处插入，而非替换整篇文档。
        if tool == "uuid_generate" {
            let insert_range = if valid_range { range.clone() } else { 0..0 };
            let mut next = content;
            next.replace_range(insert_range, &generate_uuid_v4());
            if let Some(doc) = self.documents.get_mut(doc_id) {
                doc.set_content(next);
            }
            self.schedule_autosave(cx);
            self.status = StatusMessage::success("已插入 UUID v4");
            cx.notify();
            return true;
        }

        // JWT 解码输出到新标签页，不修改当前文档。
        if tool == "jwt_decode" {
            let source = if has_selection {
                target.clone()
            } else {
                content.clone()
            };
            match decode_jwt(&source) {
                Ok(output) => {
                    let id = self.documents.new_untitled();
                    if let Some(doc) = self.documents.get_mut(id) {
                        doc.set_title("JWT Payload");
                        doc.set_syntax(SyntaxId::Json);
                        doc.set_content(output);
                    }
                    self.side_by_side_diff = None;
                    self.schedule_autosave(cx);
                    self.status = StatusMessage::success("已解码 JWT Payload 到新标签页");
                }
                Err(err) => {
                    self.status = StatusMessage::error(format!("JWT 解码失败: {err}"));
                }
            }
            cx.notify();
            return true;
        }

        let transform: Result<(String, String), String> = match tool {
            "hash_md5" => Ok(("已计算 MD5".into(), hash_text(HashAlgorithm::Md5, &target))),
            "hash_sha1" => Ok((
                "已计算 SHA-1".into(),
                hash_text(HashAlgorithm::Sha1, &target),
            )),
            "hash_sha256" => Ok((
                "已计算 SHA-256".into(),
                hash_text(HashAlgorithm::Sha256, &target),
            )),
            "radix_dec_hex" => convert_radix(&target, 10, 16)
                .map(|out| ("已转换为十六进制".into(), out))
                .map_err(|e| e.to_string()),
            "radix_hex_dec" => convert_radix(&target, 16, 10)
                .map(|out| ("已转换为十进制".into(), out))
                .map_err(|e| e.to_string()),
            "radix_dec_bin" => convert_radix(&target, 10, 2)
                .map(|out| ("已转换为二进制".into(), out))
                .map_err(|e| e.to_string()),
            "radix_bin_dec" => convert_radix(&target, 2, 10)
                .map(|out| ("已转换为十进制".into(), out))
                .map_err(|e| e.to_string()),
            "radix_dec_oct" => convert_radix(&target, 10, 8)
                .map(|out| ("已转换为八进制".into(), out))
                .map_err(|e| e.to_string()),
            "radix_oct_dec" => convert_radix(&target, 8, 10)
                .map(|out| ("已转换为十进制".into(), out))
                .map_err(|e| e.to_string()),
            "json_to_yaml" => json_to_yaml(&target)
                .map(|out| ("已将 JSON 转为 YAML".into(), out))
                .map_err(|e| e.to_string()),
            "yaml_to_json" => yaml_to_json(&target)
                .map(|out| ("已将 YAML 转为 JSON".into(), out))
                .map_err(|e| e.to_string()),
            "json_to_toml" => json_to_toml(&target)
                .map(|out| ("已将 JSON 转为 TOML".into(), out))
                .map_err(|e| e.to_string()),
            "toml_to_json" => toml_to_json(&target)
                .map(|out| ("已将 TOML 转为 JSON".into(), out))
                .map_err(|e| e.to_string()),
            "base64_encode" => Ok(("Base64 编码完成".into(), base64_encode(&target))),
            "base64_decode" => base64_decode(&target)
                .map(|out| ("Base64 解码完成".into(), out))
                .map_err(|e| e.to_string()),
            "url_encode" => Ok(("URL 编码完成".into(), url_encode(&target))),
            "url_decode" => url_decode(&target)
                .map(|out| ("URL 解码完成".into(), out))
                .map_err(|e| e.to_string()),
            "hex_encode" => Ok(("Hex 编码完成".into(), hex_encode(&target))),
            "hex_decode" => hex_decode(&target)
                .map(|out| ("Hex 解码完成".into(), out))
                .map_err(|e| e.to_string()),
            "sort_lines" => Ok((
                "已排序行".into(),
                sort_lines(&target, &SortOptions::default()),
            )),
            "dedupe_lines" => Ok(("已行去重".into(), npx_core::dedupe_lines(&target, true))),
            "remove_empty_lines" => Ok(("已移除空行".into(), remove_empty_lines(&target))),
            "trim_trailing" => Ok(("已去除行尾空白".into(), trim_trailing_whitespace(&target))),
            _ => return false,
        };

        match transform {
            Ok((label, output)) => {
                let new_content = if has_selection {
                    let mut next = content;
                    next.replace_range(range, &output);
                    next
                } else {
                    output
                };
                if let Some(doc) = self.documents.get_mut(doc_id) {
                    doc.set_content(new_content);
                }
                self.schedule_autosave(cx);
                self.status = StatusMessage::success(label);
            }
            Err(err) => {
                self.status = StatusMessage::error(format!("处理失败: {err}"));
            }
        }
        cx.notify();
        true
    }
}

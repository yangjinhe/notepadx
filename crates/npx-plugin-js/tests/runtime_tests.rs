//! QuickJS 插件运行时集成测试：宿主交互、权限、超时、乐观锁与热重载。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use npx_core::DocumentId;
use npx_plugin_api::{
    DiffOptions, DiffScope, HostBridge, HostError, HttpRequest, HttpResponse, NewTabOptions,
    PickOptions, PluginCallContext, PluginError, PluginManifest, PluginRuntime, PromptOptions,
    RuntimeConfig, Selection, SideBySideDiffOptions, ToastLevel,
};
use npx_plugin_js::{QuickJsPluginManager, SafeHttpClient};
use serde_json::json;

#[derive(Debug, Clone)]
struct ProposedDiff {
    new_text: String,
    options: DiffOptions,
    accepted: bool,
}

#[derive(Default)]
struct MockState {
    doc_text: String,
    doc_revision: u64,
    selection: Selection,
    prompts: VecDeque<Option<String>>,
    prompt_options: Vec<PromptOptions>,
    /// 模拟用户在宿主异步等待（如 AI 请求/弹窗）期间手动编辑文档。
    edit_on_prompt: Option<String>,
    next_diff_accepted: bool,
    proposed_diffs: Vec<ProposedDiff>,
    opened_tabs: Vec<(String, NewTabOptions)>,
    side_by_side: Vec<(String, String, SideBySideDiffOptions)>,
    toasts: Vec<(String, ToastLevel)>,
    settings: HashMap<String, serde_json::Value>,
    http_calls: usize,
    last_http_request: Option<HttpRequest>,
}

struct MockHost {
    state: Mutex<MockState>,
    http: SafeHttpClient,
    http_calls: Arc<AtomicUsize>,
}

impl MockHost {
    fn new(text: &str, selection_text: &str) -> Arc<Self> {
        let start = text.find(selection_text).unwrap_or(0);
        let end = start + selection_text.len();
        Arc::new(Self {
            state: Mutex::new(MockState {
                doc_text: text.to_string(),
                doc_revision: 0,
                selection: Selection {
                    text: selection_text.to_string(),
                    start,
                    end,
                },
                ..Default::default()
            }),
            http: SafeHttpClient::new().unwrap(),
            http_calls: Arc::new(AtomicUsize::new(0)),
        })
    }

    fn with_state<R>(&self, f: impl FnOnce(&mut MockState) -> R) -> R {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut guard)
    }
}

#[async_trait]
impl HostBridge for MockHost {
    async fn get_document_text(&self, _doc_id: DocumentId) -> Result<String, HostError> {
        Ok(self.with_state(|s| s.doc_text.clone()))
    }

    async fn get_selection(&self, _doc_id: DocumentId) -> Result<Selection, HostError> {
        Ok(self.with_state(|s| s.selection.clone()))
    }

    async fn replace_selection(
        &self,
        _doc_id: DocumentId,
        expected_revision: u64,
        text: String,
    ) -> Result<u64, HostError> {
        self.with_state(|s| {
            if expected_revision != s.doc_revision {
                return Err(HostError::RevisionConflict {
                    expected: expected_revision,
                    actual: s.doc_revision,
                });
            }
            let range =
                s.selection.start.min(s.doc_text.len())..s.selection.end.min(s.doc_text.len());
            s.doc_text.replace_range(range.clone(), &text);
            s.selection = Selection {
                text: text.clone(),
                start: range.start,
                end: range.start + text.len(),
            };
            s.doc_revision += 1;
            Ok(s.doc_revision)
        })
    }

    async fn replace_all(
        &self,
        _doc_id: DocumentId,
        expected_revision: u64,
        text: String,
    ) -> Result<u64, HostError> {
        self.with_state(|s| {
            if expected_revision != s.doc_revision {
                return Err(HostError::RevisionConflict {
                    expected: expected_revision,
                    actual: s.doc_revision,
                });
            }
            s.doc_text = text;
            s.doc_revision += 1;
            Ok(s.doc_revision)
        })
    }

    async fn propose_diff(
        &self,
        _doc_id: DocumentId,
        expected_revision: u64,
        new_text: String,
        options: DiffOptions,
    ) -> Result<bool, HostError> {
        self.with_state(|s| {
            if expected_revision != s.doc_revision {
                return Err(HostError::RevisionConflict {
                    expected: expected_revision,
                    actual: s.doc_revision,
                });
            }
            let accepted = s.next_diff_accepted;
            s.proposed_diffs.push(ProposedDiff {
                new_text: new_text.clone(),
                options: options.clone(),
                accepted,
            });
            if accepted {
                match options.scope {
                    DiffScope::Selection => {
                        let range = s.selection.start..s.selection.end;
                        if range.end <= s.doc_text.len() {
                            s.doc_text.replace_range(range, &new_text);
                        }
                    }
                    DiffScope::Document => {
                        s.doc_text = new_text;
                    }
                }
                s.doc_revision += 1;
            }
            Ok(accepted)
        })
    }

    async fn open_new_tab(
        &self,
        content: String,
        options: NewTabOptions,
    ) -> Result<String, HostError> {
        self.with_state(|s| {
            let id = format!("tab-{}", s.opened_tabs.len() + 1);
            s.opened_tabs.push((content, options));
            Ok(id)
        })
    }

    async fn open_side_by_side_diff(
        &self,
        left: String,
        right: String,
        options: SideBySideDiffOptions,
    ) -> Result<(), HostError> {
        self.with_state(|s| s.side_by_side.push((left, right, options)));
        Ok(())
    }

    async fn prompt(&self, options: PromptOptions) -> Result<Option<String>, HostError> {
        // 在返回前模拟用户编辑，验证宿主乐观锁冲突路径。
        let answer = self.with_state(|s| {
            s.prompt_options.push(options);
            if let Some(new_text) = s.edit_on_prompt.take() {
                s.doc_text = new_text;
                s.doc_revision += 1;
            }
            s.prompts.pop_front().unwrap_or(None)
        });
        Ok(answer)
    }

    async fn pick(&self, _options: PickOptions) -> Result<Option<String>, HostError> {
        Ok(None)
    }

    async fn toast(&self, message: String, level: ToastLevel) -> Result<(), HostError> {
        self.with_state(|s| s.toasts.push((message, level)));
        Ok(())
    }

    async fn http_fetch(&self, request: HttpRequest) -> Result<HttpResponse, HostError> {
        let count = self.http_calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.with_state(|s| {
            s.http_calls = count;
            s.last_http_request = Some(request.clone());
        });
        self.http
            .fetch(
                request,
                Duration::from_secs(5),
                Duration::from_secs(10),
                1024 * 1024,
            )
            .await
    }

    async fn settings_get(
        &self,
        _plugin_id: &str,
        key: &str,
    ) -> Result<Option<serde_json::Value>, HostError> {
        Ok(self.with_state(|s| s.settings.get(key).cloned()))
    }
}

fn manifest(id: &str, command_id: &str, http: Vec<String>) -> PluginManifest {
    PluginManifest::from_json_str(
        &json!({
            "id": id,
            "name": format!("Test Plugin {id}"),
            "version": "0.1.0",
            "entry": "index.js",
            "permissions": { "http": http },
            "contributes": {
                "commands": [{ "id": command_id, "title": format!("Run {command_id}") }],
                "settings": [
                    { "key": "endpoint", "type": "string", "default": "http://localhost:11434" }
                ]
            }
        })
        .to_string(),
    )
    .unwrap()
}

fn fast_config() -> RuntimeConfig {
    RuntimeConfig {
        command_timeout: Duration::from_millis(150),
        ..RuntimeConfig::default()
    }
}

async fn run_plugin(
    host: Arc<MockHost>,
    manifest: PluginManifest,
    source: &str,
    command_id: &str,
    revision: u64,
) -> Result<(), PluginError> {
    let manager = QuickJsPluginManager::new(host, fast_config());
    let plugin_id = manifest.id.clone();
    manager.load_inline(manifest, source.to_string()).await?;
    let doc_id = DocumentId::new();
    manager
        .execute_command(&plugin_id, command_id, doc_id, revision)
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_reads_selection_prompts_and_replaces() {
    let host = MockHost::new("hello world", "hello");
    host.with_state(|s| s.prompts.push_back(Some("upper".into())));
    let source = r#"
        globalThis.onCommand = async function (ctx) {
            const sel = await ctx.editor.getSelection();
            if (sel.text !== "hello") throw new Error("bad selection: " + sel.text);
            const mode = await ctx.ui.prompt({ title: "如何改写？", defaultValue: "upper" });
            const next = mode === "upper" ? sel.text.toUpperCase() : sel.text;
            await ctx.editor.replaceSelection(next);
            await ctx.ui.toast("done", "success");
        };
    "#;
    let result = run_plugin(
        host.clone(),
        manifest("rewrite", "rewrite.run", vec![]),
        source,
        "rewrite.run",
        0,
    )
    .await;
    assert!(result.is_ok(), "插件执行失败: {result:?}");
    host.with_state(|s| {
        assert_eq!(s.doc_text, "HELLO world");
        assert_eq!(s.doc_revision, 1);
        assert_eq!(s.toasts.len(), 1);
        assert_eq!(s.toasts[0].1, ToastLevel::Success);
        assert_eq!(s.prompt_options[0].title, "如何改写？");
        assert_eq!(s.prompt_options[0].default_value.as_deref(), Some("upper"));
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn inline_diff_accept_and_reject() {
    let source = r#"
        globalThis.onCommand = async function (ctx) {
            const ok = await ctx.editor.proposeDiff("HELLO", { title: "AI", scope: "selection" });
            await ctx.ui.toast(ok ? "accepted" : "rejected", "info");
        };
    "#;

    let host = MockHost::new("hello world", "hello");
    host.with_state(|s| s.next_diff_accepted = true);
    run_plugin(
        host.clone(),
        manifest("diff-accept", "diff.run", vec![]),
        source,
        "diff.run",
        0,
    )
    .await
    .unwrap();
    host.with_state(|s| {
        assert_eq!(s.doc_text, "HELLO world");
        assert_eq!(s.proposed_diffs.len(), 1);
        assert_eq!(s.proposed_diffs[0].new_text, "HELLO");
        assert_eq!(s.proposed_diffs[0].options.title.as_deref(), Some("AI"));
        assert_eq!(s.proposed_diffs[0].options.scope, DiffScope::Selection);
        assert!(s.proposed_diffs[0].accepted);
        assert_eq!(s.toasts[0].0, "accepted");
    });

    let host2 = MockHost::new("hello world", "hello");
    host2.with_state(|s| s.next_diff_accepted = false);
    run_plugin(
        host2.clone(),
        manifest("diff-reject", "diff.run", vec![]),
        source,
        "diff.run",
        0,
    )
    .await
    .unwrap();
    host2.with_state(|s| {
        assert_eq!(s.doc_text, "hello world");
        assert!(!s.proposed_diffs[0].accepted);
        assert_eq!(s.toasts[0].0, "rejected");
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_fetch_without_permission_is_rejected_before_host_call() {
    let host = MockHost::new("abc", "abc");
    let source = r#"
        globalThis.onCommand = async function (ctx) {
            await ctx.http.fetch("https://example.com/data");
        };
    "#;
    let result = run_plugin(
        host.clone(),
        manifest("no-http", "nohttp.run", vec![]),
        source,
        "nohttp.run",
        0,
    )
    .await;
    match result {
        Err(PluginError::Script(message)) => {
            assert!(
                message.contains("权限") || message.contains("permission"),
                "错误消息应明确提示权限被拒绝: {message}"
            );
        }
        other => panic!("应返回权限拒绝脚本错误，实际: {other:?}"),
    }
    assert_eq!(host.http_calls.load(Ordering::SeqCst), 0);
    host.with_state(|s| assert_eq!(s.http_calls, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_fetch_allowed_to_local_server() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 1024];
        let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buf).await;
        let body = r#"{"ok":true}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, response.as_bytes()).await;
    });

    let host = MockHost::new("abc", "abc");
    let source = r#"
        globalThis.onCommand = async function (ctx) {
            const resp = await ctx.http.fetch("http://PLACEHOLDER/echo", { method: "POST", body: "hi" });
            if (resp.status !== 200) throw new Error("bad status " + resp.status);
            const parsed = JSON.parse(resp.text);
            await ctx.editor.openNewTab(JSON.stringify(parsed), { title: "response" });
            const endpoint = await ctx.settings.get("endpoint");
            await ctx.ui.toast("endpoint=" + endpoint, "info");
        };
    "#
    .replace("PLACEHOLDER", &addr.to_string());

    let result = run_plugin(
        host.clone(),
        manifest("with-http", "http.run", vec![format!("http://{addr}/*")]),
        &source,
        "http.run",
        0,
    )
    .await;
    assert!(result.is_ok(), "插件执行失败: {result:?}");
    server.await.unwrap();
    host.with_state(|s| {
        assert_eq!(s.http_calls, 1);
        assert_eq!(s.opened_tabs.len(), 1);
        assert_eq!(s.opened_tabs[0].0, r#"{"ok":true}"#);
        assert_eq!(
            s.last_http_request.as_ref().unwrap().method.as_deref(),
            Some("POST")
        );
        assert_eq!(s.toasts[0].0, "endpoint=http://localhost:11434");
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn infinite_loop_is_interrupted_without_affecting_other_plugins() {
    let host = MockHost::new("abc", "abc");
    let manager = QuickJsPluginManager::new(host.clone(), fast_config());
    let bad_source = r#"
        globalThis.onCommand = async function (ctx) {
            while (true) {}
        };
    "#;
    manager
        .load_inline(manifest("bad", "bad.run", vec![]), bad_source.to_string())
        .await
        .unwrap();
    let start = Instant::now();
    let result = manager
        .execute_command("bad", "bad.run", DocumentId::new(), 0)
        .await;
    let elapsed = start.elapsed();
    assert!(
        matches!(result, Err(PluginError::Timeout)),
        "应超时中断，实际: {result:?}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "中断耗时过长: {elapsed:?}"
    );

    // 恶意插件超时后，宿主与其他插件仍应正常工作。
    let good_source = r#"
        globalThis.onCommand = async function (ctx) {
            await ctx.ui.toast("still alive", "info");
        };
    "#;
    manager
        .load_inline(
            manifest("good", "good.run", vec![]),
            good_source.to_string(),
        )
        .await
        .unwrap();
    manager
        .execute_command("good", "good.run", DocumentId::new(), 0)
        .await
        .unwrap();
    host.with_state(|s| assert_eq!(s.toasts[0].0, "still alive"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn optimistic_lock_reports_conflict_instead_of_overwriting() {
    let host = MockHost::new("original text", "original");
    host.with_state(|s| {
        s.prompts.push_back(Some("rewrite".into()));
        s.edit_on_prompt = Some("user typed this while waiting".into());
    });
    let source = r#"
        globalThis.onCommand = async function (ctx) {
            await ctx.ui.prompt({ title: "AI 改写要求" });
            await ctx.editor.replaceAll("AI REWRITE RESULT");
        };
    "#;
    let result = run_plugin(
        host.clone(),
        manifest("conflict", "conflict.run", vec![]),
        source,
        "conflict.run",
        0,
    )
    .await;
    match result {
        Err(PluginError::Script(message)) => {
            assert!(
                message.contains("revision") || message.contains("修改"),
                "错误消息应提示版本冲突: {message}"
            );
        }
        other => panic!("应返回版本冲突错误，实际: {other:?}"),
    }
    host.with_state(|s| {
        assert_eq!(s.doc_text, "user typed this while waiting");
        assert_eq!(s.doc_revision, 1);
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hot_reload_picks_up_updated_script_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    let plugin_dir = dir.path().join("demo");
    std::fs::create_dir_all(&plugin_dir).unwrap();
    let manifest_json = json!({
        "id": "demo",
        "name": "Demo",
        "version": "0.1.0",
        "entry": "index.js",
        "contributes": { "commands": [{ "id": "demo.run", "title": "Demo Run" }] }
    })
    .to_string();
    std::fs::write(plugin_dir.join("manifest.json"), manifest_json).unwrap();
    std::fs::write(
        plugin_dir.join("index.js"),
        r#"globalThis.onCommand = async function (ctx) { await ctx.editor.openNewTab("v1", { title: "v1" }); };"#,
    )
    .unwrap();

    let host = MockHost::new("abc", "abc");
    let manager = QuickJsPluginManager::new(host.clone(), fast_config());
    let loaded = manager.load_from_dir(&plugin_dir).await.unwrap();
    assert_eq!(loaded.id, "demo");
    assert_eq!(manager.command_descriptors().len(), 1);

    manager
        .execute_command("demo", "demo.run", DocumentId::new(), 0)
        .await
        .unwrap();
    host.with_state(|s| assert_eq!(s.opened_tabs.last().unwrap().0, "v1"));

    std::fs::write(
        plugin_dir.join("index.js"),
        r#"globalThis.onCommand = async function (ctx) { await ctx.editor.openNewTab("v2", { title: "v2" }); };"#,
    )
    .unwrap();
    manager.reload_plugin("demo").await.unwrap();
    manager
        .execute_command("demo", "demo.run", DocumentId::new(), 0)
        .await
        .unwrap();
    host.with_state(|s| {
        assert_eq!(s.opened_tabs.len(), 2);
        assert_eq!(s.opened_tabs.last().unwrap().0, "v2");
        assert_eq!(s.opened_tabs.last().unwrap().1.title.as_deref(), Some("v2"));
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_script_syntax_and_runtime_errors_are_readable() {
    let host = MockHost::new("abc", "abc");
    let result = run_plugin(
        host.clone(),
        manifest("syntax", "syntax.run", vec![]),
        "globalThis.onCommand = async function(ctx) { this is not valid js }",
        "syntax.run",
        0,
    )
    .await;
    assert!(result.is_err());

    let result = run_plugin(
        host.clone(),
        manifest("throw", "throw.run", vec![]),
        r#"globalThis.onCommand = async function(ctx) { throw new Error("boom"); };"#,
        "throw.run",
        0,
    )
    .await;
    match result {
        Err(PluginError::Script(message)) => {
            assert!(message.contains("boom"), "应保留 JS 错误消息: {message}")
        }
        other => panic!("应返回脚本错误: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_command_is_rejected() {
    let host = MockHost::new("abc", "abc");
    let manager = QuickJsPluginManager::new(host, fast_config());
    manager
        .load_inline(
            manifest("cmd", "cmd.run", vec![]),
            "globalThis.onCommand = async function(ctx) {};".into(),
        )
        .await
        .unwrap();
    let result = manager
        .execute_command("cmd", "cmd.missing", DocumentId::new(), 0)
        .await;
    assert!(matches!(result, Err(PluginError::CommandNotFound(_))));
}

#[allow(dead_code)]
fn _assert_plugin_call_context_type(_: PluginCallContext) {}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn memory_limit_stops_runaway_allocation() {
    let host = MockHost::new("abc", "abc");
    let mut config = fast_config();
    config.memory_limit_bytes = 4 * 1024 * 1024;
    config.command_timeout = Duration::from_secs(3);
    let manager = QuickJsPluginManager::new(host, config);
    let source = r#"
        globalThis.onCommand = async function (ctx) {
            const chunks = [];
            while (true) {
                chunks.push("x".repeat(64 * 1024));
            }
        };
    "#;
    manager
        .load_inline(
            manifest("memory-hog", "mem.run", vec![]),
            source.to_string(),
        )
        .await
        .unwrap();
    let result = manager
        .execute_command("memory-hog", "mem.run", DocumentId::new(), 0)
        .await;
    match result {
        Err(PluginError::MemoryLimit) => {}
        Err(PluginError::Script(message)) => {
            let lower = message.to_ascii_lowercase();
            assert!(
                lower.contains("memory") || lower.contains("alloc"),
                "应因内存上限失败，实际消息: {message}"
            );
        }
        other => panic!("应返回内存超限错误，实际: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_vm_is_initialized_lazily_on_first_dispatch() {
    let host = MockHost::new("abc", "abc");
    let manager = QuickJsPluginManager::new(host, fast_config());
    // 语法错误在加载阶段不会触发解析：VM 还未创建，只登记清单与命令。
    manager
        .load_inline(
            manifest("lazy", "lazy.run", vec![]),
            "globalThis.onCommand = async function(ctx) { this is not valid js }".into(),
        )
        .await
        .unwrap();
    assert_eq!(manager.command_descriptors().len(), 1);
    let result = manager
        .execute_command("lazy", "lazy.run", DocumentId::new(), 0)
        .await;
    assert!(matches!(result, Err(PluginError::Script(_))));
}

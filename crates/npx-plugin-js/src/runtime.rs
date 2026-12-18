//! QuickJS 插件运行时：每个插件独立 AsyncRuntime/AsyncContext，受内存与超时护栏约束。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use npx_plugin_api::{
    DiffOptions, HostBridge, HostError, HttpRequest, NewTabOptions, PickOptions, PluginCallContext,
    PluginError, PluginManifest, PromptOptions, RuntimeConfig, SideBySideDiffOptions, ToastLevel,
};
use rquickjs::function::Async;
use rquickjs::promise::MaybePromise;
use rquickjs::{CatchResultExt, CaughtError, Ctx, Function, Value};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};

/// JS 启动时注入的声明式 SDK，对应 `sdk/notepadx.d.ts`。
const BOOTSTRAP_JS: &str = r#"
(function () {
  async function __call(method, payload) {
    const raw = await globalThis.__hostCall(method, JSON.stringify(payload ?? {}));
    const res = JSON.parse(raw);
    if (!res.ok) {
      const err = new Error(res.error || ("host call failed: " + method));
      if (res.code) err.code = res.code;
      throw err;
    }
    return res.value;
  }

  globalThis.ctx = {
    get commandId() { return globalThis.__currentCommandId; },
    editor: {
      getText: () => __call("editor.getText", {}),
      getSelection: () => __call("editor.getSelection", {}),
      replaceSelection: (text) => __call("editor.replaceSelection", { text: String(text) }).then(() => undefined),
      replaceAll: (text) => __call("editor.replaceAll", { text: String(text) }).then(() => undefined),
      proposeDiff: (newText, options) => __call("editor.proposeDiff", { newText: String(newText), options: options ?? {} }),
      openNewTab: (content, options) => __call("editor.openNewTab", { content: String(content), options: options ?? {} }),
      openSideBySideDiff: (left, right, options) => __call("editor.openSideBySideDiff", { left: String(left), right: String(right), options: options ?? {} }).then(() => undefined),
    },
    ui: {
      prompt: (options) => __call("ui.prompt", {
        title: String((options && options.title) || ""),
        placeholder: (options && options.placeholder) ?? null,
        defaultValue: (options && options.defaultValue) ?? null,
        multiline: !!(options && options.multiline),
      }),
      pick: (options) => __call("ui.pick", {
        title: String((options && options.title) || ""),
        items: (options && options.items) || [],
      }),
      toast: (message, level) => __call("ui.toast", { message: String(message), level: level || "info" }).then(() => undefined),
    },
    http: {
      fetch: (url, init) => __call("http.fetch", { url: String(url), init: init ?? {} }),
    },
    settings: {
      get: (key) => __call("settings.get", { key: String(key) }),
    },
  };
})();
"#;

/// 单次命令调用期间在宿主函数闭包间共享的状态。
struct PluginShared {
    manifest: PluginManifest,
    host: Arc<dyn HostBridge>,
    /// 当前命令上下文；每次命令串行执行，进入/退出时写入和清空。
    call: Mutex<Option<PluginCallContext>>,
    start: Instant,
    timeout_ms: u64,
    /// 截止时间（相对 start 的毫秒数），0 表示暂停计时。
    deadline_ms: Arc<AtomicU64>,
    /// interrupt handler 是否真的触发了超时中断，用于区分普通脚本错误与超时。
    interrupted: Arc<AtomicBool>,
}

impl PluginShared {
    fn current_call(&self) -> Option<PluginCallContext> {
        self.call
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn set_revision(&self, new_revision: u64) {
        let mut guard = self
            .call
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(call) = guard.as_mut() {
            call.revision = new_revision;
        }
    }

    /// 暂停超时计时，避免等待用户输入弹窗被误判为插件死循环。
    fn pause_timeout(&self) {
        self.deadline_ms.store(0, Ordering::SeqCst);
    }

    /// 宿主调用返回后恢复一个完整超时窗口。
    fn resume_timeout(&self) {
        let deadline = self.start.elapsed().as_millis() as u64 + self.timeout_ms;
        self.deadline_ms.store(deadline, Ordering::SeqCst);
    }
}

/// 宿主调用统一信封，确保 JS 侧能拿到稳定错误消息而非 panic。
#[derive(Debug, Serialize)]
struct HostEnvelope {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<JsonValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
}

impl HostEnvelope {
    fn ok(value: JsonValue) -> Self {
        Self {
            ok: true,
            value: Some(value),
            error: None,
            code: None,
        }
    }

    fn err(error: impl ToString, code: &str) -> Self {
        Self {
            ok: false,
            value: None,
            error: Some(error.to_string()),
            code: Some(code.to_string()),
        }
    }
}

fn envelope_to_json(envelope: HostEnvelope) -> String {
    // 序列化 HostEnvelope 不会失败（只含普通 JSON 值）。
    serde_json::to_string(&envelope).unwrap_or_else(|_| {
        r#"{"ok":false,"error":"host envelope serialization failed","code":"internal"}"#.to_string()
    })
}

/// 把 QuickJS 异常转成可读字符串，保留 JS 抛出的 Error.message。
fn caught_to_string<'js>(ctx: &Ctx<'js>, caught: CaughtError<'js>) -> String {
    match caught {
        CaughtError::Exception(ex) => ex
            .message()
            .or_else(|| ex.stack())
            .unwrap_or_else(|| "JavaScript exception".to_string()),
        CaughtError::Value(value) => match ctx.json_stringify(value) {
            Ok(Some(s)) => s.to_string().unwrap_or_default(),
            _ => "JavaScript non-Error value thrown".to_string(),
        },
        CaughtError::Error(err) => err.to_string(),
    }
}

fn rq_error_to_string<'js>(ctx: &Ctx<'js>, err: rquickjs::Error) -> String {
    match CaughtError::catch(ctx, Err::<(), _>(err)) {
        Err(caught) => caught_to_string(ctx, caught),
        Ok(_) => unreachable!("Err 转为 Ok 不应发生"),
    }
}

#[allow(clippy::result_large_err)] // 信封是错误转换中间形态，避免在每个调用点额外 Box 分配。
fn parse_payload<T: for<'de> Deserialize<'de>>(payload: &str) -> Result<T, HostEnvelope> {
    serde_json::from_str(payload)
        .map_err(|e| HostEnvelope::err(format!("参数解析失败: {e}"), "invalid_argument"))
}

fn host_error_envelope(err: HostError) -> HostEnvelope {
    let code = match &err {
        HostError::RevisionConflict { .. } => "revision_conflict",
        HostError::PermissionDenied(_) => "permission_denied",
        HostError::DocumentNotFound(_) => "document_not_found",
        HostError::InvalidArgument(_) => "invalid_argument",
        HostError::Http(_) => "http_error",
        HostError::Unsupported(_) => "unsupported",
        HostError::Internal(_) => "internal",
    };
    HostEnvelope::err(err, code)
}

/// 执行一次宿主调用；任何宿主错误都转换成信封而不是 Rust panic。
async fn handle_host_call(shared: Arc<PluginShared>, method: String, payload: String) -> String {
    let Some(call) = shared.current_call() else {
        return envelope_to_json(HostEnvelope::err(
            "当前没有活动的插件命令上下文",
            "invalid_argument",
        ));
    };
    let doc_id = call.document_id;
    let host = shared.host.clone();
    let manifest = shared.manifest.clone();

    let result: Result<JsonValue, HostEnvelope> = match method.as_str() {
        "editor.getText" => host
            .get_document_text(doc_id)
            .await
            .map(JsonValue::String)
            .map_err(host_error_envelope),
        "editor.getSelection" => host
            .get_selection(doc_id)
            .await
            .and_then(|sel| {
                serde_json::to_value(sel).map_err(|e| HostError::Internal(e.to_string()))
            })
            .map_err(host_error_envelope),
        "editor.replaceSelection" => {
            async {
                let args: ReplaceArgs = parse_payload(&payload)?;
                let revision = host
                    .replace_selection(doc_id, call.revision, args.text)
                    .await
                    .map_err(host_error_envelope)?;
                shared.set_revision(revision);
                Ok(json!(revision))
            }
            .await
        }
        "editor.replaceAll" => {
            async {
                let args: ReplaceArgs = parse_payload(&payload)?;
                let revision = host
                    .replace_all(doc_id, call.revision, args.text)
                    .await
                    .map_err(host_error_envelope)?;
                shared.set_revision(revision);
                Ok(json!(revision))
            }
            .await
        }
        "editor.proposeDiff" => {
            async {
                let args: ProposeDiffArgs = parse_payload(&payload)?;
                let options: DiffOptions = serde_json::from_value(args.options).map_err(|e| {
                    HostEnvelope::err(format!("Diff 选项无效: {e}"), "invalid_argument")
                })?;
                host.propose_diff(doc_id, call.revision, args.new_text, options)
                    .await
                    .map(JsonValue::Bool)
                    .map_err(host_error_envelope)
            }
            .await
        }
        "editor.openNewTab" => {
            async {
                let args: OpenNewTabArgs = parse_payload(&payload)?;
                let options: NewTabOptions = serde_json::from_value(args.options).map_err(|e| {
                    HostEnvelope::err(format!("新建标签选项无效: {e}"), "invalid_argument")
                })?;
                host.open_new_tab(args.content, options)
                    .await
                    .map(JsonValue::String)
                    .map_err(host_error_envelope)
            }
            .await
        }
        "editor.openSideBySideDiff" => {
            async {
                let args: SideBySideArgs = parse_payload(&payload)?;
                let options: SideBySideDiffOptions =
                    serde_json::from_value(args.options).map_err(|e| {
                        HostEnvelope::err(format!("Diff 选项无效: {e}"), "invalid_argument")
                    })?;
                host.open_side_by_side_diff(args.left, args.right, options)
                    .await
                    .map(|_| JsonValue::Null)
                    .map_err(host_error_envelope)
            }
            .await
        }
        "ui.prompt" => {
            async {
                let options: PromptOptions = parse_payload(&payload)?;
                host.prompt(options)
                    .await
                    .map(|v| v.map(JsonValue::String).unwrap_or(JsonValue::Null))
                    .map_err(host_error_envelope)
            }
            .await
        }
        "ui.pick" => {
            async {
                let options: PickOptions = parse_payload(&payload)?;
                host.pick(options)
                    .await
                    .map(|v| v.map(JsonValue::String).unwrap_or(JsonValue::Null))
                    .map_err(host_error_envelope)
            }
            .await
        }
        "ui.toast" => {
            async {
                let args: ToastArgs = parse_payload(&payload)?;
                let level: ToastLevel = serde_json::from_value(JsonValue::String(args.level))
                    .map_err(|e| {
                        HostEnvelope::err(format!("Toast 级别无效: {e}"), "invalid_argument")
                    })?;
                host.toast(args.message, level)
                    .await
                    .map(|_| JsonValue::Null)
                    .map_err(host_error_envelope)
            }
            .await
        }
        "http.fetch" => {
            async {
                let args: HttpFetchArgs = parse_payload(&payload)?;
                // 权限校验必须在发起请求前完成，未声明白名单的插件直接拒绝。
                if !manifest.permissions.http_allowed(&args.url) {
                    return Err(HostEnvelope::err(
                        format!(
                            "插件 `{}` 未获得访问 `{}` 的 http 权限",
                            manifest.id, args.url
                        ),
                        "permission_denied",
                    ));
                }
                let init = args.init.unwrap_or_default();
                let request = HttpRequest {
                    url: args.url,
                    method: init.method,
                    headers: init.headers.unwrap_or_default(),
                    body: init.body,
                    timeout_ms: init.timeout_ms,
                };
                host.http_fetch(request)
                    .await
                    .and_then(|resp| {
                        serde_json::to_value(resp).map_err(|e| HostError::Internal(e.to_string()))
                    })
                    .map_err(host_error_envelope)
            }
            .await
        }
        "settings.get" => {
            async {
                let args: SettingsGetArgs = parse_payload(&payload)?;
                match host.settings_get(&manifest.id, &args.key).await {
                    Ok(Some(value)) => Ok(value),
                    Ok(None) => Ok(manifest
                        .setting_default(&args.key)
                        .cloned()
                        .unwrap_or(JsonValue::Null)),
                    Err(err) => Err(host_error_envelope(err)),
                }
            }
            .await
        }
        other => Err(HostEnvelope::err(
            format!("未知宿主方法: {other}"),
            "invalid_argument",
        )),
    };

    match result {
        Ok(value) => envelope_to_json(HostEnvelope::ok(value)),
        Err(envelope) => envelope_to_json(envelope),
    }
}

#[derive(Deserialize)]
struct ReplaceArgs {
    text: String,
}

#[derive(Deserialize)]
struct ProposeDiffArgs {
    #[serde(rename = "newText")]
    new_text: String,
    #[serde(default)]
    options: JsonValue,
}

#[derive(Deserialize)]
struct OpenNewTabArgs {
    content: String,
    #[serde(default)]
    options: JsonValue,
}

#[derive(Deserialize)]
struct SideBySideArgs {
    left: String,
    right: String,
    #[serde(default)]
    options: JsonValue,
}

#[derive(Deserialize)]
struct ToastArgs {
    message: String,
    #[serde(default = "default_toast_level")]
    level: String,
}

fn default_toast_level() -> String {
    "info".into()
}

#[derive(Deserialize)]
struct HttpFetchArgs {
    url: String,
    #[serde(default)]
    init: Option<HttpFetchInit>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct HttpFetchInit {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    headers: Option<std::collections::HashMap<String, String>>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
struct SettingsGetArgs {
    key: String,
}

/// 单个插件的 QuickJS 实例。
pub struct JsPluginInstance {
    manifest: PluginManifest,
    source: String,
    runtime: rquickjs::AsyncRuntime,
    context: rquickjs::AsyncContext,
    shared: Arc<PluginShared>,
    dispatch_lock: tokio::sync::Mutex<()>,
    timeout_ms: u64,
}

impl JsPluginInstance {
    /// 创建隔离运行时、安装宿主函数、执行 bootstrap 与插件源码。
    pub async fn new(
        manifest: PluginManifest,
        source: String,
        host: Arc<dyn HostBridge>,
        config: RuntimeConfig,
    ) -> Result<Self, PluginError> {
        manifest.validate()?;
        let runtime = rquickjs::AsyncRuntime::new()
            .map_err(|e| PluginError::Runtime(format!("创建 QuickJS runtime 失败: {e}")))?;
        runtime.set_memory_limit(config.memory_limit_bytes).await;
        runtime.set_max_stack_size(config.max_stack_bytes).await;

        let timeout_ms = config.command_timeout.as_millis().max(1) as u64;
        let start = Instant::now();
        let deadline_ms = Arc::new(AtomicU64::new(0));
        let interrupted = Arc::new(AtomicBool::new(false));
        let interrupt_deadline = deadline_ms.clone();
        let interrupt_flag = interrupted.clone();
        runtime
            .set_interrupt_handler(Some(Box::new(move || {
                let deadline = interrupt_deadline.load(Ordering::Relaxed);
                let expired = deadline != 0 && start.elapsed().as_millis() as u64 >= deadline;
                if expired {
                    interrupt_flag.store(true, Ordering::SeqCst);
                }
                expired
            })))
            .await;

        let context = rquickjs::AsyncContext::full(&runtime)
            .await
            .map_err(|e| PluginError::Runtime(format!("创建 QuickJS context 失败: {e}")))?;

        let shared = Arc::new(PluginShared {
            manifest: manifest.clone(),
            host,
            call: Mutex::new(None),
            start,
            timeout_ms,
            deadline_ms,
            interrupted,
        });
        let shared_for_fn = shared.clone();
        let source_for_eval = source.clone();

        let init_result = context
            .async_with(async move |ctx| -> Result<(), String> {
                let host_fn = Function::new(
                    ctx.clone(),
                    Async(move |method: String, payload: String| {
                        let shared = shared_for_fn.clone();
                        async move {
                            // 等待宿主（可能是用户输入弹窗）期间暂停超时计时。
                            shared.pause_timeout();
                            let out = handle_host_call(shared.clone(), method, payload).await;
                            shared.resume_timeout();
                            Ok::<String, rquickjs::Error>(out)
                        }
                    }),
                )
                .and_then(|f| f.with_name("__hostCall"))
                .map_err(|e| rq_error_to_string(&ctx, e))?;
                ctx.globals()
                    .set("__hostCall", host_fn)
                    .map_err(|e| rq_error_to_string(&ctx, e))?;
                ctx.eval::<(), _>(BOOTSTRAP_JS)
                    .map_err(|e| rq_error_to_string(&ctx, e))?;
                ctx.eval::<(), _>(source_for_eval)
                    .map_err(|e| rq_error_to_string(&ctx, e))?;
                let on_command_type: String = ctx
                    .eval("typeof globalThis.onCommand")
                    .map_err(|e| rq_error_to_string(&ctx, e))?;
                if on_command_type != "function" {
                    return Err(format!(
                        "插件入口必须定义 globalThis.onCommand = async function(ctx) {{...}}，实际类型: {on_command_type}"
                    ));
                }
                Ok(())
            })
            .await
            .map_err(|e| PluginError::Runtime(format!("初始化插件失败: {e:?}")))?;

        if let Err(message) = init_result {
            return Err(PluginError::Script(message));
        }

        Ok(Self {
            manifest,
            source,
            runtime,
            context,
            shared,
            dispatch_lock: tokio::sync::Mutex::new(()),
            timeout_ms,
        })
    }

    /// 插件源码副本；用于热重载/诊断时读取。
    pub fn source(&self) -> &str {
        &self.source
    }

    /// 插件当前清单。
    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    /// 派发一条已声明命令；同一插件实例内部串行执行，避免共享调用上下文串台。
    pub async fn dispatch(&self, call: PluginCallContext) -> Result<(), PluginError> {
        if call.plugin_id != self.manifest.id {
            return Err(PluginError::CommandNotFound(format!(
                "调用上下文插件 `{}` 与实例 `{}` 不匹配",
                call.plugin_id, self.manifest.id
            )));
        }
        if self.manifest.command(&call.command_id).is_none() {
            return Err(PluginError::CommandNotFound(call.command_id));
        }

        let _guard = self.dispatch_lock.lock().await;
        {
            let mut slot = self
                .shared
                .call
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *slot = Some(call.clone());
        }
        self.shared.interrupted.store(false, Ordering::SeqCst);
        let deadline = self.shared.start.elapsed().as_millis() as u64 + self.timeout_ms;
        self.shared.deadline_ms.store(deadline, Ordering::SeqCst);

        let command_id = call.command_id.clone();
        let run_result = self
            .context
            .async_with(async move |ctx| -> Result<(), String> {
                ctx.globals()
                    .set("__currentCommandId", command_id)
                    .map_err(|e| rq_error_to_string(&ctx, e))?;
                let result: MaybePromise = ctx
                    .eval("globalThis.onCommand(ctx)")
                    .catch(&ctx)
                    .map_err(|e| caught_to_string(&ctx, e))?;
                let _: Value = result
                    .into_future::<Value>()
                    .await
                    .catch(&ctx)
                    .map_err(|e| caught_to_string(&ctx, e))?;
                Ok(())
            })
            .await;

        let mut outcome = match run_result {
            Ok(Ok(())) => Ok(()),
            Ok(Err(message)) => Err(message),
            Err(job_error) => Err(format!("QuickJS job failed: {job_error}")),
        };

        // 有些插件可能在命令末尾不 await toast 等宿主调用，排空挂起 job 直到完成。
        if outcome.is_ok() {
            match tokio::time::timeout(
                std::time::Duration::from_millis(self.timeout_ms.saturating_mul(2).max(100)),
                self.runtime.idle(),
            )
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(job_error)) => {
                    outcome = Err(format!("QuickJS pending job failed: {job_error}"))
                }
                Err(_) => {
                    self.shared.interrupted.store(true, Ordering::SeqCst);
                    outcome = Err("interrupted".to_string());
                }
            }
        }

        let timed_out = self.shared.interrupted.load(Ordering::SeqCst);
        self.shared.deadline_ms.store(0, Ordering::SeqCst);
        {
            let mut slot = self
                .shared
                .call
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *slot = None;
        }

        match outcome {
            Ok(()) => Ok(()),
            Err(_) if timed_out => Err(PluginError::Timeout),
            Err(message) => {
                if message.to_ascii_lowercase().contains("out of memory") {
                    Err(PluginError::MemoryLimit)
                } else {
                    Err(PluginError::Script(message))
                }
            }
        }
    }
}

//! 插件运行时与 GPUI 主线程之间的桥接层。
//!
//! 插件在 Tokio 线程执行，所有涉及文档/UI 的操作都通过 `BridgeRequest` 发送到主线程，
//! 主线程在下一帧渲染时处理并回填 `oneshot` 结果，保证 GPUI Entity 只被 UI 线程访问。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use npx_core::DocumentId;
use npx_plugin_api::{
    DiffOptions, HostBridge, HostError, HttpRequest, HttpResponse, NewTabOptions, PickOptions,
    PluginCallContext, PromptOptions, RuntimeConfig, Selection, SideBySideDiffOptions, ToastLevel,
};
use npx_plugin_js::SafeHttpClient;
use tokio::sync::{mpsc::UnboundedSender, oneshot};

/// 从插件运行时发往 GPUI 主线程的请求。
pub enum BridgeRequest {
    GetText {
        doc_id: DocumentId,
        reply: oneshot::Sender<Result<String, HostError>>,
    },
    GetSelection {
        doc_id: DocumentId,
        reply: oneshot::Sender<Result<Selection, HostError>>,
    },
    ReplaceSelection {
        doc_id: DocumentId,
        expected_revision: u64,
        text: String,
        reply: oneshot::Sender<Result<u64, HostError>>,
    },
    ReplaceAll {
        doc_id: DocumentId,
        expected_revision: u64,
        text: String,
        reply: oneshot::Sender<Result<u64, HostError>>,
    },
    ProposeDiff {
        doc_id: DocumentId,
        expected_revision: u64,
        new_text: String,
        options: DiffOptions,
        reply: oneshot::Sender<Result<bool, HostError>>,
    },
    OpenNewTab {
        content: String,
        options: NewTabOptions,
        reply: oneshot::Sender<Result<String, HostError>>,
    },
    OpenSideBySideDiff {
        left: String,
        right: String,
        options: SideBySideDiffOptions,
        reply: oneshot::Sender<Result<(), HostError>>,
    },
    Prompt {
        options: PromptOptions,
        reply: oneshot::Sender<Result<Option<String>, HostError>>,
    },
    Pick {
        options: PickOptions,
        reply: oneshot::Sender<Result<Option<String>, HostError>>,
    },
    Toast {
        message: String,
        level: ToastLevel,
    },
    /// 后台插件任务完成通知（由 UI 自身发送给自己的队列）。
    PluginFinished {
        message: String,
        level: ToastLevel,
        is_error: bool,
    },
}

/// 按插件 ID 分组的持久化设置映射。
pub type PluginSettingsMap = HashMap<String, HashMap<String, serde_json::Value>>;

/// 实现 `HostBridge` 的 UI 侧桥接器，持有向主线程发送请求的通道。
pub struct UiHostBridge {
    tx: UnboundedSender<BridgeRequest>,
    http: SafeHttpClient,
    config: RuntimeConfig,
    settings: Arc<Mutex<PluginSettingsMap>>,
}

impl UiHostBridge {
    /// 创建桥接器；HTTP 客户端初始化失败时退化为不可用错误。
    pub fn new(
        tx: UnboundedSender<BridgeRequest>,
        config: RuntimeConfig,
        settings: Arc<Mutex<PluginSettingsMap>>,
    ) -> Result<Self, HostError> {
        let http = SafeHttpClient::new()?;
        Ok(Self {
            tx,
            http,
            config,
            settings,
        })
    }

    async fn send<R>(
        &self,
        build: impl FnOnce(oneshot::Sender<Result<R, HostError>>) -> BridgeRequest,
    ) -> Result<R, HostError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(build(reply_tx))
            .map_err(|_| HostError::Internal("UI 主线程已退出".into()))?;
        reply_rx
            .await
            .map_err(|_| HostError::Internal("UI 请求被取消".into()))?
    }
}

#[async_trait]
impl HostBridge for UiHostBridge {
    async fn get_document_text(&self, doc_id: DocumentId) -> Result<String, HostError> {
        self.send(|reply| BridgeRequest::GetText { doc_id, reply })
            .await
    }

    async fn get_selection(&self, doc_id: DocumentId) -> Result<Selection, HostError> {
        self.send(|reply| BridgeRequest::GetSelection { doc_id, reply })
            .await
    }

    async fn replace_selection(
        &self,
        doc_id: DocumentId,
        expected_revision: u64,
        text: String,
    ) -> Result<u64, HostError> {
        self.send(|reply| BridgeRequest::ReplaceSelection {
            doc_id,
            expected_revision,
            text,
            reply,
        })
        .await
    }

    async fn replace_all(
        &self,
        doc_id: DocumentId,
        expected_revision: u64,
        text: String,
    ) -> Result<u64, HostError> {
        self.send(|reply| BridgeRequest::ReplaceAll {
            doc_id,
            expected_revision,
            text,
            reply,
        })
        .await
    }

    async fn propose_diff(
        &self,
        doc_id: DocumentId,
        expected_revision: u64,
        new_text: String,
        options: DiffOptions,
    ) -> Result<bool, HostError> {
        self.send(|reply| BridgeRequest::ProposeDiff {
            doc_id,
            expected_revision,
            new_text,
            options,
            reply,
        })
        .await
    }

    async fn open_new_tab(
        &self,
        content: String,
        options: NewTabOptions,
    ) -> Result<String, HostError> {
        self.send(|reply| BridgeRequest::OpenNewTab {
            content,
            options,
            reply,
        })
        .await
    }

    async fn open_side_by_side_diff(
        &self,
        left: String,
        right: String,
        options: SideBySideDiffOptions,
    ) -> Result<(), HostError> {
        self.send(|reply| BridgeRequest::OpenSideBySideDiff {
            left,
            right,
            options,
            reply,
        })
        .await
    }

    async fn prompt(&self, options: PromptOptions) -> Result<Option<String>, HostError> {
        self.send(|reply| BridgeRequest::Prompt { options, reply })
            .await
    }

    async fn pick(&self, options: PickOptions) -> Result<Option<String>, HostError> {
        self.send(|reply| BridgeRequest::Pick { options, reply })
            .await
    }

    async fn toast(&self, message: String, level: ToastLevel) -> Result<(), HostError> {
        let _ = self.tx.send(BridgeRequest::Toast { message, level });
        Ok(())
    }

    async fn http_fetch(&self, request: HttpRequest) -> Result<HttpResponse, HostError> {
        // 白名单已由运行时在调用本方法前校验，这里负责受限网络请求本身。
        self.http
            .fetch(
                request,
                self.config.default_http_timeout,
                self.config.max_http_timeout,
                self.config.max_http_response_bytes,
            )
            .await
    }

    async fn settings_get(
        &self,
        plugin_id: &str,
        key: &str,
    ) -> Result<Option<serde_json::Value>, HostError> {
        let guard = self
            .settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(guard
            .get(plugin_id)
            .and_then(|plugin_settings| plugin_settings.get(key))
            .cloned())
    }
}

/// HTTP 客户端初始化失败时的兜底桥接器，仅用于保证应用可启动。
pub struct FailingHostBridge {
    message: String,
}

impl FailingHostBridge {
    /// 以可读错误信息构造兜底桥接器。
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

#[async_trait]
impl HostBridge for FailingHostBridge {
    async fn get_document_text(&self, _doc_id: DocumentId) -> Result<String, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn get_selection(&self, _doc_id: DocumentId) -> Result<Selection, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn replace_selection(
        &self,
        _doc_id: DocumentId,
        _expected_revision: u64,
        _text: String,
    ) -> Result<u64, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn replace_all(
        &self,
        _doc_id: DocumentId,
        _expected_revision: u64,
        _text: String,
    ) -> Result<u64, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn propose_diff(
        &self,
        _doc_id: DocumentId,
        _expected_revision: u64,
        _new_text: String,
        _options: DiffOptions,
    ) -> Result<bool, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn open_new_tab(
        &self,
        _content: String,
        _options: NewTabOptions,
    ) -> Result<String, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn open_side_by_side_diff(
        &self,
        _left: String,
        _right: String,
        _options: SideBySideDiffOptions,
    ) -> Result<(), HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn prompt(&self, _options: PromptOptions) -> Result<Option<String>, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn pick(&self, _options: PickOptions) -> Result<Option<String>, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn toast(&self, _message: String, _level: ToastLevel) -> Result<(), HostError> {
        Ok(())
    }
    async fn http_fetch(&self, _request: HttpRequest) -> Result<HttpResponse, HostError> {
        Err(HostError::Unsupported(self.message.clone()))
    }
    async fn settings_get(
        &self,
        _plugin_id: &str,
        _key: &str,
    ) -> Result<Option<serde_json::Value>, HostError> {
        Ok(None)
    }
}

/// 方便测试或日志输出时展示插件调用上下文。
pub fn describe_call(call: &PluginCallContext) -> String {
    format!(
        "{}/{} doc={} rev={}",
        call.plugin_id, call.command_id, call.document_id, call.revision
    )
}

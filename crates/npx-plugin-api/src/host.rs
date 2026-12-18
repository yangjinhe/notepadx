//! 宿主-插件双向协议类型与 `HostBridge` 抽象。
//!
//! GPUI 主线程实现该 trait，把文档读写、弹窗、Diff 审阅和设置访问桥接到插件运行时。

use std::collections::HashMap;

use async_trait::async_trait;
use npx_core::DocumentId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 当前选区（字符偏移由宿主编辑器定义，插件只做透传）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Selection {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// 声明式输入弹窗参数。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PromptOptions {
    pub title: String,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub multiline: bool,
}

/// 声明式选择弹窗单项。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PickItem {
    pub label: String,
    pub value: String,
    #[serde(default)]
    pub detail: Option<String>,
}

/// 声明式选择弹窗参数。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PickOptions {
    pub title: String,
    pub items: Vec<PickItem>,
}

/// Inline Diff 的作用范围。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum DiffScope {
    #[default]
    Selection,
    Document,
}

/// Inline Diff 建议选项。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiffOptions {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub scope: DiffScope,
}

/// 新建标签页选项。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct NewTabOptions {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub syntax: Option<String>,
}

/// 并排 Diff 选项。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SideBySideDiffOptions {
    #[serde(default)]
    pub left_title: Option<String>,
    #[serde(default)]
    pub right_title: Option<String>,
}

/// 通知级别。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ToastLevel {
    #[default]
    Info,
    Success,
    Warn,
    Error,
}

/// 受权限约束的 HTTP 请求描述。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct HttpRequest {
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// HTTP 响应（简化文本协议，满足 AI 插件需求）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub text: String,
}

/// 插件一次命令调用的上下文，用于乐观锁校验与归属识别。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginCallContext {
    pub plugin_id: String,
    pub command_id: String,
    pub document_id: DocumentId,
    /// 调用开始时的文档 revision；宿主写回时必须与其匹配或提示冲突。
    pub revision: u64,
}

/// 宿主桥接错误。
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HostError {
    #[error("文档不存在: {0}")]
    DocumentNotFound(String),

    #[error("文档已被修改（期望 revision={expected}，实际 revision={actual}）")]
    RevisionConflict { expected: u64, actual: u64 },

    #[error("权限被拒绝: {0}")]
    PermissionDenied(String),

    #[error("HTTP 请求失败: {0}")]
    Http(String),

    #[error("宿主不支持该能力: {0}")]
    Unsupported(String),

    #[error("参数无效: {0}")]
    InvalidArgument(String),

    #[error("宿主内部错误: {0}")]
    Internal(String),
}

/// 宿主提供给插件的全部受控能力；每条方法都对应 SDK 中的一个原语。
#[async_trait]
pub trait HostBridge: Send + Sync {
    async fn get_document_text(&self, doc_id: DocumentId) -> Result<String, HostError>;
    async fn get_selection(&self, doc_id: DocumentId) -> Result<Selection, HostError>;

    /// 替换当前选区；版本不匹配时返回 `RevisionConflict`。
    async fn replace_selection(
        &self,
        doc_id: DocumentId,
        expected_revision: u64,
        text: String,
    ) -> Result<u64, HostError>;

    /// 替换整篇文档；版本不匹配时返回 `RevisionConflict`。
    async fn replace_all(
        &self,
        doc_id: DocumentId,
        expected_revision: u64,
        text: String,
    ) -> Result<u64, HostError>;

    /// 展示 Inline Diff 并等待用户 Accept/Reject；返回是否接受。
    async fn propose_diff(
        &self,
        doc_id: DocumentId,
        expected_revision: u64,
        new_text: String,
        options: DiffOptions,
    ) -> Result<bool, HostError>;

    /// 新建标签页并返回新文档 ID（字符串形式）。
    async fn open_new_tab(
        &self,
        content: String,
        options: NewTabOptions,
    ) -> Result<String, HostError>;

    /// 打开左右并排 Diff 视图。
    async fn open_side_by_side_diff(
        &self,
        left: String,
        right: String,
        options: SideBySideDiffOptions,
    ) -> Result<(), HostError>;

    async fn prompt(&self, options: PromptOptions) -> Result<Option<String>, HostError>;
    async fn pick(&self, options: PickOptions) -> Result<Option<String>, HostError>;
    async fn toast(&self, message: String, level: ToastLevel) -> Result<(), HostError>;

    /// 执行受控 HTTP 请求；运行时已完成域名白名单校验。
    async fn http_fetch(&self, request: HttpRequest) -> Result<HttpResponse, HostError>;

    /// 读取插件设置；返回 `None` 时运行时回退到 manifest 默认值。
    async fn settings_get(
        &self,
        plugin_id: &str,
        key: &str,
    ) -> Result<Option<serde_json::Value>, HostError>;
}

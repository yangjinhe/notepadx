//! 插件声明式弹窗（prompt / pick / inline diff）的状态类型。

use npx_core::DocumentId;
use npx_plugin_api::{DiffOptions, PickOptions, PromptOptions, Selection};
use tokio::sync::oneshot;

use npx_core::DiffResult;

/// 等待用户回答的 prompt 弹窗。
pub struct PendingPrompt {
    pub options: PromptOptions,
    pub reply: oneshot::Sender<Result<Option<String>, npx_plugin_api::HostError>>,
}

/// 等待用户选择项的 pick 弹窗。
pub struct PendingPick {
    pub options: PickOptions,
    pub reply: oneshot::Sender<Result<Option<String>, npx_plugin_api::HostError>>,
}

/// 等待用户 Accept/Reject 的 Inline Diff 建议。
pub struct PendingDiffProposal {
    pub doc_id: DocumentId,
    pub expected_revision: u64,
    pub new_text: String,
    pub options: DiffOptions,
    /// 提案生成时的选区范围（scope=selection 时用于构造替换后的全文）。
    pub selection: Option<Selection>,
    pub preview: DiffResult,
    pub reply: oneshot::Sender<Result<bool, npx_plugin_api::HostError>>,
}

/// 顶部状态提示消息级别由 ToastLevel 决定，统一用文本+级别存储。
#[derive(Debug, Clone)]
pub struct StatusMessage {
    pub text: String,
    pub level: npx_plugin_api::ToastLevel,
}

impl StatusMessage {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            level: npx_plugin_api::ToastLevel::Info,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            level: npx_plugin_api::ToastLevel::Error,
        }
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            level: npx_plugin_api::ToastLevel::Success,
        }
    }

    pub fn warn(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            level: npx_plugin_api::ToastLevel::Warn,
        }
    }
}

//! Core 层统一错误类型，便于 UI 与插件桥接层给出可读提示。

use thiserror::Error;

/// 核心领域操作中可能出现的错误。
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON 解析失败: {0}")]
    Json(#[from] serde_json::Error),

    #[error("YAML 解析/序列化失败: {0}")]
    Yaml(String),

    #[error("TOML 解析/序列化失败: {0}")]
    Toml(String),

    #[error("XML 解析/格式化失败: {0}")]
    Xml(String),

    #[error("CSV 解析/格式化失败: {0}")]
    Csv(String),

    #[error("正则表达式错误: {0}")]
    Regex(#[from] regex::Error),

    #[error("未知编码: {0}")]
    UnknownEncoding(String),

    #[error("无效参数: {0}")]
    InvalidInput(String),

    #[error("文档尚未绑定磁盘路径，无法执行该操作")]
    UnnamedDocument,

    #[error("文档版本冲突: 期望 revision={expected}, 实际 revision={actual}")]
    RevisionConflict { expected: u64, actual: u64 },

    #[error("会话格式损坏: {0}")]
    CorruptSession(String),
}

/// Core 层统一 `Result` 别名。
pub type Result<T> = std::result::Result<T, CoreError>;

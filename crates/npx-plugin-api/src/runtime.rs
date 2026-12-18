//! 插件运行时抽象、错误类型与沙箱配置。

use std::time::Duration;

use async_trait::async_trait;
use thiserror::Error;

use crate::host::{HostError, PluginCallContext};
use crate::manifest::PluginManifest;

/// 插件运行时统一错误。
#[derive(Debug, Error)]
pub enum PluginError {
    #[error("插件清单错误: {0}")]
    Manifest(String),

    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("插件脚本错误: {0}")]
    Script(String),

    #[error("插件执行超时")]
    Timeout,

    #[error("插件执行内存超限")]
    MemoryLimit,

    #[error("插件权限被拒绝: {0}")]
    PermissionDenied(String),

    #[error("插件未找到: {0}")]
    PluginNotFound(String),

    #[error("插件命令未找到: {0}")]
    CommandNotFound(String),

    #[error("宿主错误: {0}")]
    Host(#[from] HostError),

    #[error("插件运行时错误: {0}")]
    Runtime(String),
}

/// 插件沙箱与请求限制默认配置。
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    /// 单插件 QuickJS 内存上限，默认 32 MB。
    pub memory_limit_bytes: usize,
    /// QuickJS 栈上限，默认 512 KB。
    pub max_stack_bytes: usize,
    /// 单次命令同步执行的最大时间，超时由 interrupt handler 中断。
    pub command_timeout: Duration,
    /// 单次 HTTP 请求默认超时。
    pub default_http_timeout: Duration,
    /// 允许单次 HTTP 请求的最大超时，防止插件滥用挂起任务。
    pub max_http_timeout: Duration,
    /// HTTP 响应体最大字节数。
    pub max_http_response_bytes: usize,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            memory_limit_bytes: 32 * 1024 * 1024,
            max_stack_bytes: 512 * 1024,
            command_timeout: Duration::from_secs(5),
            default_http_timeout: Duration::from_secs(30),
            max_http_timeout: Duration::from_secs(60),
            max_http_response_bytes: 8 * 1024 * 1024,
        }
    }
}

/// 可替换的插件运行时抽象（当前实现为 QuickJS，未来可替换为其他引擎）。
#[async_trait]
pub trait PluginRuntime: Send + Sync {
    /// 加载或覆盖一个插件实例（相同 ID 会被替换）。
    async fn load_plugin(
        &self,
        manifest: PluginManifest,
        source: String,
    ) -> Result<(), PluginError>;

    /// 从磁盘重新读取某个插件的 manifest 与入口脚本，实现热重载。
    async fn reload_plugin(&self, plugin_id: &str) -> Result<(), PluginError>;

    /// 卸载插件并释放其 QuickJS 运行时。
    async fn unload_plugin(&self, plugin_id: &str) -> Result<(), PluginError>;

    /// 返回当前已加载插件的清单快照。
    fn plugins(&self) -> Vec<PluginManifest>;

    /// 派发插件命令；调用期间宿主通过 `HostBridge` 完成 UI/文档交互。
    async fn dispatch_command(
        &self,
        plugin_id: &str,
        command_id: &str,
        call: PluginCallContext,
    ) -> Result<(), PluginError>;
}

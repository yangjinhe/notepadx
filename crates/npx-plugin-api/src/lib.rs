//! 插件清单、声明式权限模型与宿主桥接协议。
//!
//! 该 crate 不依赖任何 UI 或 JS 引擎，可被测试代码、UI 与插件运行时共同引用。

pub mod host;
pub mod manifest;
pub mod runtime;

pub use host::{
    DiffOptions, DiffScope, HostBridge, HostError, HttpRequest, HttpResponse, NewTabOptions,
    PickItem, PickOptions, PluginCallContext, PromptOptions, Selection, SideBySideDiffOptions,
    ToastLevel,
};
pub use manifest::{
    CommandContribution, Contributions, HttpPattern, Permissions, PluginManifest,
    SettingContribution, MANIFEST_FILE,
};
pub use runtime::{PluginError, PluginRuntime, RuntimeConfig};

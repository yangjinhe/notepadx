//! 应用级偏好设置：持久化宿主编辑体验开关。

use serde::{Deserialize, Serialize};

/// 应用级偏好（保存于 `<data_dir>/app_settings.json`）。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct AppSettings {
    /// 编辑器是否启用软换行。
    #[serde(default)]
    pub word_wrap: bool,
}

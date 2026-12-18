//! 命令面板状态与过滤辅助。

use gpui_kit::component::input::InputState;
use gpui_kit::Entity;
use npx_core::CommandRegistry;

/// 命令面板 UI 状态。
pub struct CommandPaletteState {
    pub input: Entity<InputState>,
    pub visible: bool,
    pub selected: usize,
}

impl CommandPaletteState {
    /// 创建命令面板状态。
    pub fn new(input: Entity<InputState>) -> Self {
        Self {
            input,
            visible: false,
            selected: 0,
        }
    }

    /// 返回当前查询过滤后的命令 ID 列表。
    pub fn filtered_ids(&self, registry: &CommandRegistry, query: &str) -> Vec<String> {
        registry
            .filter(query)
            .into_iter()
            .map(|c| c.id.clone())
            .collect()
    }
}

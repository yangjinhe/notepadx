//! GPUI + gpui-component 界面层：主工作区、编辑器、查找、Diff、Markdown 与插件桥接。

extern crate gpui_kit as gpui;

pub mod app_settings;
pub mod bridge;
pub mod builtins;
pub mod command_palette;
pub mod diff_view;
pub mod editor_view;
pub mod find_bar;
pub mod folder;
pub mod markdown_view;
pub mod menus;
pub mod plugin_modal;
pub mod search_panel;
pub mod updater;
pub mod workspace;

pub use workspace::{BootConfig, Workspace};

/// 初始化 gpui-component 全局状态；需在应用启动时调用一次。
pub fn init(cx: &mut gpui_kit::App) {
    gpui_kit::init(cx);
}

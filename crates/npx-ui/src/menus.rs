//! 应用菜单定义：同一份菜单规格同时生成 GPUI 原生菜单（macOS 顶部菜单栏）
//! 与窗口内 DropdownMenu（Windows/Linux 菜单栏）。

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{Context, Menu, MenuItem, SharedString, Window};
use npx_core::CommandDescriptor;

use crate::workspace::{
    CloseTabAction, CompareTabsAction, FindNextAction, NewTabAction, OpenFileAction, QuitAction,
    ReloadPluginsAction, ReplaceAllAction, RunCommand, SaveFileAction, SaveFileAsAction,
    ShowAboutAction, ToggleFindAction, ToggleMarkdownPreviewAction, TogglePaletteAction,
    ToggleSidebarAction,
};

/// 菜单项触发的动作（用于生成 GPUI Action）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    NewTab,
    OpenFile,
    SaveFile,
    SaveFileAs,
    CloseTab,
    Find,
    Palette,
    ToggleSidebar,
    ToggleMarkdownPreview,
    CompareTabs,
    ReloadPlugins,
    FindNext,
    ReplaceAll,
    Quit,
    ShowAbout,
    /// 执行命令注册表中的命令 ID（编码、工具、插件命令等）。
    RunCommand(String),
}

impl MenuAction {
    /// 转换为 GPUI 的 boxed Action，供 PopupMenu / 原生 MenuItem 分发。
    pub fn boxed(&self) -> Box<dyn gpui_kit::Action> {
        match self {
            MenuAction::NewTab => Box::new(NewTabAction),
            MenuAction::OpenFile => Box::new(OpenFileAction),
            MenuAction::SaveFile => Box::new(SaveFileAction),
            MenuAction::SaveFileAs => Box::new(SaveFileAsAction),
            MenuAction::CloseTab => Box::new(CloseTabAction),
            MenuAction::Find => Box::new(ToggleFindAction),
            MenuAction::Palette => Box::new(TogglePaletteAction),
            MenuAction::ToggleSidebar => Box::new(ToggleSidebarAction),
            MenuAction::ToggleMarkdownPreview => Box::new(ToggleMarkdownPreviewAction),
            MenuAction::CompareTabs => Box::new(CompareTabsAction),
            MenuAction::ReloadPlugins => Box::new(ReloadPluginsAction),
            MenuAction::FindNext => Box::new(FindNextAction),
            MenuAction::ReplaceAll => Box::new(ReplaceAllAction),
            MenuAction::Quit => Box::new(QuitAction),
            MenuAction::ShowAbout => Box::new(ShowAboutAction),
            MenuAction::RunCommand(id) => Box::new(RunCommand { id: id.clone() }),
        }
    }

    /// 用于 gpui 原生菜单构造（需要具体 Action 类型）。
    fn to_native_item(&self, label: impl Into<SharedString>) -> MenuItem {
        MenuItem::Action {
            name: label.into(),
            action: self.boxed(),
            os_action: None,
            checked: false,
            disabled: false,
        }
    }
}

/// 菜单项定义。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    Item { label: String, action: MenuAction },
    Separator,
}

fn item(label: impl Into<String>, action: MenuAction) -> MenuEntry {
    MenuEntry::Item {
        label: label.into(),
        action,
    }
}

/// 一个顶层菜单。
#[derive(Debug, Clone)]
pub struct MenuSpec {
    pub label: &'static str,
    pub entries: Vec<MenuEntry>,
}

/// 根据当前插件命令动态生成菜单规格。
pub fn menu_specs(plugin_commands: &[CommandDescriptor]) -> Vec<MenuSpec> {
    let mut plugin_entries = vec![
        item("重载插件", MenuAction::ReloadPlugins),
        MenuEntry::Separator,
    ];
    for cmd in plugin_commands {
        plugin_entries.push(item(
            cmd.title.clone(),
            MenuAction::RunCommand(cmd.id.clone()),
        ));
    }
    if plugin_commands.is_empty() {
        plugin_entries.push(item("（暂无已加载插件命令）", MenuAction::ReloadPlugins));
    }

    vec![
        MenuSpec {
            label: "文件",
            entries: vec![
                item("新建", MenuAction::NewTab),
                item("打开...", MenuAction::OpenFile),
                MenuEntry::Separator,
                item("保存", MenuAction::SaveFile),
                item("另存为...", MenuAction::SaveFileAs),
                MenuEntry::Separator,
                item("关闭标签页", MenuAction::CloseTab),
                item("退出", MenuAction::Quit),
            ],
        },
        MenuSpec {
            label: "编辑",
            entries: vec![
                item("查找/替换...", MenuAction::Find),
                item("命令面板...", MenuAction::Palette),
                MenuEntry::Separator,
                item("换行符: LF", MenuAction::RunCommand("edit.eol_lf".into())),
                item(
                    "换行符: CRLF",
                    MenuAction::RunCommand("edit.eol_crlf".into()),
                ),
                item("换行符: CR", MenuAction::RunCommand("edit.eol_cr".into())),
            ],
        },
        MenuSpec {
            label: "搜索",
            entries: vec![
                item("查找/替换...", MenuAction::Find),
                item("查找下一个", MenuAction::FindNext),
                MenuEntry::Separator,
                item("全部替换", MenuAction::ReplaceAll),
            ],
        },
        MenuSpec {
            label: "视图",
            entries: vec![
                item("显示/隐藏侧边栏", MenuAction::ToggleSidebar),
                item("Markdown 分屏预览", MenuAction::ToggleMarkdownPreview),
                MenuEntry::Separator,
                item("命令面板...", MenuAction::Palette),
            ],
        },
        MenuSpec {
            label: "编码",
            entries: vec![
                item(
                    "转换为 UTF-8",
                    MenuAction::RunCommand("edit.convert_utf8".into()),
                ),
                item(
                    "转换为 GBK",
                    MenuAction::RunCommand("edit.convert_gbk".into()),
                ),
                item(
                    "转换为 UTF-16 LE",
                    MenuAction::RunCommand("edit.convert_utf16le".into()),
                ),
                MenuEntry::Separator,
                item(
                    "以 UTF-8 重新打开",
                    MenuAction::RunCommand("edit.reopen_utf8".into()),
                ),
                item(
                    "以 GBK 重新打开",
                    MenuAction::RunCommand("edit.reopen_gbk".into()),
                ),
                item(
                    "以 UTF-16 LE 重新打开",
                    MenuAction::RunCommand("edit.reopen_utf16le".into()),
                ),
            ],
        },
        MenuSpec {
            label: "语言",
            entries: vec![
                item("自动检测", MenuAction::RunCommand("syntax.auto".into())),
                MenuEntry::Separator,
                item(
                    "Plain Text",
                    MenuAction::RunCommand("syntax.plaintext".into()),
                ),
                item("JSON", MenuAction::RunCommand("syntax.json".into())),
                item("YAML", MenuAction::RunCommand("syntax.yaml".into())),
                item("TOML", MenuAction::RunCommand("syntax.toml".into())),
                item("XML", MenuAction::RunCommand("syntax.xml".into())),
                item("CSV", MenuAction::RunCommand("syntax.csv".into())),
                MenuEntry::Separator,
                item("Markdown", MenuAction::RunCommand("syntax.markdown".into())),
                item("Rust", MenuAction::RunCommand("syntax.rust".into())),
                item(
                    "JavaScript",
                    MenuAction::RunCommand("syntax.javascript".into()),
                ),
                item(
                    "TypeScript",
                    MenuAction::RunCommand("syntax.typescript".into()),
                ),
                item("Python", MenuAction::RunCommand("syntax.python".into())),
                item("Shell", MenuAction::RunCommand("syntax.shell".into())),
                MenuEntry::Separator,
                item("HTML", MenuAction::RunCommand("syntax.html".into())),
                item("CSS", MenuAction::RunCommand("syntax.css".into())),
                item("SQL", MenuAction::RunCommand("syntax.sql".into())),
                item("INI", MenuAction::RunCommand("syntax.ini".into())),
            ],
        },
        MenuSpec {
            label: "工具",
            entries: vec![
                item(
                    "格式化 JSON",
                    MenuAction::RunCommand("tools.json_format".into()),
                ),
                item("排序行", MenuAction::RunCommand("tools.sort_lines".into())),
                item(
                    "行去重",
                    MenuAction::RunCommand("tools.dedupe_lines".into()),
                ),
                MenuEntry::Separator,
                item("对比两个标签页", MenuAction::CompareTabs),
                item("Markdown 分屏预览", MenuAction::ToggleMarkdownPreview),
            ],
        },
        MenuSpec {
            label: "插件",
            entries: plugin_entries,
        },
        MenuSpec {
            label: "帮助",
            entries: vec![item("关于 NotepadX", MenuAction::ShowAbout)],
        },
    ]
}

/// 构造 macOS 原生应用菜单（其余平台调用 set_menus 也会被安全接受）。
pub fn native_menus(plugin_commands: &[CommandDescriptor]) -> Vec<Menu> {
    let specs = menu_specs(plugin_commands);
    #[allow(unused_mut)]
    let mut menus: Vec<Menu> = specs
        .into_iter()
        .map(|spec| {
            let items: Vec<MenuItem> = spec
                .entries
                .into_iter()
                .map(|entry| match entry {
                    MenuEntry::Item { label, action } => action.to_native_item(label),
                    MenuEntry::Separator => MenuItem::separator(),
                })
                .collect();
            Menu::new(spec.label).items(items)
        })
        .collect();

    #[cfg(target_os = "macos")]
    {
        let app_menu = Menu::new("NotepadX").items([
            MenuAction::ShowAbout.to_native_item("关于 NotepadX"),
            MenuItem::separator(),
            MenuAction::Quit.to_native_item("退出 NotepadX"),
        ]);
        menus.insert(0, app_menu);
    }
    menus
}

/// 把菜单规格应用到 gpui-component 的 PopupMenu（窗口内下拉菜单）。
pub fn apply_popup_menu(
    mut menu: PopupMenu,
    entries: &[MenuEntry],
    _window: &mut Window,
    _cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    menu = menu.min_w(gpui_kit::px(220.));
    for entry in entries {
        menu = match entry {
            MenuEntry::Item { label, action } => {
                menu.item(PopupMenuItem::new(label.clone()).action(action.boxed()))
            }
            MenuEntry::Separator => menu.separator(),
        };
    }
    menu
}

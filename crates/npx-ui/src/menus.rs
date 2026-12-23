//! 应用菜单定义：同一份菜单规格同时生成 GPUI 原生菜单（macOS 顶部菜单栏）
//! 与窗口内 DropdownMenu（Windows/Linux 菜单栏）。

use std::path::{Path, PathBuf};

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{Context, Menu, MenuItem, SharedString, Window};
use npx_plugin_api::PluginManifest;

use crate::workspace::{
    CloseTabAction, CompareTabsAction, FindNextAction, NewTabAction, NoopAction, OpenFileAction,
    OpenRecentFile, QuitAction, ReloadPluginsAction, ReplaceAllAction, RunCommand, SaveFileAction,
    SaveFileAsAction, ShowAboutAction, ToggleFindAction, TogglePaletteAction, ToggleSidebarAction,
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
    CompareTabs,
    ReloadPlugins,
    FindNext,
    ReplaceAll,
    Quit,
    ShowAbout,
    /// 打开最近文件列表中的某个路径。
    OpenRecent(PathBuf),
    /// 空菜单占位项：点击不执行任何操作。
    Noop,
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
            MenuAction::CompareTabs => Box::new(CompareTabsAction),
            MenuAction::ReloadPlugins => Box::new(ReloadPluginsAction),
            MenuAction::FindNext => Box::new(FindNextAction),
            MenuAction::ReplaceAll => Box::new(ReplaceAllAction),
            MenuAction::Quit => Box::new(QuitAction),
            MenuAction::ShowAbout => Box::new(ShowAboutAction),
            MenuAction::OpenRecent(path) => Box::new(OpenRecentFile {
                path: path.to_string_lossy().into_owned(),
            }),
            MenuAction::Noop => Box::new(NoopAction),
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
    Item {
        label: String,
        action: MenuAction,
    },
    Separator,
    Submenu {
        label: String,
        entries: Vec<MenuEntry>,
    },
}

fn item(label: impl Into<String>, action: MenuAction) -> MenuEntry {
    MenuEntry::Item {
        label: label.into(),
        action,
    }
}

fn submenu(label: impl Into<String>, entries: Vec<MenuEntry>) -> MenuEntry {
    MenuEntry::Submenu {
        label: label.into(),
        entries,
    }
}

/// 一个顶层菜单。
#[derive(Debug, Clone)]
pub struct MenuSpec {
    pub label: &'static str,
    pub entries: Vec<MenuEntry>,
}

/// 按显示名字母序分组语言选项：首字符（不区分大小写）相同的归为一组。
///
/// 返回的组和组内条目均已按字母序稳定排序；仅当组内语言不少于 2 项时
/// 才应渲染为二级菜单，单项语言直接作为一级菜单项展示，避免无意义的单层子菜单。
pub fn language_menu_groups() -> Vec<(char, Vec<(&'static str, &'static str)>)> {
    let mut options: Vec<(&'static str, &'static str)> = npx_core::LANGUAGE_OPTIONS.to_vec();
    options.sort_by(|a, b| {
        a.1.to_ascii_lowercase()
            .cmp(&b.1.to_ascii_lowercase())
            .then_with(|| a.1.cmp(b.1))
    });
    let mut groups: Vec<(char, Vec<(&'static str, &'static str)>)> = Vec::new();
    for option in options {
        let initial = option
            .1
            .chars()
            .next()
            .map(|c| c.to_ascii_uppercase())
            .unwrap_or('#');
        match groups.last_mut() {
            Some((letter, items)) if *letter == initial => items.push(option),
            _ => groups.push((initial, vec![option])),
        }
    }
    groups
}

/// 最近文件在菜单中的显示文本：保留路径尾部（含文件名），过长时从左侧截断。
fn recent_file_label(path: &Path) -> String {
    let raw = path.display().to_string();
    // Windows canonicalize 会带上 `\\?\` 前缀，菜单展示时去掉更易读。
    #[cfg(windows)]
    let text = raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string();
    #[cfg(not(windows))]
    let text = raw;
    const MAX_CHARS: usize = 72;
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= MAX_CHARS {
        text
    } else {
        let tail: String = chars[chars.len() - (MAX_CHARS - 1)..].iter().collect();
        format!("…{tail}")
    }
}

/// 构造“最近打开”子菜单条目。
fn recent_file_entries(recent_files: &[PathBuf]) -> Vec<MenuEntry> {
    if recent_files.is_empty() {
        return vec![item("（暂无最近文件）", MenuAction::Noop)];
    }
    let mut entries: Vec<MenuEntry> = recent_files
        .iter()
        .map(|path| {
            item(
                recent_file_label(path),
                MenuAction::OpenRecent(path.clone()),
            )
        })
        .collect();
    entries.push(MenuEntry::Separator);
    entries.push(item(
        "清除最近打开记录",
        MenuAction::RunCommand("file.clear_recent".into()),
    ));
    entries
}

/// 根据当前已加载插件与最近文件动态生成菜单规格：每个插件一个子菜单，命令与“设置...”归入各自分组。
pub fn menu_specs(plugins: &[PluginManifest], recent_files: &[PathBuf]) -> Vec<MenuSpec> {
    let mut plugin_entries = vec![
        item("重载插件", MenuAction::ReloadPlugins),
        MenuEntry::Separator,
    ];
    for manifest in plugins {
        let mut entries: Vec<MenuEntry> = manifest
            .contributes
            .commands
            .iter()
            .map(|cmd| item(cmd.title.clone(), MenuAction::RunCommand(cmd.id.clone())))
            .collect();
        if !entries.is_empty() {
            entries.push(MenuEntry::Separator);
        }
        entries.push(item(
            "设置...",
            MenuAction::RunCommand(format!("plugin.settings.{}", manifest.id)),
        ));
        if entries.is_empty() {
            entries.push(item("（无命令）", MenuAction::ReloadPlugins));
        }
        plugin_entries.push(submenu(manifest.name.clone(), entries));
    }
    if plugins.is_empty() {
        plugin_entries.push(item("（暂无已加载插件）", MenuAction::ReloadPlugins));
    }

    vec![
        MenuSpec {
            label: "文件",
            entries: vec![
                item("新建", MenuAction::NewTab),
                item("打开...", MenuAction::OpenFile),
                item(
                    "打开文件夹...",
                    MenuAction::RunCommand("file.open_folder".into()),
                ),
                submenu("最近打开", recent_file_entries(recent_files)),
                MenuEntry::Separator,
                item("保存", MenuAction::SaveFile),
                item("另存为...", MenuAction::SaveFileAs),
                MenuEntry::Separator,
                item("关闭标签页", MenuAction::CloseTab),
                MenuEntry::Separator,
                item("设置...", MenuAction::RunCommand("app.settings".into())),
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
                MenuEntry::Separator,
                submenu(
                    "书签",
                    vec![
                        item(
                            "切换书签",
                            MenuAction::RunCommand("edit.toggle_bookmark".into()),
                        ),
                        item(
                            "下一个书签",
                            MenuAction::RunCommand("edit.next_bookmark".into()),
                        ),
                        item(
                            "上一个书签",
                            MenuAction::RunCommand("edit.prev_bookmark".into()),
                        ),
                        item(
                            "清除全部书签",
                            MenuAction::RunCommand("edit.clear_bookmarks".into()),
                        ),
                    ],
                ),
            ],
        },
        MenuSpec {
            label: "搜索",
            entries: vec![
                item(
                    "在文件中搜索...",
                    MenuAction::RunCommand("search.in_files".into()),
                ),
                MenuEntry::Separator,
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
                MenuEntry::Separator,
                item(
                    "Markdown: 源码模式",
                    MenuAction::RunCommand("view.markdown_source".into()),
                ),
                item(
                    "Markdown: 预览模式",
                    MenuAction::RunCommand("view.markdown_preview".into()),
                ),
                item(
                    "Markdown: 分栏模式",
                    MenuAction::RunCommand("view.markdown_split".into()),
                ),
                MenuEntry::Separator,
                submenu(
                    "代码折叠",
                    vec![
                        item("全部折叠", MenuAction::RunCommand("view.fold_all".into())),
                        item("全部展开", MenuAction::RunCommand("view.unfold_all".into())),
                        item(
                            "折叠第 1 层",
                            MenuAction::RunCommand("view.fold_level_1".into()),
                        ),
                        item(
                            "折叠第 2 层",
                            MenuAction::RunCommand("view.fold_level_2".into()),
                        ),
                    ],
                ),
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
            entries: {
                let mut entries = vec![
                    item("自动检测", MenuAction::RunCommand("syntax.auto".into())),
                    MenuEntry::Separator,
                ];
                for (initial, languages) in language_menu_groups() {
                    if languages.len() == 1 {
                        // 单字母只有一种语言时直接显示一级项，避免多余嵌套。
                        let (id, label) = languages[0];
                        entries.push(item(label, MenuAction::RunCommand(id.into())));
                    } else {
                        let children = languages
                            .into_iter()
                            .map(|(id, label)| item(label, MenuAction::RunCommand(id.into())))
                            .collect();
                        entries.push(submenu(initial.to_string(), children));
                    }
                }
                entries
            },
        },
        MenuSpec {
            label: "工具",
            entries: vec![
                item(
                    "格式化 JSON",
                    MenuAction::RunCommand("tools.json_format".into()),
                ),
                item(
                    "压缩 JSON",
                    MenuAction::RunCommand("tools.json_minify".into()),
                ),
                item(
                    "JSON: 按键名排序并格式化",
                    MenuAction::RunCommand("tools.json_sort_keys".into()),
                ),
                item(
                    "校验 JSON",
                    MenuAction::RunCommand("tools.json_validate".into()),
                ),
                item(
                    "格式化 XML",
                    MenuAction::RunCommand("tools.xml_format".into()),
                ),
                item(
                    "格式化 HTML",
                    MenuAction::RunCommand("tools.html_format".into()),
                ),
                submenu(
                    "行处理",
                    vec![
                        item("排序行", MenuAction::RunCommand("tools.sort_lines".into())),
                        item(
                            "行去重",
                            MenuAction::RunCommand("tools.dedupe_lines".into()),
                        ),
                        item(
                            "移除空行",
                            MenuAction::RunCommand("tools.remove_empty_lines".into()),
                        ),
                        item(
                            "去除行尾空白",
                            MenuAction::RunCommand("tools.trim_trailing".into()),
                        ),
                    ],
                ),
                submenu(
                    "编码转换",
                    vec![
                        item(
                            "Base64 编码",
                            MenuAction::RunCommand("tools.base64_encode".into()),
                        ),
                        item(
                            "Base64 解码",
                            MenuAction::RunCommand("tools.base64_decode".into()),
                        ),
                        item(
                            "URL 编码",
                            MenuAction::RunCommand("tools.url_encode".into()),
                        ),
                        item(
                            "URL 解码",
                            MenuAction::RunCommand("tools.url_decode".into()),
                        ),
                        item(
                            "Hex 编码",
                            MenuAction::RunCommand("tools.hex_encode".into()),
                        ),
                        item(
                            "Hex 解码",
                            MenuAction::RunCommand("tools.hex_decode".into()),
                        ),
                        item(
                            "解码 JWT Payload 到新标签页",
                            MenuAction::RunCommand("tools.jwt_decode".into()),
                        ),
                        item(
                            "插入 UUID v4",
                            MenuAction::RunCommand("tools.uuid_generate".into()),
                        ),
                    ],
                ),
                MenuEntry::Separator,
                submenu(
                    "哈希",
                    vec![
                        item("MD5", MenuAction::RunCommand("tools.hash_md5".into())),
                        item("SHA-1", MenuAction::RunCommand("tools.hash_sha1".into())),
                        item(
                            "SHA-256",
                            MenuAction::RunCommand("tools.hash_sha256".into()),
                        ),
                    ],
                ),
                submenu(
                    "进制转换",
                    vec![
                        item(
                            "十进制 → 十六进制",
                            MenuAction::RunCommand("tools.radix_dec_hex".into()),
                        ),
                        item(
                            "十六进制 → 十进制",
                            MenuAction::RunCommand("tools.radix_hex_dec".into()),
                        ),
                        item(
                            "十进制 → 二进制",
                            MenuAction::RunCommand("tools.radix_dec_bin".into()),
                        ),
                        item(
                            "二进制 → 十进制",
                            MenuAction::RunCommand("tools.radix_bin_dec".into()),
                        ),
                        item(
                            "十进制 → 八进制",
                            MenuAction::RunCommand("tools.radix_dec_oct".into()),
                        ),
                        item(
                            "八进制 → 十进制",
                            MenuAction::RunCommand("tools.radix_oct_dec".into()),
                        ),
                    ],
                ),
                submenu(
                    "结构化转换",
                    vec![
                        item(
                            "JSON → YAML",
                            MenuAction::RunCommand("tools.json_to_yaml".into()),
                        ),
                        item(
                            "YAML → JSON",
                            MenuAction::RunCommand("tools.yaml_to_json".into()),
                        ),
                        item(
                            "JSON → TOML",
                            MenuAction::RunCommand("tools.json_to_toml".into()),
                        ),
                        item(
                            "TOML → JSON",
                            MenuAction::RunCommand("tools.toml_to_json".into()),
                        ),
                    ],
                ),
                MenuEntry::Separator,
                item("对比两个标签页", MenuAction::CompareTabs),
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

/// 递归把菜单项定义转换为 gpui 原生 MenuItem。
fn entry_to_native(entry: MenuEntry) -> MenuItem {
    match entry {
        MenuEntry::Item { label, action } => action.to_native_item(label),
        MenuEntry::Separator => MenuItem::separator(),
        MenuEntry::Submenu { label, entries } => {
            let items: Vec<MenuItem> = entries.into_iter().map(entry_to_native).collect();
            MenuItem::Submenu(Menu::new(label).items(items))
        }
    }
}

/// 构造 macOS 原生应用菜单（其余平台调用 set_menus 也会被安全接受）。
pub fn native_menus(plugins: &[PluginManifest], recent_files: &[PathBuf]) -> Vec<Menu> {
    let specs = menu_specs(plugins, recent_files);
    #[allow(unused_mut)]
    let mut menus: Vec<Menu> = specs
        .into_iter()
        .map(|spec| {
            let items: Vec<MenuItem> = spec.entries.into_iter().map(entry_to_native).collect();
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
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    menu = menu.min_w(gpui_kit::px(220.));
    for entry in entries {
        menu = match entry {
            MenuEntry::Item { label, action } => {
                menu.item(PopupMenuItem::new(label.clone()).action(action.boxed()))
            }
            MenuEntry::Separator => menu.separator(),
            MenuEntry::Submenu { label, entries } => {
                let entries = entries.clone();
                let submenu = PopupMenu::build(window, cx, move |menu, window, cx| {
                    apply_popup_menu(menu, &entries, window, cx)
                });
                menu.item(PopupMenuItem::submenu(label.clone(), submenu))
            }
        };
    }
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_menu_groups_commands_and_settings() {
        let manifest = PluginManifest::from_json_str(
            r#"{
                "id": "demo",
                "name": "Demo Plugin",
                "version": "0.1.0",
                "entry": "index.js",
                "contributes": {
                    "commands": [
                        { "id": "demo.one", "title": "Demo: One" },
                        { "id": "demo.two", "title": "Demo: Two" }
                    ],
                    "settings": [
                        { "key": "endpoint", "label": "Endpoint", "type": "string", "default": "" }
                    ]
                }
            }"#,
        )
        .unwrap();
        let specs = menu_specs(&[manifest], &[]);
        let plugins = specs.iter().find(|spec| spec.label == "插件").unwrap();
        let MenuEntry::Submenu { label, entries } = plugins
            .entries
            .iter()
            .find(|entry| matches!(entry, MenuEntry::Submenu { .. }))
            .unwrap()
        else {
            unreachable!()
        };
        assert_eq!(label, "Demo Plugin");
        assert!(entries.iter().any(|entry| matches!(
            entry,
            MenuEntry::Item { label, action }
                if label == "Demo: One" && *action == MenuAction::RunCommand("demo.one".into())
        )));
        assert!(entries.iter().any(|entry| matches!(
            entry,
            MenuEntry::Item { label, action }
                if label == "设置..." && *action == MenuAction::RunCommand("plugin.settings.demo".into())
        )));
    }
    #[test]
    fn file_menu_shows_recent_files_and_empty_state() {
        let files = vec![PathBuf::from("/tmp/a.txt"), PathBuf::from("/tmp/b.rs")];
        let specs = menu_specs(&[], &files);
        let file = specs.iter().find(|spec| spec.label == "文件").unwrap();
        let MenuEntry::Submenu { label, entries } = file
            .entries
            .iter()
            .find(|entry| matches!(entry, MenuEntry::Submenu { label, .. } if label == "最近打开"))
            .unwrap()
        else {
            unreachable!()
        };
        assert_eq!(label, "最近打开");
        assert!(entries.iter().any(|entry| matches!(
            entry,
            MenuEntry::Item { label, action }
                if label.ends_with("a.txt")
                    && *action == MenuAction::OpenRecent(PathBuf::from("/tmp/a.txt"))
        )));
        assert!(entries.iter().any(|entry| matches!(
            entry,
            MenuEntry::Item { label, action }
                if label == "清除最近打开记录"
                    && *action == MenuAction::RunCommand("file.clear_recent".into())
        )));

        let empty_specs = menu_specs(&[], &[]);
        let empty_file = empty_specs
            .iter()
            .find(|spec| spec.label == "文件")
            .unwrap();
        let MenuEntry::Submenu { entries, .. } = empty_file
            .entries
            .iter()
            .find(|entry| matches!(entry, MenuEntry::Submenu { label, .. } if label == "最近打开"))
            .unwrap()
        else {
            unreachable!()
        };
        assert!(entries.iter().any(|entry| matches!(
            entry,
            MenuEntry::Item { label, action } if label.contains("暂无") && *action == MenuAction::Noop
        )));
    }
    #[test]
    fn language_menu_groups_alphabetically_by_initial() {
        let groups = language_menu_groups();
        assert!(groups.len() >= 15);
        let total: usize = groups.iter().map(|(_, items)| items.len()).sum();
        assert_eq!(total, npx_core::LANGUAGE_OPTIONS.len());
        // 首字母组严格递增且不重复。
        let initials: Vec<char> = groups.iter().map(|(initial, _)| *initial).collect();
        let mut sorted = initials.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(initials, sorted);

        let c_group = groups.iter().find(|(initial, _)| *initial == 'C').unwrap();
        let labels: Vec<&str> = c_group.1.iter().map(|(_, label)| *label).collect();
        assert_eq!(labels, vec!["C", "C#", "C++", "CMake", "CSS", "CSV"]);
        assert!(c_group.1.iter().all(|(id, _)| id.starts_with("syntax.")));

        let specs = menu_specs(&[], &[]);
        let language = specs.iter().find(|spec| spec.label == "语言").unwrap();
        let submenu_labels: Vec<&str> = language
            .entries
            .iter()
            .filter_map(|entry| match entry {
                MenuEntry::Submenu { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        let direct_labels: Vec<&str> = language
            .entries
            .iter()
            .filter_map(|entry| match entry {
                MenuEntry::Item {
                    label,
                    action: MenuAction::RunCommand(id),
                } if id.starts_with("syntax.") && id != "syntax.auto" => Some(label.as_str()),
                _ => None,
            })
            .collect();

        // 多语言首字母保留二级菜单，单语言首字母直接作为一级项按字母序混排。
        assert!(!submenu_labels.contains(&"A"));
        assert!(submenu_labels.contains(&"C"));
        assert!(!submenu_labels.contains(&"D"));
        assert_eq!(direct_labels.first(), Some(&"Astro"));
        assert!(direct_labels.contains(&"Diff"));
        assert_eq!(submenu_labels[0], "C");
        assert_eq!(direct_labels[1], "Diff");
        // 所有单语言首字母组都直接成为一级项。
        let single_count = groups.iter().filter(|(_, items)| items.len() == 1).count();
        assert_eq!(direct_labels.len(), single_count);
        // 各级语言条目总和与选项数量一致。
        let grouped_total: usize = language
            .entries
            .iter()
            .map(|entry| match entry {
                MenuEntry::Submenu { entries, .. } => entries.len(),
                MenuEntry::Item {
                    action: MenuAction::RunCommand(id),
                    ..
                } if id.starts_with("syntax.") && id != "syntax.auto" => 1,
                _ => 0,
            })
            .sum();
        assert_eq!(grouped_total, npx_core::LANGUAGE_OPTIONS.len());
    }

    #[test]
    fn tools_menu_exposes_xml_and_html_format() {
        let specs = menu_specs(&[], &[]);
        let tools = specs.iter().find(|spec| spec.label == "工具").unwrap();
        for id in ["tools.xml_format", "tools.html_format"] {
            assert!(tools.entries.iter().any(|entry| matches!(
                entry,
                MenuEntry::Item { action, .. }
                    if *action == MenuAction::RunCommand(id.into())
            )));
        }
    }

    #[test]
    fn view_menu_exposes_markdown_modes() {
        let specs = menu_specs(&[], &[]);
        let view = specs.iter().find(|spec| spec.label == "视图").unwrap();
        for id in [
            "view.markdown_source",
            "view.markdown_preview",
            "view.markdown_split",
        ] {
            assert!(view.entries.iter().any(|entry| matches!(
                entry,
                MenuEntry::Item { action, .. }
                    if *action == MenuAction::RunCommand(id.into())
            )));
        }
    }
    #[test]
    fn menus_expose_search_folder_settings_bookmarks_and_tools() {
        let specs = menu_specs(&[], &[]);
        let file = specs.iter().find(|spec| spec.label == "文件").unwrap();
        for id in ["file.open_folder", "app.settings"] {
            assert!(file.entries.iter().any(|entry| matches!(
                entry,
                MenuEntry::Item { action, .. }
                    if *action == MenuAction::RunCommand(id.into())
            )));
        }
        let search = specs.iter().find(|spec| spec.label == "搜索").unwrap();
        assert!(search.entries.iter().any(|entry| matches!(
            entry,
            MenuEntry::Item { action, .. }
                if *action == MenuAction::RunCommand("search.in_files".into())
        )));
        let edit = specs.iter().find(|spec| spec.label == "编辑").unwrap();
        assert!(edit.entries.iter().any(|entry| matches!(
            entry,
            MenuEntry::Submenu { label, .. } if label == "书签"
        )));
        let view = specs.iter().find(|spec| spec.label == "视图").unwrap();
        assert!(view.entries.iter().any(|entry| matches!(
            entry,
            MenuEntry::Submenu { label, .. } if label == "代码折叠"
        )));
        let tools = specs.iter().find(|spec| spec.label == "工具").unwrap();
        for label in ["行处理", "编码转换", "哈希", "进制转换", "结构化转换"] {
            assert!(tools.entries.iter().any(|entry| matches!(
                entry,
                MenuEntry::Submenu { label: sub, .. } if sub == label
            )));
        }
    }
}

//! 工作区辅助函数：右键菜单构造、命令展示文本、最近文件与插件设置持久化。

use super::*;

/// 为编辑器右键菜单构造一个触发命令注册表项的动作。
pub(super) fn context_menu_command(id: &str) -> Box<dyn gpui_kit::Action> {
    Box::new(RunCommand { id: id.to_string() })
}

/// 构造编辑器自定义右键菜单：保留撤销/剪切/复制/粘贴/全选，并补充查找、保存与文本工具。
pub(super) fn build_editor_context_menu(
    state: &Entity<EditorState>,
    menu: NativeMenu,
    cx: &mut App,
) -> NativeMenu {
    let (capabilities, is_empty) = {
        let state = state.read(cx);
        (state.context_menu_capabilities(), state.value().is_empty())
    };
    let editable = capabilities.is_editable();
    let copyable = capabilities.is_copyable();

    let mut language_menu = NativeMenu::new().menu("自动检测", context_menu_command("syntax.auto"));
    language_menu = language_menu.separator();
    for (initial, languages) in menus::language_menu_groups() {
        if languages.len() == 1 {
            // 与主菜单保持一致：同首字母仅一项时直接平铺，不创建二级菜单。
            let (id, label) = languages[0];
            language_menu = language_menu.menu(label, context_menu_command(id));
        } else {
            let mut group_menu = NativeMenu::new();
            for (id, label) in languages {
                group_menu = group_menu.menu(label, context_menu_command(id));
            }
            language_menu = language_menu.submenu(initial.to_string(), group_menu);
        }
    }

    menu.menu_with_disabled("撤销", !editable, Box::new(Undo))
        .menu_with_disabled("重做", !editable, Box::new(Redo))
        .separator()
        .menu_with_disabled("剪切", !(editable && copyable), Box::new(Cut))
        .menu_with_disabled("复制", !copyable, Box::new(Copy))
        .menu_with_disabled("粘贴", !editable, Box::new(Paste))
        .menu_with_disabled("全选", is_empty, Box::new(SelectAll))
        .separator()
        .menu("查找/替换...", context_menu_command("edit.find"))
        .menu("保存", context_menu_command("file.save"))
        .menu("另存为...", context_menu_command("file.save_as"))
        .separator()
        .submenu(
            "文本工具",
            NativeMenu::new()
                .menu("格式化 JSON", context_menu_command("tools.json_format"))
                .menu("压缩 JSON", context_menu_command("tools.json_minify"))
                .menu(
                    "JSON: 按键名排序并格式化",
                    context_menu_command("tools.json_sort_keys"),
                )
                .menu("校验 JSON", context_menu_command("tools.json_validate"))
                .menu("格式化 XML", context_menu_command("tools.xml_format"))
                .menu("格式化 HTML", context_menu_command("tools.html_format"))
                .separator()
                .submenu(
                    "行处理",
                    NativeMenu::new()
                        .menu("排序行", context_menu_command("tools.sort_lines"))
                        .menu("行去重", context_menu_command("tools.dedupe_lines"))
                        .menu("移除空行", context_menu_command("tools.remove_empty_lines"))
                        .menu("去除行尾空白", context_menu_command("tools.trim_trailing")),
                )
                .submenu(
                    "编码转换",
                    NativeMenu::new()
                        .menu("Base64 编码", context_menu_command("tools.base64_encode"))
                        .menu("Base64 解码", context_menu_command("tools.base64_decode"))
                        .menu("URL 编码", context_menu_command("tools.url_encode"))
                        .menu("URL 解码", context_menu_command("tools.url_decode"))
                        .menu("Hex 编码", context_menu_command("tools.hex_encode"))
                        .menu("Hex 解码", context_menu_command("tools.hex_decode"))
                        .menu(
                            "解码 JWT Payload 到新标签页",
                            context_menu_command("tools.jwt_decode"),
                        )
                        .menu("插入 UUID v4", context_menu_command("tools.uuid_generate")),
                )
                .submenu(
                    "哈希",
                    NativeMenu::new()
                        .menu("MD5", context_menu_command("tools.hash_md5"))
                        .menu("SHA-1", context_menu_command("tools.hash_sha1"))
                        .menu("SHA-256", context_menu_command("tools.hash_sha256")),
                )
                .submenu(
                    "进制转换",
                    NativeMenu::new()
                        .menu(
                            "十进制 → 十六进制",
                            context_menu_command("tools.radix_dec_hex"),
                        )
                        .menu(
                            "十六进制 → 十进制",
                            context_menu_command("tools.radix_hex_dec"),
                        )
                        .menu(
                            "十进制 → 二进制",
                            context_menu_command("tools.radix_dec_bin"),
                        )
                        .menu(
                            "二进制 → 十进制",
                            context_menu_command("tools.radix_bin_dec"),
                        )
                        .menu(
                            "十进制 → 八进制",
                            context_menu_command("tools.radix_dec_oct"),
                        )
                        .menu(
                            "八进制 → 十进制",
                            context_menu_command("tools.radix_oct_dec"),
                        ),
                )
                .submenu(
                    "结构化转换",
                    NativeMenu::new()
                        .menu("JSON → YAML", context_menu_command("tools.json_to_yaml"))
                        .menu("YAML → JSON", context_menu_command("tools.yaml_to_json"))
                        .menu("JSON → TOML", context_menu_command("tools.json_to_toml"))
                        .menu("TOML → JSON", context_menu_command("tools.toml_to_json")),
                ),
        )
        .submenu("文件类型", language_menu)
        .separator()
        .menu("关闭标签页", context_menu_command("tab.close"))
}

/// 把命令注册表中的分类名转换为界面语言。
pub(super) fn display_category(category: &str) -> &str {
    match category.to_ascii_lowercase().as_str() {
        "file" => "文件",
        "edit" => "编辑",
        "view" => "视图",
        "tools" => "工具",
        "plugins" => "插件",
        "search" => "搜索",
        "app" => "应用",
        "language" => "语言",
        _ => category,
    }
}

/// 根据平台格式化快捷键显示（macOS 使用符号，其它平台使用 Ctrl+Shift+N 风格）。
pub(super) fn display_shortcut(raw: &str) -> String {
    let parts: Vec<String> = raw
        .split('-')
        .map(|part| {
            let lower = part.to_ascii_lowercase();
            if cfg!(target_os = "macos") {
                match lower.as_str() {
                    "ctrl" | "cmd" | "command" => "⌘".to_string(),
                    "shift" => "⇧".to_string(),
                    "alt" | "option" => "⌥".to_string(),
                    other => other.to_ascii_uppercase(),
                }
            } else {
                match lower.as_str() {
                    "ctrl" | "cmd" | "command" => "Ctrl".to_string(),
                    "shift" => "Shift".to_string(),
                    "alt" | "option" => "Alt".to_string(),
                    other => other.to_ascii_uppercase(),
                }
            }
        })
        .collect();
    if cfg!(target_os = "macos") {
        parts.join("")
    } else {
        parts.join("+")
    }
}

/// 截取发布说明前两行非空内容并限制长度，避免关于弹窗被长文本撑开。
pub(super) fn first_lines_preview(notes: &str) -> String {
    let mut text = String::new();
    for line in notes
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(2)
    {
        if !text.is_empty() {
            text.push_str(" / ");
        }
        text.push_str(line);
    }
    const MAX_CHARS: usize = 120;
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > MAX_CHARS {
        let mut truncated: String = chars[..MAX_CHARS].iter().collect();
        truncated.push('…');
        truncated
    } else {
        text
    }
}

/// 解析插件新建标签页传入的语法名。
pub(super) fn syntax_from_label(label: &str) -> SyntaxId {
    SyntaxId::from_label(label)
}

/// 最近打开记录文件路径。
pub(super) fn recent_files_path(data_dir: &Path) -> PathBuf {
    data_dir.join("recent_files.json")
}

/// 读取最近打开记录；文件不存在或损坏时回退空列表。
pub(super) fn load_recent_files(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(bytes) = std::fs::read(recent_files_path(data_dir)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = serde_json::from_slice(&bytes).unwrap_or_default();
    files.truncate(MAX_RECENT_FILES);
    files
}

/// 原子写入最近打开记录。
pub(super) fn save_recent_files(data_dir: &Path, files: &[PathBuf]) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(files).map_err(|err| err.to_string())?;
    write_atomic(&recent_files_path(data_dir), &bytes).map_err(|err| err.to_string())
}

/// 把路径插入最近列表头部：规范化路径、去重并截断到上限。
pub(super) fn push_recent_file(list: &mut Vec<PathBuf>, path: &Path) {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    list.retain(|item| item != &canonical);
    list.insert(0, canonical);
    list.truncate(MAX_RECENT_FILES);
}

/// 将平台“打开方式”回调传入的 file:// URL 或普通路径解析为本地路径。
pub(super) fn file_url_to_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with("file://") {
        let url = Url::parse(raw).ok()?;
        url.to_file_path().ok()
    } else {
        Some(PathBuf::from(raw))
    }
}

/// 从 data_dir/settings.json 加载插件设置；不存在或损坏时回退空映射。
pub(super) fn load_plugin_settings(data_dir: &Path) -> PluginSettingsMap {
    let path = data_dir.join("settings.json");
    let Ok(bytes) = std::fs::read(&path) else {
        return HashMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// 读取应用级偏好；文件不存在或损坏时使用默认值。
pub(super) fn load_app_settings(data_dir: &Path) -> AppSettings {
    let path = data_dir.join(APP_SETTINGS_FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return AppSettings::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// 原子写入应用级偏好设置。
pub(super) fn save_app_settings(data_dir: &Path, settings: &AppSettings) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(|err| err.to_string())?;
    write_atomic(&data_dir.join(APP_SETTINGS_FILE), &bytes).map_err(|err| err.to_string())
}

/// 读取最近文件夹工作区状态；不存在或损坏时返回错误由调用方忽略。
pub(super) fn load_folder_session(data_dir: &Path) -> Result<FolderSession, String> {
    let path = data_dir.join(FOLDER_SESSION_FILE);
    let bytes = std::fs::read(&path).map_err(|err| err.to_string())?;
    serde_json::from_slice(&bytes).map_err(|err| err.to_string())
}

/// 原子写入最近文件夹工作区状态。
pub(super) fn save_folder_session(data_dir: &Path, session: &FolderSession) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(session).map_err(|err| err.to_string())?;
    write_atomic(&data_dir.join(FOLDER_SESSION_FILE), &bytes).map_err(|err| err.to_string())
}

/// 从 data_dir/authorized_plugins.json 加载已授权插件 ID 集合。
pub(super) fn load_authorized_plugins(data_dir: &Path) -> HashSet<String> {
    let path = data_dir.join(AUTHORIZED_PLUGINS_FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return HashSet::new();
    };
    serde_json::from_slice::<Vec<String>>(&bytes)
        .unwrap_or_default()
        .into_iter()
        .collect()
}

/// 原子写入已授权插件 ID 集合（排序后保存，保证文件稳定）。
pub(super) fn save_authorized_plugins(
    data_dir: &Path,
    authorized: &HashSet<String>,
) -> Result<(), String> {
    let mut ids: Vec<String> = authorized.iter().cloned().collect();
    ids.sort();
    let bytes = serde_json::to_vec_pretty(&ids).map_err(|err| err.to_string())?;
    write_atomic(&data_dir.join(AUTHORIZED_PLUGINS_FILE), &bytes).map_err(|err| err.to_string())
}

pub(super) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

//! 命令注册表：统一索引内置命令与插件贡献的命令，供命令面板和快捷键使用。

use serde::{Deserialize, Serialize};

/// 命令来源。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CommandSource {
    Builtin,
    Plugin { plugin_id: String },
}

/// 一条可执行命令的元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandDescriptor {
    pub id: String,
    pub title: String,
    pub category: Option<String>,
    pub shortcut: Option<String>,
    pub source: CommandSource,
}

/// 维护命令列表并提供简单过滤检索。
#[derive(Debug, Default, Clone)]
pub struct CommandRegistry {
    commands: Vec<CommandDescriptor>,
}

impl CommandRegistry {
    /// 创建空命令表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册命令；若 ID 已存在则替换旧描述，避免热重载插件产生重复项。
    pub fn register(&mut self, command: CommandDescriptor) {
        if let Some(existing) = self.commands.iter_mut().find(|c| c.id == command.id) {
            *existing = command;
        } else {
            self.commands.push(command);
        }
    }

    /// 移除某插件的全部命令（插件卸载或热重载前调用）。
    pub fn remove_plugin(&mut self, plugin_id: &str) {
        self.commands.retain(
            |c| !matches!(&c.source, CommandSource::Plugin { plugin_id: id } if id == plugin_id),
        );
    }

    /// 注册所有内置命令。
    pub fn register_builtin_defaults(&mut self) {
        let builtins = [
            ("file.new", "新建标签页", "File", Some("ctrl-n")),
            ("file.open", "打开文件...", "File", Some("ctrl-o")),
            ("file.open_folder", "打开文件夹...", "File", None),
            ("file.clear_recent", "清除最近打开记录", "File", None),
            ("file.save", "保存", "File", Some("ctrl-s")),
            ("file.save_as", "另存为...", "File", Some("ctrl-shift-s")),
            ("tab.close", "关闭标签页", "File", Some("ctrl-w")),
            ("edit.find", "查找/替换...", "Edit", Some("ctrl-f")),
            (
                "search.in_files",
                "在文件中搜索...",
                "Search",
                Some("ctrl-shift-f"),
            ),
            ("edit.toggle_bookmark", "切换书签", "Edit", None),
            ("edit.next_bookmark", "下一个书签", "Edit", None),
            ("edit.prev_bookmark", "上一个书签", "Edit", None),
            ("edit.clear_bookmarks", "清除全部书签", "Edit", None),
            ("edit.find_next", "查找下一个", "Edit", Some("f3")),
            ("edit.replace_all", "全部替换", "Edit", None),
            (
                "edit.command_palette",
                "命令面板...",
                "View",
                Some("ctrl-shift-p"),
            ),
            ("view.fold_all", "代码折叠: 全部折叠", "View", None),
            ("view.unfold_all", "代码折叠: 全部展开", "View", None),
            ("view.fold_level_1", "代码折叠: 折叠第 1 层", "View", None),
            ("view.fold_level_2", "代码折叠: 折叠第 2 层", "View", None),
            ("view.markdown_source", "Markdown: 源码模式", "View", None),
            ("view.markdown_preview", "Markdown: 预览模式", "View", None),
            ("view.markdown_split", "Markdown: 分栏模式", "View", None),
            ("edit.line_ending", "切换换行符 LF/CRLF/CR", "Edit", None),
            ("edit.eol_lf", "换行符: 转为 LF", "Edit", None),
            ("edit.eol_crlf", "换行符: 转为 CRLF", "Edit", None),
            ("edit.eol_cr", "换行符: 转为 CR", "Edit", None),
            ("edit.convert_utf8", "编码: 转换为 UTF-8", "Encoding", None),
            ("edit.convert_gbk", "编码: 转换为 GBK", "Encoding", None),
            (
                "edit.convert_utf16le",
                "编码: 转换为 UTF-16 LE",
                "Encoding",
                None,
            ),
            (
                "edit.reopen_utf8",
                "编码: 以 UTF-8 重新打开",
                "Encoding",
                None,
            ),
            ("edit.reopen_gbk", "编码: 以 GBK 重新打开", "Encoding", None),
            (
                "edit.reopen_utf16le",
                "编码: 以 UTF-16 LE 重新打开",
                "Encoding",
                None,
            ),
            ("tools.json_format", "格式化 JSON", "Tools", None),
            ("tools.json_minify", "压缩 JSON", "Tools", None),
            (
                "tools.json_sort_keys",
                "JSON: 按键名排序并格式化",
                "Tools",
                None,
            ),
            ("tools.json_validate", "校验 JSON", "Tools", None),
            ("tools.xml_format", "格式化 XML", "Tools", None),
            ("tools.html_format", "格式化 HTML", "Tools", None),
            ("tools.sort_lines", "排序行", "Tools", None),
            ("tools.dedupe_lines", "行去重", "Tools", None),
            ("tools.hash_md5", "计算 MD5", "Tools", None),
            ("tools.hash_sha1", "计算 SHA-1", "Tools", None),
            ("tools.hash_sha256", "计算 SHA-256", "Tools", None),
            (
                "tools.radix_dec_hex",
                "进制: 十进制转十六进制",
                "Tools",
                None,
            ),
            (
                "tools.radix_hex_dec",
                "进制: 十六进制转十进制",
                "Tools",
                None,
            ),
            ("tools.radix_dec_bin", "进制: 十进制转二进制", "Tools", None),
            ("tools.radix_bin_dec", "进制: 二进制转十进制", "Tools", None),
            ("tools.radix_dec_oct", "进制: 十进制转八进制", "Tools", None),
            ("tools.radix_oct_dec", "进制: 八进制转十进制", "Tools", None),
            ("tools.json_to_yaml", "JSON -> YAML", "Tools", None),
            ("tools.yaml_to_json", "YAML -> JSON", "Tools", None),
            ("tools.json_to_toml", "JSON -> TOML", "Tools", None),
            ("tools.toml_to_json", "TOML -> JSON", "Tools", None),
            ("tools.base64_encode", "Base64 编码", "Tools", None),
            ("tools.base64_decode", "Base64 解码", "Tools", None),
            ("tools.url_encode", "URL 编码", "Tools", None),
            ("tools.url_decode", "URL 解码", "Tools", None),
            ("tools.hex_encode", "Hex 编码", "Tools", None),
            ("tools.hex_decode", "Hex 解码", "Tools", None),
            (
                "tools.jwt_decode",
                "解码 JWT Payload 到新标签页",
                "Tools",
                None,
            ),
            ("tools.uuid_generate", "插入 UUID v4", "Tools", None),
            ("tools.remove_empty_lines", "移除空行", "Tools", None),
            ("tools.trim_trailing", "去除行尾空白", "Tools", None),
            (
                "diff.compare_tabs",
                "对比当前两个标签页",
                "Tools",
                Some("ctrl-shift-d"),
            ),
            ("plugins.reload", "重载插件", "Plugins", None),
            ("app.settings", "设置...", "App", None),
            ("syntax.auto", "文件类型: 自动检测", "Language", None),
        ];
        for (id, title, category, shortcut) in builtins {
            self.register(CommandDescriptor {
                id: id.to_string(),
                title: title.to_string(),
                category: Some(category.to_string()),
                shortcut: shortcut.map(str::to_string),
                source: CommandSource::Builtin,
            });
        }
        // 所有可手动选择的语言共享同一份列表，命令面板与语言菜单保持一致。
        for (id, label) in crate::document::LANGUAGE_OPTIONS {
            self.register(CommandDescriptor {
                id: (*id).to_string(),
                title: format!("文件类型: {label}"),
                category: Some("Language".to_string()),
                shortcut: None,
                source: CommandSource::Builtin,
            });
        }
    }

    /// 注册插件 manifest 中声明的命令。
    pub fn register_plugin_commands(
        &mut self,
        plugin_id: &str,
        commands: &[crate::CommandDescriptor],
    ) {
        for cmd in commands {
            let mut cloned = cmd.clone();
            cloned.source = CommandSource::Plugin {
                plugin_id: plugin_id.to_string(),
            };
            self.register(cloned);
        }
    }

    /// 全部命令。
    pub fn all(&self) -> &[CommandDescriptor] {
        &self.commands
    }

    /// 按 ID 查找。
    pub fn find(&self, id: &str) -> Option<&CommandDescriptor> {
        self.commands.iter().find(|c| c.id == id)
    }

    /// 不区分大小写的子串过滤，供命令面板输入时实时筛选。
    pub fn filter(&self, query: &str) -> Vec<&CommandDescriptor> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return self.commands.iter().collect();
        }
        self.commands
            .iter()
            .filter(|c| {
                c.title.to_lowercase().contains(&q)
                    || c.id.to_lowercase().contains(&q)
                    || c.category
                        .as_deref()
                        .is_some_and(|cat| cat.to_lowercase().contains(&q))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_filter_and_replace() {
        let mut registry = CommandRegistry::new();
        registry.register_builtin_defaults();
        let initial = registry.all().len();
        assert!(initial >= 10);
        let found = registry.filter("JSON");
        assert!(found.iter().any(|c| c.id == "tools.json_format"));

        registry.register(CommandDescriptor {
            id: "tools.json_format".into(),
            title: "格式化 JSON（覆盖）".into(),
            category: Some("Tools".into()),
            shortcut: None,
            source: CommandSource::Builtin,
        });
        assert_eq!(registry.all().len(), initial);
        assert!(registry
            .find("tools.json_format")
            .unwrap()
            .title
            .contains("覆盖"));
        for (id, label) in crate::document::LANGUAGE_OPTIONS {
            let command = registry.find(id).expect("语言命令应已注册");
            assert_eq!(command.title, format!("文件类型: {label}"));
        }
    }
}

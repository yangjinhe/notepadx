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
            ("file.clear_recent", "清除最近打开记录", "File", None),
            ("file.save", "保存", "File", Some("ctrl-s")),
            ("file.save_as", "另存为...", "File", Some("ctrl-shift-s")),
            ("tab.close", "关闭标签页", "File", Some("ctrl-w")),
            ("edit.find", "查找/替换...", "Edit", Some("ctrl-f")),
            ("edit.find_next", "查找下一个", "Edit", Some("f3")),
            ("edit.replace_all", "全部替换", "Edit", None),
            (
                "edit.command_palette",
                "命令面板...",
                "View",
                Some("ctrl-shift-p"),
            ),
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
            ("tools.sort_lines", "排序行", "Tools", None),
            ("tools.dedupe_lines", "行去重", "Tools", None),
            (
                "diff.compare_tabs",
                "对比当前两个标签页",
                "Tools",
                Some("ctrl-shift-d"),
            ),
            ("plugins.reload", "重载插件", "Plugins", None),
            ("syntax.auto", "文件类型: 自动检测", "Language", None),
            ("syntax.plaintext", "文件类型: Plain Text", "Language", None),
            ("syntax.json", "文件类型: JSON", "Language", None),
            ("syntax.yaml", "文件类型: YAML", "Language", None),
            ("syntax.toml", "文件类型: TOML", "Language", None),
            ("syntax.xml", "文件类型: XML", "Language", None),
            ("syntax.csv", "文件类型: CSV", "Language", None),
            ("syntax.markdown", "文件类型: Markdown", "Language", None),
            ("syntax.rust", "文件类型: Rust", "Language", None),
            (
                "syntax.javascript",
                "文件类型: JavaScript",
                "Language",
                None,
            ),
            (
                "syntax.typescript",
                "文件类型: TypeScript",
                "Language",
                None,
            ),
            ("syntax.python", "文件类型: Python", "Language", None),
            ("syntax.shell", "文件类型: Shell", "Language", None),
            ("syntax.html", "文件类型: HTML", "Language", None),
            ("syntax.css", "文件类型: CSS", "Language", None),
            ("syntax.sql", "文件类型: SQL", "Language", None),
            ("syntax.ini", "文件类型: INI", "Language", None),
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
    }
}

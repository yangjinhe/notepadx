//! 语言标识与 Markdown 视图模式：供文档模型、会话恢复与命令注册共享。

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Markdown 文档视图模式：源码 / 只读预览 / 可拖动分栏。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkdownViewMode {
    /// 仅显示源码编辑器。
    #[default]
    Source,
    /// 仅显示渲染后的只读预览。
    Preview,
    /// 左侧源码编辑器 + 右侧预览，可拖动分隔条调整宽度。
    Split,
}

impl MarkdownViewMode {
    /// 快捷键切换顺序：源码 → 分栏 → 预览 → 源码。
    pub fn next(self) -> Self {
        match self {
            Self::Source => Self::Split,
            Self::Split => Self::Preview,
            Self::Preview => Self::Source,
        }
    }
}

/// 可在“语言”菜单中手动选择的语言命令（命令 ID，显示名），按显示名字母序排列。
pub const LANGUAGE_OPTIONS: &[(&str, &str)] = &[
    ("syntax.astro", "Astro"),
    ("syntax.c", "C"),
    ("syntax.csharp", "C#"),
    ("syntax.cpp", "C++"),
    ("syntax.cmake", "CMake"),
    ("syntax.css", "CSS"),
    ("syntax.csv", "CSV"),
    ("syntax.diff", "Diff"),
    ("syntax.ejs", "EJS"),
    ("syntax.elixir", "Elixir"),
    ("syntax.erb", "ERB"),
    ("syntax.go", "Go"),
    ("syntax.graphql", "GraphQL"),
    ("syntax.html", "HTML"),
    ("syntax.ini", "INI"),
    ("syntax.java", "Java"),
    ("syntax.javascript", "JavaScript"),
    ("syntax.json", "JSON"),
    ("syntax.kotlin", "Kotlin"),
    ("syntax.lua", "Lua"),
    ("syntax.make", "Makefile"),
    ("syntax.markdown", "Markdown"),
    ("syntax.php", "PHP"),
    ("syntax.plaintext", "Plain Text"),
    ("syntax.proto", "Protocol Buffers"),
    ("syntax.python", "Python"),
    ("syntax.ruby", "Ruby"),
    ("syntax.rust", "Rust"),
    ("syntax.scala", "Scala"),
    ("syntax.shell", "Shell"),
    ("syntax.sql", "SQL"),
    ("syntax.svelte", "Svelte"),
    ("syntax.swift", "Swift"),
    ("syntax.toml", "TOML"),
    ("syntax.tsx", "TSX"),
    ("syntax.typescript", "TypeScript"),
    ("syntax.xml", "XML"),
    ("syntax.yaml", "YAML"),
    ("syntax.zig", "Zig"),
];

/// 轻量语法标识，用于状态栏、编辑器高亮和会话恢复。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SyntaxId {
    #[default]
    PlainText,
    Json,
    Yaml,
    Toml,
    Xml,
    Csv,
    Markdown,
    Rust,
    JavaScript,
    TypeScript,
    Python,
    Shell,
    Html,
    Css,
    Sql,
    Ini,
    Astro,
    C,
    Cpp,
    CSharp,
    Cmake,
    Diff,
    Ejs,
    Elixir,
    Erb,
    Go,
    GraphQl,
    Java,
    Kotlin,
    Lua,
    Make,
    Php,
    Proto,
    Ruby,
    Scala,
    Svelte,
    Swift,
    Tsx,
    Zig,
    Other(String),
}

impl SyntaxId {
    /// 用于状态栏显示的短标签。
    pub fn label(&self) -> String {
        match self {
            Self::PlainText => "Plain Text".into(),
            Self::Json => "JSON".into(),
            Self::Yaml => "YAML".into(),
            Self::Toml => "TOML".into(),
            Self::Xml => "XML".into(),
            Self::Csv => "CSV".into(),
            Self::Markdown => "Markdown".into(),
            Self::Rust => "Rust".into(),
            Self::JavaScript => "JavaScript".into(),
            Self::TypeScript => "TypeScript".into(),
            Self::Python => "Python".into(),
            Self::Shell => "Shell".into(),
            Self::Html => "HTML".into(),
            Self::Css => "CSS".into(),
            Self::Sql => "SQL".into(),
            Self::Ini => "INI".into(),
            Self::Astro => "Astro".into(),
            Self::C => "C".into(),
            Self::Cpp => "C++".into(),
            Self::CSharp => "C#".into(),
            Self::Cmake => "CMake".into(),
            Self::Diff => "Diff".into(),
            Self::Ejs => "EJS".into(),
            Self::Elixir => "Elixir".into(),
            Self::Erb => "ERB".into(),
            Self::Go => "Go".into(),
            Self::GraphQl => "GraphQL".into(),
            Self::Java => "Java".into(),
            Self::Kotlin => "Kotlin".into(),
            Self::Lua => "Lua".into(),
            Self::Make => "Makefile".into(),
            Self::Php => "PHP".into(),
            Self::Proto => "Protocol Buffers".into(),
            Self::Ruby => "Ruby".into(),
            Self::Scala => "Scala".into(),
            Self::Svelte => "Svelte".into(),
            Self::Swift => "Swift".into(),
            Self::Tsx => "TSX".into(),
            Self::Zig => "Zig".into(),
            Self::Other(name) => name.clone(),
        }
    }

    /// 供 gpui-component 高亮器使用的小写语言名；未知语言回退为 plaintext。
    pub fn highlighter_language(&self) -> &str {
        match self {
            Self::PlainText => "text",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::Xml => "xml",
            Self::Csv => "csv",
            Self::Markdown => "markdown",
            Self::Rust => "rust",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Python => "python",
            Self::Shell => "bash",
            Self::Html => "html",
            Self::Css => "css",
            Self::Sql => "sql",
            Self::Ini => "ini",
            Self::Astro => "astro",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::CSharp => "csharp",
            Self::Cmake => "cmake",
            Self::Diff => "diff",
            Self::Ejs => "ejs",
            Self::Elixir => "elixir",
            Self::Erb => "erb",
            Self::Go => "go",
            Self::GraphQl => "graphql",
            Self::Java => "java",
            Self::Kotlin => "kotlin",
            Self::Lua => "lua",
            Self::Make => "make",
            Self::Php => "php",
            Self::Proto => "proto",
            Self::Ruby => "ruby",
            Self::Scala => "scala",
            Self::Svelte => "svelte",
            Self::Swift => "swift",
            Self::Tsx => "tsx",
            Self::Zig => "zig",
            Self::Other(_) => "plaintext",
        }
    }

    /// 按扩展名与特殊文件名推断语法。
    pub fn from_path(path: &Path) -> Self {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if file_name == "cmakelists.txt" {
            return Self::Cmake;
        }
        if file_name == "makefile" || file_name == "gnumakefile" {
            return Self::Make;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match ext.as_str() {
            "astro" => Self::Astro,
            "c" | "h" => Self::C,
            "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "h++" | "ipp" => Self::Cpp,
            "cs" | "csx" => Self::CSharp,
            "cmake" => Self::Cmake,
            "css" | "scss" | "sass" | "less" => Self::Css,
            "csv" | "tsv" => Self::Csv,
            "diff" | "patch" => Self::Diff,
            "ejs" => Self::Ejs,
            "ex" | "exs" => Self::Elixir,
            "erb" => Self::Erb,
            "go" => Self::Go,
            "graphql" | "gql" => Self::GraphQl,
            "htm" | "html" => Self::Html,
            "ini" | "cfg" | "conf" | "properties" => Self::Ini,
            "java" => Self::Java,
            "js" | "mjs" | "cjs" | "jsx" => Self::JavaScript,
            "json" | "jsonc" | "json5" => Self::Json,
            "kt" | "kts" | "ktm" => Self::Kotlin,
            "lua" => Self::Lua,
            "mak" | "mk" => Self::Make,
            "md" | "markdown" | "mdx" => Self::Markdown,
            "php" | "php3" | "php4" | "php5" | "phtml" => Self::Php,
            "proto" => Self::Proto,
            "py" | "pyw" | "pyi" => Self::Python,
            "rb" | "rake" | "gemspec" => Self::Ruby,
            "rs" => Self::Rust,
            "scala" | "sc" => Self::Scala,
            "sh" | "bash" | "zsh" => Self::Shell,
            "sql" => Self::Sql,
            "svelte" => Self::Svelte,
            "swift" => Self::Swift,
            "toml" => Self::Toml,
            "tsx" => Self::Tsx,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "xml" | "xhtml" | "svg" | "plist" | "xsd" | "xsl" | "xslt" => Self::Xml,
            "yaml" | "yml" => Self::Yaml,
            "zig" => Self::Zig,
            "" => Self::PlainText,
            other => Self::Other(other.to_string()),
        }
    }

    /// 解析语言名称或命令键（`syntax.` 后的部分、插件传入的语言名）。
    pub fn from_label(label: &str) -> Self {
        match label.trim().to_ascii_lowercase().as_str() {
            "astro" => Self::Astro,
            "c" => Self::C,
            "c++" | "cpp" | "cc" | "cxx" => Self::Cpp,
            "c#" | "csharp" | "cs" => Self::CSharp,
            "cmake" => Self::Cmake,
            "css" | "scss" | "less" => Self::Css,
            "csv" | "tsv" => Self::Csv,
            "diff" | "patch" => Self::Diff,
            "ejs" => Self::Ejs,
            "elixir" | "ex" | "exs" => Self::Elixir,
            "erb" => Self::Erb,
            "go" | "golang" => Self::Go,
            "graphql" | "gql" => Self::GraphQl,
            "html" | "htm" => Self::Html,
            "ini" => Self::Ini,
            "java" => Self::Java,
            "javascript" | "js" | "jsx" => Self::JavaScript,
            "json" | "jsonc" | "json5" => Self::Json,
            "kotlin" | "kt" | "kts" => Self::Kotlin,
            "lua" => Self::Lua,
            "make" | "makefile" | "gnumakefile" => Self::Make,
            "markdown" | "md" | "mdx" => Self::Markdown,
            "php" => Self::Php,
            "plaintext" | "plain" | "text" | "txt" => Self::PlainText,
            "proto" | "protobuf" => Self::Proto,
            "python" | "py" => Self::Python,
            "ruby" | "rb" => Self::Ruby,
            "rust" | "rs" => Self::Rust,
            "scala" | "sc" => Self::Scala,
            "shell" | "bash" | "sh" | "zsh" => Self::Shell,
            "sql" => Self::Sql,
            "svelte" => Self::Svelte,
            "swift" => Self::Swift,
            "toml" => Self::Toml,
            "tsx" => Self::Tsx,
            "typescript" | "ts" => Self::TypeScript,
            "xml" | "xhtml" | "svg" | "plist" => Self::Xml,
            "yaml" | "yml" => Self::Yaml,
            "zig" => Self::Zig,
            _ => Self::PlainText,
        }
    }

    /// 综合路径、shebang 与内容首字符推断语法。
    ///
    /// 未知扩展名（如 `.log`/`.txt`）也会尝试按内容识别，避免把含 JSON/HTML
    /// 的普通文本文件误判为 Plain Text。
    pub fn detect(path: Option<&Path>, content: &str) -> Self {
        let by_path = path.map(Self::from_path).unwrap_or(Self::PlainText);
        if !matches!(by_path, Self::PlainText | Self::Other(_)) {
            return by_path;
        }
        if let Some(by_content) = Self::detect_from_content(content) {
            return by_content;
        }
        by_path
    }

    /// 仅根据内容特征推断语言；无法判断时返回 `None`。
    fn detect_from_content(content: &str) -> Option<Self> {
        // 超大文件每次按键都做完整解析代价过高，内容探测设定上限。
        const MAX_DETECT_BYTES: usize = 64 * 1024;
        if content.is_empty() || content.len() > MAX_DETECT_BYTES {
            return None;
        }
        if content.starts_with("#!") {
            let first_line = content
                .lines()
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if first_line.contains("python") {
                return Some(Self::Python);
            }
            if first_line.contains("node") {
                return Some(Self::JavaScript);
            }
            if first_line.contains("ruby") {
                return Some(Self::Ruby);
            }
            if first_line.contains("php") {
                return Some(Self::Php);
            }
            if first_line.contains("lua") {
                return Some(Self::Lua);
            }
            if first_line.contains("elixir") {
                return Some(Self::Elixir);
            }
            if first_line.contains("bash")
                || first_line.contains("sh")
                || first_line.contains("zsh")
            {
                return Some(Self::Shell);
            }
        }
        let trimmed = content.trim_start();
        let trimmed_end = trimmed.trim_end();
        // 仅当首尾括号闭合时才尝试 JSON 解析，避免用户连续输入时每个按键都跑完整解析。
        if (trimmed.starts_with('{') || trimmed.starts_with('['))
            && (trimmed_end.ends_with('}') || trimmed_end.ends_with(']'))
            && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
        {
            return Some(Self::Json);
        }
        let lower_head: String = trimmed
            .chars()
            .take(64)
            .collect::<String>()
            .to_ascii_lowercase();
        if lower_head.starts_with("<!doctype html") || lower_head.starts_with("<html") {
            return Some(Self::Html);
        }
        if lower_head.starts_with("<?xml") {
            return Some(Self::Xml);
        }
        None
    }
}

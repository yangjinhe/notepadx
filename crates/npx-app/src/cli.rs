//! 命令行参数解析与数据目录/便携模式探测。

use std::path::{Path, PathBuf};

/// 解析后的命令行参数。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliArgs {
    pub files: Vec<PathBuf>,
    pub diff: Option<(PathBuf, PathBuf)>,
    pub portable: bool,
    /// 打开后跳转到 1 起始的行/列。
    pub goto: Option<(u32, u32)>,
    /// 打开后立即查找的关键词。
    pub find: Option<String>,
    /// 强制以指定编码打开首个文件。
    pub encoding: Option<String>,
    /// 强制指定首个文件的换行符：lf / crlf / cr。
    pub eol: Option<String>,
    pub help: bool,
    pub version: bool,
}

/// 解析 `notepadx [--portable] [--diff a b] [files...]`。
pub fn parse_args<I>(args: I) -> Result<CliArgs, String>
where
    I: IntoIterator<Item = String>,
{
    let mut parsed = CliArgs::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--help" | "-h" => parsed.help = true,
            "--version" | "-V" => parsed.version = true,
            "--portable" | "-p" => parsed.portable = true,
            "--goto" | "-g" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "--goto 需要行号或 行,列".to_string())?;
                parsed.goto = Some(parse_goto(&raw)?);
            }
            "--find" | "-m" => {
                let pattern = iter
                    .next()
                    .ok_or_else(|| "--find 需要查找关键词".to_string())?;
                if pattern.is_empty() {
                    return Err("--find 关键词不能为空".into());
                }
                parsed.find = Some(pattern);
            }
            "--encoding" => {
                let name = iter
                    .next()
                    .ok_or_else(|| "--encoding 需要编码名称".to_string())?;
                if name.trim().is_empty() {
                    return Err("--encoding 名称不能为空".into());
                }
                parsed.encoding = Some(name);
            }
            "--eol" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "--eol 需要 lf/crlf/cr".to_string())?;
                let normalized = match value.to_ascii_lowercase().as_str() {
                    "lf" | "unix" => "lf",
                    "crlf" | "dos" | "windows" => "crlf",
                    "cr" | "mac" => "cr",
                    _ => return Err(format!("未知换行符: {value}（可选 lf/crlf/cr）")),
                };
                parsed.eol = Some(normalized.to_string());
            }
            "--diff" => {
                let left = iter
                    .next()
                    .ok_or_else(|| "--diff 需要两个文件路径".to_string())?;
                let right = iter
                    .next()
                    .ok_or_else(|| "--diff 需要两个文件路径".to_string())?;
                if parsed.diff.is_some() {
                    return Err("--diff 只能指定一次".into());
                }
                parsed.diff = Some((PathBuf::from(left), PathBuf::from(right)));
            }
            "--" => {
                parsed.files.extend(iter.map(PathBuf::from));
                break;
            }
            // macOS Finder 启动应用时可能附带进程序列号参数，直接忽略。
            other if other.starts_with("-psn_") => {}
            other if other.starts_with('-') => {
                return Err(format!("未知参数: {other}"));
            }
            other => parsed.files.push(PathBuf::from(other)),
        }
    }
    Ok(parsed)
}

/// 解析 `行` 或 `行,列` 形式的跳转位置，行列均从 1 开始。
fn parse_goto(raw: &str) -> Result<(u32, u32), String> {
    let mut parts = raw.split(',');
    let line_raw = parts.next().unwrap_or_default().trim();
    let column_raw = parts.next().unwrap_or("1").trim();
    if parts.next().is_some() {
        return Err(format!("--goto 位置格式非法: {raw}（示例 12 或 12,4）"));
    }
    let line: u32 = line_raw
        .parse()
        .map_err(|_| format!("--goto 行号非法: {raw}"))?;
    let column: u32 = column_raw
        .parse()
        .map_err(|_| format!("--goto 列号非法: {raw}"))?;
    if line == 0 || column == 0 {
        return Err("--goto 行号和列号必须大于 0".into());
    }
    Ok((line, column))
}

/// 判断是否启用便携模式：显式 `--portable` 或可执行文件同目录存在 `portable/`。
pub fn is_portable(explicit: bool, exe_dir: &Path) -> bool {
    explicit || exe_dir.join("portable").is_dir()
}

/// 返回数据目录（便携目录或平台标准配置目录）。
pub fn resolve_data_dir(
    explicit_portable: bool,
    exe_dir: &Path,
    env_home: Option<&Path>,
) -> PathBuf {
    if is_portable(explicit_portable, exe_dir) {
        return exe_dir.join("portable");
    }
    platform_config_dir(env_home)
}

/// 平台标准配置目录：
/// - macOS: `~/Library/Application Support/NotepadX`
/// - Windows: `%APPDATA%/notepadx`
/// - Linux/其他: `$XDG_CONFIG_HOME/notepadx` 或 `~/.config/notepadx`
fn platform_config_dir(env_home: Option<&Path>) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            PathBuf::from(appdata).join("notepadx")
        } else if let Some(home) = env_home {
            home.join(".notepadx")
        } else {
            PathBuf::from(".notepadx")
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = env_home {
            home.join("Library")
                .join("Application Support")
                .join("NotepadX")
        } else {
            PathBuf::from("NotepadX")
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("notepadx");
            }
        }
        if let Some(home) = env_home {
            return home.join(".config").join("notepadx");
        }
        PathBuf::from(".notepadx")
    }
}

/// 从环境变量读取主目录。
pub fn env_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// CLI 帮助文本。
pub const HELP_TEXT: &str = "\
NotePadX - AI 时代的轻量跨平台文本工作台

用法:
  notepadx [选项] [文件...]
  notepadx --diff <左侧文件> <右侧文件>

选项:
  -p, --portable     以便携模式运行（配置/草稿/插件写入可执行文件旁 portable/）
  --diff a b         启动时并排对比两个文件
  -g, --goto L[,C]   打开后跳转到第 L 行（可选第 C 列）
  -m, --find TEXT    打开后立即查找指定文本
  --encoding NAME    强制以指定编码打开首个文件（如 utf-8 / gbk）
  --eol STYLE        强制首个文件换行符：lf / crlf / cr
  -h, --help         显示帮助
  -V, --version      显示版本
";

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_files_diff_and_portable() {
        let parsed = parse_args(args(&[
            "--portable",
            "a.txt",
            "--diff",
            "x.txt",
            "y.txt",
            "--",
            "-weird.txt",
        ]))
        .unwrap();
        assert!(parsed.portable);
        assert_eq!(
            parsed.files,
            vec![PathBuf::from("a.txt"), PathBuf::from("-weird.txt")]
        );
        assert_eq!(
            parsed.diff,
            Some((PathBuf::from("x.txt"), PathBuf::from("y.txt")))
        );
    }

    #[test]
    fn parses_goto_find_encoding_and_eol() {
        let parsed = parse_args(args(&[
            "--goto",
            "12,4",
            "--find",
            "needle",
            "--encoding",
            "gbk",
            "--eol",
            "CRLF",
            "a.txt",
        ]))
        .unwrap();
        assert_eq!(parsed.goto, Some((12, 4)));
        assert_eq!(parsed.find.as_deref(), Some("needle"));
        assert_eq!(parsed.encoding.as_deref(), Some("gbk"));
        assert_eq!(parsed.eol.as_deref(), Some("crlf"));
        assert_eq!(parsed.files, vec![PathBuf::from("a.txt")]);

        assert_eq!(parse_args(args(&["-g", "5"])).unwrap().goto, Some((5, 1)));
        assert!(parse_args(args(&["--goto", "0"])).is_err());
        assert!(parse_args(args(&["--goto", "x"])).is_err());
        assert!(parse_args(args(&["--eol", "bad"])).is_err());
        assert!(parse_args(args(&["--find"])).is_err());
    }

    #[test]
    fn rejects_unknown_and_incomplete_diff() {
        assert!(parse_args(args(&["--nope"])).is_err());
        assert!(parse_args(args(&["--diff", "only-one"])).is_err());
    }

    #[test]
    fn ignores_macos_psn_argument() {
        let parsed = parse_args(args(&["-psn_0_123456", "notes.txt"])).unwrap();
        assert_eq!(parsed.files, vec![PathBuf::from("notes.txt")]);
    }

    #[test]
    fn portable_detection_and_data_dir() {
        let dir = tempfile::tempdir().unwrap();
        let exe_dir = dir.path();
        assert!(!is_portable(false, exe_dir));
        assert!(is_portable(true, exe_dir));
        std::fs::create_dir_all(exe_dir.join("portable")).unwrap();
        assert!(is_portable(false, exe_dir));
        assert_eq!(
            resolve_data_dir(true, exe_dir, None),
            exe_dir.join("portable")
        );
    }
}

//! 命令行参数解析与数据目录/便携模式探测。

use std::path::{Path, PathBuf};

/// 解析后的命令行参数。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliArgs {
    pub files: Vec<PathBuf>,
    pub diff: Option<(PathBuf, PathBuf)>,
    pub portable: bool,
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

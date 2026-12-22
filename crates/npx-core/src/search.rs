//! 目录内文本搜索：流式遍历、编码探测、二进制跳过与结果定位。
//!
//! 搜索采用逐行匹配（支持正则/大小写/全词），避免整文件大正则带来的回溯与内存问题。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::document::LineEnding;
use crate::encoding::{decode_bytes, detect_encoding};
use crate::error::{CoreError, Result};
use crate::workbench::{find_matches, SearchOptions};

/// 默认单文件大小上限（10MB），防止搜索误选超大文件拖慢界面。
pub const DEFAULT_MAX_FILE_SIZE: u64 = 10 * 1024 * 1024;
/// 默认最多收集的匹配数。
pub const DEFAULT_MAX_MATCHES: usize = 5000;
/// 默认最多扫描的文件数。
pub const DEFAULT_MAX_FILES: usize = 20000;

/// 目录搜索选项。
#[derive(Debug, Clone)]
pub struct FileSearchOptions {
    /// 文本匹配选项（正则/大小写/全词）。
    pub search: SearchOptions,
    /// 包含通配符列表；为空表示不过滤。例如 `*.rs`、`src/**/*.md`。
    pub include_globs: Vec<String>,
    /// 排除通配符列表；优先于包含规则。
    pub exclude_globs: Vec<String>,
    /// 是否包含隐藏文件与隐藏目录（名称以 `.` 开头）。
    pub include_hidden: bool,
    /// 单文件大小上限（字节），超过则跳过并计入统计。
    pub max_file_size: u64,
    /// 最多收集的匹配条数，达到后停止扫描并标记 truncated。
    pub max_matches: usize,
    /// 最多扫描的文件数量。
    pub max_files: usize,
}

impl Default for FileSearchOptions {
    fn default() -> Self {
        Self {
            search: SearchOptions::default(),
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            include_hidden: false,
            max_file_size: DEFAULT_MAX_FILE_SIZE,
            max_matches: DEFAULT_MAX_MATCHES,
            max_files: DEFAULT_MAX_FILES,
        }
    }
}

/// 单条目录搜索结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSearchMatch {
    pub path: PathBuf,
    /// 1 起始行号。
    pub line: usize,
    /// 1 起始字符列号。
    pub column: usize,
    /// 匹配到的文本。
    pub text: String,
    /// 该行预览文本（已去除行尾 CR 并截断过长内容）。
    pub line_text: String,
}

/// 目录搜索汇总报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileSearchReport {
    pub matches: Vec<FileSearchMatch>,
    /// 实际读取并搜索的文本文件数量。
    pub files_scanned: usize,
    /// 命中至少一处的文件数量。
    pub files_matched: usize,
    /// 因包含 NUL 字节而跳过的二进制文件数量。
    pub skipped_binary: usize,
    /// 因超过大小上限而跳过的文件数量。
    pub skipped_large: usize,
    /// 是否因达到匹配/文件上限而提前停止。
    pub truncated: bool,
    /// 是否被取消。
    pub cancelled: bool,
}

/// 把界面输入的通配符文本按逗号或分号拆分为规则列表。
pub fn parse_glob_list(raw: &str) -> Vec<String> {
    raw.split([',', ';'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// 规整路径分隔符，供通配符匹配使用。
fn normalize_slashes(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_string()
}

/// 单段通配符匹配：支持 `*` 与 `?`。
fn match_segment(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 递归匹配路径段，`**` 可跨任意多级目录。
fn match_segments(pattern: &[&str], target: &[&str]) -> bool {
    if pattern.is_empty() {
        return target.is_empty();
    }
    if pattern[0] == "**" {
        // `**` 匹配零个或多个路径段。
        if match_segments(&pattern[1..], target) {
            return true;
        }
        return !target.is_empty() && match_segments(pattern, &target[1..]);
    }
    if target.is_empty() {
        return false;
    }
    match_segment(pattern[0], target[0]) && match_segments(&pattern[1..], &target[1..])
}

/// 判断相对路径是否匹配通配符。
///
/// 不含 `/` 的模式只匹配文件名；包含 `/` 的模式按路径段匹配并支持 `**`。
pub fn glob_matches(pattern: &str, relative_path: &str) -> bool {
    let pattern = normalize_slashes(pattern.trim());
    let path = normalize_slashes(relative_path);
    if pattern.is_empty() {
        return false;
    }
    if !pattern.contains('/') {
        let name = path.rsplit('/').next().unwrap_or(&path);
        return match_segment(&pattern, name);
    }
    let pattern_segments: Vec<&str> = pattern
        .split('/')
        .filter(|segment| !segment.is_empty() || *segment == "**")
        .collect();
    // 去掉空段但保留 `**`，防止尾部斜杠造成误判。
    let pattern_segments: Vec<&str> = pattern_segments
        .into_iter()
        .filter(|segment| !segment.is_empty())
        .collect();
    let target_segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match_segments(&pattern_segments, &target_segments)
}

/// 判断文件是否通过包含/排除通配符过滤。
fn path_allowed(path: &Path, relative: &str, options: &FileSearchOptions) -> bool {
    let relative = normalize_slashes(relative);
    if options
        .exclude_globs
        .iter()
        .any(|pattern| glob_matches(pattern, &relative))
    {
        return false;
    }
    if options.include_globs.is_empty() {
        return true;
    }
    options
        .include_globs
        .iter()
        .any(|pattern| glob_matches(pattern, &relative))
        || path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                options
                    .include_globs
                    .iter()
                    .any(|pattern| !pattern.contains('/') && glob_matches(pattern, name))
            })
}

/// 粗略判断文件是否为二进制：检查前 8KB 是否含 NUL（UTF-16 BOM 例外）。
fn looks_binary(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return false;
    }
    bytes.iter().take(8192).any(|byte| *byte == 0)
}

/// 截断过长行预览，保证结果面板渲染可控。
fn preview_line(line: &str) -> String {
    const MAX_CHARS: usize = 240;
    let mut chars = line.chars();
    let preview: String = chars.by_ref().take(MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}

/// 搜索单个文件并追加匹配；返回是否命中。
fn search_file(
    path: &Path,
    pattern: &str,
    options: &FileSearchOptions,
    report: &mut FileSearchReport,
    cancel: &AtomicBool,
) -> Result<bool> {
    let metadata = fs::metadata(path)?;
    if metadata.len() > options.max_file_size {
        report.skipped_large += 1;
        return Ok(false);
    }
    let bytes = fs::read(path)?;
    if looks_binary(&bytes) {
        report.skipped_binary += 1;
        return Ok(false);
    }
    let detected = detect_encoding(&bytes);
    let (decoded, _) = decode_bytes(&bytes, detected.encoding, detected.bom);
    let normalized = LineEnding::to_lf(&decoded);
    report.files_scanned += 1;

    let mut matched = false;
    for (line_idx, raw_line) in normalized.split('\n').enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            return Ok(matched);
        }
        let line = raw_line.trim_end_matches('\r');
        let found = find_matches(line, pattern, &options.search)?;
        for item in found {
            if report.matches.len() >= options.max_matches {
                report.truncated = true;
                return Ok(true);
            }
            matched = true;
            let column = line[..item.start.min(line.len())].chars().count() + 1;
            report.matches.push(FileSearchMatch {
                path: path.to_path_buf(),
                line: line_idx + 1,
                column,
                text: item.text,
                line_text: preview_line(line),
            });
        }
    }
    Ok(matched)
}

/// 递归遍历目录并搜索文本；`cancel` 置位后尽快停止。
pub fn search_files(
    root: &Path,
    pattern: &str,
    options: &FileSearchOptions,
    cancel: &AtomicBool,
) -> Result<FileSearchReport> {
    if pattern.is_empty() {
        return Err(CoreError::InvalidInput("搜索内容不能为空".into()));
    }
    if !root.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "搜索目录不存在或不是目录: {}",
            root.display()
        )));
    }
    let mut report = FileSearchReport::default();
    let mut matched_paths = std::collections::HashSet::new();
    // 显式栈避免递归深度风险；同时跳过符号链接目录以防目录循环。
    let mut stack: Vec<(PathBuf, PathBuf)> = vec![(root.to_path_buf(), PathBuf::new())];
    let mut scanned_files = 0usize;
    while let Some((dir, relative_dir)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut items: Vec<_> = entries.flatten().collect();
        items.sort_by_key(|entry| entry.file_name());
        // 目录逆序入栈以保持按名称正序遍历的稳定输出。
        for entry in items.into_iter().rev() {
            let name = entry.file_name();
            let name_lossy = name.to_string_lossy();
            if !options.include_hidden && name_lossy.starts_with('.') {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            let relative = if relative_dir.as_os_str().is_empty() {
                PathBuf::from(&*name_lossy)
            } else {
                relative_dir.join(&*name_lossy)
            };
            if file_type.is_dir() {
                stack.push((path, relative));
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            if scanned_files >= options.max_files {
                report.truncated = true;
                break;
            }
            let relative_text = relative.to_string_lossy().replace('\\', "/");
            if !path_allowed(&path, &relative_text, options) {
                continue;
            }
            scanned_files += 1;
            let matched = search_file(&path, pattern, options, &mut report, cancel)?;
            if matched && matched_paths.insert(path) {
                report.files_matched += 1;
            }
            if report.truncated {
                break;
            }
        }
        if report.truncated || report.cancelled {
            break;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::encode_text;
    use encoding_rs::GBK;

    fn write(dir: &Path, name: &str, content: &str) {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn glob_matching_handles_filenames_and_double_star() {
        assert!(glob_matches("*.rs", "src/main.rs"));
        assert!(glob_matches("*.rs", "main.rs"));
        assert!(!glob_matches("*.rs", "src/main.md"));
        assert!(glob_matches("src/**/*.rs", "src/main.rs"));
        assert!(glob_matches("src/**/*.rs", "src/a/b/main.rs"));
        assert!(!glob_matches("src/**/*.rs", "other/main.rs"));
        assert!(glob_matches("**/test/*.txt", "a/b/test/x.txt"));
        assert_eq!(
            parse_glob_list("*.rs, src/*.toml; *.md"),
            vec!["*.rs", "src/*.toml", "*.md"]
        );
    }

    #[test]
    fn searches_files_respects_filters_binary_and_encoding() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.rs", "fn alpha() {}\nlet alpha = 1;\n");
        write(dir.path(), "b.md", "alpha here\n");
        write(dir.path(), ".hidden.rs", "alpha hidden\n");
        write(dir.path(), "sub/c.rs", "alpha in sub\n");
        fs::write(dir.path().join("binary.bin"), b"alpha\0\0").unwrap();
        fs::write(
            dir.path().join("gbk.txt"),
            encode_text("中文 alpha 内容\n", GBK, false),
        )
        .unwrap();

        let cancel = AtomicBool::new(false);
        let mut options = FileSearchOptions {
            include_globs: vec!["*.rs".into(), "*.txt".into()],
            exclude_globs: vec!["sub/**".into()],
            ..Default::default()
        };
        let report = search_files(dir.path(), "alpha", &options, &cancel).unwrap();
        assert!(report
            .matches
            .iter()
            .any(|m| m.path.ends_with("a.rs") && m.line == 2));
        assert!(report
            .matches
            .iter()
            .any(|m| m.path.ends_with("gbk.txt") && m.text == "alpha"));
        assert!(!report
            .matches
            .iter()
            .any(|m| m.path.ends_with(".hidden.rs")));
        assert!(!report.matches.iter().any(|m| m.path.ends_with("c.rs")));
        assert!(!report.matches.iter().any(|m| m.path.ends_with("b.md")));

        options.include_hidden = true;
        options.include_globs = vec!["*.rs".into()];
        let report = search_files(dir.path(), "alpha", &options, &cancel).unwrap();
        assert!(report
            .matches
            .iter()
            .any(|m| m.path.ends_with(".hidden.rs")));
        assert!(!report.matches.iter().any(|m| m.path.ends_with("sub/c.rs")));

        options.exclude_globs.clear();
        options.include_globs = vec!["*.rs".into()];
        let report = search_files(dir.path(), "alpha", &options, &cancel).unwrap();
        assert!(report.matches.iter().any(|m| m.path.ends_with("sub/c.rs")));

        // 非文本文件应被跳过并计数。
        let all = FileSearchOptions {
            include_globs: vec!["binary.bin".into()],
            ..Default::default()
        };
        let report = search_files(dir.path(), "alpha", &all, &cancel).unwrap();
        assert!(report.matches.is_empty());
        assert_eq!(report.skipped_binary, 1);
    }

    #[test]
    fn supports_regex_case_and_whole_word_with_line_column() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "x.txt", "你好 alpha\nBeta alpha beta\nalpha1\n");
        let cancel = AtomicBool::new(false);
        let options = FileSearchOptions {
            search: SearchOptions {
                case_sensitive: false,
                whole_word: false,
                regex: false,
            },
            ..Default::default()
        };
        let report = search_files(dir.path(), r"beta", &options, &cancel).unwrap();
        assert_eq!(report.matches.len(), 2);
        assert_eq!(report.matches[0].line, 2);
        // "Beta" 从第 1 列开始。
        assert_eq!(report.matches[0].column, 1);

        let options = FileSearchOptions {
            search: SearchOptions {
                case_sensitive: true,
                whole_word: true,
                regex: false,
            },
            ..Default::default()
        };
        let report = search_files(dir.path(), "alpha", &options, &cancel).unwrap();
        assert_eq!(report.matches.len(), 2);
        assert!(report.matches.iter().all(|m| m.line != 3));

        let options = FileSearchOptions {
            search: SearchOptions {
                case_sensitive: false,
                whole_word: false,
                regex: true,
            },
            ..Default::default()
        };
        let report = search_files(dir.path(), r"a\w+", &options, &cancel).unwrap();
        assert!(!report.matches.is_empty());
    }

    #[test]
    fn stops_on_cancel_and_reports_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let content = "alpha\n".repeat(50);
        write(dir.path(), "a.txt", &content);
        let cancel = AtomicBool::new(false);
        let options = FileSearchOptions {
            max_matches: 5,
            ..Default::default()
        };
        let report = search_files(dir.path(), "alpha", &options, &cancel).unwrap();
        assert_eq!(report.matches.len(), 5);
        assert!(report.truncated);

        cancel.store(true, Ordering::Relaxed);
        let options = FileSearchOptions::default();
        let report = search_files(dir.path(), "alpha", &options, &cancel).unwrap();
        assert!(report.cancelled);
        assert!(report.matches.is_empty());
    }
}

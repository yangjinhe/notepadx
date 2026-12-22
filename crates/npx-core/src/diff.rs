//! 行级 + 字符级 Diff，支持任意两份文档（含未命名草稿）与 AI 建议对比。

use similar::{ChangeTag, DiffOp, TextDiff};

use crate::document::Document;

/// 行变更类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineChange {
    Equal,
    Insert,
    Delete,
    Replace,
}

/// 行内字符片段类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKind {
    Equal,
    Insert,
    Delete,
}

/// 行内差异片段，分别用于旧文本与新文本的着色渲染。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSegment {
    pub kind: SegmentKind,
    pub text: String,
}

/// 并排 Diff 中的一行（删除行只有旧侧，新增行只有新侧）。
#[derive(Debug, Clone)]
pub struct DiffRow {
    pub change: LineChange,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub old_text: Option<String>,
    pub new_text: Option<String>,
    pub old_inline: Vec<InlineSegment>,
    pub new_inline: Vec<InlineSegment>,
}

/// Diff 统计摘要。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiffStats {
    pub additions: usize,
    pub deletions: usize,
    pub unchanged: usize,
}

/// 完整 Diff 结果。
#[derive(Debug, Clone)]
pub struct DiffResult {
    pub rows: Vec<DiffRow>,
    pub stats: DiffStats,
}

impl DiffResult {
    /// 返回所有差异行（非 Equal 行）在 `rows` 中的索引，供差异跳转使用。
    pub fn change_rows(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !matches!(row.change, LineChange::Equal))
            .map(|(index, _)| index)
            .collect()
    }
}

/// 比较两份文本文档。
pub fn diff_documents(old: &Document, new: &Document) -> DiffResult {
    diff_texts(old.content(), new.content())
}

/// 比较两段 LF 文本，生成并排行与行内差异。
pub fn diff_texts(old: &str, new: &str) -> DiffResult {
    let old_lines: Vec<&str> = old.split('\n').collect();
    let new_lines: Vec<&str> = new.split('\n').collect();
    let diff = TextDiff::from_lines(old, new);
    let mut rows = Vec::new();
    let mut stats = DiffStats::default();

    for op in diff.ops() {
        match *op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for offset in 0..len {
                    rows.push(DiffRow {
                        change: LineChange::Equal,
                        old_line: Some(old_index + offset + 1),
                        new_line: Some(new_index + offset + 1),
                        old_text: Some(old_lines[old_index + offset].to_string()),
                        new_text: Some(new_lines[new_index + offset].to_string()),
                        old_inline: Vec::new(),
                        new_inline: Vec::new(),
                    });
                    stats.unchanged += 1;
                }
            }
            DiffOp::Delete {
                old_index, old_len, ..
            } => {
                for offset in 0..old_len {
                    rows.push(DiffRow {
                        change: LineChange::Delete,
                        old_line: Some(old_index + offset + 1),
                        new_line: None,
                        old_text: Some(old_lines[old_index + offset].to_string()),
                        new_text: None,
                        old_inline: Vec::new(),
                        new_inline: Vec::new(),
                    });
                    stats.deletions += 1;
                }
            }
            DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for offset in 0..new_len {
                    rows.push(DiffRow {
                        change: LineChange::Insert,
                        old_line: None,
                        new_line: Some(new_index + offset + 1),
                        old_text: None,
                        new_text: Some(new_lines[new_index + offset].to_string()),
                        old_inline: Vec::new(),
                        new_inline: Vec::new(),
                    });
                    stats.additions += 1;
                }
            }
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                // 成对行做字符级高亮；多出来的行按纯删除/纯新增补齐。
                let paired = old_len.min(new_len);
                for offset in 0..paired {
                    let old_line = old_lines[old_index + offset];
                    let new_line = new_lines[new_index + offset];
                    let (old_inline, new_inline) = inline_diff(old_line, new_line);
                    rows.push(DiffRow {
                        change: LineChange::Replace,
                        old_line: Some(old_index + offset + 1),
                        new_line: Some(new_index + offset + 1),
                        old_text: Some(old_line.to_string()),
                        new_text: Some(new_line.to_string()),
                        old_inline,
                        new_inline,
                    });
                    stats.deletions += 1;
                    stats.additions += 1;
                }
                for offset in paired..old_len {
                    rows.push(DiffRow {
                        change: LineChange::Delete,
                        old_line: Some(old_index + offset + 1),
                        new_line: None,
                        old_text: Some(old_lines[old_index + offset].to_string()),
                        new_text: None,
                        old_inline: Vec::new(),
                        new_inline: Vec::new(),
                    });
                    stats.deletions += 1;
                }
                for offset in paired..new_len {
                    rows.push(DiffRow {
                        change: LineChange::Insert,
                        old_line: None,
                        new_line: Some(new_index + offset + 1),
                        old_text: None,
                        new_text: Some(new_lines[new_index + offset].to_string()),
                        old_inline: Vec::new(),
                        new_inline: Vec::new(),
                    });
                    stats.additions += 1;
                }
            }
        }
    }

    DiffResult { rows, stats }
}

/// 计算两行的字符级差异，返回旧侧与新侧片段。
fn inline_diff(old: &str, new: &str) -> (Vec<InlineSegment>, Vec<InlineSegment>) {
    let diff = TextDiff::from_chars(old, new);
    let mut old_segments = Vec::new();
    let mut new_segments = Vec::new();
    for change in diff.iter_all_changes() {
        let text = change.value().to_string();
        if text.is_empty() {
            continue;
        }
        match change.tag() {
            ChangeTag::Equal => {
                push_segment(&mut old_segments, SegmentKind::Equal, &text);
                push_segment(&mut new_segments, SegmentKind::Equal, &text);
            }
            ChangeTag::Delete => push_segment(&mut old_segments, SegmentKind::Delete, &text),
            ChangeTag::Insert => push_segment(&mut new_segments, SegmentKind::Insert, &text),
        }
    }
    (old_segments, new_segments)
}

/// 合并相邻同类片段，避免渲染出过多小 span。
fn push_segment(target: &mut Vec<InlineSegment>, kind: SegmentKind, text: &str) {
    if let Some(last) = target.last_mut() {
        if last.kind == kind {
            last.text.push_str(text);
            return;
        }
    }
    target.push(InlineSegment {
        kind,
        text: text.to_string(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_and_inline_diff() {
        let result = diff_texts("alpha\nbeta\ngamma\n", "alpha\nbeta changed\ngamma\n");
        assert!(result.stats.unchanged >= 2);
        assert!(result.stats.additions >= 1);
        assert!(result.stats.deletions >= 1);
        let replace_row = result
            .rows
            .iter()
            .find(|r| {
                matches!(r.change, LineChange::Replace) && r.old_text.as_deref() == Some("beta")
            })
            .or_else(|| {
                result.rows.iter().find(|r| {
                    r.old_text.as_deref() == Some("beta")
                        && r.new_text.as_deref() == Some("beta changed")
                })
            })
            .expect("应存在 beta 行的替换行");
        assert!(!replace_row.old_inline.is_empty());
        assert!(!replace_row.new_inline.is_empty());
        assert!(replace_row
            .new_inline
            .iter()
            .any(|s| s.kind == SegmentKind::Insert));
    }

    #[test]
    fn identical_text_has_no_changes() {
        let result = diff_texts("same\ntext", "same\ntext");
        assert_eq!(result.stats.additions, 0);
        assert_eq!(result.stats.deletions, 0);
        assert!(result.rows.iter().all(|r| r.change == LineChange::Equal));
    }

    #[test]
    fn diff_untitled_documents() {
        let mut a = Document::new_untitled(1);
        let mut b = Document::new_untitled(2);
        a.set_content("one\ntwo");
        b.set_content("one\nthree");
        let result = diff_documents(&a, &b);
        assert!(!result.rows.is_empty());
    }
    #[test]
    fn change_rows_skips_equal_lines() {
        let result = diff_texts("a\nb\n", "a\nc\nd\n");
        let rows = result.change_rows();
        assert!(!rows.is_empty());
        assert!(rows
            .iter()
            .all(|idx| !matches!(result.rows[*idx].change, LineChange::Equal)));
    }
}

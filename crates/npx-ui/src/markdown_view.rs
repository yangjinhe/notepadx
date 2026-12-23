//! Markdown 预览与标题大纲提取。

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::Entity;

/// 单个 Markdown 标题条目（行号为 1-based，便于跳转）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineHeading {
    pub line: usize,
    pub level: usize,
    pub title: String,
}

/// 提取 ATX 风格标题（`#` 到 `######`），跳过代码块内部内容。
pub fn extract_outline(content: &str) -> Vec<OutlineHeading> {
    let mut headings = Vec::new();
    let mut in_fence = false;
    let mut fence_marker = String::new();
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = trimmed.chars().take(3).collect::<String>();
            if !in_fence {
                in_fence = true;
                fence_marker = marker;
            } else if marker == fence_marker {
                in_fence = false;
                fence_marker.clear();
            }
            continue;
        }
        if in_fence {
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if !(1..=6).contains(&hashes) {
            continue;
        }
        let rest = &trimmed[hashes..];
        if !rest.starts_with(' ') && !rest.starts_with('\t') {
            continue;
        }
        let title = rest.trim().trim_end_matches('#').trim();
        if !title.is_empty() {
            headings.push(OutlineHeading {
                line: idx + 1,
                level: hashes,
                title: title.to_string(),
            });
        }
    }
    headings
}

/// 生成绑定到持久化 `TextViewState` 的 Markdown 预览元素。
///
/// 每个标签页持有独立的 `TextViewState`，切换标签不会重新创建解析状态或短暂丢失
/// 内容高度，从而避免滚动位置被重置。
pub fn preview_element(state: &Entity<TextViewState>) -> TextView {
    TextView::new(state)
}

/// 为大纲条目生成带缩进的展示文本。
pub fn outline_label(heading: &OutlineHeading) -> String {
    let indent = "  ".repeat(heading.level.saturating_sub(1));
    format!("{indent}{}", heading.title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_headings_and_skips_code_fences() {
        let md = "# Title\n\n```rust\n# not a heading\n```\n## Section\n### Sub ###\n#NoSpace\n";
        let outline = extract_outline(md);
        assert_eq!(outline.len(), 3);
        assert_eq!(
            outline[0],
            OutlineHeading {
                line: 1,
                level: 1,
                title: "Title".into()
            }
        );
        assert_eq!(outline[1].line, 6);
        assert_eq!(outline[1].level, 2);
        assert_eq!(outline[2].title, "Sub");
    }
}

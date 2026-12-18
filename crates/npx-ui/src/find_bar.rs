//! 查找/替换条的状态、匹配计算与纯逻辑辅助。

use gpui_kit::component::input::InputState;
use gpui_kit::Entity;
use npx_core::{find_matches, replace_all, MatchRange, ReplaceOutcome, SearchOptions};

/// 查找栏状态；输入框实体常驻，显隐由布尔值控制。
pub struct FindState {
    pub search_input: Entity<InputState>,
    pub replace_input: Entity<InputState>,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub visible: bool,
    /// 当前匹配游标，用于“查找下一个”。
    pub current_index: usize,
    pub status: Option<String>,
}

impl FindState {
    /// 创建查找栏并初始化两个输入框。
    pub fn new(search_input: Entity<InputState>, replace_input: Entity<InputState>) -> Self {
        Self {
            search_input,
            replace_input,
            case_sensitive: false,
            whole_word: false,
            regex: false,
            visible: false,
            current_index: 0,
            status: None,
        }
    }

    /// 当前查找选项。
    pub fn options(&self) -> SearchOptions {
        SearchOptions {
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.regex,
        }
    }

    /// 计算当前文本的匹配列表并更新状态提示。
    pub fn compute_matches(&mut self, text: &str, pattern: &str) -> Vec<MatchRange> {
        match find_matches(text, pattern, &self.options()) {
            Ok(matches) => {
                if pattern.is_empty() {
                    self.status = None;
                } else if matches.is_empty() {
                    self.status = Some("无匹配".into());
                } else {
                    self.status = Some(format!("{} 处匹配", matches.len()));
                }
                if self.current_index >= matches.len() {
                    self.current_index = 0;
                }
                matches
            }
            Err(err) => {
                self.status = Some(format!("正则错误: {err}"));
                Vec::new()
            }
        }
    }

    /// 执行当前文档的全局替换。
    pub fn do_replace_all(
        &mut self,
        text: &str,
        pattern: &str,
        replacement: &str,
    ) -> Option<ReplaceOutcome> {
        match replace_all(text, pattern, replacement, &self.options()) {
            Ok(outcome) => {
                self.status = Some(format!("已替换 {} 处", outcome.count));
                Some(outcome)
            }
            Err(err) => {
                self.status = Some(format!("替换失败: {err}"));
                None
            }
        }
    }
}

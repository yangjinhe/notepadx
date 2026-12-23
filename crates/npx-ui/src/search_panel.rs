//! 文件内搜索面板状态：输入框、选项、异步结果与取消令牌。

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::Entity;
use npx_core::{FileSearchReport, SearchOptions};

/// 目录搜索结果面板的可变状态。
pub struct FileSearchState {
    pub query_input: Entity<InputState>,
    pub include_input: Entity<InputState>,
    pub exclude_input: Entity<InputState>,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    /// 搜索根目录；为空时回退到打开的工作区或活动文件所在目录。
    pub root: Option<PathBuf>,
    pub running: bool,
    pub report: Option<FileSearchReport>,
    pub status: Option<String>,
    pub cancel: Option<Arc<AtomicBool>>,
    /// 侧栏“在文件中搜索”面板是否展开；按需显示，避免侧栏始终堆满区块。
    pub visible: bool,
}

impl FileSearchState {
    /// 使用已创建并常驻的三个输入框构造搜索状态。
    pub fn new(
        query_input: Entity<InputState>,
        include_input: Entity<InputState>,
        exclude_input: Entity<InputState>,
    ) -> Self {
        Self {
            query_input,
            include_input,
            exclude_input,
            case_sensitive: false,
            whole_word: false,
            regex: false,
            root: None,
            running: false,
            report: None,
            status: None,
            cancel: None,
            visible: false,
        }
    }

    /// 当前匹配选项。
    pub fn options(&self) -> SearchOptions {
        SearchOptions {
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.regex,
        }
    }
}

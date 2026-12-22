//! 文件夹工作区状态：只读目录树、展开集合与最近工作区持久化。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 持久化的文件夹工作区状态（最近根目录与展开的目录列表）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FolderSession {
    pub root: Option<PathBuf>,
    #[serde(default)]
    pub expanded: Vec<PathBuf>,
}

/// 目录树中的单个条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

/// 展开后用于渲染的扁平行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRow {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub depth: usize,
}

/// 文件夹工作区内存状态；只读打开与浏览，不执行破坏性写操作。
#[derive(Debug, Clone)]
pub struct FolderState {
    pub root: PathBuf,
    expanded: HashSet<PathBuf>,
    entries: HashMap<PathBuf, Vec<FolderEntry>>,
}

impl FolderState {
    /// 从根目录创建状态，并恢复仍然存在的展开目录。
    pub fn open(root: PathBuf, expanded: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut state = Self {
            root: root.clone(),
            expanded: HashSet::new(),
            entries: HashMap::new(),
        };
        state.load_dir(&root);
        for dir in expanded {
            if dir.starts_with(&root) && dir.is_dir() {
                state.expanded.insert(dir.clone());
                state.load_dir(&dir);
            }
        }
        state
    }

    /// 读取一个目录并缓存条目：目录在前，名称不区分大小写排序。
    fn load_dir(&mut self, dir: &Path) {
        let Ok(read_dir) = fs::read_dir(dir) else {
            self.entries.insert(dir.to_path_buf(), Vec::new());
            return;
        };
        let mut items: Vec<FolderEntry> = read_dir
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                let file_type = entry.file_type().ok()?;
                // 符号链接暂不展开，避免目录循环与越界访问。
                if file_type.is_symlink() {
                    return None;
                }
                Some(FolderEntry {
                    path,
                    name,
                    is_dir: file_type.is_dir(),
                })
            })
            .collect();
        items.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });
        self.entries.insert(dir.to_path_buf(), items);
    }

    /// 刷新根目录与所有展开目录，保留展开集合。
    pub fn refresh(&mut self) {
        self.entries.clear();
        self.load_dir(&self.root.clone());
        let expanded: Vec<PathBuf> = self.expanded.iter().cloned().collect();
        for dir in expanded {
            if dir.is_dir() {
                self.load_dir(&dir);
            } else {
                self.expanded.remove(&dir);
            }
        }
    }

    /// 切换目录展开状态；目录不存在时忽略。
    pub fn toggle_dir(&mut self, dir: &Path) {
        if !dir.is_dir() {
            return;
        }
        if self.expanded.contains(dir) {
            self.expanded.remove(dir);
        } else {
            self.expanded.insert(dir.to_path_buf());
            self.load_dir(dir);
        }
    }

    /// 展开目录（用于定位或恢复状态）。
    pub fn expand_dir(&mut self, dir: &Path) {
        if dir.is_dir() && dir.starts_with(&self.root) {
            self.expanded.insert(dir.to_path_buf());
            self.load_dir(dir);
        }
    }

    /// 判断目录是否已展开。
    pub fn is_expanded(&self, dir: &Path) -> bool {
        self.expanded.contains(dir)
    }

    /// 生成当前可见的扁平行列表（深度用于缩进）。
    pub fn visible_rows(&self) -> Vec<FolderRow> {
        let mut rows = Vec::new();
        self.collect_rows(&self.root, 0, &mut rows);
        rows
    }

    /// 递归收集展开的目录条目；深度上限保护异常目录结构。
    fn collect_rows(&self, dir: &Path, depth: usize, rows: &mut Vec<FolderRow>) {
        if depth > 64 {
            return;
        }
        let Some(entries) = self.entries.get(dir) else {
            return;
        };
        for entry in entries {
            rows.push(FolderRow {
                path: entry.path.clone(),
                name: entry.name.clone(),
                is_dir: entry.is_dir,
                depth,
            });
            if entry.is_dir && self.expanded.contains(&entry.path) {
                self.collect_rows(&entry.path, depth + 1, rows);
            }
        }
    }

    /// 导出可持久化的会话状态。
    pub fn session(&self) -> FolderSession {
        let mut expanded: Vec<PathBuf> = self.expanded.iter().cloned().collect();
        expanded.sort();
        FolderSession {
            root: Some(self.root.clone()),
            expanded,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_dirs_first_and_expands_children() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("b.txt"), "b").unwrap();
        fs::write(dir.path().join("a.txt"), "a").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub").join("inner.txt"), "i").unwrap();

        let mut state = FolderState::open(dir.path().to_path_buf(), Vec::new());
        let rows = state.visible_rows();
        assert_eq!(rows[0].name, "sub");
        assert!(rows[0].is_dir);
        assert!(rows.iter().any(|r| r.name == "a.txt"));

        state.toggle_dir(&dir.path().join("sub"));
        let rows = state.visible_rows();
        let inner = rows.iter().find(|r| r.name == "inner.txt").unwrap();
        assert_eq!(inner.depth, 1);
        state.toggle_dir(&dir.path().join("sub"));
        assert!(!state.visible_rows().iter().any(|r| r.name == "inner.txt"));
    }

    #[test]
    fn refresh_picks_up_new_files_and_roundtrips_session() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        let mut state = FolderState::open(dir.path().to_path_buf(), Vec::new());
        state.toggle_dir(&dir.path().join("sub"));
        fs::write(dir.path().join("new.txt"), "x").unwrap();
        state.refresh();
        assert!(state.visible_rows().iter().any(|r| r.name == "new.txt"));

        let session = state.session();
        let restored = FolderState::open(session.root.unwrap(), session.expanded);
        assert!(restored.is_expanded(&dir.path().join("sub")));
    }
}

//! 会话快照：把未命名草稿、标签顺序、光标/滚动位置原子持久化并在重启后恢复。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use encoding_rs::{Encoding, UTF_8};
use serde::{Deserialize, Serialize};

use crate::document::{
    disk_fingerprint, write_atomic, DiskFingerprint, Document, DocumentId, DocumentStore,
    LineEnding, MarkdownViewMode, SyntaxId,
};
use crate::encoding::{encoding_by_name, encoding_label};
use crate::error::{CoreError, Result};

/// 当前会话清单格式版本。
pub const SESSION_FORMAT_VERSION: u32 = 1;

/// 光标与滚动位置，随会话保存以便恢复现场。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
pub struct CursorState {
    pub line: u32,
    pub column: u32,
    pub scroll_top: f32,
}

/// 单个标签的持久化元信息。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionTabState {
    pub id: DocumentId,
    pub path: Option<PathBuf>,
    pub title: String,
    pub draft_file: String,
    pub encoding: String,
    pub bom: bool,
    pub line_ending: LineEnding,
    pub syntax: SyntaxId,
    /// 旧会话没有该字段时默认启用自动检测。
    #[serde(default = "default_auto_syntax")]
    pub auto_syntax: bool,
    /// 每个标签页独立的 Markdown 视图模式；旧会话默认源码模式。
    #[serde(default)]
    pub markdown_view_mode: MarkdownViewMode,
    pub dirty: bool,
    pub revision: u64,
    pub cursor: CursorState,
    pub disk_fingerprint: Option<DiskFingerprint>,
}

/// 会话字段缺省值：默认启用语言自动检测。
fn default_auto_syntax() -> bool {
    true
}

/// 写入 `<root>/manifest.json` 的清单结构。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionManifest {
    version: u32,
    active: Option<DocumentId>,
    /// 保存时计算的下一个可用未命名编号；仅作兼容信息，恢复时仍按当前标签重新计算。
    next_untitled: u64,
    tabs: Vec<SessionTabState>,
}

/// 从会话快照恢复出的结果。
#[derive(Debug)]
pub struct RestoredSession {
    pub documents: Vec<Document>,
    pub active: Option<DocumentId>,
    /// 按已恢复标签标题重新计算的下一个可用未命名编号。
    pub next_untitled: u64,
    pub cursors: HashMap<DocumentId, CursorState>,
    /// 磁盘文件在会话保存后被外部修改的标签。
    pub external_changes: Vec<DocumentId>,
}

/// 管理会话目录的持久化与加载。
#[derive(Debug, Clone)]
pub struct SessionStore {
    root: PathBuf,
}

impl SessionStore {
    /// 创建指向指定会话目录的存储（目录可暂不存在）。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 会话根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 清单文件路径。
    pub fn manifest_path(&self) -> PathBuf {
        self.root.join("manifest.json")
    }

    /// 草稿目录路径。
    pub fn drafts_dir(&self) -> PathBuf {
        self.root.join("drafts")
    }

    /// 原子保存整份会话：先写全部草稿，再原子替换 manifest。
    pub fn save(
        &self,
        store: &DocumentStore,
        cursors: &HashMap<DocumentId, CursorState>,
    ) -> Result<()> {
        fs::create_dir_all(self.drafts_dir())?;
        let mut tabs = Vec::with_capacity(store.len());
        let mut referenced = HashSet::new();

        for doc in store.iter() {
            let draft_file = format!("{}.txt", doc.id().0);
            let draft_path = self.drafts_dir().join(&draft_file);
            write_atomic(&draft_path, doc.content().as_bytes())?;
            referenced.insert(draft_file.clone());
            tabs.push(SessionTabState {
                id: doc.id(),
                path: doc.path().map(Path::to_path_buf),
                title: doc.title().to_string(),
                draft_file,
                encoding: encoding_label(doc.encoding()).to_string(),
                bom: doc.bom(),
                line_ending: doc.line_ending(),
                syntax: doc.syntax().clone(),
                auto_syntax: doc.is_auto_syntax(),
                markdown_view_mode: doc.markdown_view_mode(),
                dirty: doc.is_dirty(),
                revision: doc.revision(),
                cursor: cursors.get(&doc.id()).copied().unwrap_or_default(),
                disk_fingerprint: doc.disk_fingerprint(),
            });
        }

        let manifest = SessionManifest {
            version: SESSION_FORMAT_VERSION,
            active: store.active_id(),
            next_untitled: store.next_untitled_number(),
            tabs,
        };
        let bytes = serde_json::to_vec_pretty(&manifest)?;
        write_atomic(&self.manifest_path(), &bytes)?;

        // manifest 已提交后再清理孤儿草稿；失败不影响本次保存结果。
        self.cleanup_orphan_drafts(&referenced);
        Ok(())
    }

    /// 加载会话快照；不存在 manifest 时返回 `Ok(None)`。
    ///
    /// 残留 `.tmp` 文件会被直接忽略，从而保证崩溃时上一份有效快照仍可用。
    pub fn load(&self) -> Result<Option<RestoredSession>> {
        let manifest_path = self.manifest_path();
        if !manifest_path.exists() {
            return Ok(None);
        }
        let raw = fs::read(&manifest_path)?;
        let manifest: SessionManifest = serde_json::from_slice(&raw)
            .map_err(|e| CoreError::CorruptSession(format!("manifest.json 无法解析: {e}")))?;
        if manifest.version != SESSION_FORMAT_VERSION {
            return Err(CoreError::CorruptSession(format!(
                "不支持的会话版本 {}（期望 {}）",
                manifest.version, SESSION_FORMAT_VERSION
            )));
        }
        self.validate_draft_names(&manifest)?;

        let mut documents = Vec::new();
        let mut cursors = HashMap::new();
        let mut external_changes = Vec::new();

        for tab in manifest.tabs {
            let draft_path = self.drafts_dir().join(&tab.draft_file);
            let encoding = encoding_by_name(&tab.encoding).unwrap_or(UTF_8);
            let content = if draft_path.exists() {
                fs::read_to_string(&draft_path)?
            } else if let Some(path) = &tab.path {
                // 草稿丢失但磁盘文件还在时退化为重新读取磁盘，避免整个会话恢复失败。
                let bytes = fs::read(path)?;
                let doc = Document::from_bytes(tab.id, Some(path.clone()), &bytes);
                doc.content().to_string()
            } else {
                return Err(CoreError::CorruptSession(format!(
                    "标签 {} 的草稿文件 {} 缺失",
                    tab.id, tab.draft_file
                )));
            };

            if let Some(path) = &tab.path {
                let current = disk_fingerprint(path);
                if current != tab.disk_fingerprint {
                    external_changes.push(tab.id);
                }
            }

            let doc = Document::from_restored_parts(
                tab.id,
                tab.path,
                tab.title,
                content,
                encoding,
                tab.bom,
                tab.line_ending,
                tab.syntax,
                tab.auto_syntax,
                tab.markdown_view_mode,
                tab.dirty,
                tab.revision,
                tab.disk_fingerprint,
            );
            documents.push(doc);
            cursors.insert(tab.id, tab.cursor);
        }

        let ids: HashSet<DocumentId> = documents.iter().map(Document::id).collect();
        let active = manifest.active.filter(|id| ids.contains(id));
        // 根据已恢复的标签标题重新计算下一个可用编号，不信任旧清单中可能持续递增的计数器。
        let mut used_numbers = HashSet::new();
        for doc in &documents {
            if let Some(seq) = doc
                .title()
                .strip_prefix("Untitled-")
                .and_then(|rest| rest.parse::<u64>().ok())
            {
                used_numbers.insert(seq);
            }
        }
        let mut next_untitled = 1u64;
        while used_numbers.contains(&next_untitled) {
            next_untitled = next_untitled.saturating_add(1);
        }
        Ok(Some(RestoredSession {
            documents,
            active,
            next_untitled,
            cursors,
            external_changes,
        }))
    }

    /// 校验 draft_file 仅为文件名，防止损坏/恶意 manifest 引发路径穿越。
    fn validate_draft_names(&self, manifest: &SessionManifest) -> Result<()> {
        for tab in &manifest.tabs {
            let name = &tab.draft_file;
            let path = Path::new(name);
            if name.is_empty()
                || name.contains('/')
                || name.contains('\\')
                || name == ".."
                || path.components().count() != 1
            {
                return Err(CoreError::CorruptSession(format!("非法草稿文件名: {name}")));
            }
        }
        Ok(())
    }

    /// 删除 drafts 目录中不再被清单引用的旧草稿与残留临时文件。
    fn cleanup_orphan_drafts(&self, referenced: &HashSet<String>) {
        let Ok(entries) = fs::read_dir(self.drafts_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_tmp = name.ends_with(".tmp");
            let is_orphan_draft = name.ends_with(".txt") && !referenced.contains(&name);
            if is_tmp || is_orphan_draft {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// 把恢复出的文档装入 `DocumentStore` 并恢复激活标签。
///
/// 未命名编号由 `DocumentStore` 根据已打开标签标题动态计算，无需恢复计数器。
pub fn apply_restored_session(store: &mut DocumentStore, restored: RestoredSession) {
    for doc in restored.documents {
        store.insert(doc);
    }
    if let Some(active) = restored.active {
        store.set_active(active);
    }
}

/// 解析会话中记录的编码名称，作为便捷辅助。
pub fn restored_encoding(name: &str) -> &'static Encoding {
    encoding_by_name(name).unwrap_or(UTF_8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::encode_text;

    #[test]
    fn roundtrip_restores_untitled_and_dirty_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let session_dir = dir.path().join("session");
        let session = SessionStore::new(&session_dir);

        let mut store = DocumentStore::new();
        let untitled_id = store.new_untitled();
        store
            .get_mut(untitled_id)
            .unwrap()
            .set_content("未保存草稿\n第二行");
        let file_path = dir.path().join("sample.txt");
        fs::write(&file_path, "初始内容\n").unwrap();
        let file_id = store.open(&file_path).unwrap();
        store.get_mut(file_id).unwrap().set_content("修改后内容\n");
        store
            .get_mut(untitled_id)
            .unwrap()
            .set_markdown_view_mode(MarkdownViewMode::Preview);
        store
            .get_mut(file_id)
            .unwrap()
            .set_markdown_view_mode(MarkdownViewMode::Split);

        let mut cursors = HashMap::new();
        cursors.insert(
            untitled_id,
            CursorState {
                line: 2,
                column: 3,
                scroll_top: 42.0,
            },
        );
        session.save(&store, &cursors).unwrap();

        let restored = session.load().unwrap().unwrap();
        assert_eq!(restored.documents.len(), 2);
        assert_eq!(restored.active, Some(file_id));
        assert_eq!(restored.next_untitled, 2);
        assert_eq!(restored.cursors[&untitled_id].column, 3);

        let restored_untitled = restored
            .documents
            .iter()
            .find(|d| d.id() == untitled_id)
            .unwrap();
        assert_eq!(restored_untitled.content(), "未保存草稿\n第二行");
        assert_eq!(restored_untitled.title(), "Untitled-1");
        assert!(restored_untitled.is_dirty());
        assert_eq!(
            restored_untitled.markdown_view_mode(),
            MarkdownViewMode::Preview
        );

        let restored_file = restored
            .documents
            .iter()
            .find(|d| d.id() == file_id)
            .unwrap();
        assert_eq!(restored_file.content(), "修改后内容\n");
        // DocumentStore::open 会 canonicalize 路径；macOS 的 /var 与 Windows 的 \\?\ 前缀差异需同样处理。
        let canonical_file = std::fs::canonicalize(&file_path).unwrap();
        assert_eq!(restored_file.path(), Some(canonical_file.as_path()));
        assert!(restored_file.is_dirty());
        assert_eq!(restored_file.markdown_view_mode(), MarkdownViewMode::Split);
    }

    #[test]
    fn leftover_tmp_files_do_not_break_previous_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let session = SessionStore::new(dir.path().join("session"));
        let mut store = DocumentStore::new();
        let id = store.new_untitled();
        store.get_mut(id).unwrap().set_content("有效快照");
        session.save(&store, &HashMap::new()).unwrap();

        // 模拟写到一半崩溃：留下损坏的 manifest.json.tmp 与草稿 .tmp。
        fs::write(
            session.manifest_path().with_extension("json.tmp"),
            b"{broken",
        )
        .unwrap();
        fs::write(
            session.drafts_dir().join(format!("{}.txt.tmp", id.0)),
            b"partial",
        )
        .unwrap();

        let restored = session.load().unwrap().unwrap();
        assert_eq!(restored.documents.len(), 1);
        assert_eq!(restored.documents[0].content(), "有效快照");
    }

    #[test]
    fn detects_external_disk_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("external.txt");
        fs::write(&path, "v1\n").unwrap();
        let session = SessionStore::new(dir.path().join("session"));
        let mut store = DocumentStore::new();
        let id = store.open(&path).unwrap();
        store.get_mut(id).unwrap().set_content("local edit\n");
        session.save(&store, &HashMap::new()).unwrap();

        // 会话保存后磁盘被外部程序改写。
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&path, "v2 changed externally\n").unwrap();

        let restored = session.load().unwrap().unwrap();
        assert!(restored.external_changes.contains(&id));
        assert_eq!(restored.documents[0].content(), "local edit\n");
    }

    #[test]
    fn corrupt_manifest_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let session = SessionStore::new(dir.path());
        fs::create_dir_all(session.root()).unwrap();
        fs::write(session.manifest_path(), b"not json").unwrap();
        assert!(matches!(session.load(), Err(CoreError::CorruptSession(_))));
    }

    #[test]
    fn encoding_roundtrip_through_session() {
        let dir = tempfile::tempdir().unwrap();
        let session = SessionStore::new(dir.path().join("session"));
        let path = dir.path().join("utf16.txt");
        let bytes = encode_text("UTF-16 文本\r\n", encoding_rs::UTF_16LE, true);
        fs::write(&path, bytes).unwrap();
        let mut store = DocumentStore::new();
        store.open(&path).unwrap();
        session.save(&store, &HashMap::new()).unwrap();
        let restored = session.load().unwrap().unwrap();
        let doc = &restored.documents[0];
        assert_eq!(doc.encoding(), encoding_rs::UTF_16LE);
        assert!(doc.bom());
        assert_eq!(doc.line_ending(), LineEnding::CrLf);
        assert_eq!(doc.content(), "UTF-16 文本\n");
    }
    #[test]
    fn restore_recomputes_next_untitled_from_open_titles() {
        let dir = tempfile::tempdir().unwrap();
        let session = SessionStore::new(dir.path().join("session"));
        let mut store = DocumentStore::new();
        let first = store.new_untitled();
        let second = store.new_untitled();
        store.close(first);
        assert_eq!(store.next_untitled_number(), 1);
        session.save(&store, &HashMap::new()).unwrap();
        let restored = session.load().unwrap().unwrap();
        assert_eq!(restored.next_untitled, 1);
        assert_eq!(restored.documents.len(), 1);
        assert_eq!(restored.documents[0].id(), second);
        assert_eq!(restored.documents[0].title(), "Untitled-2");
        let mut restored_store = DocumentStore::new();
        apply_restored_session(&mut restored_store, restored);
        let next = restored_store.new_untitled();
        assert_eq!(restored_store.get(next).unwrap().title(), "Untitled-1");
    }
}

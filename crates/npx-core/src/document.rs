//! 文档模型与多标签仓库：内容统一以 LF 保存在内存，保存时再按目标编码与 EOL 输出。

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use encoding_rs::{Encoding, UTF_8};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::encoding::{decode_bytes, detect_encoding, encode_text, has_bom_for_encoding};
use crate::error::{CoreError, Result};

/// 文档唯一标识，未命名草稿也拥有稳定 ID 以便会话恢复。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DocumentId(pub Uuid);

impl DocumentId {
    /// 生成新的随机文档 ID。
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    /// 从 UUID 构造。
    pub fn from_uuid(uuid: Uuid) -> Self {
        Self(uuid)
    }
}

impl Default for DocumentId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for DocumentId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::str::FromStr for DocumentId {
    type Err = uuid::Error;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Ok(Self(Uuid::parse_str(s)?))
    }
}

/// 换行符类型；内存中始终规范为 LF，保存时转换。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    /// 返回易读标签，用于状态栏和会话清单。
    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }

    /// 解析 `lf` / `crlf` / `cr` 文本。
    pub fn from_label(label: &str) -> Option<Self> {
        match label.trim().to_ascii_lowercase().as_str() {
            "lf" | "unix" => Some(Self::Lf),
            "crlf" | "dos" | "windows" => Some(Self::CrLf),
            "cr" | "mac" => Some(Self::Cr),
            _ => None,
        }
    }

    /// 探测文本中的主导换行符；无换行时默认 LF。
    pub fn detect(text: &str) -> Self {
        let mut crlf = 0usize;
        let mut lf = 0usize;
        let mut cr = 0usize;
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        crlf += 1;
                        i += 1;
                    } else {
                        cr += 1;
                    }
                }
                b'\n' => lf += 1,
                _ => {}
            }
            i += 1;
        }
        if crlf >= lf && crlf >= cr && crlf > 0 {
            Self::CrLf
        } else if cr > lf && cr > 0 {
            Self::Cr
        } else {
            Self::Lf
        }
    }

    /// 把任意换行风格统一成 LF。
    pub fn to_lf(text: &str) -> Cow<'_, str> {
        if !text.contains('\r') {
            return Cow::Borrowed(text);
        }
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    }

    /// 把内存中的 LF 文本转换为目标换行风格。
    pub fn apply(self, lf_text: &str) -> String {
        match self {
            Self::Lf => lf_text.to_string(),
            Self::CrLf => lf_text.replace('\n', "\r\n"),
            Self::Cr => lf_text.replace('\n', "\r"),
        }
    }
}

pub use crate::language::{MarkdownViewMode, SyntaxId, LANGUAGE_OPTIONS};

/// 磁盘文件指纹，用于会话恢复时检测外部修改。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskFingerprint {
    pub modified_ms: Option<u64>,
    pub size: u64,
}

/// 计算文件当前指纹；文件不存在时返回 `None`。
pub fn disk_fingerprint(path: &Path) -> Option<DiskFingerprint> {
    let meta = fs::metadata(path).ok()?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    Some(DiskFingerprint {
        modified_ms,
        size: meta.len(),
    })
}

/// 单个标签页的完整文档状态。
#[derive(Debug, Clone)]
pub struct Document {
    id: DocumentId,
    path: Option<PathBuf>,
    title: String,
    /// 始终以 LF 规范化的文本内容，保证跨平台偏移稳定。
    content: String,
    encoding: &'static Encoding,
    bom: bool,
    line_ending: LineEnding,
    syntax: SyntaxId,
    /// 是否处于“自动检测语言”模式；手动选择语言后关闭，选择自动检测后重新开启。
    auto_syntax: bool,
    /// 当前标签页的 Markdown 视图模式；每个标签页独立保存。
    markdown_view_mode: MarkdownViewMode,
    dirty: bool,
    /// 每次内容/编码/EOL 变化递增，供插件异步写回做乐观锁校验。
    revision: u64,
    saved_revision: u64,
    disk_fingerprint: Option<DiskFingerprint>,
}

impl Document {
    /// 创建新的未命名草稿，标题使用 `Untitled-N`。
    pub fn new_untitled(seq: u64) -> Self {
        Self {
            id: DocumentId::new(),
            path: None,
            title: format!("Untitled-{seq}"),
            content: String::new(),
            encoding: UTF_8,
            bom: false,
            line_ending: LineEnding::Lf,
            syntax: SyntaxId::PlainText,
            auto_syntax: true,
            markdown_view_mode: MarkdownViewMode::Source,
            dirty: false,
            revision: 0,
            saved_revision: 0,
            disk_fingerprint: None,
        }
    }

    /// 从磁盘字节流解码并构造文档，自动探测编码与换行符。
    pub fn from_bytes(id: DocumentId, path: Option<PathBuf>, bytes: &[u8]) -> Self {
        let detected = detect_encoding(bytes);
        let (decoded, _) = decode_bytes(bytes, detected.encoding, detected.bom);
        let line_ending = LineEnding::detect(&decoded);
        let content = LineEnding::to_lf(&decoded).into_owned();
        let title = path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into());
        let syntax = SyntaxId::detect(path.as_deref(), &content);
        let fingerprint = path.as_deref().and_then(disk_fingerprint);
        Self {
            id,
            path,
            title,
            content,
            encoding: detected.encoding,
            bom: detected.bom,
            line_ending,
            syntax,
            auto_syntax: true,
            markdown_view_mode: MarkdownViewMode::Source,
            dirty: false,
            revision: 0,
            saved_revision: 0,
            disk_fingerprint: fingerprint,
        }
    }

    /// 从会话快照恢复文档；保持原始 revision 以免恢复后立即触发冲突误判。
    #[allow(clippy::too_many_arguments)]
    pub fn from_restored_parts(
        id: DocumentId,
        path: Option<PathBuf>,
        title: String,
        content_lf: String,
        encoding: &'static Encoding,
        bom: bool,
        line_ending: LineEnding,
        syntax: SyntaxId,
        auto_syntax: bool,
        markdown_view_mode: MarkdownViewMode,
        dirty: bool,
        revision: u64,
        disk_fingerprint: Option<DiskFingerprint>,
    ) -> Self {
        let syntax = if auto_syntax {
            SyntaxId::detect(path.as_deref(), &content_lf)
        } else {
            syntax
        };
        Self {
            id,
            path,
            title,
            content: content_lf,
            encoding,
            bom,
            line_ending,
            syntax,
            auto_syntax,
            markdown_view_mode,
            dirty,
            revision,
            saved_revision: if dirty {
                revision.saturating_sub(1)
            } else {
                revision
            },
            disk_fingerprint,
        }
    }

    /// 文档 ID。
    pub fn id(&self) -> DocumentId {
        self.id
    }

    /// 磁盘路径；未命名草稿为 `None`。
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// 标签页标题。
    pub fn title(&self) -> &str {
        &self.title
    }

    /// 修改标签页显示标题（用于插件新建标签页时指定标题）。
    pub fn set_title(&mut self, title: impl Into<String>) {
        self.title = title.into();
    }

    /// 内存中的 LF 规范化内容。
    pub fn content(&self) -> &str {
        &self.content
    }

    /// 当前编码。
    pub fn encoding(&self) -> &'static Encoding {
        self.encoding
    }

    /// 是否写入 BOM。
    pub fn bom(&self) -> bool {
        self.bom
    }

    /// 当前换行符设置。
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// 语法标识。
    pub fn syntax(&self) -> &SyntaxId {
        &self.syntax
    }

    /// 当前是否启用语言自动检测。
    pub fn is_auto_syntax(&self) -> bool {
        self.auto_syntax
    }

    /// 是否存在未保存修改。
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 当前乐观锁版本号。
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// 最近一次保存对应的版本号。
    pub fn saved_revision(&self) -> u64 {
        self.saved_revision
    }

    /// 最近一次保存/加载时记录的磁盘指纹。
    pub fn disk_fingerprint(&self) -> Option<DiskFingerprint> {
        self.disk_fingerprint
    }

    /// 更新内存文本；内容未变化时不递增版本号也不标脏。
    pub fn set_content(&mut self, new_content: impl Into<String>) -> u64 {
        let new_content = new_content.into();
        if new_content != self.content {
            self.content = LineEnding::to_lf(&new_content).into_owned();
            self.dirty = true;
            self.revision = self.revision.saturating_add(1);
            if self.auto_syntax {
                self.syntax = SyntaxId::detect(self.path.as_deref(), &self.content);
            }
        }
        self.revision
    }

    /// 仅当版本号匹配时才覆盖内容，用于异步插件写回防止覆盖用户输入。
    pub fn apply_if_revision(
        &mut self,
        expected: u64,
        new_content: impl Into<String>,
    ) -> Result<u64> {
        if expected != self.revision {
            return Err(CoreError::RevisionConflict {
                expected,
                actual: self.revision,
            });
        }
        Ok(self.set_content(new_content))
    }

    /// 修改换行符设置，按需标脏并递增 revision。
    pub fn set_line_ending(&mut self, line_ending: LineEnding) {
        if self.line_ending != line_ending {
            self.line_ending = line_ending;
            self.dirty = true;
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// 转换保存编码（文本内容保持不变，下次保存按新编码写出）。
    pub fn convert_to_encoding(&mut self, encoding: &'static Encoding, bom: bool) {
        if self.encoding != encoding || self.bom != bom {
            self.encoding = encoding;
            self.bom = bom;
            self.dirty = true;
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// 重新以指定编码解码磁盘文件，不改动磁盘字节。
    pub fn reopen_with_encoding(&mut self, encoding: &'static Encoding) -> Result<()> {
        let path = self.path.as_ref().ok_or(CoreError::UnnamedDocument)?;
        let bytes = fs::read(path)?;
        let bom = has_bom_for_encoding(&bytes, encoding);
        let (decoded, _) = decode_bytes(&bytes, encoding, bom);
        self.content = LineEnding::to_lf(&decoded).into_owned();
        self.encoding = encoding;
        self.bom = bom;
        self.dirty = false;
        self.revision = self.revision.saturating_add(1);
        self.saved_revision = self.revision;
        if self.auto_syntax {
            self.syntax = SyntaxId::detect(self.path.as_deref(), &self.content);
        }
        self.disk_fingerprint = disk_fingerprint(path);
        Ok(())
    }

    /// 从磁盘重新读取并解码当前文件，丢弃未保存更改并刷新指纹。
    ///
    /// 用于外部文件修改后的“重新加载”操作；会重新探测编码与换行符。
    pub fn reload_from_disk(&mut self) -> Result<()> {
        let path = self.path.clone().ok_or(CoreError::UnnamedDocument)?;
        let bytes = fs::read(&path)?;
        let detected = detect_encoding(&bytes);
        let (decoded, _) = decode_bytes(&bytes, detected.encoding, detected.bom);
        self.content = LineEnding::to_lf(&decoded).into_owned();
        self.encoding = detected.encoding;
        self.bom = detected.bom;
        self.line_ending = LineEnding::detect(&decoded);
        self.dirty = false;
        self.revision = self.revision.saturating_add(1);
        self.saved_revision = self.revision;
        if self.auto_syntax {
            self.syntax = SyntaxId::detect(self.path.as_deref(), &self.content);
        }
        self.disk_fingerprint = disk_fingerprint(&path);
        Ok(())
    }

    /// 以干净状态指定换行符，用于命令行强制 EOL 打开而不把文档标记为已修改。
    pub fn set_initial_line_ending(&mut self, line_ending: LineEnding) {
        self.line_ending = line_ending;
    }

    /// 手动切换语法高亮；不改变脏状态，并关闭自动检测以免后续输入覆盖选择。
    pub fn set_syntax(&mut self, syntax: SyntaxId) {
        self.syntax = syntax;
        self.auto_syntax = false;
    }

    /// 开启语言自动检测并按当前路径/内容立即重新推断语法。
    pub fn enable_auto_syntax(&mut self) -> SyntaxId {
        self.auto_syntax = true;
        self.syntax = SyntaxId::detect(self.path.as_deref(), &self.content);
        self.syntax.clone()
    }

    /// 当前标签页的 Markdown 视图模式。
    pub fn markdown_view_mode(&self) -> MarkdownViewMode {
        self.markdown_view_mode
    }

    /// 设置当前标签页的 Markdown 视图模式（仅视图状态，不影响内容和脏状态）。
    pub fn set_markdown_view_mode(&mut self, mode: MarkdownViewMode) {
        self.markdown_view_mode = mode;
    }

    /// 生成待写入磁盘的字节（应用当前 EOL 与编码/BOM）。
    pub fn encode_for_save(&self) -> Vec<u8> {
        let with_eol = self.line_ending.apply(&self.content);
        encode_text(&with_eol, self.encoding, self.bom)
    }

    /// 保存到已有路径；未绑定路径时返回错误。
    pub fn save(&mut self) -> Result<()> {
        let path = self.path.clone().ok_or(CoreError::UnnamedDocument)?;
        self.save_as(path)
    }

    /// 另存到指定路径，原子写入磁盘并更新标题、路径与脏状态。
    pub fn save_as(&mut self, path: impl Into<PathBuf>) -> Result<()> {
        let path = path.into();
        let bytes = self.encode_for_save();
        write_atomic(&path, &bytes)?;
        self.title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into());
        self.path = Some(path.clone());
        self.dirty = false;
        self.saved_revision = self.revision;
        self.disk_fingerprint = disk_fingerprint(&path);
        if self.auto_syntax {
            self.syntax = SyntaxId::detect(Some(&path), &self.content);
        }
        Ok(())
    }
}

/// 原子写入：先完整写入同目录临时文件并 `sync_all`，再 rename 覆盖目标。
///
/// 进程在写入中途崩溃时最多留下 `.tmp` 文件，不会破坏上一份有效内容。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);
    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    // Windows 上 rename 覆盖已存在文件在标准库实现中会使用 replace 语义。
    fs::rename(&tmp_path, path)?;
    Ok(())
}

/// 多标签文档仓库，维护打开顺序与当前激活标签。
#[derive(Debug, Default, Clone)]
pub struct DocumentStore {
    documents: HashMap<DocumentId, Document>,
    order: Vec<DocumentId>,
    active: Option<DocumentId>,
}

impl DocumentStore {
    /// 创建空仓库。
    pub fn new() -> Self {
        Self::default()
    }

    /// 新建未命名草稿并设为当前激活标签。
    ///
    /// 编号复用当前已打开标签中未占用的最小正整数，关闭后的编号可被重新使用。
    pub fn new_untitled(&mut self) -> DocumentId {
        let seq = self.next_untitled_number();
        let doc = Document::new_untitled(seq);
        let id = doc.id();
        self.insert(doc);
        self.active = Some(id);
        id
    }

    /// 计算下一个可用的 `Untitled-N` 编号：避免与当前打开的任何标签标题冲突。
    pub fn next_untitled_number(&self) -> u64 {
        let mut used = std::collections::HashSet::new();
        for doc in self.documents.values() {
            if let Some(seq) = doc
                .title()
                .strip_prefix("Untitled-")
                .and_then(|rest| rest.parse::<u64>().ok())
            {
                used.insert(seq);
            }
        }
        let mut candidate = 1u64;
        while used.contains(&candidate) {
            candidate = candidate.saturating_add(1);
        }
        candidate
    }

    /// 插入已构造文档并激活。
    pub fn insert(&mut self, doc: Document) {
        let id = doc.id();
        self.documents.insert(id, doc);
        if !self.order.contains(&id) {
            self.order.push(id);
        }
        self.active = Some(id);
    }

    /// 打开磁盘文件；若同一路径已打开则直接激活已有标签。
    pub fn open(&mut self, path: impl AsRef<Path>) -> Result<DocumentId> {
        let path = path.as_ref();
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(existing) = self
            .documents
            .values()
            .find(|d| d.path.as_deref() == Some(canonical.as_path()))
        {
            self.active = Some(existing.id());
            return Ok(existing.id());
        }
        let bytes = fs::read(&canonical)?;
        let id = DocumentId::new();
        let doc = Document::from_bytes(id, Some(canonical), &bytes);
        self.insert(doc);
        Ok(id)
    }

    /// 按 ID 不可变读取文档。
    pub fn get(&self, id: DocumentId) -> Option<&Document> {
        self.documents.get(&id)
    }

    /// 按 ID 可变读取文档。
    pub fn get_mut(&mut self, id: DocumentId) -> Option<&mut Document> {
        self.documents.get_mut(&id)
    }

    /// 当前激活标签 ID。
    pub fn active_id(&self) -> Option<DocumentId> {
        self.active
    }

    /// 切换当前激活标签；不存在时忽略。
    pub fn set_active(&mut self, id: DocumentId) {
        if self.documents.contains_key(&id) {
            self.active = Some(id);
        }
    }

    /// 当前激活文档引用。
    pub fn active(&self) -> Option<&Document> {
        self.active.and_then(|id| self.documents.get(&id))
    }

    /// 当前激活文档可变引用。
    pub fn active_mut(&mut self) -> Option<&mut Document> {
        let id = self.active?;
        self.documents.get_mut(&id)
    }

    /// 按标签顺序返回 ID 列表。
    pub fn order(&self) -> &[DocumentId] {
        &self.order
    }

    /// 按标签顺序遍历文档。
    pub fn iter(&self) -> impl Iterator<Item = &Document> {
        self.order.iter().filter_map(|id| self.documents.get(id))
    }

    /// 文档数量。
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// 是否没有任何文档。
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// 关闭标签并返回被移除的文档；若关闭的是激活标签则激活相邻标签。
    pub fn close(&mut self, id: DocumentId) -> Option<Document> {
        let pos = self.order.iter().position(|&x| x == id)?;
        self.order.remove(pos);
        let removed = self.documents.remove(&id);
        if self.active == Some(id) {
            self.active = if self.order.is_empty() {
                None
            } else {
                Some(self.order[pos.min(self.order.len() - 1)])
            };
        }
        removed
    }

    /// 将指定标签移动到新的顺序位置（越界会被夹到末尾）。
    ///
    /// 拖动排序只影响标签顺序，不改变当前激活标签或文档内容。
    pub fn move_document(&mut self, id: DocumentId, to_index: usize) -> bool {
        if !self.documents.contains_key(&id) {
            return false;
        }
        let Some(from_index) = self.order.iter().position(|x| *x == id) else {
            return false;
        };
        self.order.remove(from_index);
        let insert_at = to_index.min(self.order.len());
        self.order.insert(insert_at, id);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::encoding_by_name;

    #[test]
    fn line_ending_detection_and_apply() {
        assert_eq!(LineEnding::detect("a\nb\n"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("a\r\nb\r\n"), LineEnding::CrLf);
        assert_eq!(LineEnding::detect("a\rb\r"), LineEnding::Cr);
        assert_eq!(LineEnding::detect("no newline"), LineEnding::Lf);
        assert_eq!(LineEnding::CrLf.apply("a\nb"), "a\r\nb");
        assert_eq!(LineEnding::to_lf("a\r\nb\rc"), "a\nb\nc");
    }

    #[test]
    fn revision_optimistic_lock() {
        let mut doc = Document::new_untitled(1);
        assert_eq!(doc.revision(), 0);
        let rev = doc.set_content("hello");
        assert_eq!(rev, 1);
        assert_eq!(doc.apply_if_revision(1, "world").unwrap(), 2);
        assert!(matches!(
            doc.apply_if_revision(1, "stale"),
            Err(CoreError::RevisionConflict {
                expected: 1,
                actual: 2
            })
        ));
        assert_eq!(doc.content(), "world");
    }

    #[test]
    fn open_save_preserves_gbk_and_crlf() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gbk.txt");
        let gbk = encoding_by_name("gbk").unwrap();
        let original = "第一行\r\n第二行\r\n";
        fs::write(&path, encode_text(original, gbk, false)).unwrap();

        let mut store = DocumentStore::new();
        let id = store.open(&path).unwrap();
        let doc = store.get(id).unwrap();
        assert_eq!(doc.encoding(), gbk);
        assert_eq!(doc.line_ending(), LineEnding::CrLf);
        assert_eq!(doc.content(), "第一行\n第二行\n");
        assert!(!doc.is_dirty());

        let mut doc = store.close(id).unwrap();
        doc.set_content("第一行\n第二行改\n");
        doc.save().unwrap();
        let bytes = fs::read(&path).unwrap();
        let (decoded, had_errors) = decode_bytes(&bytes, gbk, false);
        assert!(!had_errors);
        assert_eq!(decoded, "第一行\r\n第二行改\r\n");
    }

    #[test]
    fn reopen_with_encoding_decodes_without_changing_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.txt");
        let gbk = encoding_by_name("gbk").unwrap();
        let bytes = encode_text("中文", gbk, false);
        fs::write(&path, &bytes).unwrap();
        let mut doc = Document::from_bytes(DocumentId::new(), Some(path.clone()), &bytes);
        // 强制先用 UTF-8 误解码，再重新以 GBK 打开。
        doc.reopen_with_encoding(gbk).unwrap();
        assert_eq!(doc.content(), "中文");
        assert_eq!(doc.encoding(), gbk);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!doc.is_dirty());
    }

    #[test]
    fn move_document_reorders_tabs() {
        let mut store = DocumentStore::new();
        let a = store.new_untitled();
        let b = store.new_untitled();
        let c = store.new_untitled();
        store.set_active(b);
        assert!(store.move_document(a, 2));
        assert_eq!(store.order(), &[b, c, a]);
        assert_eq!(store.active_id(), Some(b));
        assert!(store.move_document(c, 0));
        assert_eq!(store.order(), &[c, b, a]);
        assert!(!store.move_document(DocumentId::new(), 1));
    }

    #[test]
    fn untitled_numbering_reuses_smallest_available_slot() {
        let mut store = DocumentStore::new();
        let first = store.new_untitled();
        let second = store.new_untitled();
        let third = store.new_untitled();
        assert_eq!(store.get(first).unwrap().title(), "Untitled-1");
        assert_eq!(store.get(second).unwrap().title(), "Untitled-2");
        assert_eq!(store.get(third).unwrap().title(), "Untitled-3");

        // 关闭中间标签后，新标签复用最小空缺编号 2。
        store.close(second);
        let reused = store.new_untitled();
        assert_eq!(store.get(reused).unwrap().title(), "Untitled-2");

        // 关闭剩余全部未命名标签后从 1 重新开始。
        store.close(first);
        store.close(third);
        store.close(reused);
        let fresh = store.new_untitled();
        assert_eq!(store.get(fresh).unwrap().title(), "Untitled-1");

        // 已打开文件即使标题类似 Untitled-N 也不占用编号。
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.txt");
        fs::write(&path, "x").unwrap();
        store.open(&path).unwrap();
        let next = store.new_untitled();
        assert_eq!(store.get(next).unwrap().title(), "Untitled-2");
    }

    #[test]
    fn syntax_detection() {
        assert_eq!(SyntaxId::from_path(Path::new("a.json")), SyntaxId::Json);
        assert_eq!(
            SyntaxId::detect(None, "#!/usr/bin/env python3\nprint(1)"),
            SyntaxId::Python
        );
        assert_eq!(SyntaxId::detect(None, "{\"a\": 1}"), SyntaxId::Json);
        assert_eq!(SyntaxId::detect(None, "just text"), SyntaxId::PlainText);
        // 未知扩展名也应按内容识别，而不是直接当作 Other。
        assert_eq!(
            SyntaxId::detect(Some(Path::new("notes.log")), "{\"a\": 1}"),
            SyntaxId::Json
        );
        assert_eq!(
            SyntaxId::detect(Some(Path::new("notes.log")), "<!DOCTYPE html><html></html>"),
            SyntaxId::Html
        );
        assert_eq!(SyntaxId::from_path(Path::new("main.cpp")), SyntaxId::Cpp);
        assert_eq!(
            SyntaxId::from_path(Path::new("Program.cs")),
            SyntaxId::CSharp
        );
        assert_eq!(
            SyntaxId::from_path(Path::new("CMakeLists.txt")),
            SyntaxId::Cmake
        );
        assert_eq!(SyntaxId::from_path(Path::new("Makefile")), SyntaxId::Make);
        assert_eq!(SyntaxId::from_path(Path::new("App.tsx")), SyntaxId::Tsx);
        assert_eq!(
            SyntaxId::from_path(Path::new("schema.graphql")),
            SyntaxId::GraphQl
        );
        assert_eq!(
            SyntaxId::detect(None, "#!/usr/bin/env ruby\nputs 1"),
            SyntaxId::Ruby
        );
        assert_eq!(SyntaxId::from_label("C++"), SyntaxId::Cpp);
        assert_eq!(SyntaxId::from_label("Makefile"), SyntaxId::Make);
    }

    #[test]
    fn language_options_are_sorted_unique_and_parseable() {
        let mut previous = String::new();
        let mut seen = std::collections::HashSet::new();
        for (id, label) in LANGUAGE_OPTIONS {
            assert!(seen.insert(*id), "duplicate command id: {id}");
            let key = id.strip_prefix("syntax.").unwrap();
            assert_eq!(SyntaxId::from_label(key).label(), *label);
            let lower = label.to_ascii_lowercase();
            assert!(
                lower >= previous,
                "{label} should be sorted after {previous}"
            );
            previous = lower;
        }
    }

    #[test]
    fn markdown_view_mode_is_per_document() {
        let mut first = Document::new_untitled(1);
        let mut second = Document::new_untitled(2);
        assert_eq!(first.markdown_view_mode(), MarkdownViewMode::Source);
        first.set_markdown_view_mode(MarkdownViewMode::Preview);
        second.set_markdown_view_mode(MarkdownViewMode::Split);
        assert_eq!(first.markdown_view_mode(), MarkdownViewMode::Preview);
        assert_eq!(second.markdown_view_mode(), MarkdownViewMode::Split);
        assert!(!first.is_dirty());
    }

    #[test]
    fn auto_syntax_follows_content_until_manual_override() {
        let mut doc = Document::new_untitled(1);
        assert!(doc.is_auto_syntax());
        doc.set_content("{\"a\": 1}");
        assert_eq!(doc.syntax(), &SyntaxId::Json);

        doc.set_syntax(SyntaxId::Python);
        assert!(!doc.is_auto_syntax());
        doc.set_content("[1, 2]");
        assert_eq!(doc.syntax(), &SyntaxId::Python);

        assert_eq!(doc.enable_auto_syntax(), SyntaxId::Json);
        assert!(doc.is_auto_syntax());
    }
    #[test]
    fn reload_from_disk_picks_up_external_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("watch.txt");
        fs::write(&path, "old\n").unwrap();
        let mut store = DocumentStore::new();
        let id = store.open(&path).unwrap();
        let doc = store.get_mut(id).unwrap();
        doc.set_content("dirty local\n");
        assert!(doc.is_dirty());
        fs::write(&path, "new external\n").unwrap();
        doc.reload_from_disk().unwrap();
        assert_eq!(doc.content(), "new external\n");
        assert!(!doc.is_dirty());
        assert_eq!(doc.saved_revision(), doc.revision());
        assert_eq!(
            doc.disk_fingerprint(),
            crate::document::disk_fingerprint(&path)
        );
    }
}

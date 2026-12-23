//! UI 无关的领域核心：文档模型、编码、会话快照、Diff、文本加工与命令注册表。

pub mod command;
pub mod diff;
pub mod document;
pub mod encoding;
pub mod error;
pub mod hash;
pub mod html_format;
pub mod language;
pub mod search;
pub mod session;
pub mod workbench;

pub use command::{CommandDescriptor, CommandRegistry, CommandSource};
pub use diff::{
    diff_documents, diff_texts, DiffResult, DiffRow, DiffStats, InlineSegment, LineChange,
    SegmentKind,
};
pub use document::{
    Document, DocumentId, DocumentStore, LineEnding, MarkdownViewMode, SyntaxId, LANGUAGE_OPTIONS,
};
pub use encoding::{
    decode_bytes, detect_encoding, encode_text, encoding_by_name, encoding_label,
    has_bom_for_encoding, DetectedEncoding,
};
pub use error::{CoreError, Result};
pub use hash::{hash_bytes, hash_text, HashAlgorithm};
pub use html_format::format_html;
pub use search::{
    glob_matches, parse_glob_list, search_files, FileSearchMatch, FileSearchOptions,
    FileSearchReport,
};
pub use session::{
    CursorState, RestoredSession, SessionStore, SessionTabState, SESSION_FORMAT_VERSION,
};
pub use workbench::{
    base64_decode, base64_encode, convert_radix, decode_jwt, dedupe_lines, find_matches,
    format_json, format_toml, format_xml, format_yaml, generate_uuid_v4, hex_decode, hex_encode,
    json_to_toml, json_to_yaml, remove_empty_lines, replace_all, sort_lines, toml_to_json,
    trim_trailing_whitespace, url_decode, url_encode, validate_json, yaml_to_json, MatchRange,
    ReplaceOutcome, SearchOptions, SortOptions,
};

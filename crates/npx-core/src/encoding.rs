//! 编码探测、解码与编码输出，封装 `chardetng` + `encoding_rs`。

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8};

use crate::error::{CoreError, Result};

/// 编码探测结果，包含实际编码与是否带 BOM。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedEncoding {
    pub encoding: &'static Encoding,
    pub bom: bool,
}

/// 根据 BOM 与统计特征探测字节流编码。
///
/// 先识别显式 BOM，避免 `chardetng` 对短文本误判；无 BOM 时再交给统计检测器。
pub fn detect_encoding(bytes: &[u8]) -> DetectedEncoding {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return DetectedEncoding {
            encoding: UTF_8,
            bom: true,
        };
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return DetectedEncoding {
            encoding: UTF_16LE,
            bom: true,
        };
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return DetectedEncoding {
            encoding: UTF_16BE,
            bom: true,
        };
    }

    // 空文件默认按 UTF-8 处理，新建空文件时最符合直觉。
    if bytes.is_empty() {
        return DetectedEncoding {
            encoding: UTF_8,
            bom: false,
        };
    }

    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let encoding = detector.guess(None, Utf8Detection::Allow);
    DetectedEncoding {
        encoding,
        bom: false,
    }
}

/// 判断给定字节流在指定编码下是否带有对应 BOM。
pub fn has_bom_for_encoding(bytes: &[u8], encoding: &'static Encoding) -> bool {
    let prefix = bom_bytes(encoding);
    !prefix.is_empty() && bytes.starts_with(prefix)
}

/// 返回某编码对应的 BOM 字节；无 BOM 概念的编码返回空切片。
pub fn bom_bytes(encoding: &'static Encoding) -> &'static [u8] {
    if encoding == UTF_8 {
        &[0xEF, 0xBB, 0xBF]
    } else if encoding == UTF_16LE {
        &[0xFF, 0xFE]
    } else if encoding == UTF_16BE {
        &[0xFE, 0xFF]
    } else {
        &[]
    }
}

/// 按指定编码解码字节流，并按 `bom` 决定是否剥离 BOM 前缀。
///
/// 返回 `(文本, 是否存在替换字符)`；非法字节由 `encoding_rs` 替换为 U+FFFD，不 panic。
pub fn decode_bytes(bytes: &[u8], encoding: &'static Encoding, bom: bool) -> (String, bool) {
    let raw = if bom {
        let prefix = bom_bytes(encoding);
        bytes.strip_prefix(prefix).unwrap_or(bytes)
    } else {
        bytes
    };
    let (decoded, had_errors) = encoding.decode_without_bom_handling(raw);
    (decoded.into_owned(), had_errors)
}

/// 按指定编码输出文本字节，并按 `bom` 追加 BOM。
///
/// UTF-16 需要手动补 BOM，因为 `encoding_rs::encode` 不会自动写入 BOM。
pub fn encode_text(text: &str, encoding: &'static Encoding, bom: bool) -> Vec<u8> {
    // encoding_rs 的 `encode` 不支持 UTF-16 输出（会退回 UTF-8），因此 UTF-16 手动编码。
    if encoding == UTF_16LE || encoding == UTF_16BE {
        let bom_len = if bom { 2 } else { 0 };
        let mut out = Vec::with_capacity(bom_len + text.len() * 2);
        if bom {
            out.extend_from_slice(bom_bytes(encoding));
        }
        for unit in text.encode_utf16() {
            if encoding == UTF_16LE {
                out.extend_from_slice(&unit.to_le_bytes());
            } else {
                out.extend_from_slice(&unit.to_be_bytes());
            }
        }
        return out;
    }
    let (encoded, _, _) = encoding.encode(text);
    let mut out = Vec::with_capacity(encoded.len() + bom_bytes(encoding).len());
    if bom {
        out.extend_from_slice(bom_bytes(encoding));
    }
    out.extend_from_slice(&encoded);
    out
}

/// 根据名称/别名查找静态编码对象。
pub fn encoding_by_name(name: &str) -> Option<&'static Encoding> {
    Encoding::for_label(name.trim().as_bytes())
}

/// 返回编码的稳定名称，用于会话清单与设置持久化。
pub fn encoding_label(encoding: &'static Encoding) -> &'static str {
    encoding.name()
}

/// 确认给定编码对象可被解析，否则返回错误。
pub fn require_encoding(name: &str) -> Result<&'static Encoding> {
    encoding_by_name(name).ok_or_else(|| CoreError::UnknownEncoding(name.to_string()))
}

/// 测试/调用方按名称解析编码的便捷入口。
pub fn resolve_encoding(name: &str) -> Result<&'static Encoding> {
    require_encoding(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{GBK, SHIFT_JIS, WINDOWS_1252};

    #[test]
    fn utf8_bom_roundtrip() {
        let bytes = encode_text("你好, NotepadX\n", UTF_8, true);
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
        let detected = detect_encoding(&bytes);
        assert_eq!(detected.encoding, UTF_8);
        assert!(detected.bom);
        let (text, had_errors) = decode_bytes(&bytes, detected.encoding, detected.bom);
        assert!(!had_errors);
        assert_eq!(text, "你好, NotepadX\n");
    }

    #[test]
    fn utf16le_and_be_roundtrip() {
        let text = "中文测试 abc 😀";
        for (enc, bom_prefix) in [(UTF_16LE, &[0xFF, 0xFE][..]), (UTF_16BE, &[0xFE, 0xFF][..])] {
            let bytes = encode_text(text, enc, true);
            assert_eq!(&bytes[..2], bom_prefix);
            let detected = detect_encoding(&bytes);
            assert_eq!(detected.encoding, enc);
            assert!(detected.bom);
            let (decoded, had_errors) = decode_bytes(&bytes, enc, true);
            assert!(!had_errors);
            assert_eq!(decoded, text);
        }
    }

    #[test]
    fn legacy_encodings_roundtrip_and_invalid_bytes_do_not_panic() {
        let text = "这是 GBK 测试文本";
        let bytes = encode_text(text, GBK, false);
        let detected = detect_encoding(&bytes);
        assert_eq!(detected.encoding, GBK);
        let (decoded, had_errors) = decode_bytes(&bytes, GBK, false);
        assert!(!had_errors);
        assert_eq!(decoded, text);

        let sjis = encode_text("日本語のテキスト", SHIFT_JIS, false);
        let (decoded, _) = decode_bytes(&sjis, SHIFT_JIS, false);
        assert_eq!(decoded, "日本語のテキスト");

        // 故意塞入非法 UTF-8 字节，验证不会 panic 且会产生替换字符错误标记。
        let bad = [0xFF, 0xFE, 0xFD, b'a'];
        let (decoded, had_errors) = decode_bytes(&bad, WINDOWS_1252, false);
        assert!(!had_errors);
        assert!(!decoded.is_empty());
        let (_, had_errors) = decode_bytes(&bad, UTF_8, false);
        assert!(had_errors);
    }

    #[test]
    fn resolve_encoding_aliases() {
        assert_eq!(resolve_encoding("utf-8").unwrap(), UTF_8);
        assert_eq!(resolve_encoding("gbk").unwrap().name(), "GBK");
        assert!(resolve_encoding("definitely-not-an-encoding").is_err());
    }
}

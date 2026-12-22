//! 文本校验哈希：MD5 / SHA-1 / SHA-256 的十六进制摘要输出。

use md5::Md5;
use sha1_smol::Sha1;
use sha2::{Digest, Sha256};

/// 支持的哈希算法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashAlgorithm {
    /// 仅用于非安全校验场景。
    Md5,
    /// 仅用于兼容旧校验和，不建议用于新安全设计。
    Sha1,
    Sha256,
}

impl HashAlgorithm {
    /// 用于界面与命令标题的短名称。
    pub fn label(self) -> &'static str {
        match self {
            Self::Md5 => "MD5",
            Self::Sha1 => "SHA-1",
            Self::Sha256 => "SHA-256",
        }
    }
}

/// 计算字节流哈希并返回小写十六进制字符串。
pub fn hash_bytes(algorithm: HashAlgorithm, data: &[u8]) -> String {
    match algorithm {
        HashAlgorithm::Md5 => {
            let mut hasher = Md5::new();
            hasher.update(data);
            hex::encode(hasher.finalize())
        }
        HashAlgorithm::Sha1 => {
            let mut hasher = Sha1::new();
            hasher.update(data);
            hasher.digest().to_string()
        }
        HashAlgorithm::Sha256 => {
            let mut hasher = Sha256::new();
            hasher.update(data);
            hex::encode(hasher.finalize())
        }
    }
}

/// 按 UTF-8 字节计算文本哈希（与常见命令行工具对文本文件的结果一致）。
pub fn hash_text(algorithm: HashAlgorithm, text: &str) -> String {
    hash_bytes(algorithm, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_standard_vectors() {
        assert_eq!(
            hash_text(HashAlgorithm::Md5, "abc"),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            hash_text(HashAlgorithm::Sha1, "abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hash_text(HashAlgorithm::Sha256, "abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn hash_empty_and_unicode() {
        assert_eq!(
            hash_text(HashAlgorithm::Sha256, ""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let unicode = hash_text(HashAlgorithm::Sha256, "你好");
        assert_eq!(unicode.len(), 64);
        assert_ne!(
            hash_text(HashAlgorithm::Md5, "你好"),
            hash_text(HashAlgorithm::Md5, "世界")
        );
    }
}

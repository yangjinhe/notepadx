//! 应用更新检查：请求 GitHub Releases 最新版本、比较版本号并持久化自动检查开关。

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use npx_core::document::write_atomic;
use serde::{Deserialize, Serialize};

/// 项目 GitHub 仓库地址（关于弹窗展示与更新信息入口）。
pub const REPO_URL: &str = "https://github.com/yangjinhe/notepadx";
/// GitHub Releases API 最新正式版接口。
const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/yangjinhe/notepadx/releases/latest";

/// 持久化的更新设置；默认开启自动检查。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdaterConfig {
    #[serde(default = "default_auto_check")]
    pub auto_check: bool,
}

fn default_auto_check() -> bool {
    true
}

impl Default for UpdaterConfig {
    fn default() -> Self {
        Self { auto_check: true }
    }
}

/// 更新设置文件路径。
pub fn updater_config_path(data_dir: &Path) -> PathBuf {
    data_dir.join("updater.json")
}

/// 读取更新设置；文件缺失或损坏时回退为默认值（自动检查开启）。
pub fn load_updater_config(data_dir: &Path) -> UpdaterConfig {
    fs::read(updater_config_path(data_dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// 原子写入更新设置。
pub fn save_updater_config(data_dir: &Path, config: &UpdaterConfig) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(config).map_err(|err| err.to_string())?;
    write_atomic(&updater_config_path(data_dir), &bytes).map_err(|err| err.to_string())
}

/// 发现的新版本信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    /// 去掉前缀 `v` 的版本号，例如 `0.1.8`。
    pub version: String,
    /// 原始 tag 名，例如 `v0.1.8`。
    pub tag: String,
    /// GitHub Release 页面地址。
    pub release_url: String,
    /// 发布标题。
    pub name: Option<String>,
    /// 发布说明（Markdown 文本）。
    pub notes: Option<String>,
    /// 与当前平台/架构匹配的优先下载地址；没有匹配产物时回退到发布页面。
    pub download_url: String,
}

/// 一次检查更新的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpToDate { latest: String },
    Available(UpdateInfo),
}

/// 关于弹窗中展示的更新状态。
#[derive(Debug, Clone, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate {
        latest: String,
    },
    Available(UpdateInfo),
    Failed(String),
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

/// 去掉版本号两侧空白与开头的 `v`/`V`。
fn normalize_version(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).trim().to_string()
}

/// 解析主版本号 `major.minor.patch`，可带 `-prerelease` 与 `+build` 后缀。
fn parse_version(raw: &str) -> Option<((u64, u64, u64), Option<String>)> {
    let normalized = normalize_version(raw);
    if normalized.is_empty() {
        return None;
    }
    let without_build = normalized.split('+').next().unwrap_or_default();
    let (core, prerelease) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre.to_string())),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(((major, minor, patch), prerelease))
}

/// 比较两个版本号；无法解析时返回 `None`。
fn compare_versions(latest: &str, current: &str) -> Option<Ordering> {
    let (latest_core, latest_pre) = parse_version(latest)?;
    let (current_core, current_pre) = parse_version(current)?;
    match latest_core.cmp(&current_core) {
        Ordering::Equal => Some(match (latest_pre, current_pre) {
            (None, None) => Ordering::Equal,
            // 同核心版本下正式版高于预发布版。
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => a.cmp(&b),
        }),
        other => Some(other),
    }
}

/// 为新版本选择当前平台对应的下载产物，Windows 优先安装包（setup.exe）。
fn select_asset(assets: &[GitHubAsset], os: &str, arch: &str) -> Option<String> {
    let needle = match os {
        "windows" => "windows-x86_64".to_string(),
        "macos" => match arch {
            "aarch64" => "macos-arm64".to_string(),
            _ => "macos-x86_64".to_string(),
        },
        "linux" => "linux-x86_64".to_string(),
        _ => return None,
    };
    let candidates: Vec<&GitHubAsset> = assets
        .iter()
        .filter(|asset| asset.name.contains(&needle))
        .collect();
    if os == "windows" {
        if let Some(installer) = candidates
            .iter()
            .find(|asset| asset.name.ends_with("-setup.exe"))
        {
            return Some(installer.browser_download_url.clone());
        }
    }
    candidates
        .first()
        .map(|asset| asset.browser_download_url.clone())
}

/// 把 GitHub Release JSON 计算为更新检查结果，便于离线单测。
fn evaluate_release_json(json: &str, current_version: &str) -> Result<UpdateCheckOutcome, String> {
    let release: GitHubRelease =
        serde_json::from_str(json).map_err(|err| format!("解析发布信息失败: {err}"))?;
    let latest = normalize_version(&release.tag_name);
    match compare_versions(&latest, current_version) {
        Some(Ordering::Greater) => {
            let download_url = select_asset(
                &release.assets,
                std::env::consts::OS,
                std::env::consts::ARCH,
            )
            .unwrap_or_else(|| release.html_url.clone());
            Ok(UpdateCheckOutcome::Available(UpdateInfo {
                version: latest,
                tag: release.tag_name,
                release_url: release.html_url,
                name: release.name,
                notes: release.body,
                download_url,
            }))
        }
        Some(_) => Ok(UpdateCheckOutcome::UpToDate { latest }),
        None => Err(format!("无法解析版本号: {}", release.tag_name)),
    }
}

/// 请求 GitHub 最新发布并判断是否有可用更新。
pub async fn check_for_update(current_version: &str) -> Result<UpdateCheckOutcome, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent(format!("NotepadX/{current_version}"))
        .build()
        .map_err(|err| format!("创建 HTTP 客户端失败: {err}"))?;
    let response = client
        .get(LATEST_RELEASE_API_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|err| format!("请求失败: {err}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("GitHub API 返回 HTTP {}", status.as_u16()));
    }
    let body = response
        .text()
        .await
        .map_err(|err| format!("读取响应失败: {err}"))?;
    evaluate_release_json(&body, current_version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert_eq!(compare_versions("v0.1.8", "0.1.7"), Some(Ordering::Greater));
        assert_eq!(compare_versions("0.1.7", "v0.1.7"), Some(Ordering::Equal));
        assert_eq!(compare_versions("v0.1.6", "0.1.7"), Some(Ordering::Less));
        assert_eq!(compare_versions("v0.2.0", "0.1.9"), Some(Ordering::Greater));
        assert_eq!(
            compare_versions("v0.1.8-beta", "0.1.8"),
            Some(Ordering::Less)
        );
        assert_eq!(
            compare_versions("v0.1.8", "0.1.8-beta"),
            Some(Ordering::Greater)
        );
        assert_eq!(compare_versions("not-a-version", "0.1.7"), None);
    }

    #[test]
    fn parses_release_assets_and_outcome() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/yangjinhe/notepadx/releases/tag/v0.2.0",
            "name": "NotepadX v0.2.0",
            "body": "release notes",
            "assets": [
                {"name": "notepadx-0.2.0-windows-x86_64.zip", "browser_download_url": "https://example.com/win.zip"},
                {"name": "notepadx-0.2.0-windows-x86_64-setup.exe", "browser_download_url": "https://example.com/win-setup.exe"},
                {"name": "notepadx-0.2.0-linux-x86_64.tar.gz", "browser_download_url": "https://example.com/linux.tar.gz"}
            ]
        }"#;
        let release: GitHubRelease = serde_json::from_str(json).unwrap();
        assert_eq!(
            select_asset(&release.assets, "windows", "x86_64").as_deref(),
            Some("https://example.com/win-setup.exe")
        );
        assert_eq!(
            select_asset(&release.assets, "linux", "x86_64").as_deref(),
            Some("https://example.com/linux.tar.gz")
        );
        let outcome = evaluate_release_json(json, "0.1.7").unwrap();
        match outcome {
            UpdateCheckOutcome::Available(info) => {
                assert_eq!(info.version, "0.2.0");
                assert_eq!(info.tag, "v0.2.0");
                assert_eq!(info.notes.as_deref(), Some("release notes"));
                assert!(info.download_url.contains(if cfg!(target_os = "windows") {
                    "win-setup.exe"
                } else if cfg!(target_os = "macos") {
                    "releases/tag"
                } else {
                    "linux.tar.gz"
                }));
            }
            other => panic!("expected available, got {other:?}"),
        }
        assert_eq!(
            evaluate_release_json(json, "0.2.0").unwrap(),
            UpdateCheckOutcome::UpToDate {
                latest: "0.2.0".into()
            }
        );
    }

    #[test]
    fn updater_config_defaults_true_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let config = load_updater_config(dir.path());
        assert!(config.auto_check);
        save_updater_config(dir.path(), &UpdaterConfig { auto_check: false }).unwrap();
        assert!(!load_updater_config(dir.path()).auto_check);
        std::fs::write(updater_config_path(dir.path()), b"{broken").unwrap();
        assert!(load_updater_config(dir.path()).auto_check);
    }
}

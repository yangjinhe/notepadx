//! 插件 manifest 解析、校验与 HTTP 域名白名单匹配。

use std::path::{Component, Path};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::runtime::PluginError;

/// 每个插件目录固定的清单文件名。
pub const MANIFEST_FILE: &str = "manifest.json";

/// 插件清单根结构。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    pub entry: String,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub contributes: Contributions,
}

fn default_version() -> String {
    "0.1.0".into()
}

impl PluginManifest {
    /// 校验清单字段、入口路径安全性与权限模式合法性。
    pub fn validate(&self) -> Result<(), PluginError> {
        if self.id.is_empty() || self.id.len() > 64 {
            return Err(PluginError::Manifest("插件 id 长度需在 1..=64".into()));
        }
        if !self
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(PluginError::Manifest(
                "插件 id 仅允许小写字母、数字、连字符和下划线".into(),
            ));
        }
        if self.name.trim().is_empty() {
            return Err(PluginError::Manifest("插件 name 不能为空".into()));
        }
        validate_relative_entry(&self.entry)?;
        self.permissions.validate()?;

        let mut command_ids = std::collections::HashSet::new();
        for cmd in &self.contributes.commands {
            if cmd.id.trim().is_empty() || cmd.title.trim().is_empty() {
                return Err(PluginError::Manifest("插件命令 id/title 不能为空".into()));
            }
            if !command_ids.insert(cmd.id.as_str()) {
                return Err(PluginError::Manifest(format!(
                    "插件命令 id 重复: {}",
                    cmd.id
                )));
            }
        }
        let mut setting_keys = std::collections::HashSet::new();
        for setting in &self.contributes.settings {
            if setting.key.trim().is_empty() {
                return Err(PluginError::Manifest("插件设置 key 不能为空".into()));
            }
            if !setting_keys.insert(setting.key.as_str()) {
                return Err(PluginError::Manifest(format!(
                    "插件设置 key 重复: {}",
                    setting.key
                )));
            }
        }
        Ok(())
    }

    /// 从 manifest.json 文本解析并校验。
    pub fn from_json_str(json: &str) -> Result<Self, PluginError> {
        let manifest: Self = serde_json::from_str(json)
            .map_err(|e| PluginError::Manifest(format!("manifest.json 解析失败: {e}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// 查找命令声明。
    pub fn command(&self, command_id: &str) -> Option<&CommandContribution> {
        self.contributes
            .commands
            .iter()
            .find(|c| c.id == command_id)
    }

    /// 将命令贡献转换为核心命令描述符，供命令面板注册。
    pub fn command_descriptors(&self) -> Vec<npx_core::CommandDescriptor> {
        self.contributes
            .commands
            .iter()
            .map(|cmd| npx_core::CommandDescriptor {
                id: cmd.id.clone(),
                title: cmd.title.clone(),
                category: Some(self.name.clone()),
                shortcut: cmd.shortcut.clone(),
                source: npx_core::CommandSource::Plugin {
                    plugin_id: self.id.clone(),
                },
            })
            .collect()
    }
}

/// 校验入口必须为插件目录内的相对路径，拒绝绝对路径与 `..`。
fn validate_relative_entry(entry: &str) -> Result<(), PluginError> {
    if entry.trim().is_empty() {
        return Err(PluginError::Manifest("插件 entry 不能为空".into()));
    }
    let path = Path::new(entry);
    if path.is_absolute() {
        return Err(PluginError::Manifest("插件 entry 不能是绝对路径".into()));
    }
    for component in path.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            _ => {
                return Err(PluginError::Manifest(
                    "插件 entry 不能包含 `..` 或根目录".into(),
                ))
            }
        }
    }
    Ok(())
}

/// 声明式权限清单；纯文本插件无需声明即可运行。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Permissions {
    #[serde(default)]
    pub http: Vec<String>,
    #[serde(default)]
    pub clipboard: bool,
}

impl Permissions {
    /// 校验全部 HTTP 白名单模式能否被解析。
    pub fn validate(&self) -> Result<(), PluginError> {
        for pattern in &self.http {
            HttpPattern::parse(pattern).map_err(|e| {
                PluginError::Manifest(format!("非法 http 权限模式 `{pattern}`: {e}"))
            })?;
        }
        Ok(())
    }

    /// 判断目标 URL 是否命中任一已声明 HTTP 白名单模式。
    ///
    /// 只做域名/协议/端口/路径前缀匹配，不解析重定向；运行时必须禁用自动重定向。
    pub fn http_allowed(&self, url: &str) -> bool {
        let Ok(target) = Url::parse(url) else {
            return false;
        };
        if !target.username().is_empty() || target.password().is_some() {
            return false;
        }
        self.http
            .iter()
            .filter_map(|p| HttpPattern::parse(p).ok())
            .any(|pattern| pattern.matches(&target))
    }
}

/// 已解析的 HTTP 权限模式，例如 `https://api.openai.com/*` 或 `http://localhost:11434/*`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpPattern {
    scheme: String,
    host: String,
    port: u16,
    path_glob: String,
}

impl HttpPattern {
    /// 解析权限模式；host 支持 `*.example.com` 通配子域。
    pub fn parse(pattern: &str) -> Result<Self, String> {
        let pattern = pattern.trim();
        let (scheme, rest) = pattern
            .split_once("://")
            .ok_or_else(|| "缺少 scheme://".to_string())?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err("仅支持 http/https".into());
        }
        let (authority, path_glob) = match rest.find('/') {
            Some(idx) => (&rest[..idx], rest[idx..].to_string()),
            None => (rest, "/*".to_string()),
        };
        if authority.is_empty() {
            return Err("缺少 host".into());
        }
        if authority.contains('@') {
            return Err("不允许在权限模式中包含用户信息".into());
        }
        let (host, port) = split_host_port(authority)?;
        if host.is_empty() || host.chars().any(char::is_whitespace) {
            return Err("host 非法".into());
        }
        if host.contains('*') && !host.starts_with("*.") {
            return Err("host 通配仅支持 *.example.com 形式".into());
        }
        let default_port = if scheme == "https" { 443 } else { 80 };
        let port = match port {
            Some(p) => p,
            None => default_port,
        };
        Ok(Self {
            scheme,
            host: host.to_ascii_lowercase(),
            port,
            path_glob,
        })
    }

    /// 判断解析后的 URL 是否匹配本模式。
    pub fn matches(&self, url: &Url) -> bool {
        if url.scheme() != self.scheme {
            return false;
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        let host = host.to_ascii_lowercase();
        let host_ok = if let Some(suffix) = self.host.strip_prefix("*.") {
            host.ends_with(&format!(".{suffix}")) && host != suffix
        } else {
            host == self.host
        };
        if !host_ok {
            return false;
        }
        let effective_port = url.port_or_known_default().unwrap_or(self.port);
        if effective_port != self.port {
            return false;
        }
        glob_match(&self.path_glob, url.path())
    }
}

/// 拆分 authority 中的 host 与端口，兼容 IPv6 `[::1]:port`。
fn split_host_port(authority: &str) -> Result<(String, Option<u16>), String> {
    if let Some(stripped) = authority.strip_prefix('[') {
        let end = stripped
            .find(']')
            .ok_or_else(|| "IPv6 host 缺少 `]`".to_string())?;
        let host = format!("[{}]", &stripped[..end]);
        let tail = &stripped[end + 1..];
        if tail.is_empty() {
            return Ok((host, None));
        }
        let port_str = tail
            .strip_prefix(':')
            .ok_or_else(|| "IPv6 host 后的端口格式非法".to_string())?;
        let port = port_str
            .parse::<u16>()
            .map_err(|_| "端口非法".to_string())?;
        return Ok((host, Some(port)));
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        if !host.contains(':') && !port_str.is_empty() {
            let port = port_str
                .parse::<u16>()
                .map_err(|_| "端口非法".to_string())?;
            return Ok((host.to_string(), Some(port)));
        }
    }
    Ok((authority.to_string(), None))
}

/// 简化 glob：`*` 匹配任意长度字符（包括 `/`）。
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 插件向宿主贡献的命令。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CommandContribution {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub shortcut: Option<String>,
    #[serde(default)]
    pub menu: Vec<String>,
}

/// 插件向宿主贡献的设置项。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SettingContribution {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub default: serde_json::Value,
    /// 在插件设置弹窗中展示的可读名称；缺省回退为 key。
    #[serde(default)]
    pub label: Option<String>,
    /// 可选说明文字。
    #[serde(default)]
    pub description: Option<String>,
}

/// manifest 中的贡献声明。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Contributions {
    #[serde(default)]
    pub commands: Vec<CommandContribution>,
    #[serde(default)]
    pub settings: Vec<SettingContribution>,
}

impl PluginManifest {
    /// 返回某设置键的默认值。
    pub fn setting_default(&self, key: &str) -> Option<&serde_json::Value> {
        self.contributes
            .settings
            .iter()
            .find(|s| s.key == key)
            .map(|s| &s.default)
    }
}

/// 按 manifest 解析设置默认值。
pub fn default_settings(manifest: &PluginManifest) -> serde_json::Map<String, serde_json::Value> {
    manifest
        .contributes
        .settings
        .iter()
        .map(|s| (s.key.clone(), s.default.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_validate_manifest() {
        let json = r#"{
            "id": "ai-transform",
            "name": "AI Text Transform",
            "version": "0.1.0",
            "entry": "index.js",
            "permissions": {
                "http": ["https://api.openai.com/*", "http://localhost:11434/*"]
            },
            "contributes": {
                "commands": [
                    { "id": "ai.rewrite", "title": "AI: 改写选中文本...", "shortcut": "ctrl-shift-k", "menu": ["editor/context"] }
                ],
                "settings": [
                    { "key": "baseUrl", "type": "string", "default": "http://localhost:11434/v1" }
                ]
            }
        }"#;
        let manifest = PluginManifest::from_json_str(json).unwrap();
        assert_eq!(manifest.id, "ai-transform");
        assert_eq!(manifest.contributes.commands.len(), 1);
        assert_eq!(
            manifest.setting_default("baseUrl").unwrap(),
            "http://localhost:11434/v1"
        );
        assert!(manifest
            .permissions
            .http_allowed("https://api.openai.com/v1/chat"));
        assert!(!manifest
            .permissions
            .http_allowed("https://evil.com/v1/chat"));
        assert!(!manifest
            .permissions
            .http_allowed("https://api.openai.com.evil.com/v1"));
        assert!(manifest
            .permissions
            .http_allowed("http://localhost:11434/api/tags"));
        assert!(!manifest
            .permissions
            .http_allowed("http://localhost:11435/api/tags"));
    }

    #[test]
    fn rejects_unsafe_entry_and_bad_ids() {
        let mut m = PluginManifest {
            id: "bad/id".into(),
            name: "x".into(),
            version: "1".into(),
            entry: "../evil.js".into(),
            permissions: Permissions::default(),
            contributes: Contributions::default(),
        };
        assert!(m.validate().is_err());
        m.id = "good-id".into();
        assert!(m.validate().is_err());
        m.entry = "index.js".into();
        assert!(m.validate().is_ok());
    }

    #[test]
    fn wildcard_subdomain_and_path_matching() {
        let permissions = Permissions {
            http: vec!["https://*.example.com/api/*".into()],
            clipboard: false,
        };
        assert!(permissions.http_allowed("https://a.example.com/api/x?q=1"));
        assert!(permissions.http_allowed("https://a.b.example.com/api/y"));
        assert!(!permissions.http_allowed("https://example.com/api/x"));
        assert!(!permissions.http_allowed("https://a.example.com/other"));
        assert!(!permissions.http_allowed("https://a.example.com/api/../secret"));
        assert!(!permissions.http_allowed("ftp://a.example.com/api/x"));
    }

    #[test]
    fn userinfo_and_bad_scheme_rejected() {
        assert!(HttpPattern::parse("ftp://example.com/*").is_err());
        assert!(HttpPattern::parse("https://user@example.com/*").is_err());
        let permissions = Permissions {
            http: vec!["https://example.com/*".into()],
            clipboard: false,
        };
        assert!(!permissions.http_allowed("https://user:pass@example.com/x"));
    }
}

//! 内置插件加载与基础命令冒烟测试（始终走与外部插件相同的 QuickJS API）。

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use npx_core::DocumentId;
use npx_plugin_api::{
    DiffOptions, HostBridge, HostError, HttpRequest, HttpResponse, NewTabOptions, PickOptions,
    PluginManifest, PluginRuntime, PromptOptions, RuntimeConfig, Selection, SideBySideDiffOptions,
    ToastLevel,
};
use npx_plugin_js::QuickJsPluginManager;
use serde_json::json;

const AI_MANIFEST: &str = include_str!("../../../plugins-builtin/ai-transform/manifest.json");
const AI_SOURCE: &str = include_str!("../../../plugins-builtin/ai-transform/index.js");
const DATA_MANIFEST: &str = include_str!("../../../plugins-builtin/json-yaml-tools/manifest.json");
const DATA_SOURCE: &str = include_str!("../../../plugins-builtin/json-yaml-tools/index.js");
const TEXT_MANIFEST: &str = include_str!("../../../plugins-builtin/text-utils/manifest.json");
const TEXT_SOURCE: &str = include_str!("../../../plugins-builtin/text-utils/index.js");

#[derive(Default)]
struct State {
    doc_text: String,
    revision: u64,
    selection: Selection,
    toasts: Vec<String>,
    opened_tabs: Vec<String>,
}

struct BuiltinHost {
    state: Mutex<State>,
}

impl BuiltinHost {
    fn new(text: &str) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                doc_text: text.to_string(),
                ..Default::default()
            }),
        })
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.state.lock().unwrap())
    }
}

#[async_trait]
impl HostBridge for BuiltinHost {
    async fn get_document_text(&self, _doc_id: DocumentId) -> Result<String, HostError> {
        Ok(self.with(|s| s.doc_text.clone()))
    }

    async fn get_selection(&self, _doc_id: DocumentId) -> Result<Selection, HostError> {
        Ok(self.with(|s| s.selection.clone()))
    }

    async fn replace_selection(
        &self,
        _doc_id: DocumentId,
        expected_revision: u64,
        text: String,
    ) -> Result<u64, HostError> {
        self.with(|s| {
            if expected_revision != s.revision {
                return Err(HostError::RevisionConflict {
                    expected: expected_revision,
                    actual: s.revision,
                });
            }
            s.doc_text = text;
            s.revision += 1;
            Ok(s.revision)
        })
    }

    async fn replace_all(
        &self,
        _doc_id: DocumentId,
        expected_revision: u64,
        text: String,
    ) -> Result<u64, HostError> {
        self.replace_selection(DocumentId::new(), expected_revision, text)
            .await
    }

    async fn propose_diff(
        &self,
        _doc_id: DocumentId,
        _expected_revision: u64,
        _new_text: String,
        _options: DiffOptions,
    ) -> Result<bool, HostError> {
        Ok(false)
    }

    async fn open_new_tab(
        &self,
        content: String,
        _options: NewTabOptions,
    ) -> Result<String, HostError> {
        self.with(|s| {
            s.opened_tabs.push(content);
            Ok("tab".to_string())
        })
    }

    async fn open_side_by_side_diff(
        &self,
        _left: String,
        _right: String,
        _options: SideBySideDiffOptions,
    ) -> Result<(), HostError> {
        Ok(())
    }

    async fn prompt(&self, _options: PromptOptions) -> Result<Option<String>, HostError> {
        Ok(None)
    }

    async fn pick(&self, _options: PickOptions) -> Result<Option<String>, HostError> {
        Ok(None)
    }

    async fn toast(&self, message: String, _level: ToastLevel) -> Result<(), HostError> {
        self.with(|s| s.toasts.push(message));
        Ok(())
    }

    async fn http_fetch(&self, _request: HttpRequest) -> Result<HttpResponse, HostError> {
        Err(HostError::Unsupported("测试宿主不发起 HTTP".into()))
    }

    async fn settings_get(
        &self,
        _plugin_id: &str,
        _key: &str,
    ) -> Result<Option<serde_json::Value>, HostError> {
        Ok(None)
    }
}

async fn load_builtins(host: Arc<BuiltinHost>) -> QuickJsPluginManager {
    let manager = QuickJsPluginManager::new(
        host,
        RuntimeConfig {
            command_timeout: std::time::Duration::from_secs(2),
            ..RuntimeConfig::default()
        },
    );
    for (manifest_text, source) in [
        (AI_MANIFEST, AI_SOURCE),
        (DATA_MANIFEST, DATA_SOURCE),
        (TEXT_MANIFEST, TEXT_SOURCE),
    ] {
        let manifest = PluginManifest::from_json_str(manifest_text).unwrap();
        manager
            .load_inline(manifest, source.to_string())
            .await
            .unwrap();
    }
    manager
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn builtin_manifests_and_scripts_load() {
    let host = BuiltinHost::new("");
    let manager = load_builtins(host).await;
    let manifests = manager.plugins();
    assert_eq!(manifests.len(), 3);
    assert!(manifests.iter().any(|m| m.id == "ai-transform"));
    assert!(manifests.iter().any(|m| m.id == "json-yaml-tools"));
    assert!(manifests.iter().any(|m| m.id == "text-utils"));
    assert!(manager.command_descriptors().len() >= 20);
    // AI 插件默认允许本地 Ollama 与 OpenAI，但未声明白名单的域名被拦截。
    let ai = manifests.iter().find(|m| m.id == "ai-transform").unwrap();
    assert!(ai
        .permissions
        .http_allowed("http://localhost:11434/v1/chat/completions"));
    assert!(!ai.permissions.http_allowed("https://evil.example/steal"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn text_utils_base64_roundtrip_and_jwt_decode() {
    let host = BuiltinHost::new("hello 世界");
    let manager = load_builtins(host.clone()).await;
    let doc_id = DocumentId::new();
    let rev = host.with(|s| s.revision);

    manager
        .execute_command("text-utils", "text.base64_encode", doc_id, rev)
        .await
        .unwrap();
    let encoded = host.with(|s| s.doc_text.clone());
    assert_eq!(encoded, "aGVsbG8g5LiW55WM");

    let rev = host.with(|s| s.revision);
    manager
        .execute_command("text-utils", "text.base64_decode", doc_id, rev)
        .await
        .unwrap();
    assert_eq!(host.with(|s| s.doc_text.clone()), "hello 世界");

    // JWT 解码输出到新标签页。
    let header = "eyJhbGciOiJIUzI1NiJ9";
    let payload = "eyJzdWIiOiIxMjMiLCJuYW1lIjoi5byg5LiJIn0";
    host.with(|s| {
        s.doc_text = format!("{header}.{payload}.c2ln");
    });
    let rev = host.with(|s| s.revision);
    manager
        .execute_command("text-utils", "text.jwt_decode", doc_id, rev)
        .await
        .unwrap();
    let tab = host.with(|s| s.opened_tabs[0].clone());
    let parsed: serde_json::Value = serde_json::from_str(&tab).unwrap();
    assert_eq!(parsed["payload"]["sub"], "123");
    assert_eq!(parsed["payload"]["name"], "张三");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn json_tools_format_sort_and_convert() {
    let host = BuiltinHost::new(r#"{"b":1,"a":[2,3]}"#);
    let manager = load_builtins(host.clone()).await;
    let doc_id = DocumentId::new();

    let rev = host.with(|s| s.revision);
    manager
        .execute_command("json-yaml-tools", "json.sort_keys", doc_id, rev)
        .await
        .unwrap();
    let formatted = host.with(|s| s.doc_text.clone());
    assert!(formatted.find("\"a\"").unwrap() < formatted.find("\"b\"").unwrap());
    assert!(formatted.contains('\n'));

    let rev = host.with(|s| s.revision);
    manager
        .execute_command("json-yaml-tools", "json.to_yaml", doc_id, rev)
        .await
        .unwrap();
    let yaml = host.with(|s| s.doc_text.clone());
    assert!(yaml.contains("a:"));
    assert!(yaml.contains("b: 1"));

    let rev = host.with(|s| s.revision);
    manager
        .execute_command("json-yaml-tools", "yaml.to_json", doc_id, rev)
        .await
        .unwrap();
    let back: serde_json::Value = serde_json::from_str(&host.with(|s| s.doc_text.clone())).unwrap();
    assert_eq!(back, json!({"a": [2, 3], "b": 1}));

    host.with(|s| s.doc_text = r#"{"name":"x","nested":{"k":1}}"#.into());
    let rev = host.with(|s| s.revision);
    manager
        .execute_command("json-yaml-tools", "json.to_toml", doc_id, rev)
        .await
        .unwrap();
    let toml_text = host.with(|s| s.doc_text.clone());
    assert!(toml_text.contains("name = \"x\""));
    assert!(toml_text.contains("[nested]"));
    assert!(toml_text.contains("k = 1"));

    let rev = host.with(|s| s.revision);
    manager
        .execute_command("json-yaml-tools", "toml.to_json", doc_id, rev)
        .await
        .unwrap();
    let toml_back: serde_json::Value =
        serde_json::from_str(&host.with(|s| s.doc_text.clone())).unwrap();
    assert_eq!(toml_back["nested"]["k"], 1);
}

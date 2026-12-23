//! 插件管理器：扫描目录、热重载、卸载与命令派发。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use tokio::sync::OnceCell;

use async_trait::async_trait;
use npx_core::{CommandDescriptor, DocumentId};
use npx_plugin_api::{
    HostBridge, PluginCallContext, PluginError, PluginManifest, PluginRuntime, RuntimeConfig,
    MANIFEST_FILE,
};

use crate::runtime::JsPluginInstance;

/// 已加载插件及其磁盘位置（用于热重载）；QuickJS VM 在首次派发命令时懒初始化。
struct LoadedPlugin {
    manifest: PluginManifest,
    dir: Option<PathBuf>,
    source: String,
    instance: OnceCell<Arc<JsPluginInstance>>,
}

/// QuickJS 插件管理器，实现 `PluginRuntime`。
pub struct QuickJsPluginManager {
    host: Arc<dyn HostBridge>,
    config: RuntimeConfig,
    plugins: RwLock<HashMap<String, Arc<LoadedPlugin>>>,
}

impl QuickJsPluginManager {
    /// 创建管理器；此时尚未加载任何插件。
    pub fn new(host: Arc<dyn HostBridge>, config: RuntimeConfig) -> Self {
        Self {
            host,
            config,
            plugins: RwLock::new(HashMap::new()),
        }
    }

    /// 从单个插件目录加载（目录内需有 manifest.json 与声明的入口文件）。
    pub async fn load_from_dir(
        &self,
        dir: impl AsRef<Path>,
    ) -> Result<PluginManifest, PluginError> {
        let dir = dir.as_ref();
        let (manifest, source) = read_plugin_dir(dir)?;
        self.insert_plugin(manifest.clone(), source, Some(dir.to_path_buf()))?;
        Ok(manifest)
    }

    /// 扫描插件根目录下的直接子目录并加载全部插件。
    pub async fn load_plugins_dir(
        &self,
        root: impl AsRef<Path>,
    ) -> Result<Vec<PluginManifest>, PluginError> {
        let root = root.as_ref();
        let mut entries: Vec<PathBuf> = fs::read_dir(root)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.join(MANIFEST_FILE).is_file())
            .collect();
        entries.sort();
        let mut loaded = Vec::new();
        for dir in entries {
            loaded.push(self.load_from_dir(dir).await?);
        }
        Ok(loaded)
    }

    /// 直接加载内存中的插件（内置插件或测试场景）。
    pub async fn load_inline(
        &self,
        manifest: PluginManifest,
        source: String,
    ) -> Result<(), PluginError> {
        self.insert_plugin(manifest, source, None)
    }

    /// 校验并登记插件；暂不创建 QuickJS 运行时，等到首次派发命令再初始化。
    fn insert_plugin(
        &self,
        manifest: PluginManifest,
        source: String,
        dir: Option<PathBuf>,
    ) -> Result<(), PluginError> {
        manifest.validate()?;
        let loaded = Arc::new(LoadedPlugin {
            manifest: manifest.clone(),
            dir,
            source,
            instance: OnceCell::new(),
        });
        let mut guard = self
            .plugins
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(manifest.id.clone(), loaded);
        Ok(())
    }

    /// 获取插件实例，首次访问时在异步运行时中创建 QuickJS 上下文。
    async fn instance_for(
        &self,
        loaded: &Arc<LoadedPlugin>,
    ) -> Result<Arc<JsPluginInstance>, PluginError> {
        let manifest = loaded.manifest.clone();
        let source = loaded.source.clone();
        let host = self.host.clone();
        let config = self.config.clone();
        let instance = loaded
            .instance
            .get_or_try_init(|| async move {
                JsPluginInstance::new(manifest, source, host, config)
                    .await
                    .map(Arc::new)
            })
            .await?;
        Ok(instance.clone())
    }

    /// 返回当前全部插件命令描述符，可直接注册到核心命令表。
    pub fn command_descriptors(&self) -> Vec<CommandDescriptor> {
        let guard = self
            .plugins
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut out: Vec<CommandDescriptor> = guard
            .values()
            .flat_map(|p| p.manifest.command_descriptors())
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// 派发命令的便捷入口，自动构造 `PluginCallContext`。
    pub async fn execute_command(
        &self,
        plugin_id: &str,
        command_id: &str,
        document_id: DocumentId,
        revision: u64,
    ) -> Result<(), PluginError> {
        let call = PluginCallContext {
            plugin_id: plugin_id.to_string(),
            command_id: command_id.to_string(),
            document_id,
            revision,
        };
        self.dispatch_command(plugin_id, command_id, call).await
    }

    /// 从磁盘重新读取指定插件并替换实例（热重载）。
    async fn reload_from_disk(&self, plugin_id: &str) -> Result<(), PluginError> {
        let loaded = self.get_loaded(plugin_id)?;
        let dir = loaded.dir.clone().ok_or_else(|| {
            PluginError::Runtime(format!("插件 `{plugin_id}` 不是从目录加载的，无法热重载"))
        })?;
        let (manifest, source) = read_plugin_dir(&dir)?;
        if manifest.id != plugin_id {
            return Err(PluginError::Manifest(format!(
                "热重载时插件 id 改变: 原为 `{plugin_id}`，新为 `{}`",
                manifest.id
            )));
        }
        self.insert_plugin(manifest, source, Some(dir))
    }

    fn get_loaded(&self, plugin_id: &str) -> Result<Arc<LoadedPlugin>, PluginError> {
        let guard = self
            .plugins
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .get(plugin_id)
            .cloned()
            .ok_or_else(|| PluginError::PluginNotFound(plugin_id.to_string()))
    }

    /// 卸载插件；不存在时也视为成功（幂等）。
    pub fn remove_plugin(&self, plugin_id: &str) {
        let mut guard = self
            .plugins
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(plugin_id);
    }
}

#[async_trait]
impl PluginRuntime for QuickJsPluginManager {
    async fn load_plugin(
        &self,
        manifest: PluginManifest,
        source: String,
    ) -> Result<(), PluginError> {
        self.load_inline(manifest, source).await
    }

    async fn reload_plugin(&self, plugin_id: &str) -> Result<(), PluginError> {
        self.reload_from_disk(plugin_id).await
    }

    async fn unload_plugin(&self, plugin_id: &str) -> Result<(), PluginError> {
        self.remove_plugin(plugin_id);
        Ok(())
    }

    fn plugins(&self) -> Vec<PluginManifest> {
        let guard = self
            .plugins
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut list: Vec<PluginManifest> = guard.values().map(|p| p.manifest.clone()).collect();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        list
    }

    async fn dispatch_command(
        &self,
        plugin_id: &str,
        command_id: &str,
        call: PluginCallContext,
    ) -> Result<(), PluginError> {
        let loaded = self.get_loaded(plugin_id)?;
        if loaded.manifest.command(command_id).is_none() {
            return Err(PluginError::CommandNotFound(command_id.to_string()));
        }
        let instance = self.instance_for(&loaded).await?;
        instance.dispatch(call).await
    }
}

/// 读取插件目录中的 manifest 与入口源码，并校验入口不越出目录。
fn read_plugin_dir(dir: &Path) -> Result<(PluginManifest, String), PluginError> {
    let manifest_path = dir.join(MANIFEST_FILE);
    let manifest_text = fs::read_to_string(&manifest_path).map_err(|e| {
        PluginError::Manifest(format!("读取 {} 失败: {e}", manifest_path.display()))
    })?;
    let manifest = PluginManifest::from_json_str(&manifest_text)?;
    let entry_path = dir.join(&manifest.entry);
    // 双重校验：即使清单已校验过相对路径，也确保 join 后仍位于插件目录内。
    let canonical_dir = fs::canonicalize(dir)?;
    let canonical_entry = fs::canonicalize(&entry_path).map_err(|e| {
        PluginError::Manifest(format!("插件入口 {} 无法读取: {e}", entry_path.display()))
    })?;
    if !canonical_entry.starts_with(&canonical_dir) {
        return Err(PluginError::Manifest("插件入口越出插件目录".into()));
    }
    let source = fs::read_to_string(&canonical_entry)?;
    Ok((manifest, source))
}

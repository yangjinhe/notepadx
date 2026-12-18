//! 内置插件源码内嵌，确保打包后的可执行文件无需外部文件即可加载官方插件。

/// `(manifest.json 文本, index.js 文本)` 列表。
pub const BUILTIN_PLUGINS: [(&str, &str); 3] = [
    (
        include_str!("../../../plugins-builtin/ai-transform/manifest.json"),
        include_str!("../../../plugins-builtin/ai-transform/index.js"),
    ),
    (
        include_str!("../../../plugins-builtin/json-yaml-tools/manifest.json"),
        include_str!("../../../plugins-builtin/json-yaml-tools/index.js"),
    ),
    (
        include_str!("../../../plugins-builtin/text-utils/manifest.json"),
        include_str!("../../../plugins-builtin/text-utils/index.js"),
    ),
];

# 插件开发指南

## 目录结构

```text
<data_dir>/plugins/<plugin-id>/
├── manifest.json
└── index.js
```

外部插件放在数据目录的 `plugins/` 下（便携模式为 `<exe>/portable/plugins/`）。启动时自动加载；修改 JS 后执行命令面板 `plugins.reload` 即可热重载。

## manifest.json

```json
{
  "id": "my-plugin",
  "name": "My Plugin",
  "version": "0.1.0",
  "entry": "index.js",
  "permissions": {
    "http": ["https://api.example.com/*", "http://localhost:11434/*"]
  },
  "contributes": {
    "commands": [
      { "id": "my.cmd", "title": "My: 执行命令", "shortcut": "ctrl-alt-m", "menu": ["tools"] }
    ],
    "settings": [
      {
        "key": "endpoint",
        "label": "服务地址",
        "description": "OpenAI 兼容接口地址",
        "type": "string",
        "default": "http://localhost:11434"
      }
    ]
  }
}
```

- `id` 仅允许小写字母、数字、`-`、`_`，长度 1..=64。
- `entry` 必须位于插件目录内部，禁止绝对路径与 `..`。
- 未声明 `http` 权限的插件调用 `ctx.http.fetch` 会在发起请求前被拒绝。
- 域名模式支持精确 host 与 `*.example.com` 子域通配，端口需精确匹配；HTTP 客户端不跟随重定向。
- 声明了 `http` 或 `clipboard` 权限的插件首次执行命令时，宿主会弹出授权确认并展示权限范围；允许结果持久化到 `<data_dir>/authorized_plugins.json`，拒绝后不会执行该命令。无敏感权限的插件直接运行。

## 入口约定

```js
globalThis.onCommand = async function (ctx) {
  if (ctx.commandId === "my.cmd") {
    // ...
  }
};
```

一个插件可以贡献多条命令，用 `ctx.commandId` 区分。

## API 速查

完整 TypeScript 类型见 `sdk/notepadx.d.ts`。

- `ctx.editor.getText()` / `getSelection()`
- `ctx.editor.replaceSelection(text)` / `replaceAll(text)` —— 受乐观锁 `revision` 保护，异步等待后若文档被用户修改会抛出冲突错误
- `ctx.editor.proposeDiff(newText, { title, scope: "selection" | "document" })` —— 弹出 Inline Diff，返回 `boolean`
- `ctx.editor.openNewTab(content, { title, syntax })` —— 返回新标签 ID
- `ctx.editor.openSideBySideDiff(left, right, { leftTitle, rightTitle })`
- `ctx.ui.prompt({ title, placeholder, defaultValue, multiline })` -> `string | null`
- `ctx.ui.pick({ title, items })` -> `value | null`
- `ctx.ui.toast(message, "info" | "success" | "warn" | "error")`
- `ctx.http.fetch(url, { method, headers, body, timeoutMs })` -> `{ status, text }`
- `ctx.settings.get(key)` —— 宿主未配置时回退 manifest 默认值；用户可在 `插件 → <插件名> → 设置...` 中修改，保存在 `<data_dir>/settings.json`

## 运行时护栏

- 单插件独立 QuickJS 运行时与上下文，全局对象互不污染。
- 默认内存上限 32MB、栈上限 512KB、同步执行超时 5 秒；等待用户输入/网络期间暂停超时计时。
- `while (true) {}` 会在超时后被 QuickJS interrupt handler 中断，不影响宿主与其他插件。
- 插件脚本加载时会检查 `globalThis.onCommand` 是否为函数。

## 示例：30 行选区加前缀

```js
function utf8ToBase64(text) {
  const bytes = [];
  for (const ch of unescape(encodeURIComponent(text))) bytes.push(ch.charCodeAt(0));
  return btoa(String.fromCharCode(...bytes));
}

globalThis.onCommand = async function (ctx) {
  const sel = await ctx.editor.getSelection();
  if (!sel.text) {
    await ctx.ui.toast("请先选中文本", "warn");
    return;
  }
  const prefix = await ctx.ui.prompt({
    title: "输入前缀",
    defaultValue: ">> ",
  });
  if (prefix === null) return;
  const accepted = await ctx.editor.proposeDiff(prefix + sel.text, {
    title: "添加前缀",
    scope: "selection",
  });
  await ctx.ui.toast(accepted ? "已应用" : "已放弃", "success");
};
```

## 内置插件

- `ai-transform`：OpenAI 兼容接口（默认本地 Ollama `http://localhost:11434/v1`）改写/提问选中文本，Inline Diff 采纳。
- `json-yaml-tools`：JSON 格式化/压缩/排序/校验、JSON↔YAML/TOML 常见子集转换。
- `text-utils`：Base64/URL/Hex 编解码、JWT payload 解码到新标签、UUID 生成、行排序/去重/去空行/去行尾空白。

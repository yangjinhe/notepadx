// JSON/YAML/TOML 工具插件：纯文本操作，不申请任何 HTTP/剪贴板权限。
// 转换器覆盖常见配置文本子集；复杂 YAML/TOML 语法建议使用核心工作台 Rust 实现。

function getTargetSelection(selection) {
  return selection && selection.text && selection.text.length > 0;
}

async function applyText(ctx, text) {
  const selection = await ctx.editor.getSelection();
  if (getTargetSelection(selection)) {
    await ctx.editor.replaceSelection(text);
  } else {
    await ctx.editor.replaceAll(text);
  }
}

async function readText(ctx) {
  const selection = await ctx.editor.getSelection();
  if (getTargetSelection(selection)) return selection.text;
  return await ctx.editor.getText();
}

function sortValue(value) {
  if (Array.isArray(value)) return value.map(sortValue);
  if (value && typeof value === "object") {
    const out = {};
    for (const key of Object.keys(value).sort()) out[key] = sortValue(value[key]);
    return out;
  }
  return value;
}

// --- 轻量 YAML 输出（覆盖 JSON 兼容值） ---
function yamlScalar(value) {
  if (value === null || value === undefined) return "null";
  if (typeof value === "boolean" || typeof value === "number") return String(value);
  const s = String(value);
  if (s === "" || /^[\s-?:,\[\]{}#&*!|>'"%@`]/.test(s) || /:\s|\s#|\n/.test(s) || /^(true|false|null|-?\d+(\.\d+)?)$/i.test(s)) {
    return JSON.stringify(s);
  }
  return s;
}

function toYaml(value, indent) {
  indent = indent || 0;
  const pad = " ".repeat(indent);
  if (Array.isArray(value)) {
    if (value.length === 0) return "[]";
    return value
      .map((item) => {
        if (item && typeof item === "object") {
          const nested = toYaml(item, indent + 2);
          return pad + "- " + nested.trimStart();
        }
        return pad + "- " + yamlScalar(item);
      })
      .join("\n");
  }
  if (value && typeof value === "object") {
    const keys = Object.keys(value);
    if (keys.length === 0) return "{}";
    return keys
      .map((key) => {
        const v = value[key];
        if (v && typeof v === "object") {
          const nested = toYaml(v, indent + 2);
          const marker = Array.isArray(v) && v.length === 0 ? " []" : v && !Array.isArray(v) && Object.keys(v).length === 0 ? " {}" : "\n" + nested;
          return pad + key + ":" + marker;
        }
        return pad + key + ": " + yamlScalar(v);
      })
      .join("\n");
  }
  return pad + yamlScalar(value);
}

// --- 轻量 YAML 解析（映射/序列/标量，不支持锚点与多文档） ---
function parseYamlScalar(raw) {
  const s = raw.trim();
  if (s === "" || s === "null" || s === "~") return null;
  if (s === "true") return true;
  if (s === "false") return false;
  if (/^-?\d+$/.test(s)) return Number(s);
  if (/^-?\d+\.\d+$/.test(s)) return Number(s);
  if ((s.startsWith('"') && s.endsWith('"')) || (s.startsWith("'") && s.endsWith("'"))) {
    return JSON.parse(s.startsWith("'") ? '"' + s.slice(1, -1).replace(/"/g, '\\"') + '"' : s);
  }
  if (s.startsWith("[") || s.startsWith("{")) return JSON.parse(s.replace(/'/g, '"'));
  return s;
}

function parseYaml(text) {
  const lines = text
    .replace(/\r\n?/g, "\n")
    .split("\n")
    .filter((line) => line.trim() !== "" && !line.trim().startsWith("#"));
  if (lines.length === 0) return null;
  const root = { value: null };
  const stack = [{ indent: -1, container: root, key: null }];
  for (const line of lines) {
    const indent = line.match(/^ */)[0].length;
    const content = line.trim();
    while (stack.length > 1 && indent <= stack[stack.length - 1].indent) stack.pop();
    const top = stack[stack.length - 1];
    let parent = top.container;
    if (top.key !== null && parent && typeof parent === "object") {
      parent = parent[top.key];
      top.key = null;
    }
    if (content.startsWith("- ")) {
      if (!Array.isArray(parent)) throw new Error("YAML 结构错误：序列缺少父级数组");
      const item = content.slice(2).trim();
      if (item.includes(":")) {
        const idx = item.indexOf(":");
        const obj = {};
        obj[item.slice(0, idx).trim()] = parseYamlScalar(item.slice(idx + 1));
        parent.push(obj);
        stack.push({ indent, container: obj, key: null });
      } else {
        parent.push(parseYamlScalar(item));
      }
    } else {
      const idx = content.indexOf(":");
      if (idx < 0) throw new Error("YAML 行缺少冒号: " + content);
      const key = content.slice(0, idx).trim();
      const rest = content.slice(idx + 1).trim();
      if (rest === "") {
        const obj = {};
        parent[key] = obj;
        stack.push({ indent, container: parent, key });
      } else {
        parent[key] = parseYamlScalar(rest);
      }
    }
  }
  // 解析空值容器：把 object 占位符按下一个缩进节点自动替换较复杂，这里保持对象。
  return root.value;
}

// 更稳妥的 YAML 解析：用缩进栈直接构建。
function parseYamlStrict(text) {
  const lines = text
    .replace(/\r\n?/g, "\n")
    .split("\n")
    .map((line) => ({ raw: line, trimmed: line.trim() }))
    .filter((l) => l.trimmed !== "" && !l.trimmed.startsWith("#"));
  if (lines.length === 0) return null;

  const parseBlock = (start, indent) => {
    if (start >= lines.length) return [null, start];
    const first = lines[start];
    const isList = first.trimmed.startsWith("- ");
    let container = isList ? [] : {};
    let i = start;
    while (i < lines.length) {
      const line = lines[i];
      const curIndent = line.raw.match(/^ */)[0].length;
      if (curIndent < indent) break;
      if (curIndent > indent) throw new Error("YAML 缩进不一致: " + line.trimmed);
      if (isList) {
        if (!line.trimmed.startsWith("- ")) break;
        const rest = line.trimmed.slice(2).trim();
        if (rest === "") {
          const [child, next] = parseBlock(i + 1, indent + 2);
          container.push(child);
          i = next;
        } else if (rest.includes(":")) {
          const idx = rest.indexOf(":");
          const key = rest.slice(0, idx).trim();
          const tail = rest.slice(idx + 1).trim();
          const obj = {};
          if (tail === "") {
            const [child, next] = parseBlock(i + 1, indent + 2);
            obj[key] = child;
            i = next;
          } else {
            obj[key] = parseYamlScalar(tail);
            i += 1;
          }
          container.push(obj);
        } else {
          container.push(parseYamlScalar(rest));
          i += 1;
        }
      } else {
        if (line.trimmed.startsWith("- ")) break;
        const idx = line.trimmed.indexOf(":");
        if (idx < 0) throw new Error("YAML 行缺少冒号: " + line.trimmed);
        const key = line.trimmed.slice(0, idx).trim();
        const rest = line.trimmed.slice(idx + 1).trim();
        if (rest === "") {
          if (i + 1 < lines.length && lines[i + 1].raw.match(/^ */)[0].length > indent) {
            const [child, next] = parseBlock(i + 1, lines[i + 1].raw.match(/^ */)[0].length);
            container[key] = child;
            i = next;
          } else {
            container[key] = null;
            i += 1;
          }
        } else {
          container[key] = parseYamlScalar(rest);
          i += 1;
        }
      }
    }
    return [container, i];
  };

  const [value] = parseBlock(0, lines[0].raw.match(/^ */)[0].length);
  return value;
}

// --- 轻量 TOML 输出/解析（覆盖表与标量/数组） ---
function tomlScalar(value) {
  if (typeof value === "string") return JSON.stringify(value);
  if (typeof value === "boolean" || typeof value === "number") return String(value);
  if (Array.isArray(value)) return "[" + value.map(tomlScalar).join(", ") + "]";
  throw new Error("TOML 顶层仅支持对象，且值需为标量/数组/子表");
}

function toToml(obj) {
  if (!obj || typeof obj !== "object" || Array.isArray(obj)) {
    throw new Error("只有顶层为对象的 JSON 才能转换为 TOML");
  }
  const lines = [];
  const tables = [];
  const walk = (object, prefix) => {
    for (const key of Object.keys(object)) {
      const value = object[key];
      if (value && typeof value === "object" && !Array.isArray(value)) {
        tables.push({ name: prefix ? prefix + "." + key : key, value });
      } else if (value && typeof value === "object" && Array.isArray(value)) {
        lines.push(key + " = " + tomlScalar(value));
      } else if (value !== null && value !== undefined) {
        lines.push(key + " = " + tomlScalar(value));
      }
    }
  };
  walk(obj, "");
  for (const table of tables) {
    if (lines.length > 0 || tables.length > 1) lines.push("");
    lines.push("[" + table.name + "]");
    for (const key of Object.keys(table.value)) {
      const value = table.value[key];
      if (value && typeof value === "object" && !Array.isArray(value)) {
        tables.push({ name: table.name + "." + key, value });
      } else {
        lines.push(key + " = " + tomlScalar(value));
      }
    }
  }
  return lines.join("\n").replace(/\n{3,}/g, "\n\n") + "\n";
}

function parseToml(text) {
  const result = {};
  let current = result;
  for (const rawLine of text.replace(/\r\n?/g, "\n").split("\n")) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    if (line.startsWith("[") && line.endsWith("]")) {
      const path = line.slice(1, -1).trim().split(".").map((s) => s.trim());
      let node = result;
      for (const key of path) {
        if (!node[key] || typeof node[key] !== "object") node[key] = {};
        node = node[key];
      }
      current = node;
      continue;
    }
    const eq = line.indexOf("=");
    if (eq < 0) throw new Error("TOML 行缺少等号: " + line);
    const key = line.slice(0, eq).trim();
    const valueText = line.slice(eq + 1).trim();
    let value;
    try {
      value = JSON.parse(valueText.replace(/'([^']*)'/g, (_, s) => JSON.stringify(s)));
    } catch (e) {
      if (valueText === "true") value = true;
      else if (valueText === "false") value = false;
      else throw new Error("TOML 值解析失败: " + valueText);
    }
    current[key] = value;
  }
  return result;
}

async function run(ctx) {
  const command = ctx.commandId;
  const input = await readText(ctx);

  if (command === "json.validate") {
    JSON.parse(input);
    await ctx.ui.toast("JSON 语法合法", "success");
    return;
  }

  if (command === "json.format" || command === "json.minify" || command === "json.sort_keys") {
    let value = JSON.parse(input);
    if (command === "json.sort_keys") value = sortValue(value);
    const output = command === "json.minify" ? JSON.stringify(value) : JSON.stringify(value, null, 2);
    await applyText(ctx, output);
    await ctx.ui.toast("JSON 已处理", "success");
    return;
  }

  if (command === "json.to_yaml") {
    const value = JSON.parse(input);
    await applyText(ctx, toYaml(value) + "\n");
    return;
  }
  if (command === "yaml.to_json") {
    const value = parseYamlStrict(input);
    await applyText(ctx, JSON.stringify(value, null, 2));
    return;
  }
  if (command === "json.to_toml") {
    const value = JSON.parse(input);
    await applyText(ctx, toToml(value));
    return;
  }
  if (command === "toml.to_json") {
    const value = parseToml(input);
    await applyText(ctx, JSON.stringify(value, null, 2));
    return;
  }
  throw new Error("未知命令: " + command);
}

globalThis.onCommand = async function onCommand(ctx) {
  try {
    await run(ctx);
  } catch (err) {
    await ctx.ui.toast("工具执行失败: " + (err && err.message ? err.message : String(err)), "error");
    throw err;
  }
};

// 保留旧解析器引用避免未使用告警（QuickJS 不告警，仅便于后续替换）。
void parseYaml;

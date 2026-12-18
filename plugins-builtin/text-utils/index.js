// 纯文本工具插件：Base64/URL/Hex/JWT、UUID 与行级变换，零权限运行。

const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

function utf8Encode(str) {
  const bytes = [];
  for (let i = 0; i < str.length; i++) {
    let code = str.charCodeAt(i);
    if (code < 0x80) bytes.push(code);
    else if (code < 0x800) bytes.push(0xc0 | (code >> 6), 0x80 | (code & 0x3f));
    else if (code >= 0xd800 && code <= 0xdbff && i + 1 < str.length) {
      const next = str.charCodeAt(++i);
      code = 0x10000 + ((code - 0xd800) << 10) + (next - 0xdc00);
      bytes.push(0xf0 | (code >> 18), 0x80 | ((code >> 12) & 0x3f), 0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
    } else bytes.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
  }
  return bytes;
}

function utf8Decode(bytes) {
  let out = "";
  for (let i = 0; i < bytes.length; ) {
    const b = bytes[i++];
    if (b < 0x80) out += String.fromCharCode(b);
    else if (b < 0xe0) out += String.fromCharCode(((b & 0x1f) << 6) | (bytes[i++] & 0x3f));
    else if (b < 0xf0) out += String.fromCharCode(((b & 0x0f) << 12) | ((bytes[i++] & 0x3f) << 6) | (bytes[i++] & 0x3f));
    else {
      const cp = ((b & 0x07) << 18) | ((bytes[i++] & 0x3f) << 12) | ((bytes[i++] & 0x3f) << 6) | (bytes[i++] & 0x3f);
      out += String.fromCodePoint(cp);
    }
  }
  return out;
}

function base64Encode(str) {
  const bytes = utf8Encode(str);
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const a = bytes[i];
    const b = i + 1 < bytes.length ? bytes[i + 1] : 0;
    const c = i + 2 < bytes.length ? bytes[i + 2] : 0;
    out += B64[a >> 2] + B64[((a & 3) << 4) | (b >> 4)];
    out += i + 1 < bytes.length ? B64[((b & 15) << 2) | (c >> 6)] : "=";
    out += i + 2 < bytes.length ? B64[c & 63] : "=";
  }
  return out;
}

function base64Decode(str) {
  const clean = str.replace(/[\s=]/g, "").replace(/-/g, "+").replace(/_/g, "/");
  const bytes = [];
  let buffer = 0;
  let bits = 0;
  for (const ch of clean) {
    const idx = B64.indexOf(ch);
    if (idx < 0) throw new Error("非法 Base64 字符: " + ch);
    buffer = (buffer << 6) | idx;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      bytes.push((buffer >> bits) & 0xff);
    }
  }
  return utf8Decode(bytes);
}

function hexEncode(str) {
  return utf8Encode(str)
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

function hexDecode(str) {
  const clean = str.replace(/\s+/g, "");
  if (clean.length % 2 !== 0) throw new Error("Hex 长度必须为偶数");
  const bytes = [];
  for (let i = 0; i < clean.length; i += 2) {
    const byte = parseInt(clean.slice(i, i + 2), 16);
    if (Number.isNaN(byte)) throw new Error("非法 Hex 字符");
    bytes.push(byte);
  }
  return utf8Decode(bytes);
}

function uuidV4() {
  const bytes = [];
  for (let i = 0; i < 16; i++) bytes.push(Math.floor(Math.random() * 256));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = bytes.map((b) => b.toString(16).padStart(2, "0")).join("");
  return (
    hex.slice(0, 8) + "-" + hex.slice(8, 12) + "-" + hex.slice(12, 16) + "-" +
    hex.slice(16, 20) + "-" + hex.slice(20)
  );
}

async function withTarget(ctx, fn) {
  const selection = await ctx.editor.getSelection();
  if (selection.text && selection.text.length > 0) {
    const next = fn(selection.text);
    await ctx.editor.replaceSelection(next);
  } else {
    const all = await ctx.editor.getText();
    const next = fn(all);
    await ctx.editor.replaceAll(next);
  }
}

function mapLines(text, fn) {
  const trailing = text.endsWith("\n");
  const lines = text.split("\n");
  if (trailing) lines.pop();
  const out = fn(lines);
  return out.join("\n") + (trailing && out.length > 0 ? "\n" : "");
}

function decodeJwt(token) {
  const parts = token.trim().split(".");
  if (parts.length < 3) throw new Error("JWT 需要 header.payload.signature 三段");
  const header = JSON.parse(base64Decode(parts[0]));
  const payloadText = base64Decode(parts[1]);
  let payload;
  try {
    payload = JSON.parse(payloadText);
  } catch (e) {
    payload = payloadText;
  }
  return JSON.stringify({ header, payload }, null, 2);
}

async function run(ctx) {
  const cmd = ctx.commandId;
  if (cmd === "text.uuid_generate") {
    const selection = await ctx.editor.getSelection();
    if (selection.text && selection.text.length > 0) await ctx.editor.replaceSelection(uuidV4());
    else await ctx.editor.replaceSelection(uuidV4());
    return;
  }
  if (cmd === "text.jwt_decode") {
    const selection = await ctx.editor.getSelection();
    const source = selection.text && selection.text.trim() ? selection.text : await ctx.editor.getText();
    const decoded = decodeJwt(source);
    await ctx.editor.openNewTab(decoded, { title: "JWT Payload", syntax: "JSON" });
    return;
  }
  if (cmd === "text.sort_lines") {
    await withTarget(ctx, (text) => mapLines(text, (lines) => lines.slice().sort((a, b) => a.localeCompare(b))));
    return;
  }
  if (cmd === "text.dedupe_lines") {
    await withTarget(ctx, (text) => {
      const seen = new Set();
      return mapLines(text, (lines) => lines.filter((line) => (seen.has(line) ? false : (seen.add(line), true))));
    });
    return;
  }
  if (cmd === "text.remove_empty_lines") {
    await withTarget(ctx, (text) => mapLines(text, (lines) => lines.filter((line) => line.trim() !== "")));
    return;
  }
  if (cmd === "text.trim_trailing") {
    await withTarget(ctx, (text) => mapLines(text, (lines) => lines.map((line) => line.replace(/[ \t]+$/, ""))));
    return;
  }

  const transforms = {
    "text.base64_encode": base64Encode,
    "text.base64_decode": base64Decode,
    "text.url_encode": (s) => encodeURIComponent(s),
    "text.url_decode": (s) => decodeURIComponent(s),
    "text.hex_encode": hexEncode,
    "text.hex_decode": hexDecode,
  };
  const fn = transforms[cmd];
  if (!fn) throw new Error("未知命令: " + cmd);
  await withTarget(ctx, fn);
}

globalThis.onCommand = async function onCommand(ctx) {
  try {
    await run(ctx);
  } catch (err) {
    await ctx.ui.toast("文本工具失败: " + (err && err.message ? err.message : String(err)), "error");
    throw err;
  }
};

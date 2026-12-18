// AI 文本变换内置插件：使用 OpenAI 兼容接口（含本地 Ollama）对选区生成改写建议。
// 所有写回都通过 proposeDiff 交给用户 Accept/Reject，不直接覆盖文档。

function chatCompletionsUrl(baseUrl) {
  const trimmed = String(baseUrl || "").trim().replace(/\/+$/, "");
  if (!trimmed) throw new Error("AI 设置 baseUrl 不能为空");
  if (trimmed.endsWith("/chat/completions")) return trimmed;
  return trimmed + "/chat/completions";
}

async function callModel(ctx, messages) {
  const baseUrl = await ctx.settings.get("baseUrl");
  const apiKey = await ctx.settings.get("apiKey");
  const model = await ctx.settings.get("model");
  if (!model) throw new Error("AI 设置 model 不能为空");

  const headers = { "Content-Type": "application/json" };
  if (apiKey) headers["Authorization"] = "Bearer " + apiKey;

  const response = await ctx.http.fetch(chatCompletionsUrl(baseUrl), {
    method: "POST",
    headers,
    body: JSON.stringify({ model, messages, temperature: 0.2 }),
    timeoutMs: 60000,
  });
  if (response.status < 200 || response.status >= 300) {
    throw new Error("AI 请求失败（HTTP " + response.status + "）: " + response.text.slice(0, 300));
  }
  let data;
  try {
    data = JSON.parse(response.text);
  } catch (e) {
    throw new Error("AI 返回的不是合法 JSON: " + response.text.slice(0, 200));
  }
  const content =
    data &&
    data.choices &&
    data.choices[0] &&
    data.choices[0].message &&
    data.choices[0].message.content;
  if (typeof content !== "string" || !content.trim()) {
    throw new Error("AI 响应中没有 choices[0].message.content");
  }
  return content;
}

async function runTransform(ctx) {
  const selection = await ctx.editor.getSelection();
  const source = selection.text;
  if (!source.trim()) {
    throw new Error("请先选中要处理的文本");
  }

  let systemPrompt = "你是文本编辑助手，只返回处理后的文本，不要解释，不要使用 Markdown 代码块。";
  let userPrompt;
  if (ctx.commandId === "ai.chat_selection") {
    const question = await ctx.ui.prompt({
      title: "想对选中文本做什么？",
      placeholder: "例如：总结要点、提取 JSON、翻译为英文",
    });
    if (question === null) return;
    systemPrompt = "你是文本编辑助手，根据用户指令处理输入文本，只返回结果文本。";
    userPrompt = "指令：" + question + "\n\n文本：\n" + source;
  } else {
    const instruction = await ctx.ui.prompt({
      title: "AI 改写指令",
      placeholder: "润色以下文本，保持原意",
      defaultValue: "润色以下文本，保持原意、语言简洁清晰",
      multiline: true,
    });
    if (instruction === null) return;
    userPrompt = "要求：" + instruction + "\n\n待处理文本：\n" + source;
  }

  const result = await callModel(ctx, [
    { role: "system", content: systemPrompt },
    { role: "user", content: userPrompt },
  ]);
  const accepted = await ctx.editor.proposeDiff(result.trim(), {
    title: "AI 建议（选中文本）",
    scope: "selection",
  });
  await ctx.ui.toast(accepted ? "已应用 AI 建议" : "已放弃 AI 建议", accepted ? "success" : "info");
}

globalThis.onCommand = async function onCommand(ctx) {
  try {
    await runTransform(ctx);
  } catch (err) {
    await ctx.ui.toast("AI 插件错误: " + (err && err.message ? err.message : String(err)), "error");
    throw err;
  }
};

/**
 * NotepadX 插件开发 TypeScript 类型声明。
 *
 * 约定：入口脚本需定义全局函数
 * `globalThis.onCommand = async function (ctx: PluginContext) { ... }`，
 * 通过 `ctx.commandId` 判断当前触发的命令。
 */

export interface Selection {
  text: string;
  /** 选区在文档中的起始字节偏移 */
  start: number;
  /** 选区在文档中的结束字节偏移 */
  end: number;
}

export interface PromptOptions {
  title: string;
  placeholder?: string;
  defaultValue?: string;
  multiline?: boolean;
}

export interface PickItem<T extends string = string> {
  label: string;
  value: T;
  detail?: string;
}

export interface PickOptions<T extends string = string> {
  title: string;
  items: PickItem<T>[];
}

export interface DiffOptions {
  title?: string;
  /** 默认 selection：用 newText 替换当前选区；document：替换整篇文档 */
  scope?: "selection" | "document";
}

export interface NewTabOptions {
  title?: string;
  syntax?: string;
}

export interface SideBySideDiffOptions {
  leftTitle?: string;
  rightTitle?: string;
}

export interface HttpRequestInit {
  method?: string;
  headers?: Record<string, string>;
  body?: string;
  timeoutMs?: number;
}

export interface HttpResponse {
  status: number;
  text: string;
}

export interface PluginContext {
  /** 当前触发的命令 ID（来自 manifest.contributes.commands） */
  readonly commandId: string;
  editor: {
    getText(): Promise<string>;
    getSelection(): Promise<Selection>;
    /** 替换当前选区；文档在异步等待期间被用户修改时会以版本冲突拒绝 */
    replaceSelection(text: string): Promise<void>;
    /** 替换整篇文档；同样受乐观锁版本保护 */
    replaceAll(text: string): Promise<void>;
    /** 弹出 Inline Diff 供用户 Accept / Reject（AI 插件核心原语），返回是否接受 */
    proposeDiff(newText: string, options?: DiffOptions): Promise<boolean>;
    openNewTab(content: string, options?: NewTabOptions): Promise<string>;
    openSideBySideDiff(
      left: string,
      right: string,
      options?: SideBySideDiffOptions,
    ): Promise<void>;
  };
  ui: {
    prompt(options: PromptOptions): Promise<string | null>;
    pick<T extends string>(options: PickOptions<T>): Promise<T | null>;
    toast(message: string, level?: "info" | "success" | "warn" | "error"): Promise<void>;
  };
  http: {
    /** 受 manifest.permissions.http 域名白名单约束，未声明的 URL 会被拒绝 */
    fetch(
      url: string,
      init?: HttpRequestInit,
    ): Promise<HttpResponse>;
  };
  settings: {
    get<T = unknown>(key: string): Promise<T>;
  };
}

export type OnCommand = (ctx: PluginContext) => Promise<void> | void;

declare global {
  /** 运行时注入的全局上下文；在 onCommand 内部使用 */
  var ctx: PluginContext;
  /** 插件入口必须赋值的全局命令处理函数 */
  var onCommand: OnCommand;
}

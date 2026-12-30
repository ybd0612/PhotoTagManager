import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { IpcResult, PhotoTagApi, ThumbnailResult } from '../shared/types';

export type { PhotoTagApi } from '../shared/types';

declare global {
  interface Window {
    api?: PhotoTagApi;
  }
}

/**
 * IPC 桥接层（Electron → Tauri v2）。
 *
 * Electron 时代由 preload 把 42 个通道挂到 `window.api`；Tauri 下不再有 preload，
 * 这里用 `invoke` 一对一映射到 `src-tauri/src/ipc.rs` 的 `#[tauri::command]`（Rust 函数名即命令名，
 * 参数名由 Tauri 宏默认转成 camelCase），返回值仍是同一个 `IpcResult<T>` 信封，
 * 所以组件、store 与测试里的 `getApi()` 调用面保持零改动。
 */
export function getApi(): PhotoTagApi {
  // 测试通过 vi.stubGlobal('api', mock) / window.api 注入；生产环境走下面的 Tauri 实现
  if (typeof window !== 'undefined' && window.api) return window.api;
  return tauriApi;
}

/** 带错误码的 IPC 失败：调用方需要按 code 区分业务状态（如 FILE_NOT_FOUND=目录不存在） */
export class IpcError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = 'IpcError';
    this.code = code;
  }
}

/**
 * 解包统一响应信封：ok:false 时抛出 IpcError（message 为错误信息，code 供调用方分支）。
 */
export async function call<T>(promise: Promise<IpcResult<T>>): Promise<T> {
  const result = await promise;
  if (!result.ok) {
    throw new IpcError(result.error.code, result.error.message || result.error.code);
  }
  return result.data;
}

/**
 * 本地文件 URL：Tauri `asset://` 协议流式读取（Windows 上实际为 `http://asset.localhost/...`）。
 * 绝不把图片内容转 Base64 过 IPC；用户根目录由 Rust 侧在 roots:list/add 时动态放行 asset scope。
 * jsdom/Vitest 下没有 `window.__TAURI_INTERNALS__`，退化为等价形状的字符串，不抛异常。
 */
export function toFileUrl(absPath: string): string {
  try {
    return convertFileSrc(absPath, 'asset');
  } catch {
    return `asset://localhost/${encodeURIComponent(absPath)}`;
  }
}

/** 字节数格式化（预览信息展示用） */
export function formatBytes(bytes: number | undefined): string {
  if (bytes == null || Number.isNaN(bytes)) return '-';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

// ───────────────────────────── 内部实现 ─────────────────────────────

/** 统一包装：即使 invoke 本身失败（命令不存在/序列化异常）也回信封，不让调用方收到裸异常 */
async function invokeCmd<T>(cmd: string, args?: Record<string, unknown>): Promise<IpcResult<T>> {
  try {
    return await invoke<IpcResult<T>>(cmd, args);
  } catch (error) {
    return {
      ok: false,
      error: {
        code: 'IPC_ERROR',
        message: error instanceof Error ? error.message : String(error),
      },
    };
  }
}

/** 同步返回取消订阅函数的 Tauri 事件封装（listen 是异步的，取消可能在就绪前到达） */
function onEvent<T>(event: string, cb: (payload: T) => void): () => void {
  let unlisten: (() => void) | null = null;
  let cancelled = false;
  void listen<T>(event, (e) => {
    if (!cancelled) cb(e.payload);
  })
    .then((off) => {
      if (cancelled) off();
      else unlisten = off;
    })
    .catch(() => undefined);
  return () => {
    cancelled = true;
    unlisten?.();
    unlisten = null;
  };
}

/** Rust 侧缩略图结果：落盘路径 filePath，不是 Base64 */
interface RawThumbnail {
  absPath: string;
  filePath: string;
  width: number;
  height: number;
  source: ThumbnailResult['source'];
}

const NO_PREVIEW_SVG = `data:image/svg+xml;utf8,${encodeURIComponent(
  '<svg xmlns="http://www.w3.org/2000/svg" width="320" height="320"><rect width="100%" height="100%" fill="#e2e8f0"/><text x="50%" y="50%" fill="#94a3b8" font-size="18" text-anchor="middle" dominant-baseline="middle">无预览</text></svg>'
)}`;

/**
 * Rust 结果 → 既有 `ThumbnailResult.dataUrl`（字段名保留，值是 asset URL）。
 * - 未命中缓存（生成中）：getThumbnail 返回 null，网格继续显示「加载中…」占位；
 * - 解码失败：Rust 通过 thumb:ready 回推 placeholder，这里映射成「无预览」SVG，不永远转圈。
 */
function mapThumbnail(raw: RawThumbnail | null, placeholderAsNoPreview: boolean): ThumbnailResult | null {
  if (!raw) return null;
  if (!raw.filePath) {
    if (!placeholderAsNoPreview) return null;
    return {
      absPath: raw.absPath,
      dataUrl: NO_PREVIEW_SVG,
      width: raw.width,
      height: raw.height,
      source: raw.source,
    };
  }
  return {
    absPath: raw.absPath,
    dataUrl: toFileUrl(raw.filePath),
    width: raw.width,
    height: raw.height,
    source: raw.source,
  };
}

const tauriApi: PhotoTagApi = {
  trashFiles: (absPaths) => invokeCmd('file_trash', { absPaths }),
  getPrefs: () => invokeCmd('prefs_get'),
  setPrefs: (patch) => invokeCmd('prefs_set', { patch }),
  aiGetSettings: () => invokeCmd('ai_get_settings'),
  aiSaveSettings: (settings) => invokeCmd('ai_save_settings', { settings }),
  aiListModels: (baseUrl, apiKey) => invokeCmd('ai_list_models', { baseUrl, apiKey }),
  aiTestApi: (baseUrl, apiKey, model) => invokeCmd('ai_test_api', { baseUrl, apiKey, model }),
  aiTagGetSettings: () => invokeCmd('ai_tag_get_settings'),
  aiTagSaveSettings: (settings) => invokeCmd('ai_tag_save_settings', { settings }),
  aiTagImage: (absPath) => invokeCmd('ai_tag_image', { absPath }),
  aiTagsApply: (req) => invokeCmd('ai_tags_apply', { req }),
  aiTagsApplyBatch: (reqs) => invokeCmd('ai_tags_apply_batch', { reqs }),
  windowMinimize: () => invokeCmd('window_minimize'),
  windowToggleMaximize: () => invokeCmd('window_toggle_maximize'),
  windowClose: () => invokeCmd('window_close'),
  isWindowMaximized: () => invokeCmd('window_is_maximized'),
  onWindowMaximized: (cb) => onEvent<boolean>('window:maximized-changed', cb),
  pickDirectory: () => invokeCmd('dialog_pick_directory'),
  listRoots: () => invokeCmd('roots_list'),
  addRoot: (path, alias) => invokeCmd('roots_add', { path, alias: alias ?? null }),
  removeRoot: (rootId) => invokeCmd('roots_remove', { rootId }),
  renameRoot: (rootId, alias) => invokeCmd('roots_rename', { rootId, alias }),
  reorderRoots: (orderedIds) => invokeCmd('roots_reorder', { orderedIds }),
  scanStart: (rootId, rootPath, scanId) => invokeCmd('scan_start', { rootId, rootPath, scanId }),
  scanCancel: () => invokeCmd('scan_cancel'),
  onScanProgress: (cb) => onEvent('scan:progress', cb),
  onScanDone: (cb) => onEvent('scan:done', cb),
  onScanError: (cb) => onEvent('scan:error', cb),
  hideFolder: (rootId, relPath) => invokeCmd('folder_hide', { rootId, relPath }),
  unhideFolder: (rootId, relPath) => invokeCmd('folder_unhide', { rootId, relPath }),
  listHiddenFolders: (rootId) => invokeCmd('folder_list_hidden', { rootId }),
  openFolderInExplorer: (absPath) => invokeCmd('folder_open_in_explorer', { absPath }),
  openExternal: (url) => invokeCmd('shell_open_external', { url }),
  revealFileInExplorer: (absPath) => invokeCmd('file_reveal_in_explorer', { absPath }),
  renameFile: (req) => invokeCmd('file_rename', { req }),
  copyFileToClipboard: (absPath) => invokeCmd('clipboard_copy_file', { absPath }),
  copyTextToClipboard: (text) => invokeCmd('clipboard_copy_text', { text }),
  readImageTags: (absPath) => invokeCmd('tags_read_image', { absPath }),
  readBulkTags: (absPaths) => invokeCmd('tags_read_bulk', { absPaths }),
  writeImageTags: (req) => invokeCmd('tags_write_image', { req }),
  writeBatchTags: (reqs) => invokeCmd('tags_write_batch', { reqs }),
  onBatchProgress: (cb) => onEvent('tags:batch-progress', cb),
  renameTag: (from, to) => invokeCmd('tags_rename', { from, to }),
  getThumbnail: async (absPath) => {
    const result = await invokeCmd<RawThumbnail | null>('thumb_get', { absPath });
    if (!result.ok) return result;
    return { ok: true, data: mapThumbnail(result.data, false) };
  },
  getThumbnails: async (absPaths) => {
    const result = await invokeCmd<RawThumbnail[]>('thumb_get_bulk', { absPaths });
    if (!result.ok) return result;
    return {
      ok: true,
      data: result.data
        .map((raw) => mapThumbnail(raw, false))
        .filter((thumb): thumb is ThumbnailResult => thumb !== null),
    };
  },
  onThumbReady: (cb) =>
    onEvent<RawThumbnail>('thumb:ready', (raw) => {
      const mapped = mapThumbnail(raw, true);
      if (mapped) cb(mapped);
    }),
  getImageInfo: (absPath) => invokeCmd('image_info', { absPath }),
  checkUpdate: () => invokeCmd('update_check'),
  downloadUpdate: () => invokeCmd('update_download'),
  installUpdate: () => invokeCmd('update_install'),
  onUpdateStatus: (cb) => onEvent('update:status', cb),
};

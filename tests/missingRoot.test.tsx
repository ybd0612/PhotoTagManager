// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import App from '../src/App';
import { useAppStore } from '../src/store/useAppStore';
import { DEFAULT_UI_PREFS } from '../shared/types';
import type { IpcResult, PhotoTagApi } from '../shared/types';

/**
 * 根目录不存在（scan_start 返回 FILE_NOT_FOUND）的展示与提示口径：
 * - 左栏树行副标题与中间空状态都提示「目录不存在」，而不是「尚未扫描」
 * - 中间不放「重新扫描」按钮，也不弹底部 snackbar
 * - 其它启动失败保持原样（snackbar + 「重新扫描」按钮），避免掩盖真实故障
 */

/** jsdom 无排版引擎：observe 后上报一次固定尺寸，让网格跳过零尺寸早退分支 */
class ReportingResizeObserver {
  private cb: (entries: { contentRect: { width: number; height: number } }[]) => void;
  constructor(cb: (entries: { contentRect: { width: number; height: number } }[]) => void) {
    this.cb = cb;
  }
  observe(el: HTMLElement): void {
    setTimeout(() => {
      if (el.isConnected) this.cb([{ contentRect: { width: 900, height: 600 } }]);
    }, 0);
  }
  unobserve(): void {
    /* noop */
  }
  disconnect(): void {
    /* noop */
  }
}

function makeApi(scanStart: PhotoTagApi['scanStart']): PhotoTagApi {
  const ok = <T,>(data: T): Promise<IpcResult<T>> => Promise.resolve({ ok: true, data });
  return {
    onScanProgress: vi.fn(() => () => undefined),
    onScanDone: vi.fn(() => () => undefined),
    onScanError: vi.fn(() => () => undefined),
    getPrefs: vi.fn(() => ok({ ...DEFAULT_UI_PREFS })),
    setPrefs: vi.fn(() => ok({ ...DEFAULT_UI_PREFS })),
    listRoots: vi.fn(() => ok([{ id: 'r1', path: 'C:/已删除/展馆团建', alias: '展馆团建', addedAt: 1 }])),
    scanStart,
    isWindowMaximized: vi.fn(() => ok(false)),
    onWindowMaximized: vi.fn(() => () => undefined),
    windowMinimize: vi.fn(() => ok(undefined)),
    windowToggleMaximize: vi.fn(() => ok(undefined)),
    windowClose: vi.fn(() => ok(undefined)),
    checkUpdate: vi.fn(() => ok({ state: 'not-available' as const })),
    onUpdateStatus: vi.fn(() => () => undefined),
    getThumbnail: vi.fn(() => ok(null)),
    getThumbnails: vi.fn(() => ok([])),
    onThumbReady: vi.fn(() => () => undefined),
    readBulkTags: vi.fn(() => ok([])),
  } as unknown as PhotoTagApi;
}

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', ReportingResizeObserver);
  useAppStore.setState({
    roots: [],
    selectedRootId: null,
    scanState: 'idle',
    scanStateByRoot: new Map(),
    scanStats: null,
    scanStatsByRoot: new Map(),
    activeScanIds: new Map(),
    tree: [],
    treesByRoot: new Map(),
    imagesByDir: new Map(),
    scannedRoots: new Set(),
    missingRoots: new Set(),
    hiddenSet: new Set(),
    tagFilter: { tags: [], mode: 'AND' },
    selectedDir: null,
    selectedImages: new Set(),
    nameQuery: '',
    tagCache: new Map(),
    tagCounts: new Map(),
    preview: null,
    snackbar: null,
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('根目录不存在的提示', () => {
  it('FILE_NOT_FOUND：中间与左栏树都提示「目录不存在」，无重新扫描按钮，不弹底部提示', async () => {
    vi.stubGlobal(
      'api',
      makeApi(
        vi.fn(async () => ({
          ok: false as const,
          error: { code: 'FILE_NOT_FOUND', message: '根目录不存在：C:/已删除/展馆团建' },
        }))
      )
    );
    render(<App />);
    await waitFor(() => {
      expect(screen.getAllByText('目录不存在')).toHaveLength(2);
    });
    expect(screen.queryByText('尚未扫描')).toBeNull();
    expect(screen.queryByText('该目录尚未扫描')).toBeNull();
    expect(screen.queryByRole('button', { name: '重新扫描' })).toBeNull();
    expect(screen.queryByText(/根目录不存在/)).toBeNull();
    expect(useAppStore.getState().missingRoots.has('r1')).toBe(true);
    expect(useAppStore.getState().snackbar).toBeNull();
  });

  it('其它启动失败仍弹 snackbar，且保留「尚未扫描」与「重新扫描」按钮', async () => {
    vi.stubGlobal(
      'api',
      makeApi(
        vi.fn(async () => ({
          ok: false as const,
          error: { code: 'IPC_ERROR', message: '其它错误' },
        }))
      )
    );
    render(<App />);
    await waitFor(() => {
      expect(screen.getByText(/启动扫描失败：其它错误/)).toBeTruthy();
      expect(screen.getByText('该目录尚未扫描')).toBeTruthy();
    });
    expect(screen.getByText('尚未扫描')).toBeTruthy();
    expect(screen.getByRole('button', { name: '重新扫描' })).toBeTruthy();
    expect(useAppStore.getState().missingRoots.has('r1')).toBe(false);
  });
});

// @vitest-environment jsdom
// 网格多选右键「AI 一键生成标签」：逐张调视觉模型，建议交给后端替换式写 XMP，不弹确认。
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { render, fireEvent, cleanup, screen, waitFor } from '@testing-library/react';
import { ThumbnailGrid } from '../src/components/ThumbnailGrid';
import { AppLayout } from '../src/components/AppLayout';
import { rootKey, useAppStore } from '../src/store/useAppStore';
import type { ImageFile, PhotoTagApi } from '../shared/types';

class ImmediateResizeObserver {
  constructor(private cb: (entries: { contentRect: { width: number; height: number } }[]) => void) {}
  observe(): void {
    this.cb([{ contentRect: { width: 1000, height: 696 } }]);
  }
  unobserve(): void {}
  disconnect(): void {}
}

const ok = <T,>(data: T) => Promise.resolve({ ok: true as const, data });
const apiMock = {
  onThumbReady: vi.fn(() => () => undefined),
  getThumbnail: vi.fn(async () => ok(null)),
  getThumbnails: vi.fn(async () => ok([])),
  readBulkTags: vi.fn(async () => ok([])),
  writeBatchTags: vi.fn(async () => ok({ okCount: 0, failCount: 0 })),
  aiTagImage: vi.fn(async () => ok([])),
  aiTagsApplyBatch: vi.fn(async () => ok({ okCount: 0, failCount: 0 })),
  revealFileInExplorer: vi.fn(async () => ok(undefined)),
  trashFiles: vi.fn(async () => ok({ trashed: [], failed: [] })),
  copyFileToClipboard: vi.fn(async () => ok(undefined)),
  onUpdateStatus: vi.fn(() => () => undefined),
  checkUpdate: vi.fn(async () => ok({ state: 'idle' as const })),
};
const api = apiMock as unknown as PhotoTagApi;

function makeImage(name: string, tags: string[] = []): ImageFile {
  return {
    id: `id-${name}`,
    absPath: `C:\\Photos\\${name}`,
    relPath: name,
    name,
    ext: '.jpg',
    size: 1024,
    mtimeMs: 1,
    dirRelPath: '',
    tags,
  };
}

const a = makeImage('a.jpg', ['已有']);
const b = makeImage('b.jpg');
const c = makeImage('c.jpg');

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', ImmediateResizeObserver);
  vi.stubGlobal('api', api);
  for (const fn of Object.values(apiMock)) fn.mockClear();
  apiMock.getThumbnails.mockResolvedValue(ok([]));
  apiMock.readBulkTags.mockResolvedValue(ok([]));
  apiMock.aiTagsApplyBatch.mockResolvedValue(ok({ okCount: 2, failCount: 0 }));
  apiMock.aiTagImage.mockResolvedValue(ok(['工作记录', '空压机', '已有']));
  useAppStore.setState({
    roots: [{ id: 'r1', path: 'C:/Photos', alias: '照片', addedAt: 1 }],
    selectedRootId: 'r1',
    selectedDir: '',
    tree: [],
    imagesByDir: new Map([[rootKey('r1', ''), [a, b, c]]]),
    scannedRoots: new Set(['r1']),
    tagCache: new Map([[a.absPath, ['已有']]]),
    selectedImages: new Set([a.id, b.id]),
    focusedAbsPath: a.absPath,
    selectionAnchorAbsPath: a.absPath,
    preview: null,
    nameQuery: '',
    tagFilter: { tags: [], mode: 'AND' },
    snackbar: null,
    aiBatchProgress: null,
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('网格多选右键 · AI 一键生成标签', () => {
  it('右键已选图片时菜单显示「AI 一键生成标签（N 张）」', () => {
    render(<ThumbnailGrid />);
    const card = screen.getByRole('button', { name: `打开图片预览：${a.name}` });
    fireEvent.contextMenu(card);
    const item = screen.getByTestId('menu-ai-tag');
    expect(item.textContent).toContain('AI 一键生成标签（2 张）');
    expect(item.hasAttribute('disabled')).toBe(false);
  });

  it('点击后对选中集逐张识别，把建议交给后端替换式写入，不弹确认框', async () => {
    render(<ThumbnailGrid />);
    fireEvent.contextMenu(screen.getByRole('button', { name: `打开图片预览：${a.name}` }));
    fireEvent.click(screen.getByTestId('menu-ai-tag'));

    await waitFor(() =>
      expect(apiMock.aiTagImage.mock.calls.map((c) => c[0]).sort()).toEqual([a.absPath, b.absPath].sort())
    );
    // a、b 都把建议标签整批交给后端做替换式差量（人工标签由后端保留）；确认框绝不出现
    await waitFor(() => expect(apiMock.aiTagsApplyBatch).toHaveBeenCalledTimes(1));
    const reqs = apiMock.aiTagsApplyBatch.mock.calls[0][0] as {
      absPath: string;
      suggested: string[];
    }[];
    expect(reqs.map((r) => r.absPath).sort()).toEqual([a.absPath, b.absPath].sort());
    expect(reqs.find((r) => r.absPath === a.absPath)?.suggested).toEqual(['工作记录', '空压机', '已有']);
    expect(reqs.find((r) => r.absPath === b.absPath)?.suggested).toEqual(['工作记录', '空压机', '已有']);
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(useAppStore.getState().snackbar).toContain('AI 已为 2 张更新标签');
  });

  it('生成期间顶栏设置旁显示进度条、网格无遮罩，且队列锁禁止重复点击', async () => {
    const releases: Array<(v: { ok: true; data: string[] }) => void> = [];
    apiMock.aiTagImage.mockImplementation(
      () =>
        new Promise((resolve) => {
          releases.push(resolve);
        })
    );
    render(<AppLayout />);
    fireEvent.contextMenu(screen.getByRole('button', { name: `打开图片预览：${a.name}` }));
    fireEvent.click(screen.getByTestId('menu-ai-tag'));

    // 进度条出现在顶栏，网格遮罩不再存在
    await waitFor(() => expect(screen.getByTestId('ai-batch-progress').textContent).toContain('AI 生成标签 0/2'));
    expect(screen.queryByTestId('grid-ai-tag-loading')).toBeNull();
    await waitFor(() => expect(releases.length).toBe(2));

    // 生成中再右键，菜单项禁用；即使强行触发点击，队列锁也拦住重复调用
    fireEvent.contextMenu(screen.getByRole('button', { name: `打开图片预览：${a.name}` }));
    expect(screen.getByTestId('menu-ai-tag').getAttribute('aria-disabled')).toBe('true');
    fireEvent.click(screen.getByTestId('menu-ai-tag'));
    expect(apiMock.aiTagImage).toHaveBeenCalledTimes(2);

    releases[0](ok(['工作记录']));
    releases[1](ok(['空压机']));
    await waitFor(() => expect(screen.queryByTestId('ai-batch-progress')).toBeNull());
    expect(useAppStore.getState().aiBatchProgress).toBeNull();
  });
});

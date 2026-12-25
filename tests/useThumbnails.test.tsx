// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { renderHook, act, cleanup } from '@testing-library/react';
import { useThumbnails } from '../src/hooks/useThumbnails';
import type { PhotoTagApi, ThumbnailResult } from '../shared/types';

const ok = <T,>(data: T) => Promise.resolve({ ok: true as const, data });

/**
 * 回归（2026-12-25 三次修正）：拖滚动条快速跳到很下面时，onItemsRendered 每帧变化，
 * 前端若用「请求过」永久挡重复，沿途被后端替换丢弃的批次会被误认为已请求，
 * 停稳后最终视口再也不发请求 → 永久灰底。
 * 正确行为：视口停稳（防抖）后，把当前视口所有「未就绪」项整批提交。
 */
describe('useThumbnails 视口批量请求', () => {
  let getThumbnails: ReturnType<typeof vi.fn>;
  let onThumbReady: ReturnType<typeof vi.fn>;
  let readyCb: ((thumb: ThumbnailResult) => void) | null;

  beforeEach(() => {
    vi.useFakeTimers();
    readyCb = null;
    // 模拟全部未命中缓存：请求只入队，结果靠 thumb:ready 逐个回推（与真实异步生成一致）
    getThumbnails = vi.fn(async () => ok([]));
    onThumbReady = vi.fn((cb: (thumb: ThumbnailResult) => void) => {
      readyCb = cb;
      return () => {
        readyCb = null;
      };
    });
    (window as unknown as { api: PhotoTagApi }).api = {
      getThumbnails,
      onThumbReady,
      readBulkTags: vi.fn(async () => ok([])),
    } as unknown as PhotoTagApi;
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('视口连续快切后停稳，最终视口全部未就绪项仍被整批提交', async () => {
    const { rerender } = renderHook(({ paths }) => useThumbnails(paths), {
      initialProps: { paths: ['A.png', 'B.png'] },
    });

    // 模拟拖滚动条：每帧换一批路径，间隔小于防抖窗口（90ms），请求都不该发出
    const frames = [
      ['C.png', 'D.png'],
      ['E.png', 'F.png'],
      ['G.png', 'H.png'],
      ['I.png', 'J.png'],
    ];
    for (const paths of frames) {
      rerender({ paths });
      await act(async () => {
        vi.advanceTimersByTime(20);
      });
    }
    expect(getThumbnails).not.toHaveBeenCalled();

    // 停稳超过防抖窗口：只提交最终视口这一批，且保持屏幕顺序
    await act(async () => {
      vi.advanceTimersByTime(120);
      await Promise.resolve();
    });
    expect(getThumbnails).toHaveBeenCalledTimes(1);
    expect(getThumbnails.mock.calls[0][0]).toEqual(['I.png', 'J.png']);
  });

  it('已就绪（收到 thumb:ready）的路径不再重复请求，视口新增项仍会提交', async () => {
    const { rerender, result } = renderHook(({ paths }) => useThumbnails(paths), {
      initialProps: { paths: ['A.png', 'B.png'] },
    });
    await act(async () => {
      vi.advanceTimersByTime(120);
      await Promise.resolve();
    });
    expect(getThumbnails.mock.calls[0][0]).toEqual(['A.png', 'B.png']);

    // 主进程回推 B.png 已就绪（A.png 未回推）
    act(() => {
      readyCb?.({ absPath: 'B.png', dataUrl: 'asset://b', width: 320, height: 200, source: 'Native' });
    });
    expect(result.current.thumbnails.has('B.png')).toBe(true);

    // 视口滚动到 A、B、C：只有未就绪的 A、C 被提交，B 不重复请求
    getThumbnails.mockClear();
    rerender({ paths: ['A.png', 'B.png', 'C.png'] });
    await act(async () => {
      vi.advanceTimersByTime(120);
      await Promise.resolve();
    });
    expect(getThumbnails).toHaveBeenCalledTimes(1);
    expect(getThumbnails.mock.calls[0][0]).toEqual(['A.png', 'C.png']);
  });
});

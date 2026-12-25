import { useCallback, useEffect, useRef, useState } from 'react';
import { call, getApi } from '../api';
import { useAppStore } from '../store/useAppStore';
import type { ThumbnailResult } from '../../shared/types';

/**
 * 视口停稳后延迟多久再整批提交缩略图请求（ms）。
 * 拖动滚动条跳到很下面时 onItemsRendered 每帧变化，防抖避免把沿途几十屏灌进后端队列。
 */
const VIEWPORT_SETTLE_MS = 90;

/**
 * 缩略图加载 hook（D4 性能策略②）：
 * - 仅请求可视区 absPath（调用方传可视区列表）
 * - 命中内存缓存跳过；订阅 thumb:ready 增量更新
 * - 同时按需批量读取可视区图片的 XMP 标签（Q7：点击目录/预览时才读取）
 *
 * 关键约定（2026-12-25 三次修正）：**「已就绪」才算数，不是「请求过」就算数**。
 * 后端是替换式队列（视口一变就丢弃旧批次），若用 requestedThumbs 永久挡重复请求，
 * 快速滚动时沿途被丢弃的批次会被误认为「已请求」，停稳后最终屏再也不发请求 → 永久灰底。
 * 因此这里只记录真正拿到缩略图的路径 + 版本，并等视口停稳后整批提交当前视口全部未就绪项。
 */
export function useThumbnails(
  absPaths: string[],
  versions?: Map<string, string>
): {
  thumbnails: Map<string, ThumbnailResult>;
} {
  const [thumbnails, setThumbnails] = useState<Map<string, ThumbnailResult>>(new Map());
  /** 已就绪路径 → 就绪时的版本；只有真正拿到缩略图（含「无预览」）才记入 */
  const readyVersions = useRef<Map<string, string>>(new Map());
  /** 最新版本表，供 thumb:ready 异步回推时记录就绪版本 */
  const versionsRef = useRef(versions);
  versionsRef.current = versions;
  const requestedTags = useRef<Set<string>>(new Set());

  const markReady = useCallback((thumb: ThumbnailResult) => {
    readyVersions.current.set(thumb.absPath, versionsRef.current?.get(thumb.absPath) ?? thumb.absPath);
    setThumbnails((prev) => {
      const next = new Map(prev);
      next.set(thumb.absPath, thumb);
      return next;
    });
  }, []);

  // 订阅主进程缩略图生成完成推送（幂等：同一 absPath 覆盖更新）
  useEffect(() => {
    return getApi().onThumbReady(markReady);
  }, [markReady]);

  // 视口停稳后整批提交当前视口所有「未就绪」缩略图。
  // 后端 request_batch 幂等（命中直接返回、未命中按序替换队列）：即便之前的请求被滚动丢弃，
  // 停稳后这一批一定能重新排上并从前往后出图，彻底解决「拖到很下面后永久灰底」。
  useEffect(() => {
    const timer = window.setTimeout(() => {
      const missing = absPaths.filter((p) => {
        const version = versions?.get(p) ?? p;
        return readyVersions.current.get(p) !== version;
      });
      if (missing.length === 0) return;
      void (async () => {
        try {
          const results = await call(getApi().getThumbnails(missing));
          for (const thumb of results) markReady(thumb);
        } catch {
          // 失败不重试：组件层用占位图兜底
        }
      })();
    }, VIEWPORT_SETTLE_MS);
    return () => window.clearTimeout(timer);
  }, [absPaths, versions, markReady]);

  // 按需批量读取可视区标签（写入 tagCache / tagCounts）
  const tagCache = useAppStore((s) => s.tagCache);
  const tagEpoch = useAppStore((s) => s.tagEpoch);
  // 标签重命名/合并后失效已请求集合，允许重新按需读取
  useEffect(() => {
    requestedTags.current.clear();
  }, [tagEpoch]);

  useEffect(() => {
    const missing = absPaths.filter((p) => !tagCache.has(p) && !requestedTags.current.has(p));
    if (missing.length === 0) return;
    missing.forEach((p) => requestedTags.current.add(p));
    let cancelled = false;

    void (async () => {
      try {
        const results = await call(getApi().readBulkTags(missing));
        if (!cancelled) {
          useAppStore.getState().setTagsForImages(results);
        }
      } catch {
        // 标签读取失败不阻塞浏览
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [absPaths, tagCache, tagEpoch]);

  return { thumbnails };
}

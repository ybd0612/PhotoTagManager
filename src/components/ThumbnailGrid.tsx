import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent, type MutableRefObject } from 'react';
import { Box, Button, Card, Chip, Menu, MenuItem, Paper, Stack, TextField, Typography } from '@mui/material';
import CheckCircleIcon from '@mui/icons-material/CheckCircle';
import AutoAwesomeIcon from '@mui/icons-material/AutoAwesome';
import { FixedSizeGrid, type GridChildComponentProps } from 'react-window';
import { rootKey, useAppStore } from '../store/useAppStore';
import { useThumbnails } from '../hooks/useThumbnails';
import { rescan } from '../hooks/useScan';
import { useTrashImages } from '../hooks/useTrashImages';
import { useRenameImage } from '../hooks/useRenameImage';
import { call, getApi, toFileUrl } from '../api';
import { collectDirAndDescendants } from '../utils/folders';
import { isEditableTarget } from '../utils/keyboard';
import { matchTag, ROW_RATIO, sortImages, THUMB_SIZES } from '../utils/viewFilters';
import { overlay, tokens } from '../theme/tokens';
import type { ImageFile, ThumbnailResult } from '../../shared/types';

/**
 * 缩略图网格（R09）：react-window 虚拟滚动，只渲染可视区；D4 性能策略④。
 * 支持 Ctrl/⌘ 单击切换、Shift+单击区间多选、点击预览；标签角标右下角展示。
 *
 * 键盘模型（2026-10-21）：**容器聚焦 + 单游标**，不给每个 cell 加 tabIndex。
 * 两条理由：① 一屏几十个 tile 都是 tab stop 时 Tab 键等于废掉；
 * ② react-window 会卸载视口外的 cell，焦点挂在 cell 上一滚动就掉到 body，方向键随即失效。
 * 所以焦点始终在容器上，cell 只是画布：游标由 aria-activedescendant 指认。
 *
 * 三态分离：游标（方向键，只管"我在哪"）/ 多选（Shift+方向、Shift+单击、Ctrl+A、Ctrl+单击）/ 预览（Enter）。
 * 方向键不动多选——批量条那套依赖 Ctrl 多选，改成"单选替换"要把扩展选择全部重做。
 */

/** 网格间距：走 8pt 刻度的 s4（16px）。比原来的 12 松一档，tile 之间的呼吸感是「高级」的一半来源 */
const GAP = 16;

/** 单元格 DOM id：容器用 aria-activedescendant 指认游标（读屏跟着走） */
const cellDomId = (index: number): string => `ptm-grid-cell-${index}`;

/** 批量标签输入框的 id：多选后按 T 要跨组件把焦点送进去（id 在这里是契约） */
const BATCH_TAG_INPUT_ID = 'ptm-batch-tag-input';

/**
 * 容器与 window 兜底共用的最小事件形状：React 合成事件与原生 KeyboardEvent 都满足。
 * target 用来判断是不是在输入框里（isEditableTarget）。
 */
type GridKeyEvent = Pick<KeyboardEvent, 'key' | 'shiftKey' | 'ctrlKey' | 'altKey' | 'metaKey' | 'preventDefault'> & {
  target?: EventTarget | null;
};

/** 缩略图生成前的纯色底：加载提示交给叠加的 SpinKit 呼吸点，不在这里画文字以免重叠 */
const PLACEHOLDER = `data:image/svg+xml;utf8,${encodeURIComponent(
  `<svg xmlns="http://www.w3.org/2000/svg" width="160" height="140"><rect width="100%" height="100%" fill="#f1f3f6"/></svg>`
)}`;

/**
 * Cell 必须是模块顶层的稳定组件，绝不能内联在 ThumbnailGrid 函数体内。
 * 原因（真机实测 2026-12-25）：内联 cell 每次 store 更新都是新函数引用，react-window
 * 会据此卸载重建 cell DOM；而卡片 onMouseDown 会把游标写进 store，于是「按下 → 松开」
 * 之间卡片节点被换掉，浏览器按 DOM 规范把 click 派发到共同祖先，卡片的 onClick 收不到，
 * 表现为 Ctrl/Shift 多选甚至普通单击全部失效（jsdom 的 fireEvent.click 直接派发，绕过了
 * mousedown→重建这条链，所以单测一直全过）。把 Cell 提到顶层 + 走 itemData 传参后，
 * DOM 节点恒定，只更新 props，click 稳定送达。
 */
interface GridCellData {
  cols: number;
  filtered: ImageFile[];
  thumbnails: Map<string, ThumbnailResult>;
  tagCache: Map<string, string[]>;
  selectedImages: Set<string>;
  focusedAbsPath: string | null;
  imageErrors: Set<string>;
  retryNonce: Map<string, number>;
  /** 捕获 mousedown 那一刻的修饰键：Windows 上「先松 Ctrl 再松鼠标」时 click.ctrlKey 已为 false */
  modsRef: MutableRefObject<{ ctrl: boolean; shift: boolean }>;
  onFocusCell: (absPath: string) => void;
  onCellClick: (image: ImageFile, index: number, ctrl: boolean, shift: boolean) => void;
  onContextMenu: (event: MouseEvent, image: ImageFile) => void;
  onMarkError: (absPath: string) => void;
  onRetry: (absPath: string) => void;
}

function GridCell({ columnIndex, rowIndex, style, data }: GridChildComponentProps<GridCellData>): JSX.Element | null {
  const {
    cols,
    filtered,
    thumbnails,
    tagCache,
    selectedImages,
    focusedAbsPath,
    imageErrors,
    retryNonce,
    modsRef,
    onFocusCell,
    onCellClick,
    onContextMenu,
    onMarkError,
    onRetry,
  } = data;
  const index = rowIndex * cols + columnIndex;
  const image = filtered[index];
  if (!image) return null;
  const thumb = thumbnails.get(image.absPath);
  const directPreview = image.ext === '.gif' || image.ext === '.webp';
  const tags = tagCache.get(image.absPath) ?? image.tags ?? [];
  const selected = selectedImages.has(image.id);
  const focused = image.absPath === focusedAbsPath;
  const imageError = imageErrors.has(image.absPath);
  const nonce = retryNonce.get(image.absPath) ?? 0;
  const imageSrc = directPreview ? toFileUrl(image.absPath) : (thumb?.dataUrl ?? PLACEHOLDER);

  return (
    // 子项不再是 tab stop：键盘入口只有一个（外层容器），见文件头注释
    <div style={{ ...style, padding: GAP / 2 }} role="gridcell" id={cellDomId(index)} aria-selected={selected}>
      <Card
        className="relative h-full w-full cursor-pointer select-none overflow-hidden"
        role="button"
        aria-label={`打开图片预览：${image.name}`}
        onClick={(e) => {
          // 修饰键取 click 与 mousedown 的并集：既能读按下时的键，也兼容「先松键再松鼠标」
          const ctrl = e.ctrlKey || e.metaKey || modsRef.current.ctrl;
          const shift = e.shiftKey || modsRef.current.shift;
          modsRef.current = { ctrl: false, shift: false };
          onCellClick(image, index, ctrl, shift);
        }}
        // 先于容器 focus 落游标：否则容器 onFocus 会先把游标拽到第一张，再被 click 覆盖，肉眼闪一下
        onMouseDown={(e) => {
          modsRef.current = { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey };
          onFocusCell(image.absPath);
        }}
        onContextMenu={(e) => onContextMenu(e, image)}
        sx={{
          // 静止态不带阴影：一屏几十个 tile 同时画阴影是纯绘制开销，而 tile 本身就是照片，
          // 边界由画面与画布的色调差给出，不需要阴影来划。阴影只在 hover 出现（那一次才付）
          transition: 'transform var(--ptm-t-base) var(--ptm-ease), box-shadow var(--ptm-t-base) var(--ptm-ease)',
          '& img': { transition: 'transform 320ms var(--ptm-ease)' },
          // hover 光泽扫过：一道斜向高光从左扫到右，平时停在画面外不付绘制
          '&::before': {
            content: '""',
            position: 'absolute',
            inset: 0,
            zIndex: 2,
            pointerEvents: 'none',
            background: 'linear-gradient(115deg, transparent 30%, rgba(255,255,255,0.38) 48%, transparent 66%)',
            transform: 'translateX(-120%)',
            transition: 'transform 520ms var(--ptm-ease)',
          },
          '&:hover::before': { transform: 'translateX(120%)' },
          '&:hover': { transform: 'translateY(-3px) scale(1.015)', boxShadow: 'var(--ptm-shadow-pop)' },
          '&:hover img': { transform: 'scale(1.06)' },
          // 选中：内描边用伪元素画，好让「游标」的外环（outline）与它叠加而不互相覆盖；
          // hover 的 box-shadow 也压不到它。再压一层主色半透明底，一眼看得出这张被选了
          ...(selected
            ? {
                bgcolor: 'primary.soft',
                '&::after': {
                  content: '""',
                  position: 'absolute',
                  inset: 0,
                  border: '2px solid',
                  borderColor: 'primary.main',
                  borderRadius: 'inherit',
                  pointerEvents: 'none',
                },
              }
            : {}),
          // 游标：外环 + 深一档主色，与「选中」的内描边分成两档，同屏共存也读得清
          ...(focused ? { outline: '2px solid', outlineColor: 'primary.dark', outlineOffset: '2px' } : {}),
        }}
      >
        {imageError ? (
          <Stack alignItems="center" justifyContent="center" spacing={1} className="h-full w-full bg-surface-2">
            <Typography variant="caption" color="error" role="status">
              图片加载失败
            </Typography>
            <Button
              size="small"
              onClick={(event) => {
                event.stopPropagation();
                onRetry(image.absPath);
              }}
            >
              重试
            </Button>
          </Stack>
        ) : (
          <img
            key={`${image.absPath}-${nonce}`}
            src={imageSrc}
            alt={`图片：${image.name}`}
            aria-label={`图片：${image.name}`}
            onError={() => onMarkError(image.absPath)}
            loading="lazy"
            className="h-full w-full object-cover"
            draggable={false}
          />
        )}
        {/* 缩略图仍在生成时叠一个 SpinKit 呼吸点；就绪后随 img 一起被真实画面盖住 */}
        {!imageError && !directPreview && !thumb && (
          <Box
            className="sk-pulse pointer-events-none absolute left-1/2 top-1/2"
            aria-hidden="true"
            sx={{
              '--sk-size': '18px',
              '--sk-color': 'var(--ptm-accent)',
              transform: 'translate(-50%, -50%)',
            }}
          />
        )}
        {/* 选中标记 */}
        {selected && (
          <CheckCircleIcon
            sx={{
              position: 'absolute',
              top: 6,
              right: 6,
              fontSize: 22,
              color: 'primary.main',
              bgcolor: 'background.paper',
              borderRadius: '50%',
            }}
          />
        )}
        {/* 标签角标：常驻左上，平时就能看出这张图归在哪一组标签下 */}
        {tags.length > 0 && (
          <Box className="pointer-events-none absolute left-2 top-2 flex max-w-[78%] flex-wrap justify-start gap-1">
            {tags.slice(0, 2).map((tag) => (
              <Chip
                key={tag}
                label={tag}
                size="small"
                sx={{
                  height: 20,
                  px: 0.5,
                  fontSize: 11,
                  fontWeight: 500,
                  bgcolor: overlay.chipOnImage,
                  color: 'text.primary',
                }}
              />
            ))}
            {tags.length > 2 && (
              <Chip
                label={`+${tags.length - 2}`}
                size="small"
                sx={{
                  height: 20,
                  px: 0.5,
                  fontSize: 11,
                  fontWeight: 500,
                  bgcolor: overlay.chipOnImage,
                  color: 'text.secondary',
                }}
              />
            )}
          </Box>
        )}
        {/* 文件名：**常驻**（2026-10-20 用户要求「外层预览的时候就有这个文件名」）。
            原实现是悬停/聚焦才浮现，那是"不打扰看图"的取舍，但这张照片管理器里
            文件名本身就是主要信息（尤其相机导出的 DSCxxxx.JPG 全是序号，不显示就没法分辨），
            所以改成常驻。渐变遮罩保留 —— 白字压在任何画面上都要靠它保证读得出。 */}
        <Box
          className="absolute bottom-0 left-0 right-0 flex items-end px-2 py-1"
          sx={{
            pointerEvents: 'none',
            background: `linear-gradient(transparent, ${tokens.overlay.captionScrim})`,
          }}
        >
          <Typography
            noWrap
            variant="caption"
            sx={{ minWidth: 0, color: 'white', textShadow: overlay.textOnImage }}
            title={image.name}
          >
            {image.name}
          </Typography>
        </Box>
      </Card>
    </div>
  );
}

/** 多标签筛选：AND（默认，更精确）/ OR */
function applyTagFilter(
  images: ImageFile[],
  tags: string[],
  mode: 'AND' | 'OR',
  tagCache: Map<string, string[]>
): ImageFile[] {
  if (tags.length === 0) return images;
  return images.filter((image) => {
    const imageTags = tagCache.get(image.absPath) ?? image.tags ?? [];
    if (mode === 'AND') return tags.every((t) => imageTags.includes(t));
    return tags.some((t) => imageTags.includes(t));
  });
}

interface GridRange {
  r0: number;
  r1: number;
  c0: number;
  c1: number;
}

export function ThumbnailGrid(): JSX.Element {
  const selectedRootId = useAppStore((s) => s.selectedRootId);
  const scannedRoots = useAppStore((s) => s.scannedRoots);
  const missingRoots = useAppStore((s) => s.missingRoots);
  const selectedDir = useAppStore((s) => s.selectedDir);
  const tree = useAppStore((s) => s.tree);
  const imagesByDir = useAppStore((s) => s.imagesByDir);
  const tagFilter = useAppStore((s) => s.tagFilter);
  const tagCache = useAppStore((s) => s.tagCache);
  const selectedImages = useAppStore((s) => s.selectedImages);
  const setPreview = useAppStore((s) => s.setPreview);
  // 游标（键盘焦点位置）与「把焦点送回网格」的请求计数
  const focusedAbsPath = useAppStore((s) => s.focusedAbsPath);
  const gridFocusTick = useAppStore((s) => s.gridFocusTick);
  const nameQuery = useAppStore((s) => s.nameQuery);
  const sortKey = useAppStore((s) => s.sortKey);
  const sortDir = useAppStore((s) => s.sortDir);
  const thumbSize = useAppStore((s) => s.thumbSize);

  // 递归汇总：选中目录 + 全部后代目录的图片（选根目录 = 全盘图片），按当前根分桶
  const images = useMemo(() => {
    if (selectedRootId === null || selectedDir === null) return [];
    const dirs = collectDirAndDescendants(tree, selectedDir);
    const list: ImageFile[] = [];
    for (const d of dirs) {
      const arr = imagesByDir.get(rootKey(selectedRootId, d));
      if (arr) list.push(...arr);
    }
    // 这里不排序：排序是视图偏好，交给下面的 sortImages，否则"名称降序"永远翻不过来
    return list;
  }, [selectedRootId, selectedDir, tree, imagesByDir]);
  const rootScanned = selectedRootId !== null && scannedRoots.has(selectedRootId);
  const rootMissing = selectedRootId !== null && missingRoots.has(selectedRootId);
  // 三段管道：已选标签精确筛选 → 搜索框标签子串匹配 → 排序
  const filtered = useMemo(
    () =>
      sortImages(
        matchTag(applyTagFilter(images, tagFilter.tags, tagFilter.mode, tagCache), nameQuery, tagCache),
        sortKey,
        sortDir
      ),
    [images, tagFilter.tags, tagFilter.mode, tagCache, nameQuery, sortKey, sortDir]
  );

  const [size, setSize] = useState({ width: 0, height: 0 });
  const [range, setRange] = useState<GridRange | null>(null);
  const [contextMenu, setContextMenu] = useState<{
    mouseX: number;
    mouseY: number;
    image: ImageFile;
    paths: string[];
  } | null>(null);
  const { askTrash, dialog: trashDialog } = useTrashImages();
  const { askRename, dialog: renameDialog } = useRenameImage();
  const [imageErrors, setImageErrors] = useState<Set<string>>(new Set());
  const [retryNonce, setRetryNonce] = useState<Map<string, number>>(new Map());
  /** 多选右键「AI 一键生成标签」的进度：null = 空闲，否则显示遮罩并阻止重复触发 */
  const [aiBatch, setAiBatch] = useState<{ done: number; total: number } | null>(null);
  // 捕获 mousedown 那一刻的修饰键，供 GridCell 的 click 兜底（应对先松 Ctrl 再松鼠标）
  const modsRef = useRef<{ ctrl: boolean; shift: boolean }>({ ctrl: false, shift: false });

  const markImageError = (path: string): void => {
    setImageErrors((previous) => new Set(previous).add(path));
  };
  const retryImage = (path: string): void => {
    setImageErrors((previous) => {
      const next = new Set(previous);
      next.delete(path);
      return next;
    });
    setRetryNonce((previous) => {
      const next = new Map(previous);
      next.set(path, (next.get(path) ?? 0) + 1);
      return next;
    });
  };

  /**
   * 容器测尺走回调式 ref，不用 useEffect + []。
   * 原因：本组件有三个分支各自渲染一个带 ref 的 div（首帧的量尺占位、空态/扫描提示、网格容器），
   * effect 只在挂载那一次跑，绑到的是首帧那个占位 div；分支一切换，被观察的节点就被摘出文档，
   * 观察器从此不再回调，尺寸永远停在"还没有多选条"时的高度——批量条一出现，网格就溢出压住底部状态栏。
   */
  const observerRef = useRef<ResizeObserver | null>(null);
  /** 网格滚动实例：方向键移动后要 scrollToItem 把人跟过去 */
  const gridRef = useRef<FixedSizeGrid>(null);
  /** 真正带 tabIndex 的网格容器（首帧量尺分支和空态分支也走 attachContainer，不能混用） */
  const gridHostRef = useRef<HTMLDivElement | null>(null);
  /** 已处理过的焦点回位请求：避免筛选/重渲时反复抢焦点 */
  const handledFocusTick = useRef(0);
  const attachContainer = useCallback((el: HTMLDivElement | null) => {
    observerRef.current?.disconnect();
    observerRef.current = null;
    if (!el) return;
    // 不额外同步读 clientWidth：observe 之后浏览器会立即为这个新的观察对象上报一次初始尺寸
    const ro = new ResizeObserver((entries) => {
      const rect = entries[0].contentRect;
      setSize({ width: rect.width, height: rect.height });
    });
    ro.observe(el);
    observerRef.current = ro;
  }, []);
  // 不再额外写一条卸载时 disconnect 的 effect：开发态 StrictMode 会模拟「卸载→重挂」，
  // 那条 cleanup 会在重挂的新观察器建好之后才跑，把刚绑上的那个 disconnect 掉，
  // 导致尺寸永远量不到、网格停在空占位分支。生命周期回收已有两条更精确的路径：
  // ref 回调收到 null 时 disconnect、换节点时先 disconnect 旧的。
  /**
   * 网格分支的容器 ref：既要测尺（attachContainer），又要作为键盘焦点宿主。
   * 用 useCallback 稳定下来——内联箭头函数每次渲染都是新引用，React 会先解绑 null 再绑回，
   * ResizeObserver 跟着反复重建。
   */
  const attachGridHost = useCallback(
    (el: HTMLDivElement | null) => {
      gridHostRef.current = el;
      attachContainer(el);
    },
    [attachContainer]
  );
  // 列宽基准来自偏好档位；列宽再自适应填满容器，避免右侧留白。行高按 168×148 的比例跟随
  const baseColWidth = THUMB_SIZES[thumbSize];
  const cols = Math.max(1, Math.floor((size.width + GAP) / (baseColWidth + GAP)));
  const colWidth = Math.max(baseColWidth, Math.floor((size.width - (cols - 1) * GAP) / cols));
  const rowHeightPx = Math.round(colWidth * ROW_RATIO);
  const rowCount = Math.ceil(filtered.length / cols);

  /** 游标在当前筛选结果里的位置；-1 = 没有游标（或原目标已被筛掉） */
  const focusedIndex = useMemo(
    () => (focusedAbsPath === null ? -1 : filtered.findIndex((image) => image.absPath === focusedAbsPath)),
    [filtered, focusedAbsPath]
  );
  /** 可见行数：PageUp/PageDown 一屏一屏走 */
  const visibleRows = range ? Math.max(1, range.r1 - range.r0 + 1) : 1;

  const scrollToIndex = useCallback(
    (index: number): void => {
      if (index < 0 || index >= filtered.length || cols <= 0) return;
      gridRef.current?.scrollToItem({
        rowIndex: Math.floor(index / cols),
        columnIndex: index % cols,
        align: 'auto',
      });
    },
    [cols, filtered.length]
  );

  /**
   * 把游标落到 index。
   * extend = 按住 Shift：从锚点一路扩到 index，**替换**成这段连续区间（资源管理器同款）；
   * 不按 Shift：只移游标，多选原样不动（用户明确要求方向键不碰选择）。
   */
  const applyFocus = useCallback(
    (index: number, extend: boolean): void => {
      const target = filtered[index];
      if (!target) return;
      const state = useAppStore.getState();
      const anchor =
        state.selectionAnchorAbsPath && filtered.some((image) => image.absPath === state.selectionAnchorAbsPath)
          ? state.selectionAnchorAbsPath
          : target.absPath;
      state.setFocusedAbsPath(target.absPath);
      if (extend) {
        const anchorIndex = filtered.findIndex((image) => image.absPath === anchor);
        const from = anchorIndex < 0 ? index : Math.min(anchorIndex, index);
        const to = anchorIndex < 0 ? index : Math.max(anchorIndex, index);
        state.setSelection(new Set(filtered.slice(from, to + 1).map((image) => image.id)));
        // 锚点保持不动：连按 Shift+方向 才是"从起点一路扩"；没锚点时才拿当前位置当起点
        if (anchorIndex < 0) state.setSelectionAnchor(target.absPath);
      } else {
        // 不带 Shift 的落点成为下一次 Shift 扩展的锚点
        state.setSelectionAnchor(target.absPath);
      }
    },
    [filtered]
  );

  const moveFocus = useCallback(
    (delta: number, extend: boolean): void => {
      if (filtered.length === 0) return;
      if (focusedIndex < 0) {
        // 还没有游标：向下/向右从第一张起，向上/向左从最后一张起
        const start = delta >= 0 ? 0 : filtered.length - 1;
        applyFocus(start, extend);
        scrollToIndex(start);
        return;
      }
      const next = Math.max(0, Math.min(filtered.length - 1, focusedIndex + delta));
      applyFocus(next, extend);
      scrollToIndex(next);
    },
    [applyFocus, filtered.length, focusedIndex, scrollToIndex]
  );

  const focusLineEdge = useCallback(
    (side: 'start' | 'end', whole: boolean): void => {
      if (filtered.length === 0) return;
      const base = focusedIndex < 0 ? 0 : focusedIndex;
      const rowStart = Math.floor(base / cols) * cols;
      const index = whole
        ? side === 'start'
          ? 0
          : filtered.length - 1
        : side === 'start'
          ? rowStart
          : Math.min(rowStart + cols - 1, filtered.length - 1);
      applyFocus(index, false);
      scrollToIndex(index);
    },
    [applyFocus, cols, filtered.length, focusedIndex, scrollToIndex]
  );

  const selectAllVisible = useCallback((): void => {
    if (filtered.length === 0) return;
    const state = useAppStore.getState();
    state.setSelection(new Set(filtered.map((image) => image.id)));
    state.setSelectionAnchor(filtered[focusedIndex >= 0 ? focusedIndex : 0].absPath);
    if (focusedIndex < 0) {
      state.setFocusedAbsPath(filtered[0].absPath);
      scrollToIndex(0);
    }
  }, [filtered, focusedIndex, scrollToIndex]);

  /**
   * 键盘逻辑本体。容器 onKeyDown 与 window 兜底共用一个实现：
   * 前者管「焦点已经在网格里」，后者管「焦点被点到了别处」。
   * 参数只要最小事件形状，React 合成事件与原生 KeyboardEvent 都能直接喂进来。
   */
  const handleGridKey = (event: GridKeyEvent): void => {
    if (isEditableTarget(event.target ?? null)) return;
    const extend = event.shiftKey;
    switch (event.key) {
      case 'ArrowLeft':
        event.preventDefault();
        moveFocus(-1, extend);
        break;
      case 'ArrowRight':
        event.preventDefault();
        moveFocus(1, extend);
        break;
      case 'ArrowUp':
        event.preventDefault();
        moveFocus(-cols, extend);
        break;
      case 'ArrowDown':
        event.preventDefault();
        moveFocus(cols, extend);
        break;
      case 'PageUp':
        event.preventDefault();
        moveFocus(-visibleRows * cols, extend);
        break;
      case 'PageDown':
        event.preventDefault();
        moveFocus(visibleRows * cols, extend);
        break;
      case 'Home':
        event.preventDefault();
        focusLineEdge('start', event.ctrlKey);
        break;
      case 'End':
        event.preventDefault();
        focusLineEdge('end', event.ctrlKey);
        break;
      case 'Enter':
        // 只有 Enter 打开预览（空格归多选，2026-10-21 用户明确）
        if (focusedIndex >= 0) {
          event.preventDefault();
          setPreview(filtered[focusedIndex], filtered);
        }
        break;
      case ' ': {
        // 空格 = 选中 / 反选当前游标：方向键移、空格勾，就是多选
        if (focusedIndex < 0) break;
        event.preventDefault();
        const target = filtered[focusedIndex];
        const state = useAppStore.getState();
        state.toggleSelectImage(target.id);
        state.setSelectionAnchor(target.absPath);
        // 焦点留在网格里，连按空格能一张张勾下去
        gridHostRef.current?.focus({ preventScroll: true });
        break;
      }
      case 'a':
      case 'A':
        if (event.ctrlKey && !event.altKey && !event.metaKey) {
          event.preventDefault();
          selectAllVisible();
        }
        break;
      case 'F2':
        // 重命名的键盘入口：与右键菜单同一个框、同一条 IPC
        if (focusedIndex >= 0) {
          event.preventDefault();
          askRename(filtered[focusedIndex]);
        }
        break;
      case 'Delete': {
        // 移到回收站：多选口径与右键菜单完全一致（游标在选中集里就整批）
        if (focusedIndex < 0) break;
        event.preventDefault();
        askTrash(pathsFor(filtered[focusedIndex]));
        break;
      }
      case 'c':
      case 'C':
        if (event.ctrlKey && !event.altKey && !event.metaKey && focusedIndex >= 0) {
          event.preventDefault();
          void copyImageFile(filtered[focusedIndex].absPath);
        }
        break;
      case 't':
      case 'T':
        // 多选后直接进批量标签框：不用再去点那条工具行
        if (event.ctrlKey || event.altKey || event.metaKey) break;
        if (useAppStore.getState().selectedImages.size === 0) break;
        event.preventDefault();
        document.getElementById(BATCH_TAG_INPUT_ID)?.focus();
        break;
      case 'Escape':
        if (useAppStore.getState().selectedImages.size > 0) {
          event.preventDefault();
          useAppStore.getState().clearSelection();
        }
        break;
      case 'ContextMenu':
      case 'F10': {
        // Shift+F10 是键盘上的右键菜单；裸 F10 留给系统
        if (event.key === 'F10' && !event.shiftKey) break;
        if (focusedIndex < 0) break;
        event.preventDefault();
        // 游标那张的屏幕位置：虚拟滚动下只能从 DOM 取，取不到就退回窗口中心
        const rect = document.getElementById(cellDomId(focusedIndex))?.getBoundingClientRect();
        openContextMenu(
          filtered[focusedIndex],
          rect ? rect.left + rect.width / 2 : window.innerWidth / 2,
          rect ? rect.top + rect.height / 2 : window.innerHeight / 2
        );
        break;
      }
      default:
        break;
    }
  };

  // 兜底监听只挂一次，逻辑本体每次渲染都会重建，用 ref 取最新那份
  const handleGridKeyRef = useRef(handleGridKey);
  handleGridKeyRef.current = handleGridKey;

  /**
   * window 级兜底（2026-10-21 用户第二次反馈「点一下之后方向键失效」）。
   *
   * 焦点可能被点到树行、状态栏、卡片以外的地方，容器的 onKeyDown 就收不到。
   * 这里接管网格语义键，但有四道闸不许越界：
   * ① 输入框/文本域里的按键归它们自己；② 预览开着时归预览（←/→ 是翻页）；
   * ③ 有 MUI 对话框压着时归对话框；④ 容器已经处理过的（defaultPrevented）直接跳过，
   * 否则一次按键会走两步（游标跳两格）。
   */
  useEffect(() => {
    const NAV_KEYS = new Set(['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'PageUp', 'PageDown']);
    const onKey = (e: KeyboardEvent): void => {
      if (e.defaultPrevented) return;
      if (isEditableTarget(e.target)) return;
      if (useAppStore.getState().preview) return;
      if (document.querySelector('.MuiDialog-root')) return;

      const ctrlA = e.ctrlKey && !e.altKey && !e.metaKey && (e.key === 'a' || e.key === 'A');
      const ctrlC = e.ctrlKey && !e.altKey && !e.metaKey && (e.key === 'c' || e.key === 'C');
      const isNav = NAV_KEYS.has(e.key);
      const isEnterOrSpace = e.key === 'Enter' || e.key === ' ';
      const isF2 = e.key === 'F2';
      const isDelete = e.key === 'Delete';
      const isT = !e.ctrlKey && !e.altKey && !e.metaKey && (e.key === 't' || e.key === 'T');
      if (!isNav && !ctrlA && !ctrlC && !isDelete && !isT && !isEnterOrSpace && !isF2) return;

      // 焦点在按钮/链接/菜单项上时，Enter、空格、F2 归控件自己：
      // 否则「点过设置按钮再按 Enter」会变成打开预览，按钮反而没反应
      const target = e.target as HTMLElement | null;
      const onControl = !!target?.closest?.('button, a, [role="button"], [role="menuitem"]');
      if (onControl && (isEnterOrSpace || isF2)) return;

      gridHostRef.current?.focus({ preventScroll: true });
      handleGridKeyRef.current({
        key: e.key,
        shiftKey: e.shiftKey,
        ctrlKey: e.ctrlKey,
        altKey: e.altKey,
        metaKey: e.metaKey,
        target: e.target,
        preventDefault: () => e.preventDefault(),
      });
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  /** 容器拿到焦点时还没有游标（Tab 进来 / 关掉预览回来），把游标落到第一张 */
  const handleGridFocus = (event: React.FocusEvent<HTMLDivElement>): void => {
    if (event.target !== event.currentTarget) return;
    const state = useAppStore.getState();
    if (state.focusedAbsPath && filtered.some((image) => image.absPath === state.focusedAbsPath)) return;
    if (filtered.length === 0) return;
    applyFocus(0, false);
    scrollToIndex(0);
  };

  // 预览/对话框关掉后把焦点送回网格，并滚到游标——否则键盘链断在 body 上
  useEffect(() => {
    if (gridFocusTick === handledFocusTick.current) return;
    const host = gridHostRef.current;
    if (!host || size.width <= 0) return;
    handledFocusTick.current = gridFocusTick;
    host.focus({ preventScroll: true });
    scrollToIndex(focusedIndex >= 0 ? focusedIndex : 0);
  }, [gridFocusTick, size.width, focusedIndex, scrollToIndex]);

  // 可视区 absPath（仅请求视口内缩略图/标签）
  const visibleAbsPaths = useMemo(() => {
    if (!range || cols === 0) {
      return filtered.slice(0, 60).map((img) => img.absPath);
    }
    const start = range.r0 * cols + range.c0;
    const end = range.r1 * cols + range.c1 + 1;
    return filtered.slice(Math.max(0, start), Math.min(filtered.length, end)).map((img) => img.absPath);
  }, [range, filtered, cols]);

  const thumbnailVersions = useMemo(
    () => new Map(filtered.map((image) => [image.absPath, `${image.mtimeMs}:${image.size}`])),
    [filtered]
  );
  const { thumbnails } = useThumbnails(visibleAbsPaths, thumbnailVersions);

  const handleCellClick = (image: ImageFile, index: number, ctrl: boolean, shift: boolean): void => {
    const state = useAppStore.getState();
    // 点谁谁的游标就落谁身上：从预览回来时方向键从这里继续走
    state.setFocusedAbsPath(image.absPath);
    if (ctrl) {
      // Ctrl/⌘ + 单击：显式多选切换
      state.toggleSelectImage(image.id);
      state.setSelectionAnchor(image.absPath);
      // 多选时焦点要留在网格里，否则紧接着按方向键没反应
      gridHostRef.current?.focus({ preventScroll: true });
      return;
    }
    if (shift) {
      // Shift + 单击：从锚点一路选到这一张，与 Shift+方向键同口径（复用 applyFocus）；
      // 焦点留在网格，紧接着可继续 Shift+单击/方向键扩选或空格勾下一张
      applyFocus(index, true);
      gridHostRef.current?.focus({ preventScroll: true });
      return;
    }
    state.setSelectionAnchor(image.absPath);
    // 普通单击：仅打开预览，不改变选中状态（多选需 Ctrl/⌘ 或 Shift，避免误选）
    setPreview(image, filtered);
  };

  /**
   * 右键时决定这次动手的范围：右键的那张若在多选集内 → 整个选中集（与批量打标同口径，
   * 从 imagesByDir 取，不受当前筛选影响）；否则只动这一张。
   */
  const pathsFor = (image: ImageFile): string[] => {
    const { selectedImages, imagesByDir } = useAppStore.getState();
    if (!selectedImages.has(image.id)) return [image.absPath];
    const selected: string[] = [];
    for (const arr of imagesByDir.values()) {
      for (const img of arr) if (selectedImages.has(img.id)) selected.push(img.absPath);
    }
    return selected.length > 0 ? selected : [image.absPath];
  };

  const openContextMenu = (image: ImageFile, mouseX: number, mouseY: number): void => {
    setContextMenu({ mouseX, mouseY, image, paths: pathsFor(image) });
  };

  const handleContextMenu = (event: MouseEvent, image: ImageFile): void => {
    event.preventDefault();
    openContextMenu(image, event.clientX, event.clientY);
  };

  const handleRevealInExplorer = async (): Promise<void> => {
    const image = contextMenu?.image;
    setContextMenu(null);
    if (!image) return;
    try {
      await call(getApi().revealFileInExplorer(image.absPath));
    } catch (error) {
      useAppStore
        .getState()
        .setSnackbar(`在资源管理器中打开失败：${error instanceof Error ? error.message : String(error)}`);
    }
  };

  /**
   * 多选右键「AI 一键生成标签」：对 paths 逐张调视觉模型，建议标签直接按差量写 XMP，不弹确认框。
   * 限并发 3 避免一次打满视觉服务；单张失败不中断其余，最后汇总一次批量写 + 回填缓存。
   */
  const handleAiBatchTag = async (): Promise<void> => {
    const paths = contextMenu?.paths ?? [];
    setContextMenu(null);
    if (aiBatch !== null || paths.length === 0) return;
    const state = useAppStore.getState();
    setAiBatch({ done: 0, total: paths.length });
    const addReqs: { absPath: string; add: string[] }[] = [];
    let recognizeFailed = 0;
    try {
      const queue = [...paths];
      const worker = async (): Promise<void> => {
        while (queue.length > 0) {
          const absPath = queue.shift();
          if (!absPath) return;
          try {
            const suggested = await call(getApi().aiTagImage(absPath));
            const current = useAppStore.getState().tagCache.get(absPath) ?? [];
            const toAdd = suggested.filter((t) => !current.includes(t));
            if (toAdd.length > 0) addReqs.push({ absPath, add: toAdd });
          } catch {
            recognizeFailed += 1;
          }
          setAiBatch((prev) => (prev ? { ...prev, done: prev.done + 1 } : null));
        }
      };
      await Promise.all(Array.from({ length: Math.min(3, paths.length) }, () => worker()));
      if (addReqs.length > 0) {
        const res = await call(getApi().writeBatchTags(addReqs));
        const results = await call(getApi().readBulkTags(addReqs.map((r) => r.absPath)));
        useAppStore.getState().setTagsForImages(results);
        state.setSnackbar(
          `AI 已为 ${res.okCount} 张写入标签${res.failCount > 0 ? `，${res.failCount} 张写入失败` : ''}` +
            (recognizeFailed > 0 ? `，${recognizeFailed} 张识别失败` : '')
        );
      } else if (recognizeFailed > 0) {
        state.setSnackbar(`AI 识别失败 ${recognizeFailed} 张，其余无新增标签`);
      } else {
        state.setSnackbar('AI 未生成新标签（建议标签均已存在）');
      }
    } catch (err) {
      state.setSnackbar(`AI 一键生成标签失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setAiBatch(null);
    }
  };

  /** Ctrl+C：复制文件到剪贴板（资源管理器可直接粘贴），与预览里那条是同一个 IPC 通道 */
  const copyImageFile = async (absPath: string): Promise<void> => {
    const state = useAppStore.getState();
    try {
      await call(getApi().copyFileToClipboard(absPath));
      state.setSnackbar('已复制文件，可在资源管理器中粘贴');
    } catch {
      state.setSnackbar('复制文件失败');
    }
  };

  if (size.width <= 0) {
    return <div ref={attachContainer} className="h-full w-full" />;
  }

  if (filtered.length === 0) {
    const scanState =
      selectedRootId === null ? 'idle' : (useAppStore.getState().scanStateByRoot.get(selectedRootId) ?? 'idle');
    const scanningNow = scanState === 'scanning';
    const message = rootMissing
      ? '目录不存在'
      : !rootScanned && scanningNow
        ? '正在扫描目录，图片即将出现…'
        : !rootScanned
          ? '该目录尚未扫描'
          : images.length === 0
            ? '该目录暂无图片'
            : nameQuery.trim()
              ? `没有文件名含「${nameQuery.trim()}」的图片${tagFilter.tags.length > 0 ? '（同时受标签筛选）' : ''}`
              : '没有符合当前标签筛选的图片';
    return (
      <div ref={attachContainer} className="flex h-full w-full items-center justify-center">
        <Stack alignItems="center" spacing={1} role="status" aria-live="polite">
          <Typography variant="body2" color="text.secondary">
            {message}
          </Typography>
          {!scanningNow && !rootScanned && !rootMissing && (
            <Button size="small" onClick={() => void rescan()}>
              重新扫描
            </Button>
          )}
        </Stack>
      </div>
    );
  }

  const cellData: GridCellData = {
    cols,
    filtered,
    thumbnails,
    tagCache,
    selectedImages,
    focusedAbsPath,
    imageErrors,
    retryNonce,
    modsRef,
    onFocusCell: (absPath) => useAppStore.getState().setFocusedAbsPath(absPath),
    onCellClick: handleCellClick,
    onContextMenu: handleContextMenu,
    onMarkError: markImageError,
    onRetry: retryImage,
  };

  return (
    <div className="relative flex h-full w-full flex-col">
      {/* 多选操作条：批量添加标签 / 清除选择 */}
      {selectedImages.size > 0 && <BatchTagBar selectedIds={selectedImages} />}
      {/* overflow-hidden：观察器回调比布局晚一帧，容器缩小的那一帧里网格仍是旧高度，不裁剪就会画到状态栏上 */}
      {/* 键盘入口只有这一个：容器 focusable，子项不是 tab stop（理由见文件头注释） */}
      {/* 点网格任何位置（卡片 / 空白 / 滚动条）都要把键盘焦点收回容器：卡片本身不可聚焦，
          不补这一步焦点就落到 body —— 游标框画着、方向键却没人接。用户 2026-10-21 实测
          「点一下之后上下左右失效，进详情退出才恢复」就是这个。卡片自己的 onMouseDown
          先冒泡上来设好游标，所以这里的 focus 不会把游标误拽回第一张。 */}
      <div
        ref={attachGridHost}
        className="ptm-grid-host min-h-0 flex-1 overflow-hidden outline-none"
        tabIndex={0}
        role="grid"
        aria-label="图片网格"
        aria-activedescendant={focusedIndex >= 0 ? cellDomId(focusedIndex) : undefined}
        onKeyDown={(e) => handleGridKey(e)}
        onFocus={handleGridFocus}
        onMouseDown={() => gridHostRef.current?.focus({ preventScroll: true })}
      >
        <FixedSizeGrid
          ref={gridRef}
          columnCount={cols}
          columnWidth={colWidth}
          height={size.height}
          rowCount={rowCount}
          rowHeight={rowHeightPx}
          width={size.width}
          overscanRowCount={2}
          itemData={cellData}
          onItemsRendered={({
            visibleRowStartIndex,
            visibleRowStopIndex,
            visibleColumnStartIndex,
            visibleColumnStopIndex,
          }) => {
            setRange({
              r0: visibleRowStartIndex,
              r1: visibleRowStopIndex,
              c0: visibleColumnStartIndex,
              c1: visibleColumnStopIndex,
            });
          }}
        >
          {GridCell}
        </FixedSizeGrid>
      </div>
      <Menu
        open={contextMenu !== null}
        onClose={() => setContextMenu(null)}
        anchorReference="anchorPosition"
        anchorPosition={contextMenu ? { top: contextMenu.mouseY, left: contextMenu.mouseX } : undefined}
      >
        <MenuItem autoFocus onClick={() => void handleRevealInExplorer()}>
          在资源管理器中打开
        </MenuItem>
        <MenuItem data-testid="menu-ai-tag" disabled={aiBatch !== null} onClick={() => void handleAiBatchTag()}>
          <Stack direction="row" spacing={0.75} alignItems="center">
            <AutoAwesomeIcon fontSize="small" />
            <span>
              AI 一键生成标签
              {contextMenu && contextMenu.paths.length > 1 ? `（${contextMenu.paths.length} 张）` : ''}
            </span>
          </Stack>
        </MenuItem>
        <MenuItem
          data-testid="menu-rename"
          onClick={() => {
            const image = contextMenu?.image;
            setContextMenu(null);
            if (image) askRename(image);
          }}
        >
          重命名（F2）
        </MenuItem>
        <MenuItem
          data-testid="menu-trash"
          onClick={() => {
            const paths = contextMenu?.paths ?? [];
            setContextMenu(null);
            askTrash(paths);
          }}
        >
          移到回收站{contextMenu && contextMenu.paths.length > 1 ? `（${contextMenu.paths.length} 张）` : ''}
        </MenuItem>
      </Menu>
      {trashDialog}
      {renameDialog}
      {/* AI 一键生成标签期间的遮罩：盖住网格，阻止重复触发；sk-pulse 随 reducedMotion 降级 */}
      {aiBatch && (
        <Box
          data-testid="grid-ai-tag-loading"
          role="status"
          aria-live="polite"
          className="absolute inset-0 flex flex-col items-center justify-center gap-3"
          sx={{ bgcolor: overlay.scrim, zIndex: 10 }}
        >
          <div
            className="sk-pulse"
            aria-hidden="true"
            style={{ width: 28, height: 28, '--sk-color': 'rgba(255,255,255,0.9)' } as React.CSSProperties}
          />
          <Typography variant="body2" sx={{ color: 'white' }}>
            AI 正在生成标签（{aiBatch.done}/{aiBatch.total}）…
          </Typography>
        </Box>
      )}
    </div>
  );
}

interface BatchTagBarProps {
  selectedIds: Set<string>;
}

/** 多选后的批量操作条：统一为选中图片添加标签 / 清除选择 */
function BatchTagBar({ selectedIds }: BatchTagBarProps): JSX.Element {
  const imagesByDir = useAppStore((s) => s.imagesByDir);
  const setSnackbar = useAppStore((s) => s.setSnackbar);
  const clearSelection = useAppStore((s) => s.clearSelection);
  const setTagsForImages = useAppStore((s) => s.setTagsForImages);
  const [tag, setTag] = useState('');
  const [submitting, setSubmitting] = useState(false);

  // 选中图片的 absPath（跨所有根，selectedIds 全局唯一）
  const absPaths = useMemo(() => {
    const out: string[] = [];
    for (const arr of imagesByDir.values()) {
      for (const img of arr) {
        if (selectedIds.has(img.id)) out.push(img.absPath);
      }
    }
    return out;
  }, [selectedIds, imagesByDir]);

  const handleAdd = async (): Promise<void> => {
    const t = tag.trim();
    if (!t || absPaths.length === 0) return;
    setSubmitting(true);
    try {
      const res = await call(getApi().writeBatchTags(absPaths.map((absPath) => ({ absPath, add: [t] }))));
      // 批量写后重读标签，保证 tagCache/tagCounts 与 XMP 一致
      const results = await call(getApi().readBulkTags(absPaths));
      setTagsForImages(results);
      setSnackbar(`已为 ${res.okCount} 张图片添加标签「${t}」${res.failCount > 0 ? `，${res.failCount} 张失败` : ''}`);
      clearSelection();
      setTag('');
    } catch (error) {
      setSnackbar(`批量添加标签失败：${error instanceof Error ? error.message : String(error)}`);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Paper
      className="animate__animated animate__slideInDown flex shrink-0 items-center gap-2 border-b border-hairline bg-chrome px-3 py-2"
      // 多选条通栏压在网格上沿，属板块接缝：四角写死直角
      sx={{ bgcolor: 'var(--ptm-chrome-bg)', borderRadius: 0 }}
      data-testid="batch-tag-bar"
    >
      <TextField
        size="small"
        // 走 inputProps 而不是 id：MUI 的 id 只落到 FormControl 上，不会挂到原生 input
        inputProps={{ id: BATCH_TAG_INPUT_ID }}
        placeholder="输入标签，回车批量添加"
        value={tag}
        onChange={(e) => setTag(e.target.value)}
        disabled={submitting}
        onKeyDown={(e) => {
          if (e.key === 'Enter') void handleAdd();
        }}
        sx={{ width: 240 }}
      />
      <Button
        size="small"
        variant="contained"
        disabled={submitting || !tag.trim() || absPaths.length === 0}
        onClick={() => void handleAdd()}
      >
        {submitting ? '提交中…' : '批量添加标签'}
      </Button>
      <Button size="small" color="inherit" onClick={clearSelection}>
        清除选择
      </Button>
    </Paper>
  );
}

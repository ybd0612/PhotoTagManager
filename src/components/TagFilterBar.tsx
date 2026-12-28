import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import {
  Box,
  Button,
  Chip,
  IconButton,
  InputAdornment,
  Paper,
  Popover,
  Stack,
  SvgIcon,
  TextField,
  ToggleButton,
  ToggleButtonGroup,
  Tooltip,
  Typography,
} from '@mui/material';
import AccessTimeIcon from '@mui/icons-material/AccessTime';
import ArrowDownwardIcon from '@mui/icons-material/ArrowDownward';
import ArrowUpwardIcon from '@mui/icons-material/ArrowUpward';
import CloseIcon from '@mui/icons-material/Close';
import ExpandLessIcon from '@mui/icons-material/ExpandLess';
import ExpandMoreIcon from '@mui/icons-material/ExpandMore';
import FormatSizeIcon from '@mui/icons-material/FormatSize';
import MoreHorizIcon from '@mui/icons-material/MoreHoriz';
import SearchIcon from '@mui/icons-material/Search';
import SortByAlphaIcon from '@mui/icons-material/SortByAlpha';
import ViewComfyIcon from '@mui/icons-material/ViewComfy';
import ViewModuleIcon from '@mui/icons-material/ViewModule';
import ViewStreamIcon from '@mui/icons-material/ViewStream';
import { rootKey, useAppStore } from '../store/useAppStore';
import { collectDirAndDescendants } from '../utils/folders';
import { TAGS_PENDING } from '../utils/strings';
import type { SortKey, ThumbSize } from '../../shared/types';

/** 同时包含（AND）：两圆交集高亮 */
function AndIcon(): JSX.Element {
  return (
    <SvgIcon fontSize="small" viewBox="0 0 24 24">
      <circle cx="9" cy="12" r="6" fill="none" stroke="currentColor" strokeWidth="1.5" />
      <circle cx="15" cy="12" r="6" fill="none" stroke="currentColor" strokeWidth="1.5" />
      <path d="M12 6.804 A6 6 0 0 1 12 17.196 A6 6 0 0 1 12 6.804 Z" fill="currentColor" />
    </SvgIcon>
  );
}

/** 任一包含（OR）：两圆并集实心 */
function OrIcon(): JSX.Element {
  return (
    <SvgIcon fontSize="small" viewBox="0 0 24 24">
      <circle cx="9" cy="12" r="6" fill="currentColor" />
      <circle cx="15" cy="12" r="6" fill="currentColor" />
    </SvgIcon>
  );
}

/** 标签 chips 之间的间距（gap-1 = 4px）与「更多」按钮预留宽度（含图标 + 三位数计数） */
const TAG_GAP = 4;
const MORE_RESERVE = 112;
/** jsdom / 首帧尚无布局时的兜底可用宽度，避免 visibleCount 恒为 0 把标签全藏进「更多」 */
const FALLBACK_ROW_WIDTH = 900;

/** 测量行拿不到真实宽度时（jsdom）按字符估算 Chip 宽度：中文 13px、ASCII 7px + 约 22px 内边距 */
function estimateChipWidth(tag: string, count: number): number {
  const label = `${tag}（${count}）`;
  let text = 0;
  for (const ch of label) text += ch.charCodeAt(0) > 255 ? 13 : 7;
  return Math.ceil(text) + 22;
}

/** 在给定宽度内最多放得下几个 Chip（含间距） */
function fitChipCount(widths: number[], available: number): number {
  let used = 0;
  let count = 0;
  for (const w of widths) {
    const need = used + (count > 0 ? TAG_GAP : 0) + w;
    if (need > available) break;
    used = need;
    count += 1;
  }
  return count;
}

export interface TagChipRowProps {
  /** 按出现次数降序的标签与计数 */
  tags: [string, number][];
  selectedTags: string[];
  onToggle: (tag: string) => void;
  onClear: () => void;
}

/**
 * 标签筛选行：隐藏横向滚动条，只显示可视宽度内的前 N 个 Chip，
 * 末尾放「更多」按钮弹出全部标签面板（可搜索、连续点选不关闭）。
 * 已选标签置顶，选中后不会滚出视野；面板内保持计数降序，点选不跳动。
 */
export function TagChipRow({ tags, selectedTags, onToggle, onClear }: TagChipRowProps): JSX.Element {
  const rowRef = useRef<HTMLDivElement>(null);
  const measureRef = useRef<HTMLDivElement>(null);
  const [rowWidth, setRowWidth] = useState(0);
  const [visibleCount, setVisibleCount] = useState(tags.length);
  const [moreAnchor, setMoreAnchor] = useState<HTMLElement | null>(null);
  const [panelQuery, setPanelQuery] = useState('');

  const selectedSet = useMemo(() => new Set(selectedTags), [selectedTags]);
  /** 已选置顶（保持 tags 内的相对顺序），其余按计数降序 */
  const ordered = useMemo(() => {
    const picked = tags.filter(([t]) => selectedSet.has(t));
    const rest = tags.filter(([t]) => !selectedSet.has(t));
    return [...picked, ...rest];
  }, [tags, selectedSet]);

  const hasTags = tags.length > 0;
  // 监听可视宽度变化：窗口缩放 / 侧栏折叠时重算能放几个 Chip。
  // 依赖 hasTags：首次挂载可能还没有标签（rowRef 未渲染），标签到来后要补绑观察器。
  useLayoutEffect(() => {
    const el = rowRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const update = (width: number): void => setRowWidth(width);
    update(el.getBoundingClientRect().width);
    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (entry) update(entry.contentRect.width);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [hasTags]);

  // 用隐藏的测量行读取每个 Chip 的真实宽度，贪心算出可视个数
  useLayoutEffect(() => {
    const measureEl = measureRef.current;
    const avail = rowWidth > 0 ? rowWidth : FALLBACK_ROW_WIDTH;
    const children = measureEl ? (Array.from(measureEl.children) as HTMLElement[]) : [];
    const widths = ordered.map(([tag, count], i) => {
      const real = children[i]?.getBoundingClientRect().width ?? 0;
      return real > 0 ? real : estimateChipWidth(tag, count);
    });
    let visible = fitChipCount(widths, avail);
    // 放不下时先给「更多」按钮留出位置，再重算
    if (visible < ordered.length) visible = fitChipCount(widths, Math.max(0, avail - MORE_RESERVE));
    setVisibleCount(visible);
  }, [ordered, rowWidth]);

  const hidden = ordered.slice(visibleCount);
  const hiddenSelected = hidden.filter(([t]) => selectedSet.has(t)).length;
  const showMore = hidden.length > 0;
  const panelTags = useMemo(() => {
    const q = panelQuery.trim().toLowerCase();
    return q ? tags.filter(([t]) => t.toLowerCase().includes(q)) : tags;
  }, [tags, panelQuery]);

  const chipProps = (tag: string, count: number) => {
    const selected = selectedSet.has(tag);
    return {
      label: `${tag}（${count}）`,
      size: 'small' as const,
      variant: (selected ? 'filled' : 'outlined') as 'filled' | 'outlined',
      color: (selected ? 'primary' : 'default') as 'primary' | 'default',
      onClick: () => onToggle(tag),
      sx: { cursor: 'pointer', flexShrink: 0 },
    };
  };

  return (
    <>
      <Box className="flex items-center gap-1 px-3 py-1 overflow-hidden" role="group" aria-label="常用标签">
        {!tags.length ? (
          <Typography variant="caption" color="text.disabled" className="shrink-0">
            {TAGS_PENDING}
          </Typography>
        ) : (
          <div ref={rowRef} className="flex min-w-0 flex-1 items-center gap-1" data-testid="tag-chip-row">
            {ordered.slice(0, visibleCount).map(([tag, count]) => (
              <Tooltip key={tag} title={`${count} 张图片`}>
                <Chip {...chipProps(tag, count)} />
              </Tooltip>
            ))}
            {showMore && (
              <Tooltip
                title={
                  hiddenSelected > 0
                    ? `还有 ${hidden.length} 个标签（含 ${hiddenSelected} 个已选）`
                    : `还有 ${hidden.length} 个标签`
                }
              >
                <Button
                  size="small"
                  color="inherit"
                  data-testid="tag-more-btn"
                  onClick={(e) => setMoreAnchor(e.currentTarget)}
                  startIcon={<MoreHorizIcon fontSize="small" />}
                  sx={{ ml: 'auto', flexShrink: 0, textTransform: 'none', px: 1, minWidth: 0 }}
                >
                  更多（{hidden.length}）
                </Button>
              </Tooltip>
            )}
            {/* 全部标签都放得下时，行尾保留清除入口；有「更多」时清除移进面板，避免挤占标签空间 */}
            {!showMore && selectedTags.length > 0 && (
              <Button size="small" color="inherit" onClick={onClear} sx={{ ml: 'auto', flexShrink: 0 }}>
                清除（{selectedTags.length}）
              </Button>
            )}
          </div>
        )}
      </Box>
      {/* 离屏测量行：与可见 Chip 同款样式，用于读真实宽度，不参与布局与无障碍树 */}
      <div
        ref={measureRef}
        aria-hidden="true"
        style={{
          position: 'absolute',
          visibility: 'hidden',
          pointerEvents: 'none',
          display: 'flex',
          gap: TAG_GAP,
          height: 0,
          overflow: 'hidden',
          whiteSpace: 'nowrap',
        }}
      >
        {ordered.map(([tag, count]) => (
          <Chip key={tag} {...chipProps(tag, count)} onClick={undefined} sx={{ flexShrink: 0 }} />
        ))}
      </div>
      <Popover
        open={moreAnchor !== null}
        anchorEl={moreAnchor}
        onClose={() => {
          setMoreAnchor(null);
          setPanelQuery('');
        }}
        anchorOrigin={{ vertical: 'bottom', horizontal: 'right' }}
        transformOrigin={{ vertical: 'top', horizontal: 'right' }}
        slotProps={{ paper: { sx: { width: 320, maxWidth: '90vw', p: 1.5 } } }}
      >
        <Stack spacing={1} data-testid="tag-more-panel">
          <Stack direction="row" alignItems="center" spacing={1}>
            <TextField
              size="small"
              autoFocus
              value={panelQuery}
              onChange={(e) => setPanelQuery(e.target.value)}
              placeholder="搜索标签"
              fullWidth
              inputProps={{ 'aria-label': '在面板中搜索标签' }}
              InputProps={{
                startAdornment: (
                  <InputAdornment position="start">
                    <SearchIcon sx={{ fontSize: 16 }} />
                  </InputAdornment>
                ),
              }}
            />
            {selectedTags.length > 0 && (
              <Button size="small" color="inherit" onClick={onClear} sx={{ flexShrink: 0, textTransform: 'none' }}>
                清除（{selectedTags.length}）
              </Button>
            )}
          </Stack>
          <Box className="flex flex-wrap gap-1" sx={{ maxHeight: 320, overflowY: 'auto' }}>
            {panelTags.length === 0 ? (
              <Typography variant="caption" color="text.disabled">
                无匹配标签
              </Typography>
            ) : (
              panelTags.map(([tag, count]) => (
                <Tooltip key={tag} title={`${count} 张图片`}>
                  <Chip {...chipProps(tag, count)} />
                </Tooltip>
              ))
            )}
          </Box>
        </Stack>
      </Popover>
    </>
  );
}

/**
 * 找图工具条：两行图标化布局。
 * - 第一行：搜索框居左，排序/升降序/AND-OR 条件/缩略图/收起箭头整体居右；
 *   两条件（同时包含/任一包含）用韦恩图图标直接放在主行，不再藏进弹层。
 * - 第二行：当前上下文的标签 chips 常驻，超出可视宽度收进「更多」面板（可搜索、可连续点选），点选即切换筛选；
 *   标签仍按选中目录递归子树统计，未浏览出标签时显示引导语。
 * - 收起态：整条不占正文高度，仅保留右上角悬浮的展开箭头，缩略图网格顶到标题栏下方。
 */
export function TagFilterBar(): JSX.Element {
  const selectedRootId = useAppStore((s) => s.selectedRootId);
  const selectedDir = useAppStore((s) => s.selectedDir);
  const tree = useAppStore((s) => s.tree);
  const imagesByDir = useAppStore((s) => s.imagesByDir);
  const tagCache = useAppStore((s) => s.tagCache);
  const tagFilter = useAppStore((s) => s.tagFilter);
  const toggleFilterTag = useAppStore((s) => s.toggleFilterTag);
  const setFilterMode = useAppStore((s) => s.setFilterMode);
  const clearFilter = useAppStore((s) => s.clearFilter);
  const nameQuery = useAppStore((s) => s.nameQuery);
  /** 找图工具行是否展开（落盘）。收起后只剩右上角的展开箭头，正文上移 */
  const filterBarVisible = useAppStore((s) => s.filterBarVisible);
  const toggleFilterBar = useAppStore((s) => s.toggleFilterBar);
  const setNameQuery = useAppStore((s) => s.setNameQuery);
  const sortKey = useAppStore((s) => s.sortKey);
  const sortDir = useAppStore((s) => s.sortDir);
  const setSort = useAppStore((s) => s.setSort);
  const thumbSize = useAppStore((s) => s.thumbSize);
  const setThumbSize = useAppStore((s) => s.setThumbSize);
  const nameQueryFocusTick = useAppStore((s) => s.nameQueryFocusTick);

  const nameInputRef = useRef<HTMLInputElement>(null);

  /** Ctrl+F 的落点：聚焦并全选，直接打字就是新查询（与重命名框同一套手感） */
  useEffect(() => {
    if (nameQueryFocusTick === 0) return;
    const input = nameInputRef.current;
    if (!input) return;
    input.focus();
    input.select();
  }, [nameQueryFocusTick]);

  /** 当前上下文（选中根 + 选中目录递归子树）内图片的标签计数 */
  const contextTagCounts = useMemo(() => {
    const counts = new Map<string, number>();
    if (selectedRootId === null || selectedDir === null) return counts;
    const dirs = collectDirAndDescendants(tree, selectedDir);
    for (const d of dirs) {
      const imgs = imagesByDir.get(rootKey(selectedRootId, d));
      if (!imgs) continue;
      for (const img of imgs) {
        const tags = tagCache.get(img.absPath) ?? img.tags ?? [];
        for (const t of tags) {
          counts.set(t, (counts.get(t) ?? 0) + 1);
        }
      }
    }
    return counts;
  }, [selectedRootId, selectedDir, tree, imagesByDir, tagCache]);

  const allTags = useMemo(
    () =>
      [...contextTagCounts.entries()]
        .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], 'zh-Hans-CN'))
        .slice(0, 200),
    [contextTagCounts]
  );

  const sortOptions: { key: SortKey; label: string; icon: JSX.Element }[] = [
    { key: 'name', label: '按名称排序', icon: <SortByAlphaIcon fontSize="small" /> },
    { key: 'time', label: '按时间排序', icon: <AccessTimeIcon fontSize="small" /> },
    { key: 'size', label: '按大小排序', icon: <FormatSizeIcon fontSize="small" /> },
  ];
  const thumbOptions: { key: ThumbSize; label: string; icon: JSX.Element }[] = [
    { key: 'small', label: '小缩略图', icon: <ViewStreamIcon fontSize="small" /> },
    { key: 'medium', label: '中缩略图', icon: <ViewModuleIcon fontSize="small" /> },
    { key: 'large', label: '大缩略图', icon: <ViewComfyIcon fontSize="small" /> },
  ];

  return (
    <Paper
      className="shrink-0 bg-chrome"
      // 收起态不占正文高度：缩略图网格直接顶到标题栏下，展开箭头悬浮在右上角
      sx={{
        bgcolor: 'var(--ptm-chrome-bg)',
        borderRadius: 0,
        ...(filterBarVisible ? {} : { height: 0, position: 'relative', overflow: 'visible', zIndex: 1 }),
      }}
    >
      {filterBarVisible && (
        <>
          {/* 第一行：搜索框居左，其余图标整体居右 */}
          <Box className="ptm-band-row flex items-center px-3 py-1">
            {/* flex-1 让 Stack 撑满整行，里面的弹性占位才能把图标推到最右 */}
            <Stack direction="row" alignItems="center" spacing={1} className="min-w-0 flex-nowrap flex-1">
              <TextField
                size="small"
                inputRef={nameInputRef}
                value={nameQuery}
                onChange={(e) => setNameQuery(e.target.value)}
                onKeyDown={(e) => {
                  // Esc 清空而不是把这一行字留在那儿：Ctrl+F 进来 → 打几个字 → Esc 退出的闭环
                  if (e.key === 'Escape' && nameQuery) {
                    e.preventDefault();
                    setNameQuery('');
                  }
                }}
                placeholder="搜索标签"
                aria-label="搜索标签"
                sx={{ width: 180 }}
                InputProps={{
                  startAdornment: (
                    <InputAdornment position="start">
                      <SearchIcon sx={{ fontSize: 16 }} />
                    </InputAdornment>
                  ),
                  endAdornment: nameQuery ? (
                    <InputAdornment position="end">
                      <IconButton size="small" aria-label="清空搜索" onClick={() => setNameQuery('')}>
                        <CloseIcon fontSize="small" />
                      </IconButton>
                    </InputAdornment>
                  ) : null,
                }}
              />

              {/* 弹性占位：把搜索框以外的所有图标推到最右 */}
              <Box sx={{ flex: 1 }} />

              <ToggleButtonGroup
                exclusive
                size="small"
                value={sortKey}
                onChange={(_e, value: SortKey | null) => value && setSort(value)}
                aria-label="排序方式"
              >
                {sortOptions.map((opt) => (
                  <Tooltip key={opt.key} title={opt.label}>
                    <ToggleButton value={opt.key} aria-label={opt.label} sx={{ px: 1, py: 0.25 }}>
                      {opt.icon}
                    </ToggleButton>
                  </Tooltip>
                ))}
              </ToggleButtonGroup>
              <Tooltip title={sortDir === 'asc' ? '当前升序，点击改降序' : '当前降序，点击改升序'}>
                <IconButton size="small" aria-label="切换排序方向" onClick={() => setSort(sortKey)}>
                  {sortDir === 'asc' ? <ArrowUpwardIcon fontSize="small" /> : <ArrowDownwardIcon fontSize="small" />}
                </IconButton>
              </Tooltip>
              {/* 两条件用韦恩图图标放在主行，不藏进弹层 */}
              <ToggleButtonGroup
                exclusive
                size="small"
                value={tagFilter.mode}
                onChange={(_e, value: 'AND' | 'OR' | null) => value && setFilterMode(value)}
                aria-label="标签筛选条件"
              >
                <Tooltip title="同时包含（匹配全部所选标签）">
                  <ToggleButton value="AND" aria-label="同时包含" sx={{ px: 1, py: 0.25 }}>
                    <AndIcon />
                  </ToggleButton>
                </Tooltip>
                <Tooltip title="任一包含（匹配任一所选标签）">
                  <ToggleButton value="OR" aria-label="任一包含" sx={{ px: 1, py: 0.25 }}>
                    <OrIcon />
                  </ToggleButton>
                </Tooltip>
              </ToggleButtonGroup>
              <ToggleButtonGroup
                exclusive
                size="small"
                value={thumbSize}
                onChange={(_e, value: ThumbSize | null) => value && setThumbSize(value)}
                aria-label="缩略图大小"
              >
                {thumbOptions.map((opt) => (
                  <Tooltip key={opt.key} title={opt.label}>
                    <ToggleButton value={opt.key} aria-label={opt.label} sx={{ px: 1, py: 0.25 }}>
                      {opt.icon}
                    </ToggleButton>
                  </Tooltip>
                ))}
              </ToggleButtonGroup>

              <Tooltip title="收起搜索与排序工具条">
                <IconButton size="small" aria-label="收起筛选工具条" onClick={toggleFilterBar} className="shrink-0">
                  <ExpandLessIcon fontSize="small" />
                </IconButton>
              </Tooltip>
            </Stack>
          </Box>

          {/* 第二行：标签常驻，超出可视宽度收进「更多」面板；点芯片即切换筛选 */}
          <TagChipRow tags={allTags} selectedTags={tagFilter.tags} onToggle={toggleFilterTag} onClear={clearFilter} />
        </>
      )}

      {/* 收起态：展开箭头悬浮在右上角，带底色保证清晰可点，正文顶上来也不会挡住它 */}
      {!filterBarVisible && (
        <Tooltip title="展开搜索与排序工具条">
          <IconButton
            size="small"
            aria-label="展开筛选工具条"
            onClick={toggleFilterBar}
            sx={{
              position: 'absolute',
              right: 12,
              top: 6,
              bgcolor: 'var(--ptm-chrome-bg)',
              boxShadow: 1,
              '&:hover': { bgcolor: 'action.hover' },
            }}
          >
            <ExpandMoreIcon fontSize="small" />
          </IconButton>
        </Tooltip>
      )}
    </Paper>
  );
}

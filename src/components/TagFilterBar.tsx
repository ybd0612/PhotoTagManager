import { useEffect, useMemo, useRef } from 'react';
import {
  Box,
  Button,
  Chip,
  IconButton,
  InputAdornment,
  Paper,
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

/**
 * 找图工具条：两行图标化布局。
 * - 第一行：搜索框居左，排序/升降序/AND-OR 条件/缩略图/收起箭头整体居右；
 *   两条件（同时包含/任一包含）用韦恩图图标直接放在主行，不再藏进弹层。
 * - 第二行：当前上下文的标签 chips 常驻，横向滚动，点选即切换筛选，右侧给「清除」；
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

  const hasContext = selectedRootId !== null && selectedDir !== null;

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
                placeholder="搜索文件名"
                aria-label="搜索文件名"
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

          {/* 第二行：标签常驻，横向滚动；点芯片即切换筛选，右侧「清除」 */}
          <Box className="flex items-center gap-1 overflow-x-auto px-3 py-1" role="group" aria-label="常用标签">
            {!hasContext || allTags.length === 0 ? (
              <Typography variant="caption" color="text.disabled" className="shrink-0">
                {TAGS_PENDING}
              </Typography>
            ) : (
              allTags.map(([tag, count]) => {
                const selected = tagFilter.tags.includes(tag);
                return (
                  <Tooltip key={tag} title={`${count} 张图片`}>
                    <Chip
                      label={`${tag}（${count}）`}
                      size="small"
                      variant={selected ? 'filled' : 'outlined'}
                      color={selected ? 'primary' : 'default'}
                      onClick={() => toggleFilterTag(tag)}
                      sx={{ cursor: 'pointer', flexShrink: 0 }}
                    />
                  </Tooltip>
                );
              })
            )}
            {tagFilter.tags.length > 0 && (
              <Button size="small" color="inherit" onClick={clearFilter} sx={{ ml: 'auto', flexShrink: 0 }}>
                清除（{tagFilter.tags.length}）
              </Button>
            )}
          </Box>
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

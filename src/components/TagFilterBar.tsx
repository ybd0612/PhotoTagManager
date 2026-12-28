import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Badge,
  Box,
  Button,
  Chip,
  Divider,
  IconButton,
  InputAdornment,
  ListItemText,
  Menu,
  MenuItem,
  Paper,
  Stack,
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
import FilterAltIcon from '@mui/icons-material/FilterAlt';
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

/**
 * 找图工具条：单行图标化布局。
 * - 主行只有搜索框 + 排序图标 + 标签筛选图标（带已选数角标）+ 缩略图图标 + 收起箭头；
 *   排序/缩略图档位用图标 + Tooltip，去掉「排序」「缩略图」等常驻文字，视觉更清爽。
 * - 标签筛选（已选 chips + AND/OR + 清除 + 常用标签 + 全量标签）收进漏斗图标的弹层，
 *   能力不丢，只是不再占常驻行；弹层仍基于当前上下文（选中目录递归子树）统计标签。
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
  /** 找图工具行是否展开（落盘）。收起后只剩最右的展开箭头 */
  const filterBarVisible = useAppStore((s) => s.filterBarVisible);
  const toggleFilterBar = useAppStore((s) => s.toggleFilterBar);
  const setNameQuery = useAppStore((s) => s.setNameQuery);
  const sortKey = useAppStore((s) => s.sortKey);
  const sortDir = useAppStore((s) => s.sortDir);
  const setSort = useAppStore((s) => s.setSort);
  const thumbSize = useAppStore((s) => s.thumbSize);
  const setThumbSize = useAppStore((s) => s.setThumbSize);
  const nameQueryFocusTick = useAppStore((s) => s.nameQueryFocusTick);

  const [anchor, setAnchor] = useState<null | HTMLElement>(null);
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

  const hotTags = useMemo(
    () =>
      [...contextTagCounts.entries()]
        .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], 'zh-Hans-CN'))
        .slice(0, 20),
    [contextTagCounts]
  );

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
      className="ptm-band-row flex shrink-0 items-center border-b border-hairline bg-chrome px-3 py-1"
      // 与上下板块相接，四角必须是直的；写在 sx 里才压得住 MUI Paper 的默认圆角
      sx={{ bgcolor: 'var(--ptm-chrome-bg)', borderRadius: 0 }}
    >
      {/* 单行图标化工具条：flex-nowrap 保证任何宽度下都不折行；搜索框靠左，其余图标整体居右 */}
      <Stack direction="row" alignItems="center" spacing={1} className="min-w-0 flex-nowrap">
        {filterBarVisible && (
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
        )}

        {/* 弹性占位：把搜索框以外的所有图标推到最右，收起态则只剩最右的展开箭头 */}
        <Box sx={{ flex: 1 }} />

        {filterBarVisible && (
          <>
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
            {/* 标签筛选收进漏斗图标：角标显示已选标签数，点开弹出常用标签与 AND/OR */}
            <Tooltip title="标签筛选">
              <IconButton size="small" aria-label="标签筛选" onClick={(e) => setAnchor(e.currentTarget)}>
                <Badge badgeContent={tagFilter.tags.length} color="primary">
                  <FilterAltIcon fontSize="small" />
                </Badge>
              </IconButton>
            </Tooltip>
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
          </>
        )}

        <Tooltip title={filterBarVisible ? '收起搜索与排序工具条' : '展开搜索与排序工具条'}>
          <IconButton
            size="small"
            aria-label={filterBarVisible ? '收起筛选工具条' : '展开筛选工具条'}
            onClick={toggleFilterBar}
            className="shrink-0"
          >
            {filterBarVisible ? <ExpandLessIcon fontSize="small" /> : <ExpandMoreIcon fontSize="small" />}
          </IconButton>
        </Tooltip>
      </Stack>

      {/* 标签筛选弹层：已选 chips + AND/OR + 清除 + 常用标签 + 全量标签 */}
      <Menu
        anchorEl={anchor}
        open={Boolean(anchor)}
        onClose={() => setAnchor(null)}
        PaperProps={{ sx: { maxHeight: 420, width: 260, p: 1.5 } }}
      >
        <Stack spacing={1}>
          <Stack direction="row" alignItems="center" spacing={0.5} className="flex-wrap">
            <Typography variant="caption" color="text.secondary" className="shrink-0">
              已选
            </Typography>
            {tagFilter.tags.length === 0 ? (
              <Typography variant="caption" color="text.disabled">
                无
              </Typography>
            ) : (
              tagFilter.tags.map((tag) => (
                <Chip key={tag} label={tag} size="small" color="primary" onDelete={() => toggleFilterTag(tag)} />
              ))
            )}
          </Stack>
          <Stack direction="row" alignItems="center" spacing={0.75}>
            <ToggleButtonGroup
              exclusive
              size="small"
              value={tagFilter.mode}
              onChange={(_e, value: 'AND' | 'OR' | null) => {
                if (value) setFilterMode(value);
              }}
            >
              <ToggleButton value="AND" sx={{ px: 1.25, py: 0.25 }}>
                同时包含
              </ToggleButton>
              <ToggleButton value="OR" sx={{ px: 1.25, py: 0.25 }}>
                任一包含
              </ToggleButton>
            </ToggleButtonGroup>
            {tagFilter.tags.length > 0 && (
              <Button size="small" color="inherit" onClick={clearFilter}>
                清除
              </Button>
            )}
          </Stack>
          <Divider />
          <Stack
            direction="row"
            alignItems="center"
            spacing={0.5}
            className="flex-wrap"
            role="group"
            aria-label="常用标签"
          >
            {!hasContext || hotTags.length === 0 ? (
              <Typography variant="caption" color="text.disabled">
                {TAGS_PENDING}
              </Typography>
            ) : (
              hotTags.map(([tag, count]) => {
                const selected = tagFilter.tags.includes(tag);
                return (
                  <Tooltip key={tag} title={`${count} 张图片`}>
                    <Chip
                      label={`${tag}（${count}）`}
                      size="small"
                      variant={selected ? 'filled' : 'outlined'}
                      color={selected ? 'primary' : 'default'}
                      onClick={() => toggleFilterTag(tag)}
                      sx={{ cursor: 'pointer' }}
                    />
                  </Tooltip>
                );
              })
            )}
          </Stack>
          {hasContext && allTags.length > hotTags.length && (
            <>
              <Divider />
              <Typography variant="caption" color="text.secondary">
                更多标签
              </Typography>
              {allTags.map(([tag, count]) => {
                const selected = tagFilter.tags.includes(tag);
                return (
                  <MenuItem key={tag} selected={selected} onClick={() => toggleFilterTag(tag)} sx={{ px: 0.5 }}>
                    <ListItemText primary={tag} secondary={`${count} 张`} />
                    {selected && <Chip size="small" label="已选" color="primary" />}
                  </MenuItem>
                );
              })}
            </>
          )}
        </Stack>
      </Menu>
    </Paper>
  );
}

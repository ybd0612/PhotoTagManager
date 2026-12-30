import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Box,
  Button,
  Chip,
  Dialog,
  DialogActions,
  DialogContent,
  DialogTitle,
  IconButton,
  InputAdornment,
  Stack,
  TextField,
  Tooltip,
  Typography,
} from '@mui/material';
import CloseIcon from '@mui/icons-material/Close';
import ChevronLeftIcon from '@mui/icons-material/ChevronLeft';
import ChevronRightIcon from '@mui/icons-material/ChevronRight';
import AddIcon from '@mui/icons-material/Add';
import AutoAwesomeIcon from '@mui/icons-material/AutoAwesome';
import FolderOpenIcon from '@mui/icons-material/FolderOpen';
import ContentCopyIcon from '@mui/icons-material/ContentCopy';
import { call, getApi, toFileUrl } from '../api';
import { useTrashImages } from '../hooks/useTrashImages';
import { useRenameImage } from '../hooks/useRenameImage';
import Menu from '@mui/material/Menu';
import MenuItem from '@mui/material/MenuItem';
import { useAppStore } from '../store/useAppStore';
import { isEditableTarget } from '../utils/keyboard';
import { zoomOffsetAtCursor } from '../utils/zoomAnchor';
import { ExifInfoPanel } from './ExifInfoPanel';
import { overlay, px, tokens } from '../theme/tokens';
import type { ImageInfo } from '../../shared/types';

/**
 * 全屏预览覆盖层（R10）：大图 + ←/→ 翻页 + Esc 关闭 + 标签编辑（R07）+ 图片信息（P1）。
 */
export function PreviewOverlay(): JSX.Element | null {
  const preview = useAppStore((s) => s.preview);
  const tagCache = useAppStore((s) => s.tagCache);
  const exifPanelExpanded = useAppStore((s) => s.exifPanelExpanded);
  const toggleExifPanel = useAppStore((s) => s.toggleExifPanel);
  const closePreview = useAppStore((s) => s.closePreview);
  const requestGridFocus = useAppStore((s) => s.requestGridFocus);
  const previewStep = useAppStore((s) => s.previewStep);
  const setTagsForPath = useAppStore((s) => s.setTagsForPath);
  const setSnackbar = useAppStore((s) => s.setSnackbar);

  const [imageMenu, setImageMenu] = useState<{ x: number; y: number } | null>(null);
  const { askTrash, dialog: trashDialog } = useTrashImages();
  const { askRename, dialog: renameDialog } = useRenameImage();
  const [info, setInfo] = useState<ImageInfo | null>(null);
  const [infoLoading, setInfoLoading] = useState(false);
  const [infoError, setInfoError] = useState(false);
  const [imageError, setImageError] = useState(false);
  const [newTag, setNewTag] = useState('');
  /** AI 打标签：请求中标记 + 待用户确认的建议标签（未确认绝不写 XMP） */
  const [aiBusy, setAiBusy] = useState(false);
  const [aiSuggestion, setAiSuggestion] = useState<{ absPath: string; tags: string[] } | null>(null);
  // 长图查看：缩放（0.5~5，光标为中心）+ 拖动平移；ref 镜像避免闭包
  const [zoom, setZoomState] = useState(1);
  const [offset, setOffsetState] = useState({ x: 0, y: 0 });
  const zoomRef = useRef(1);
  const offsetRef = useRef({ x: 0, y: 0 });
  const dragRef = useRef<{ startX: number; startY: number; ox: number; oy: number } | null>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  /** 标签输入框：按 T 直接把光标送进去，不用点底栏 */
  const tagInputRef = useRef<HTMLInputElement>(null);
  /** 预览是否刚被关掉（删除最后一张时会被动关闭，那时也要把焦点送回网格） */
  const wasOpen = useRef(false);

  const setZoom = (z: number): void => {
    zoomRef.current = z;
    setZoomState(z);
  };
  const setOffset = (o: { x: number; y: number }): void => {
    offsetRef.current = o;
    setOffsetState(o);
  };
  const resetView = (): void => {
    setZoom(1);
    setOffset({ x: 0, y: 0 });
  };

  const absPath = preview?.image.absPath ?? null;

  // 打开时加载图片信息
  useEffect(() => {
    if (!absPath) return;
    let cancelled = false;
    setInfo(null);
    setInfoError(false);
    setImageError(false);
    setInfoLoading(true);
    void call(getApi().getImageInfo(absPath))
      .then((result) => {
        if (!cancelled) setInfo(result);
      })
      .catch(() => {
        if (!cancelled) setInfoError(true);
      })
      .finally(() => {
        if (!cancelled) setInfoLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [absPath]);

  // 切换图片时重置缩放/平移与待确认的 AI 建议（避免把上一张的建议写进下一张）
  useEffect(() => {
    resetView();
    setAiSuggestion(null);
    setNewTag('');
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [absPath]);

  /** 滚轮缩放（鼠标位置为锚点）；transform-origin 在舞台中心，不是左上角 */
  const handleWheel = (e: React.WheelEvent<HTMLDivElement>): void => {
    const rect = e.currentTarget.getBoundingClientRect();
    const origin = { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
    const prev = zoomRef.current;
    const next = Math.min(5, Math.max(0.5, prev * (e.deltaY < 0 ? 1.15 : 0.87)));
    setZoom(next);
    setOffset(zoomOffsetAtCursor(offsetRef.current, prev, next, { x: e.clientX, y: e.clientY }, origin));
  };

  // 拖动平移：缩放不为 1 时生效，避免缩小后偏移超出视口时无法找回图片
  useEffect(() => {
    const onMove = (e: MouseEvent): void => {
      const d = dragRef.current;
      if (!d) return;
      setOffset({ x: d.ox + (e.clientX - d.startX), y: d.oy + (e.clientY - d.startY) });
    };
    const onUp = (): void => {
      dragRef.current = null;
    };
    window.addEventListener('mousemove', onMove);
    window.addEventListener('mouseup', onUp);
    return () => {
      window.removeEventListener('mousemove', onMove);
      window.removeEventListener('mouseup', onUp);
    };
  }, []);

  /** 复制当前文件到剪贴板（可在资源管理器粘贴；文本同时写入路径） */
  const copyFileToClipboard = async (absPath: string): Promise<void> => {
    try {
      await call(getApi().copyFileToClipboard(absPath));
      setSnackbar('已复制文件，可在资源管理器中粘贴');
    } catch {
      setSnackbar('复制文件失败');
    }
  };

  const revealInExplorer = async (absPath: string): Promise<void> => {
    try {
      await call(getApi().revealFileInExplorer(absPath));
    } catch {
      setSnackbar('在资源管理器中定位失败');
    }
  };

  // 打开预览时将焦点移入对话框，切换图片时保持焦点上下文
  useEffect(() => {
    if (preview) dialogRef.current?.focus();
  }, [preview?.image.absPath]);

  /**
   * 关闭预览时把焦点送回网格。之前 closePreview 只清 store，焦点落在 body 上，
   * 键盘用户关掉大图后按方向键没有任何反应——键盘链就断在这里。
   */
  const handleClose = useCallback((): void => {
    closePreview();
    requestGridFocus();
  }, [closePreview, requestGridFocus]);

  /**
   * 被动关闭也要回焦：按 Delete 删掉最后一张时，removeImagesLocal 直接把 preview 置空，
   * 这条路不走 handleClose，焦点会掉在 body 上。
   */
  useEffect(() => {
    if (wasOpen.current && !preview) requestGridFocus();
    wasOpen.current = !!preview;
  }, [preview, requestGridFocus]);

  // 键盘：←/→ 翻页、Esc 关闭、Ctrl+C 复制当前文件、F2 重命名
  useEffect(() => {
    if (!preview) return;
    /**
     * 预览里还会叠一层 MUI Dialog（重命名框、回收站确认、设置）。
     * 那些框打开时 Esc / F2 归它们，不许再穿透到预览：否则在重命名输入框里按 Esc
     * 会把对话框和背后的大图一起关掉，用户输的东西直接没了。
     */
    const dialogOverPreviewOpen = (): boolean => document.querySelector('.MuiDialog-root') !== null;
    const onKey = (e: KeyboardEvent): void => {
      // AI 生成期间遮罩接管，键盘也不穿透（否则翻页会让结果落空、Esc 会中途关掉）
      if (aiBusy) return;
      // 标签输入框里按 ←/→ 是移光标，不许被抢去翻页（这是修复：之前会把光标吞掉）
      const editable = isEditableTarget(e.target);
      const nestedDialog = dialogOverPreviewOpen();
      if (e.key === 'Escape') {
        if (!nestedDialog) handleClose();
      } else if (!editable && e.key === 'F2') {
        // 详情里的重命名：与网格共用同一个框，改完标题与缩略图一起换
        if (nestedDialog) return;
        e.preventDefault();
        askRename(preview.image);
      } else if (
        !editable &&
        !nestedDialog &&
        !e.ctrlKey &&
        !e.altKey &&
        !e.metaKey &&
        (e.key === 't' || e.key === 'T')
      ) {
        // T：光标直接进标签框，打完回车即可
        e.preventDefault();
        tagInputRef.current?.focus();
      } else if (!editable && !nestedDialog && e.key === 'Delete') {
        // Delete：当前这张进回收站（与网格里同一个确认框）
        e.preventDefault();
        askTrash([preview.image.absPath]);
      } else if (!editable && e.key === 'ArrowLeft') previewStep(-1);
      else if (!editable && e.key === 'ArrowRight') previewStep(1);
      else if (!editable && e.ctrlKey && (e.key === 'c' || e.key === 'C')) {
        e.preventDefault();
        void copyFileToClipboard(preview.image.absPath);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [preview, handleClose, previewStep, askRename, aiBusy]);

  if (!preview) return null;

  const image = preview.image;
  const tags = tagCache.get(image.absPath) ?? image.tags ?? [];
  // 拆分绝对路径：目录部分（浅色）+ 文件名部分（白色）
  const lastSep = Math.max(image.absPath.lastIndexOf('\\'), image.absPath.lastIndexOf('/'));
  const dirPath = lastSep === -1 ? '' : image.absPath.slice(0, lastSep + 1);
  const fileName = lastSep === -1 ? image.absPath : image.absPath.slice(lastSep + 1);

  const applyWrite = async (nextTags: string[], request: { add?: string[]; remove?: string[] }): Promise<void> => {
    const prev = tagCache.get(image.absPath) ?? image.tags ?? [];
    setTagsForPath(image.absPath, nextTags);
    try {
      const result = await call(getApi().writeImageTags({ absPath: image.absPath, ...request }));
      // 后端写失败时 TagInfo.ok=false、subjects 为空，外层 okv 信封仍 ok:true，
      // 不能拿空 subjects 覆盖缓存（否则看起来像「标签被清空」），回滚并提示
      if (result.ok === false) {
        setTagsForPath(image.absPath, prev);
        setSnackbar('标签写入失败，请检查文件是否只读后重试');
        return;
      }
      setTagsForPath(result.absPath, result.subjects, result.label);
    } catch {
      setTagsForPath(image.absPath, prev);
      setSnackbar('标签写入失败，请检查文件是否只读后重试');
    }
  };

  const handleAddTag = (): void => {
    const tag = newTag.trim();
    if (!tag) return;
    setNewTag('');
    if (tags.includes(tag)) return;
    void applyWrite([...tags, tag], { add: [tag] });
  };

  const handleRemoveTag = (tag: string): void => {
    void applyWrite(
      tags.filter((t) => t !== tag),
      { remove: [tag] }
    );
  };

  /** AI 打标签：只取建议，弹确认框；用户点确认才写 XMP，取消不动文件 */
  const handleAiTag = async (): Promise<void> => {
    const target = image.absPath;
    setAiBusy(true);
    try {
      const suggested = await call(getApi().aiTagImage(target));
      // 请求期间可能已翻页或关闭：只给当前这张弹确认
      if (useAppStore.getState().preview?.image.absPath !== target) return;
      setAiSuggestion({ absPath: target, tags: suggested });
    } catch (err) {
      setSnackbar(err instanceof Error ? err.message : String(err));
    } finally {
      setAiBusy(false);
    }
  };

  /** 确认写入：只 add 差量里尚未存在的标签，保留已有标签不动 */
  const handleConfirmAiTags = (): void => {
    const suggestion = aiSuggestion;
    setAiSuggestion(null);
    if (!suggestion || suggestion.absPath !== image.absPath) return;
    const current = tagCache.get(image.absPath) ?? image.tags ?? [];
    const toAdd = suggestion.tags.filter((t) => !current.includes(t));
    if (toAdd.length === 0) {
      setSnackbar('建议标签已全部存在，未作改动');
      return;
    }
    void applyWrite([...current, ...toAdd], { add: toAdd });
    setSnackbar(`已写入 ${toAdd.length} 个 AI 标签`);
  };

  return (
    <Box
      ref={dialogRef}
      role="dialog"
      aria-modal="true"
      aria-labelledby="preview-overlay-title"
      tabIndex={-1}
      className="animate__animated animate__fadeIn fixed inset-0 flex flex-col"
      // 留在 MUI 模态带上：预览里弹出的右键菜单、回收站确认框都是 portal 挂 body、
      // 按这个带（1300）画的，覆盖层一旦抬到它之上就把自家浮层一起压住。
      // 右上角窗口控件由 WindowControls 在预览开着时显式隐藏，不靠这里的层级压它。
      // 拖拽区在 Tauri 下按元素属性判定，且只认带属性的标题栏自身及其子树；
      // 覆盖层不是标题栏后代、也不挂该属性，所以落在顶栏那排按钮上的点击不会被当成拖窗口吞掉。
      // 代价是预览开着时整窗不让拖，这符合全屏模态的惯例。
      sx={{ bgcolor: 'rgb(2,6,23)', color: 'white', zIndex: (theme) => theme.zIndex.modal }}
    >
      {/* 顶栏 */}
      <Stack
        direction="row"
        alignItems="center"
        spacing={1}
        className="h-14 shrink-0 px-3"
        sx={{ borderBottom: `1px solid ${overlay.hairline}` }}
      >
        <Tooltip title="上一张 (←)">
          <IconButton sx={{ color: 'white' }} onClick={() => previewStep(-1)}>
            <ChevronLeftIcon />
          </IconButton>
        </Tooltip>
        {/* 绝对路径：目录部分浅色 + 文件名白色 */}
        <Typography
          noWrap
          variant="subtitle1"
          id="preview-overlay-title"
          className="min-w-0 flex-1 text-center ptm-selectable"
          title={image.absPath}
        >
          <span style={{ color: overlay.dim }}>{dirPath}</span>
          <span style={{ color: 'white' }}>{fileName}</span>
          <Typography component="span" variant="caption" sx={{ color: overlay.dim, ml: 1 }}>
            {preview.index + 1} / {preview.list.length}
          </Typography>
        </Typography>
        <Tooltip title="下一张 (→)">
          <IconButton sx={{ color: 'white' }} onClick={() => previewStep(1)}>
            <ChevronRightIcon />
          </IconButton>
        </Tooltip>
        <Stack direction="row" spacing={0.5} sx={{ minWidth: 0 }}>
          <Tooltip title="在资源管理器中定位">
            <IconButton
              aria-label="在资源管理器中定位"
              sx={{ color: 'white' }}
              onClick={() => void revealInExplorer(image.absPath)}
            >
              <FolderOpenIcon />
            </IconButton>
          </Tooltip>
          <Tooltip title="复制文件">
            <IconButton
              aria-label="复制文件"
              sx={{ color: 'white' }}
              onClick={() => void copyFileToClipboard(image.absPath)}
            >
              <ContentCopyIcon />
            </IconButton>
          </Tooltip>
          <Tooltip title="关闭 (Esc)">
            <IconButton aria-label="关闭预览" sx={{ color: 'white' }} onClick={handleClose}>
              <CloseIcon />
            </IconButton>
          </Tooltip>
        </Stack>
      </Stack>

      {/* 大图区：滚轮缩放（光标为中心）+ 拖动平移（长图），双击重置 */}
      <Box
        data-testid="preview-stage"
        className={`relative flex min-h-0 flex-1 select-none items-center justify-center overflow-hidden p-4 ${
          zoom !== 1 ? 'cursor-grab active:cursor-grabbing' : ''
        }`}
        sx={{ touchAction: 'none' }}
        onContextMenu={(e) => {
          e.preventDefault();
          setImageMenu({ x: e.clientX, y: e.clientY });
        }}
        onMouseDown={(e) => {
          if (zoomRef.current !== 1) {
            dragRef.current = {
              startX: e.clientX,
              startY: e.clientY,
              ox: offsetRef.current.x,
              oy: offsetRef.current.y,
            };
            e.preventDefault();
          }
        }}
        onDoubleClick={resetView}
        onWheel={handleWheel}
      >
        {imageError ? (
          <Stack alignItems="center" spacing={1} role="alert">
            <Typography>图片加载失败</Typography>
            <Stack direction="row" spacing={1}>
              <Button color="inherit" variant="outlined" onClick={() => setImageError(false)}>
                重试
              </Button>
              <Button color="inherit" onClick={() => previewStep(1)}>
                跳过
              </Button>
              <Button color="inherit" onClick={handleClose}>
                关闭
              </Button>
            </Stack>
          </Stack>
        ) : (
          <img
            key={image.absPath}
            src={toFileUrl(image.absPath)}
            alt={image.name}
            onError={() => setImageError(true)}
            draggable={false}
            className="animate__animated animate__fadeIn max-h-full max-w-full object-contain"
            style={{
              transform: `translate(${offset.x}px, ${offset.y}px) scale(${zoom})`,
              transition: 'transform 0.06s linear',
            }}
          />
        )}
        {zoom !== 1 && (
          <Typography
            data-testid="preview-zoom-badge"
            className="pointer-events-none absolute bottom-2 right-3"
            variant="caption"
            sx={{
              color: overlay.textStrong,
              bgcolor: overlay.chip,
              px: 1,
              py: 0.25,
              borderRadius: px(tokens.radius.sm),
            }}
          >
            {Math.round(zoom * 100)}% · 双击还原
          </Typography>
        )}
        <ExifInfoPanel
          info={info}
          loading={infoLoading}
          error={infoError}
          expanded={exifPanelExpanded}
          onToggle={toggleExifPanel}
        />
      </Box>
      <Menu
        open={imageMenu !== null}
        onClose={() => setImageMenu(null)}
        anchorReference="anchorPosition"
        anchorPosition={imageMenu ? { top: imageMenu.y, left: imageMenu.x } : undefined}
      >
        <MenuItem
          data-testid="preview-menu-rename"
          onClick={() => {
            const target = image;
            setImageMenu(null);
            askRename(target);
          }}
        >
          重命名（F2）
        </MenuItem>
        <MenuItem
          data-testid="preview-menu-trash"
          onClick={() => {
            const target = image.absPath;
            setImageMenu(null);
            askTrash([target]);
          }}
        >
          移到回收站
        </MenuItem>
      </Menu>
      {trashDialog}
      {renameDialog}
      {/* 底栏下半：标签编辑（与上半同一块面板，不再各画一条分隔线） */}
      <Box className="shrink-0 px-4 pb-2.5 pt-1" sx={{ bgcolor: overlay.surfaceFaint }}>
        <Stack direction="row" spacing={1} alignItems="center" className="flex-1">
          {/* 内层 Stack 自身 flex-1 撑满整行，才能把右侧「AI 打标签」真正推到最右 */}
          <Stack direction="row" spacing={1} alignItems="center" className="flex-1 flex-wrap" sx={{ minWidth: 0 }}>
            <Typography variant="caption" sx={{ color: overlay.mid }}>
              标签：
            </Typography>
            {tags.map((tag) => (
              <Chip
                key={tag}
                label={tag}
                size="small"
                onDelete={() => handleRemoveTag(tag)}
                sx={{
                  bgcolor: overlay.surfaceStrong,
                  color: 'white',
                  // 深色底上 MUI 默认 deleteIcon（深灰）几乎看不见，提亮到可辨档、悬停再升到纯白
                  '& .MuiChip-deleteIcon': {
                    color: overlay.mid,
                    '&:hover': { color: 'white' },
                  },
                }}
              />
            ))}
            <TextField
              size="small"
              inputRef={tagInputRef}
              placeholder="输入标签，回车添加"
              value={newTag}
              onChange={(e) => setNewTag(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') handleAddTag();
              }}
              sx={{
                '& .MuiOutlinedInput-root': { color: 'white', bgcolor: overlay.surface },
                '& .MuiOutlinedInput-notchedOutline': { borderColor: overlay.fieldBorder },
                // focus 必须肉眼可辨：这块面板整层都是近黑底，只靠主题默认描边看不出光标在哪
                '& .MuiOutlinedInput-root.Mui-focused .MuiOutlinedInput-notchedOutline': {
                  borderColor: overlay.focus,
                  borderWidth: 2,
                },
                // 显式 opacity:1：MUI 给 ::placeholder 另压了一层透明度，不写会被二次衰减
                '& input::placeholder': { color: overlay.fieldPlaceholder, opacity: 1 },
              }}
              InputProps={{
                endAdornment: (
                  <InputAdornment position="end">
                    <IconButton size="small" sx={{ color: 'white' }} onClick={handleAddTag}>
                      <AddIcon fontSize="small" />
                    </IconButton>
                  </InputAdornment>
                ),
              }}
            />
          </Stack>
          <Tooltip title="调用「AI 模型」中的视觉模型提取建议标签，确认后才写入">
            <Button
              data-testid="preview-ai-tag"
              size="small"
              variant="outlined"
              disabled={aiBusy}
              onClick={() => void handleAiTag()}
              startIcon={<AutoAwesomeIcon fontSize="small" />}
              sx={{
                flexShrink: 0,
                color: 'white',
                borderColor: overlay.divider,
                textTransform: 'none',
                '&:hover': { borderColor: overlay.mid, bgcolor: overlay.surfaceHover },
              }}
            >
              {aiBusy ? '识别中…' : 'AI 打标签'}
            </Button>
          </Tooltip>
        </Stack>
      </Box>
      {/* AI 建议标签确认框：展示提取结果，用户点「确认写入」才落 XMP，取消不写 */}
      <Dialog
        open={aiSuggestion !== null}
        onClose={() => setAiSuggestion(null)}
        fullWidth
        maxWidth="xs"
        aria-labelledby="ai-tag-confirm-title"
      >
        <DialogTitle id="ai-tag-confirm-title">AI 建议标签</DialogTitle>
        <DialogContent dividers>
          <Stack spacing={1.5}>
            <Typography variant="body2">
              以下是模型为这张图片提取的标签，确认后将写入 XMP；取消不作任何改动。
            </Typography>
            <Stack direction="row" spacing={0.75} flexWrap="wrap" useFlexGap data-testid="ai-tag-suggestions">
              {aiSuggestion?.tags.map((tag) => (
                <Chip key={tag} size="small" label={tag} color="primary" variant="outlined" />
              ))}
            </Stack>
          </Stack>
        </DialogContent>
        <DialogActions>
          <Button onClick={() => setAiSuggestion(null)}>取消</Button>
          <Button variant="contained" data-testid="ai-tag-confirm" onClick={handleConfirmAiTags}>
            确认写入
          </Button>
        </DialogActions>
      </Dialog>
      {/* AI 生成标签期间的遮罩层：盖住预览，阻止误操作；sk-pulse 随系统 prefers-reduced-motion 降级 */}
      {aiBusy && (
        <Box
          data-testid="ai-tag-loading"
          role="status"
          aria-live="polite"
          className="absolute inset-0 flex flex-col items-center justify-center gap-3"
          sx={{ bgcolor: overlay.scrim, zIndex: 10 }}
        >
          <div
            className="sk-pulse"
            aria-hidden="true"
            style={{ width: 28, height: 28, '--sk-color': overlay.textStrong } as React.CSSProperties}
          />
          <Typography variant="body2" sx={{ color: overlay.textStrong }}>
            AI 正在识别标签…
          </Typography>
        </Box>
      )}
    </Box>
  );
}

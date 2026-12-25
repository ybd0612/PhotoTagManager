import { useEffect, useRef, useState } from 'react';
import Button from '@mui/material/Button';
import Dialog from '@mui/material/Dialog';
import DialogActions from '@mui/material/DialogActions';
import DialogContent from '@mui/material/DialogContent';
import DialogTitle from '@mui/material/DialogTitle';
import InputAdornment from '@mui/material/InputAdornment';
import TextField from '@mui/material/TextField';
import { stripKnownExt, validateFileStem } from '../../shared/renameValidation';
import type { ImageFile } from '../../shared/types';

/**
 * 重命名输入框（网格与预览共用一份）。
 *
 * 三条交互口径：
 * - 只编辑文件名主体，扩展名做成输入框右侧的只读后缀——改后缀不改内容，之后按后缀分流的逻辑全会错；
 * - 打开即全选主体，直接打字就是替换（用户明确要求「默认选中文件名（不带扩展名）」）；
 * - Enter 提交、Esc 取消、**失焦不提交**（防误触），失败时框留着不清输入。
 */
export interface RenameImageDialogProps {
  /** null = 关闭 */
  image: ImageFile | null;
  busy: boolean;
  /** 主进程回来的错误（同名已存在、文件被占用…） */
  error: string | null;
  onSubmit: (stem: string) => void;
  onCancel: () => void;
  onClearError: () => void;
}

/** 文件名主体：只认当前扩展名那一截，`2024.01.01 照片.jpg` 的点不会被误当扩展名 */
function stemOf(image: ImageFile): string {
  return stripKnownExt(image.name, image.ext);
}

export function RenameImageDialog({
  image,
  busy,
  error,
  onSubmit,
  onCancel,
  onClearError,
}: RenameImageDialogProps): JSX.Element {
  const [stem, setStem] = useState('');
  const [localError, setLocalError] = useState<string | null>(null);
  const selectedOnce = useRef(false);
  const open = image !== null;

  // 换了一张图（或重新打开）就重置输入与错误，并把「已全选」标记清掉
  useEffect(() => {
    if (!image) return;
    setStem(stemOf(image));
    setLocalError(null);
    selectedOnce.current = false;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [image?.absPath]);

  const submit = (): void => {
    if (!image || busy) return;
    const checked = validateFileStem(stem, image.ext);
    if (!checked.ok) {
      setLocalError(checked.reason);
      return;
    }
    setLocalError(null);
    onSubmit(checked.value);
  };

  const message = localError ?? error;

  return (
    <Dialog
      open={open}
      onClose={() => !busy && onCancel()}
      aria-labelledby="rename-dialog-title"
      maxWidth="xs"
      fullWidth
    >
      <DialogTitle id="rename-dialog-title">重命名图片</DialogTitle>
      <DialogContent>
        <TextField
          autoFocus
          fullWidth
          size="small"
          value={stem}
          onChange={(e) => {
            setStem(e.target.value);
            setLocalError(null);
            onClearError();
          }}
          onFocus={(e) => {
            // 只在第一次聚焦时全选：之后用户点回来想改某个字，不该又被全选一次
            if (!selectedOnce.current) {
              e.target.select();
              selectedOnce.current = true;
            }
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              submit();
            }
            // Esc 交给 Dialog 的 onClose 统一处理，不在这里重复关一次
          }}
          error={message !== null}
          helperText={message ?? (image?.ext ? `扩展名 ${image.ext} 保持不变` : '这个文件没有扩展名')}
          InputProps={{
            endAdornment: image?.ext ? <InputAdornment position="end">{image.ext}</InputAdornment> : undefined,
          }}
          sx={{ mt: 1 }}
        />
      </DialogContent>
      <DialogActions>
        <Button onClick={onCancel} disabled={busy} sx={{ textTransform: 'none' }}>
          取消
        </Button>
        <Button
          variant="contained"
          onClick={submit}
          disabled={busy || stem.trim().length === 0}
          sx={{ textTransform: 'none' }}
        >
          {busy ? '处理中…' : '确定'}
        </Button>
      </DialogActions>
    </Dialog>
  );
}

import { useCallback, useState } from 'react';
import { call, getApi } from '../api';
import { useAppStore } from '../store/useAppStore';
import { RenameImageDialog } from '../components/RenameImageDialog';
import type { ImageFile } from '../../shared/types';

/**
 * 「重命名」的执行端，网格与预览各挂一份。
 * 只负责：开框 → 调 IPC → 把结果交给 store.applyRename 一处对齐 → 给一条 snackbar。
 * 失败时**保留对话框与输入**，让用户就地改，而不是关掉重来。
 */
export function useRenameImage(): {
  /** 传哪张就重命名哪张（网格传游标那张，预览传当前那张） */
  askRename: (image: ImageFile) => void;
  /** 由调用方渲染到树上 */
  dialog: JSX.Element;
} {
  const [target, setTarget] = useState<ImageFile | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const applyRename = useAppStore((s) => s.applyRename);
  const setSnackbar = useAppStore((s) => s.setSnackbar);

  const askRename = useCallback((image: ImageFile) => {
    setError(null);
    setTarget(image);
  }, []);

  const submit = async (stem: string): Promise<void> => {
    if (!target) return;
    const from = target.absPath;
    setBusy(true);
    setError(null);
    try {
      const result = await call(getApi().renameFile({ absPath: from, newStem: stem }));
      applyRename(from, result);
      setSnackbar(`已重命名为 ${result.name}`);
      setTarget(null);
      // 焦点回位：在网格里改完要能接着按方向键；在预览里改完焦点仍在预览，别把大图抢掉
      if (!useAppStore.getState().preview) useAppStore.getState().requestGridFocus();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const dialog = (
    <RenameImageDialog
      image={target}
      busy={busy}
      error={error}
      onClearError={() => setError(null)}
      onSubmit={(stem) => void submit(stem)}
      onCancel={() => {
        if (busy) return;
        setTarget(null);
        setError(null);
        if (!useAppStore.getState().preview) useAppStore.getState().requestGridFocus();
      }}
    />
  );

  return { askRename, dialog };
}

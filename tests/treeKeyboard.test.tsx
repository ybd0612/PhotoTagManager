// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, fireEvent, cleanup, waitFor, screen } from '@testing-library/react';
import { FolderTree } from '../src/components/FolderTree';
import { rootKey, useAppStore } from '../src/store/useAppStore';
import type { RootActions } from '../src/hooks/useRootActions';
import type { FolderNode, ImageFile, RootEntry } from '../shared/types';

/**
 * 目录树的键盘导航（2026-10-21 第一批）。
 * 要守的两条口径：
 * ① ↑↓ / Home / End 换目录，**焦点留在树里**，可以一路往下扫；
 * ② Enter 或鼠标点击选中目录则把焦点送回网格（选目录 = 我要看这批图）。
 */

const ROOT: RootEntry = { id: 'r1', path: 'C:/Photos', alias: '照片', addedAt: 1 };

function folder(relPath: string): FolderNode {
  return {
    relPath,
    name: relPath,
    directCount: 1,
    totalCount: 1,
    hidden: false,
    childrenLoaded: true,
    children: [],
  };
}

function image(dirRelPath: string, name: string): ImageFile {
  return {
    id: `id-${name}`,
    absPath: `C:\\Photos\\${dirRelPath ? `${dirRelPath}\\` : ''}${name}`,
    relPath: dirRelPath ? `${dirRelPath}/${name}` : name,
    name,
    ext: '.jpg',
    size: 1,
    mtimeMs: 1,
    dirRelPath,
    tags: [],
  };
}

const rootActions = {
  addRoot: vi.fn(async () => undefined),
  selectRoot: vi.fn(async () => undefined),
  openRename: vi.fn(),
  openRemove: vi.fn(),
} as unknown as RootActions;

function state() {
  return useAppStore.getState();
}

beforeEach(() => {
  rootActions.selectRoot = vi.fn(async () => undefined);
  useAppStore.setState({
    roots: [ROOT],
    selectedRootId: 'r1',
    selectedDir: '',
    treesByRoot: new Map([['r1', [folder('2024'), folder('2025')]]]),
    tree: [folder('2024'), folder('2025')],
    imagesByDir: new Map([
      [rootKey('r1', ''), [image('', 'a.jpg')]],
      [rootKey('r1', '2024'), [image('2024', 'b.jpg')]],
      [rootKey('r1', '2025'), [image('2025', 'c.jpg')]],
    ]),
    hiddenSet: new Set(),
    scannedRoots: new Set(['r1']),
    scanStateByRoot: new Map([['r1', 'done']]),
    snackbar: null,
  });
});

afterEach(() => {
  cleanup();
});

/** 展开根行，让子目录出现在 rows 里 */
async function expandRoot(): Promise<HTMLElement[]> {
  render(<FolderTree rootActions={rootActions} />);
  const rootRow = screen.getByRole('treeitem', { name: /照片/ });
  rootRow.focus();
  fireEvent.keyDown(rootRow, { key: 'ArrowRight' });
  await waitFor(() => expect(screen.getAllByRole('treeitem')).toHaveLength(3));
  return screen.getAllByRole('treeitem');
}

describe('目录树键盘导航', () => {
  it('↓ 换到下一个目录，焦点跟到新行上（可以连续扫）', async () => {
    const rows = await expandRoot();
    fireEvent.keyDown(rows[0], { key: 'ArrowDown' });
    await waitFor(() => expect(state().selectedDir).toBe('2024'));
    await waitFor(() => expect(document.activeElement).toBe(screen.getAllByRole('treeitem')[1]));

    // 再按一次继续往下，不用重新定位焦点
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'ArrowDown' });
    await waitFor(() => expect(state().selectedDir).toBe('2025'));
  });

  it('↑ 回到上一个，Home / End 到首尾', async () => {
    const rows = await expandRoot();
    fireEvent.keyDown(rows[0], { key: 'End' });
    await waitFor(() => expect(state().selectedDir).toBe('2025'));

    fireEvent.keyDown(screen.getAllByRole('treeitem')[2], { key: 'ArrowUp' });
    await waitFor(() => expect(state().selectedDir).toBe('2024'));

    fireEvent.keyDown(screen.getAllByRole('treeitem')[1], { key: 'Home' });
    await waitFor(() => expect(state().selectedDir).toBe(''));
  });

  it('键盘换目录时焦点不许被送去网格（否则连按 ↓ 就断在第二步）', async () => {
    const before = state().gridFocusTick;
    const rows = await expandRoot();
    fireEvent.keyDown(rows[0], { key: 'ArrowDown' });
    await waitFor(() => expect(state().selectedDir).toBe('2024'));
    expect(state().gridFocusTick, '键盘浏览目录不该触发回焦网格').toBe(before);
  });

  it('Enter 选中目录后才把焦点送回网格', async () => {
    const rows = await expandRoot();
    const before = state().gridFocusTick;
    fireEvent.keyDown(rows[1], { key: 'Enter' });
    await waitFor(() => expect(state().selectedDir).toBe('2024'));
    await waitFor(() => expect(state().gridFocusTick).toBeGreaterThan(before));
  });

  it('已在首行还按 ↑、末行还按 ↓ 时不动（不越界、不报错）', async () => {
    const rows = await expandRoot();
    fireEvent.keyDown(rows[0], { key: 'ArrowUp' });
    await waitFor(() => expect(state().selectedDir).toBe(''));
    fireEvent.keyDown(screen.getAllByRole('treeitem')[0], { key: 'End' });
    await waitFor(() => expect(state().selectedDir).toBe('2025'));
    fireEvent.keyDown(screen.getAllByRole('treeitem')[2], { key: 'ArrowDown' });
    await waitFor(() => expect(state().selectedDir).toBe('2025'));
  });
});

// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, fireEvent, cleanup, screen, waitFor } from '@testing-library/react';
import { ThumbnailGrid } from '../src/components/ThumbnailGrid';
import { rootKey, useAppStore } from '../src/store/useAppStore';
import type { ImageFile, PhotoTagApi } from '../shared/types';

/**
 * 网格键盘导航。钉住的是四条语义（2026-10-21 用户拍板）：
 * ① 方向键**只移动游标**，不改变已选；② Shift+方向从锚点扩展多选；
 * ③ Ctrl+A 全选当前筛选结果；④ 键盘入口只有一个（容器），子项不再是 tab stop。
 *
 * 焦点模型为什么是「容器 + aria-activedescendant」而不是每个 cell 一个 tabIndex：
 * react-window 会卸载视口外的 cell，焦点挂在 cell 上一滚动就掉到 body —— 这里也顺手钉住子项不可 Tab。
 */

class ImmediateResizeObserver {
  constructor(private cb: (entries: { contentRect: { width: number; height: number } }[]) => void) {}
  observe(): void {
    this.cb([{ contentRect: { width: 1000, height: 696 } }]);
  }
  unobserve(): void {}
  disconnect(): void {}
}

const ok = <T,>(data: T) => Promise.resolve({ ok: true as const, data });
const apiMock = {
  onThumbReady: vi.fn(() => () => undefined),
  getThumbnail: vi.fn(async () => ok(null)),
  getThumbnails: vi.fn(async () => ok([])),
  readBulkTags: vi.fn(async () => ok([])),
  revealFileInExplorer: vi.fn(async () => ok(undefined)),
  trashFiles: vi.fn(async () => ok({ trashed: [], failed: [] })),
  copyFileToClipboard: vi.fn(async () => ok(undefined)),
};
const api = apiMock as unknown as PhotoTagApi;

function makeImage(name: string): ImageFile {
  return {
    id: `id-${name}`,
    absPath: `C:\\Photos\\${name}`,
    relPath: name,
    name,
    ext: '.jpg',
    size: 1024,
    mtimeMs: 1,
    dirRelPath: '',
    tags: [],
  };
}

const NAMES = ['a.jpg', 'b.jpg', 'c.jpg', 'd.jpg', 'e.jpg', 'f.jpg', 'g.jpg', 'h.jpg'];

function grid(): HTMLElement {
  const el = document.querySelector('[role="grid"]');
  expect(el, '网格容器不存在').toBeTruthy();
  return el as HTMLElement;
}

function state() {
  return useAppStore.getState();
}

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', ImmediateResizeObserver);
  vi.stubGlobal('api', api);
  apiMock.trashFiles.mockClear();
  apiMock.copyFileToClipboard.mockClear();
  useAppStore.setState({
    roots: [{ id: 'r1', path: 'C:/Photos', alias: '照片', addedAt: 1 }],
    selectedRootId: 'r1',
    selectedDir: '',
    tree: [],
    imagesByDir: new Map([[rootKey('r1', ''), NAMES.map(makeImage)]]),
    scannedRoots: new Set(['r1']),
    tagCache: new Map(),
    selectedImages: new Set(),
    focusedAbsPath: null,
    selectionAnchorAbsPath: null,
    preview: null,
    nameQuery: '',
    tagFilter: { tags: [], mode: 'AND' },
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('网格键盘导航', () => {
  it('键盘入口只有容器：容器可聚焦，子项不再是 tab stop', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    expect(host.tabIndex).toBe(0);
    const card = document.querySelector('[aria-label^="打开图片预览："]') as HTMLElement;
    expect(card.tabIndex, '子项仍是 tab stop 的话，Tab 要走几十张图').toBe(-1);
  });

  it('方向键只移动游标，不改变已选', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    expect(state().focusedAbsPath).toBe('C:\\Photos\\a.jpg');
    expect(state().selectedImages.size, '方向键不许改选择').toBe(0);

    fireEvent.keyDown(host, { key: 'ArrowRight' });
    expect(state().focusedAbsPath).toBe('C:\\Photos\\b.jpg');
    expect(state().selectedImages.size).toBe(0);
  });

  it('↑ / ↓ 按整行移动（5 列时 ↓ = +5）', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    fireEvent.keyDown(host, { key: 'ArrowDown' });
    expect(state().focusedAbsPath).toBe('C:\\Photos\\a.jpg');
    fireEvent.keyDown(host, { key: 'ArrowDown' });
    expect(state().focusedAbsPath).toBe('C:\\Photos\\f.jpg');
    fireEvent.keyDown(host, { key: 'ArrowUp' });
    expect(state().focusedAbsPath).toBe('C:\\Photos\\a.jpg');
  });

  it('Shift + 方向从锚点扩展多选，且锚点不随后续移动漂移', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    // 先把游标落到 b（无 Shift 的落点成为锚点）
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    expect(state().focusedAbsPath).toBe('C:\\Photos\\b.jpg');

    // b 为锚点，Shift+→ 扩到 c → 选中 b、c
    fireEvent.keyDown(host, { key: 'ArrowRight', shiftKey: true });
    expect(state().focusedAbsPath).toBe('C:\\Photos\\c.jpg');
    expect([...state().selectedImages].sort()).toEqual(['id-b.jpg', 'id-c.jpg']);

    // 再 Shift+→ 扩到 d，锚点仍是 b → 选中 b、c、d（不是只有 c、d）
    fireEvent.keyDown(host, { key: 'ArrowRight', shiftKey: true });
    expect([...state().selectedImages].sort()).toEqual(['id-b.jpg', 'id-c.jpg', 'id-d.jpg']);
  });

  it('Ctrl + A 全选当前筛选结果', () => {
    render(<ThumbnailGrid />);
    fireEvent.keyDown(grid(), { key: 'a', ctrlKey: true });
    expect(state().selectedImages.size).toBe(NAMES.length);
    expect(state().focusedAbsPath).toBe('C:\\Photos\\a.jpg');
  });

  it('Ctrl + A 只选筛出来的那些，不会把整目录都选上', () => {
    // 搜索框现在只搜标签：给 a.jpg 打上独有标签再搜
    useAppStore.setState({
      nameQuery: '独有标签',
      tagCache: new Map([[`C:\\Photos\\a.jpg`, ['独有标签']]]),
    });
    render(<ThumbnailGrid />);
    fireEvent.keyDown(grid(), { key: 'a', ctrlKey: true });
    expect([...state().selectedImages]).toEqual(['id-a.jpg']);
  });

  it('Enter 打开游标那张的预览', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    fireEvent.keyDown(host, { key: 'Enter' });
    expect(state().preview?.image.id).toBe('id-b.jpg');
  });

  it('空格只切换当前游标的选中，不打开预览', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    fireEvent.keyDown(host, { key: 'ArrowRight' }); // 游标落在 a
    fireEvent.keyDown(host, { key: ' ' });
    expect(state().preview, '空格不该开预览').toBeNull();
    expect([...state().selectedImages]).toEqual(['id-a.jpg']);
    // 再按一次 = 反选
    fireEvent.keyDown(host, { key: ' ' });
    expect(state().selectedImages.size).toBe(0);
  });

  it('方向键移动 + 空格勾选 = 多选，且移动不会清掉已勾的', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    fireEvent.keyDown(host, { key: ' ' });
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    fireEvent.keyDown(host, { key: ' ' });
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    expect([...state().selectedImages].sort()).toEqual(['id-a.jpg', 'id-b.jpg']);
  });

  it('Delete 打开回收站确认框，但确认之前一张都不动', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    fireEvent.keyDown(host, { key: 'Delete' });
    expect(screen.getByRole('dialog')).toBeTruthy();
    expect(apiMock.trashFiles, '只是弹确认框，不该已经调删除').not.toHaveBeenCalled();
  });

  it('Ctrl+C 把游标那张复制到剪贴板', async () => {
    render(<ThumbnailGrid />);
    fireEvent.keyDown(grid(), { key: 'ArrowRight' });
    fireEvent.keyDown(grid(), { key: 'c', ctrlKey: true });
    await waitFor(() => expect(apiMock.copyFileToClipboard).toHaveBeenCalledWith('C:\\Photos\\a.jpg'));
  });

  it('多选后按 T 把焦点直接送进批量标签框', async () => {
    render(<ThumbnailGrid />);
    const host = grid();
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    fireEvent.keyDown(host, { key: ' ' });
    await waitFor(() => expect(document.getElementById('ptm-batch-tag-input')).toBeTruthy());
    fireEvent.keyDown(host, { key: 't' });
    expect(document.activeElement).toBe(document.getElementById('ptm-batch-tag-input'));
  });

  it('Esc 清空多选', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    fireEvent.keyDown(host, { key: 'a', ctrlKey: true });
    expect(state().selectedImages.size).toBeGreaterThan(0);
    fireEvent.keyDown(host, { key: 'Escape' });
    expect(state().selectedImages.size).toBe(0);
  });

  it('点卡片后焦点必须留在容器里，否则方向键没人接', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    const card = document.querySelector('[aria-label^="打开图片预览："]') as HTMLElement;
    // 卡片本身不可聚焦，焦点会落到 body；容器的 onMouseDown 负责把它收回来
    fireEvent.mouseDown(card);
    expect(document.activeElement).toBe(host);
    // 焦点回来之后方向键立刻可用，不用先进详情再退出来。
    // 点卡片时游标已落在 a，右移一格就是 b
    fireEvent.keyDown(host, { key: 'ArrowRight' });
    expect(state().focusedAbsPath).toBe('C:\\Photos\\b.jpg');
  });
});

/**
 * window 级兜底：焦点被点到网格以外（状态栏、树行、空白）时，方向键仍要能选图。
 * 这条是用户第二次反馈「还是不行」之后加的——容器 onKeyDown 在焦点不在网格时根本收不到事件。
 */
describe('网格键盘兜底（焦点不在网格里）', () => {
  it('焦点落在 body 上时，方向键仍能驱动网格并把焦点收回容器', () => {
    render(<ThumbnailGrid />);
    const host = grid();
    fireEvent.keyDown(document.body, { key: 'ArrowRight' });
    expect(state().focusedAbsPath).toBe('C:\\Photos\\a.jpg');
    expect(document.activeElement).toBe(host);
  });

  it('焦点在输入框里时不许抢：方向键归输入框', () => {
    render(<ThumbnailGrid />);
    const input = document.createElement('input');
    document.body.appendChild(input);
    input.focus();
    fireEvent.keyDown(input, { key: 'ArrowRight' });
    expect(state().focusedAbsPath).toBeNull();
    input.remove();
  });

  it('预览开着时不许抢：←/→ 归预览翻页', () => {
    render(<ThumbnailGrid />);
    const image = makeImage('a.jpg');
    useAppStore.setState({ preview: { image, index: 0, list: [image] } });
    fireEvent.keyDown(document.body, { key: 'ArrowRight' });
    expect(state().preview?.index).toBe(0);
    useAppStore.setState({ preview: null });
  });

  it('焦点在按钮上时，Enter 归按钮自己（不许变成打开预览）', () => {
    render(<ThumbnailGrid />);
    const button = document.createElement('button');
    document.body.appendChild(button);
    button.focus();
    fireEvent.keyDown(button, { key: 'Enter' });
    expect(state().preview).toBeNull();
    button.remove();
  });
});

/**
 * 鼠标修饰键多选：Ctrl/⌘ 单击切换、Shift+单击从锚点扩展区间，
 * 与键盘 Shift+方向同口径；普通单击只开预览不改选中。
 */
describe('网格鼠标修饰键多选', () => {
  // 每次点击前现取节点，避免任何重渲染导致旧引用失效
  const cardAt = (index: number): HTMLElement => {
    const card = document.querySelectorAll('[aria-label^="打开图片预览："]')[index];
    expect(card, `第 ${index} 张卡片不存在`).toBeTruthy();
    return card as HTMLElement;
  };

  it('Ctrl + 单击切换选中，不开预览', () => {
    render(<ThumbnailGrid />);
    fireEvent.click(cardAt(1), { ctrlKey: true });
    expect([...state().selectedImages]).toEqual(['id-b.jpg']);
    expect(state().preview, 'Ctrl 多选不该打开预览').toBeNull();
    fireEvent.click(cardAt(1), { ctrlKey: true });
    expect(state().selectedImages.size, '再 Ctrl 点一次 = 反选').toBe(0);
  });

  it('Shift + 单击从锚点扩展区间，锚点不漂移，也不开预览', () => {
    render(<ThumbnailGrid />);
    fireEvent.click(cardAt(1), { ctrlKey: true }); // 锚点落在 b
    expect(state().selectionAnchorAbsPath).toBe('C:\\Photos\\b.jpg');

    fireEvent.click(cardAt(3), { shiftKey: true }); // b..d
    expect([...state().selectedImages].sort()).toEqual(['id-b.jpg', 'id-c.jpg', 'id-d.jpg']);
    expect(state().preview, 'Shift 多选不该打开预览').toBeNull();

    fireEvent.click(cardAt(5), { shiftKey: true }); // 锚点仍是 b → b..f
    expect([...state().selectedImages].sort()).toEqual(['id-b.jpg', 'id-c.jpg', 'id-d.jpg', 'id-e.jpg', 'id-f.jpg']);
    expect(state().selectionAnchorAbsPath).toBe('C:\\Photos\\b.jpg');
  });

  it('普通单击只打开预览，不改变已选', () => {
    render(<ThumbnailGrid />);
    fireEvent.click(cardAt(0), { ctrlKey: true });
    expect([...state().selectedImages]).toEqual(['id-a.jpg']);

    fireEvent.click(cardAt(2));
    expect(state().preview?.image.id).toBe('id-c.jpg');
    expect([...state().selectedImages], '普通单击不该清掉或改动已选').toEqual(['id-a.jpg']);
  });

  it('先按 Ctrl 再点、但先松 Ctrl 后松鼠标仍算多选（mousedown 捕获修饰键兜底）', () => {
    render(<ThumbnailGrid />);
    // click 事件读的是 mouseup 时刻的修饰键；Windows 上先松 Ctrl 就丢键，故用 mousedown 兜底
    fireEvent.mouseDown(cardAt(1), { ctrlKey: true });
    fireEvent.click(cardAt(1));
    expect([...state().selectedImages]).toEqual(['id-b.jpg']);
    expect(state().preview, 'Ctrl 多选不该打开预览').toBeNull();
  });

  it('先按 Shift 再点、但先松 Shift 后松鼠标仍算区间多选', () => {
    render(<ThumbnailGrid />);
    fireEvent.click(cardAt(1), { ctrlKey: true }); // 锚点落在 b
    fireEvent.mouseDown(cardAt(3), { shiftKey: true });
    fireEvent.click(cardAt(3));
    expect([...state().selectedImages].sort()).toEqual(['id-b.jpg', 'id-c.jpg', 'id-d.jpg']);
    expect(state().preview, 'Shift 多选不该打开预览').toBeNull();
  });
});

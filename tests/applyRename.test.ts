// @vitest-environment node
import { describe, it, expect, beforeEach } from 'vitest';
import { rootKey, useAppStore } from '../src/store/useAppStore';
import type { ImageFile, RenameFileResult } from '../shared/types';

/**
 * applyRename 必须一次对齐六处账目。少改一处的表现都很具体：
 * 列表不改 → 网格还是旧名字；标签缓存键不改 → 标签"丢了"；
 * 选中 id 不改 → 选中数还在但批量操作找不到这张；预览不改 → 大图标题还是旧的。
 */

const OLD = 'C:\\Photos\\2024\\a.jpg';
const NEW = 'C:\\Photos\\2024\\b.jpg';

function makeImage(overrides: Partial<ImageFile> = {}): ImageFile {
  return {
    id: 'old-id',
    absPath: OLD,
    relPath: '2024/a.jpg',
    name: 'a.jpg',
    ext: '.jpg',
    size: 1024,
    mtimeMs: 1,
    dirRelPath: '2024',
    tags: [],
    ...overrides,
  };
}

const renamed: RenameFileResult = {
  id: 'new-id',
  absPath: NEW,
  name: 'b.jpg',
  ext: '.jpg',
  size: 2048,
  mtimeMs: 2,
};

beforeEach(() => {
  const image = makeImage();
  useAppStore.setState({
    roots: [{ id: 'r1', path: 'C:/Photos', alias: '照片', addedAt: 1 }],
    selectedRootId: 'r1',
    selectedDir: '2024',
    tree: [],
    imagesByDir: new Map([[rootKey('r1', '2024'), [image]]]),
    scannedRoots: new Set(['r1']),
    tagCache: new Map([[OLD, ['全家福', '风景']]]),
    tagCounts: new Map([
      ['全家福', 1],
      ['风景', 1],
    ]),
    selectedImages: new Set(['old-id']),
    focusedAbsPath: OLD,
    selectionAnchorAbsPath: OLD,
    preview: { image, index: 0, list: [image] },
    nameQuery: '',
    tagFilter: { tags: [], mode: 'AND' },
  });
});

describe('store.applyRename', () => {
  it('列表里那一条换成新名字，relPath 与 id 一起更新', () => {
    useAppStore.getState().applyRename(OLD, renamed);
    const list = useAppStore.getState().imagesByDir.get(rootKey('r1', '2024')) ?? [];
    expect(list).toHaveLength(1);
    expect(list[0]).toMatchObject({
      id: 'new-id',
      absPath: NEW,
      name: 'b.jpg',
      relPath: '2024/b.jpg',
      size: 2048,
      mtimeMs: 2,
    });
  });

  it('标签缓存按 absPath 存的键要搬到新路径，标签本身不丢', () => {
    useAppStore.getState().applyRename(OLD, renamed);
    const { tagCache, tagCounts } = useAppStore.getState();
    expect(tagCache.has(OLD)).toBe(false);
    expect(tagCache.get(NEW)).toEqual(['全家福', '风景']);
    // 标签集合没变，计数不该被清零
    expect(tagCounts.get('全家福')).toBe(1);
  });

  it('选中集合按 id 存：旧 id 换成新 id，选中数不变', () => {
    useAppStore.getState().applyRename(OLD, renamed);
    const selected = useAppStore.getState().selectedImages;
    expect(selected.has('old-id')).toBe(false);
    expect(selected.has('new-id')).toBe(true);
    expect(selected.size).toBe(1);
  });

  it('正在预览这张时，大图与列表快照一起换成新对象', () => {
    useAppStore.getState().applyRename(OLD, renamed);
    const preview = useAppStore.getState().preview;
    expect(preview?.image.name).toBe('b.jpg');
    expect(preview?.image.absPath).toBe(NEW);
    expect(preview?.list[0].absPath).toBe(NEW);
    expect(preview?.index).toBe(0);
  });

  it('游标与 Shift 锚点跟着走，否则方向键会从一个已经不存在的路径重新开始', () => {
    useAppStore.getState().applyRename(OLD, renamed);
    expect(useAppStore.getState().focusedAbsPath).toBe(NEW);
    expect(useAppStore.getState().selectionAnchorAbsPath).toBe(NEW);
  });

  it('账本上没有这张时安静返回，不动任何数据', () => {
    const before = useAppStore.getState().imagesByDir;
    useAppStore.getState().applyRename('C:\\Photos\\不存在.jpg', renamed);
    expect(useAppStore.getState().imagesByDir).toBe(before);
  });

  it('根目录下的文件（dirRelPath 为空）relPath 就是文件名，不多一条斜杠', () => {
    const rootImage = makeImage({ absPath: 'C:\\Photos\\a.jpg', relPath: 'a.jpg', dirRelPath: '' });
    useAppStore.setState({
      imagesByDir: new Map([[rootKey('r1', ''), [rootImage]]]),
      selectedDir: '',
      preview: null,
      tagCache: new Map(),
      selectedImages: new Set(),
      focusedAbsPath: null,
      selectionAnchorAbsPath: null,
    });
    useAppStore.getState().applyRename('C:\\Photos\\a.jpg', {
      ...renamed,
      absPath: 'C:\\Photos\\b.jpg',
    });
    const list = useAppStore.getState().imagesByDir.get(rootKey('r1', '')) ?? [];
    expect(list[0].relPath).toBe('b.jpg');
  });
});

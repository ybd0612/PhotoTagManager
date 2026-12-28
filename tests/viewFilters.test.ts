// 纯函数：标签搜索 + 排序。
import { describe, it, expect } from 'vitest';
import { matchTag, sortImages, THUMB_SIZES, type SortKey, type SortDir } from '../src/utils/viewFilters';
import type { ImageFile } from '../shared/types';

function img(name: string, over: Partial<ImageFile> = {}): ImageFile {
  return {
    id: name,
    absPath: `C:/P/${name}`,
    relPath: name,
    name,
    ext: name.slice(name.lastIndexOf('.')),
    size: 1000,
    mtimeMs: 1000,
    dirRelPath: '',
    tags: [],
    ...over,
  };
}

describe('utils/viewFilters.matchTag —— 标签搜索', () => {
  const list = [
    img('a.png', { tags: ['工作记录', '空压机'] }),
    img('海边.jpg', { tags: ['风景', '海边'] }),
    img('b.md', { tags: ['MQTT'] }),
    img('无标签.jpg', { tags: [] }),
  ];
  // 模拟 tagCache 已加载了部分图片的实时标签（优先于 image.tags）
  const cache = new Map<string, string[]>([['C:/P/a.png', ['群聊截图', '空压机']]]);

  it('空查询原样返回同一批（不复制不重排）', () => {
    expect(matchTag(list, '', cache)).toEqual(list);
    expect(matchTag(list, '   ', cache)).toEqual(list);
  });

  it('只匹配标签子串，大小写不敏感，中文也能搜', () => {
    expect(matchTag(list, '空压', cache).map((i) => i.name)).toEqual(['a.png']);
    expect(matchTag(list, '海边', cache).map((i) => i.name)).toEqual(['海边.jpg']);
    expect(matchTag(list, 'mqtt', cache).map((i) => i.name)).toEqual(['b.md']);
  });

  it('只搜标签、绝不搜文件名（即便文件名包含查询词）', () => {
    expect(matchTag(list, '海边.jpg', cache)).toEqual([]);
    expect(matchTag(list, 'md', cache)).toEqual([]);
    expect(matchTag(list, '无标签', cache)).toEqual([]);
  });

  it('tagCache 优先于 image.tags，且多关键词按 AND 处理', () => {
    // a.png 实时标签是 ['群聊截图','空压机']，不再是旧 tags
    expect(matchTag(list, '群聊', cache).map((i) => i.name)).toEqual(['a.png']);
    expect(matchTag(list, '工作记录', cache)).toEqual([]);
    expect(matchTag(list, '群聊 空压', cache).map((i) => i.name)).toEqual(['a.png']);
    expect(matchTag(list, '群聊 海边', cache)).toEqual([]);
  });

  it('没匹配到就是空数组（界面要能区分"没匹配"与"目录本来就空"）', () => {
    expect(matchTag(list, '不存在的词', cache)).toEqual([]);
  });
});

describe('utils/viewFilters.sortImages —— 排序', () => {
  const a = img('b.jpg', { mtimeMs: 300, size: 50 });
  const b = img('a.jpg', { mtimeMs: 100, size: 900 });
  const c = img('c.jpg', { mtimeMs: 200, size: 500 });
  const list = [a, b, c];

  it.each<[SortKey, SortDir, string[]]>([
    ['name', 'asc', ['a.jpg', 'b.jpg', 'c.jpg']],
    ['name', 'desc', ['c.jpg', 'b.jpg', 'a.jpg']],
    // fixture：a.jpg mtime100/size900，b.jpg mtime300/size50，c.jpg mtime200/size500
    ['time', 'asc', ['a.jpg', 'c.jpg', 'b.jpg']],
    ['time', 'desc', ['b.jpg', 'c.jpg', 'a.jpg']],
    ['size', 'asc', ['b.jpg', 'c.jpg', 'a.jpg']],
    ['size', 'desc', ['a.jpg', 'c.jpg', 'b.jpg']],
  ])('%s / %s', (key, dir, want) => {
    expect(sortImages(list, key, dir).map((i) => i.name)).toEqual(want);
  });

  it('不改动传入数组（渲染层的 memo 依赖引用不变会算错）', () => {
    const before = list.map((i) => i.name);
    sortImages(list, 'size', 'desc');
    expect(list.map((i) => i.name)).toEqual(before);
  });

  it('三档缩略图尺寸是递增的具体像素值', () => {
    expect(THUMB_SIZES.small).toBeLessThan(THUMB_SIZES.medium);
    expect(THUMB_SIZES.medium).toBeLessThan(THUMB_SIZES.large);
  });
});

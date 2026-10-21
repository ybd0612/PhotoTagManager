// @vitest-environment node
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { createHash } from 'crypto';
import { dirname, join } from 'path';
import type { IpcResult, RenameFileResult } from '../shared/types';

/**
 * file:rename 的契约测试。这条通道会改用户的文件名，所以最该钉住的是：
 * ① 根外路径一律拒绝且不碰 fs；② 目标已存在不许覆盖；③ 只改大小写要走两段式（Windows 的坑）；
 * ④ 扩展名由主进程决定，用户塞进来的后缀要被剥掉。
 */
const handlers = new Map<string, (event: unknown, ...args: unknown[]) => Promise<IpcResult<unknown>>>();

const { fsp } = vi.hoisted(() => ({
  fsp: {
    stat: vi.fn(async () => ({ size: 2048, mtimeMs: 1700000000000 })),
    access: vi.fn(async () => undefined),
    rename: vi.fn(async () => undefined)
  }
}));

vi.mock('fs', () => ({ promises: fsp }));

vi.mock('electron', () => ({
  ipcMain: {
    handle: (channel: string, fn: (event: unknown, ...args: unknown[]) => Promise<IpcResult<unknown>>) => {
      handlers.set(channel, fn);
    }
  },
  app: { getPath: () => '/tmp/userData', getVersion: () => '0.1.6' },
  clipboard: { writeBuffer: vi.fn(), writeText: vi.fn() },
  dialog: { showOpenDialog: vi.fn() },
  shell: { openExternal: vi.fn(), showItemInFolder: vi.fn(), trashItem: vi.fn() }
}));

import { registerIpc } from '../electron/ipc';

registerIpc({
  roots: { list: async () => [{ id: 'r1', path: 'C:/Photos', alias: 'Photos', addedAt: 0 }] },
  getWindow: () => ({ webContents: { send: () => undefined }, isDestroyed: () => false })
} as never);

async function rename(absPath: string, newStem: string): Promise<RenameFileResult> {
  const result = await handlers.get('file:rename')!(null, { absPath, newStem });
  if (!result.ok) throw new Error(result.error.message);
  return result.data as RenameFileResult;
}

function idOf(p: string): string {
  return createHash('sha1').update(p).digest('hex').slice(0, 16);
}

beforeEach(() => {
  fsp.stat.mockClear().mockResolvedValue({ size: 2048, mtimeMs: 1700000000000 });
  fsp.access.mockReset();
  fsp.rename.mockReset().mockResolvedValue(undefined);
});

describe('ipc file:rename', () => {
  it('正常改名：只动文件名，扩展名沿用原文件，返回新 id 与派生字段', async () => {
    fsp.access.mockRejectedValueOnce(new Error('ENOENT')); // 目标不存在
    const result = await rename('C:/Photos/a.jpg', '全家福');
    const expectedPath = join('C:/Photos', '全家福.jpg');

    expect(fsp.rename).toHaveBeenCalledWith('C:/Photos/a.jpg', expectedPath);
    expect(result).toMatchObject({
      id: idOf(expectedPath),
      absPath: expectedPath,
      name: '全家福.jpg',
      ext: '.jpg',
      size: 2048,
      mtimeMs: 1700000000000
    });
  });

  it('根外路径直接拒绝，且根本不碰 fs', async () => {
    await expect(rename('C:/Windows/x.jpg', 'y')).rejects.toThrow(/不在任何已添加的目录内/);
    expect(fsp.rename).not.toHaveBeenCalled();
  });

  it('目标已存在不覆盖', async () => {
    fsp.access.mockResolvedValueOnce(undefined); // 目标存在
    await expect(rename('C:/Photos/a.jpg', 'b')).rejects.toThrow(/同名文件已存在/);
    expect(fsp.rename).not.toHaveBeenCalled();
  });

  it('非法名字在落盘前就被挡住', async () => {
    await expect(rename('C:/Photos/a.jpg', 'a/b')).rejects.toThrow(/不能包含/);
    await expect(rename('C:/Photos/a.jpg', 'CON')).rejects.toThrow(/保留名/);
    await expect(rename('C:/Photos/a.jpg', '   ')).rejects.toThrow(/不能为空/);
    expect(fsp.rename).not.toHaveBeenCalled();
  });

  it('把扩展名一起塞进来时剥掉，不会变成 a.jpg.jpg', async () => {
    fsp.access.mockRejectedValueOnce(new Error('ENOENT'));
    const result = await rename('C:/Photos/a.jpg', 'abc.jpg');
    expect(result.name).toBe('abc.jpg');
    expect(result.absPath).toBe(join('C:/Photos', 'abc.jpg'));
  });

  it('只改大小写：走两段式 rename（Windows 上直接改会 EPERM 或静默不生效）', async () => {
    // 这时 access 必然命中（本来就是自己），所以不能走"已存在"分支
    fsp.access.mockResolvedValue(undefined);
    const result = await rename('C:/Photos/a.jpg', 'A');

    expect(fsp.rename).toHaveBeenCalledTimes(2);
    const [first, second] = fsp.rename.mock.calls as unknown as [[string, string], [string, string]];
    const sameDir = (a: string, b: string): boolean =>
      dirname(a).replace(/\\/g, '/') === dirname(b).replace(/\\/g, '/');
    expect(first[0]).toBe('C:/Photos/a.jpg');
    expect(sameDir(first[1], 'C:/Photos/a.jpg')).toBe(true);
    expect(first[1]).not.toBe(join('C:/Photos', 'A.jpg')); // 先挪到临时名
    expect(second[1]).toBe(join('C:/Photos', 'A.jpg'));
    expect(result.name).toBe('A.jpg');
  });

  it('两段式的第二段失败时把文件挪回原名，不丢在临时名上', async () => {
    fsp.access.mockResolvedValue(undefined);
    fsp.rename
      .mockResolvedValueOnce(undefined) // a.jpg → tmp
      .mockRejectedValueOnce(new Error('EPERM')) // tmp → A.jpg 失败
      .mockResolvedValueOnce(undefined); // 回滚 tmp → a.jpg

    await expect(rename('C:/Photos/a.jpg', 'A')).rejects.toThrow(/EPERM/);
    const calls = fsp.rename.mock.calls as unknown as [string, string][];
    expect(calls).toHaveLength(3);
    expect(calls[2][1]).toBe('C:/Photos/a.jpg');
  });

  it('名字一个字都没改：当成功返回，不碰磁盘', async () => {
    const result = await rename('C:/Photos/a.jpg', 'a');
    expect(fsp.rename).not.toHaveBeenCalled();
    expect(result.name).toBe('a.jpg');
  });
});

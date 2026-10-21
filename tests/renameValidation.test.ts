// @vitest-environment node
import { describe, it, expect } from 'vitest';
import { stripKnownExt, validateFileStem } from '../shared/renameValidation';

/**
 * 文件名校验是重命名的唯一闸门（主进程也调它）。这里钉的是"哪些名字一定不能落到磁盘上"：
 * Windows 的非法字符、保留设备名、超长、以及那个看着像成功其实被静默截断的结尾空格/点。
 */
describe('validateFileStem', () => {
  it('正常名字放行，并把两端空白去掉', () => {
    expect(validateFileStem('  全家福 2024  ', '.jpg')).toEqual({ ok: true, value: '全家福 2024' });
    expect(validateFileStem('IMG_0001', '.jpg')).toEqual({ ok: true, value: 'IMG_0001' });
  });

  it('空名字、只有空白、点、双点一律拒绝', () => {
    for (const bad of ['', '   ', '.', '..']) {
      const result = validateFileStem(bad, '.jpg');
      expect(result.ok, `「${bad}」不该被放行`).toBe(false);
    }
  });

  it('Windows 非法字符逐个拒绝', () => {
    for (const ch of ['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
      const result = validateFileStem(`a${ch}b`, '.jpg');
      expect(result.ok, `含 ${ch} 的名字不该被放行`).toBe(false);
    }
    // 控制字符同样不行
    expect(validateFileStem('a\u0001b', '.jpg').ok).toBe(false);
  });

  it('保留设备名拒绝，但只是长得像的不拒', () => {
    for (const bad of ['CON', 'con', 'Con', 'PRN', 'AUX', 'NUL', 'COM1', 'com9', 'LPT1']) {
      expect(validateFileStem(bad, '.jpg').ok, `${bad} 是保留名`).toBe(false);
    }
    for (const okName of ['CONSOLE', 'COM10', 'LPT0', 'my-con']) {
      expect(validateFileStem(okName, '.jpg').ok, `${okName} 不是保留名`).toBe(true);
    }
  });

  it('长度按「主体 + 扩展名」算，卡在 255', () => {
    expect(validateFileStem('a'.repeat(251), '.jpg').ok).toBe(true); // 251 + 4 = 255
    const tooLong = validateFileStem('a'.repeat(252), '.jpg'); // 252 + 4 = 256
    expect(tooLong.ok).toBe(false);
    if (!tooLong.ok) expect(tooLong.reason).toContain('太长');
  });

  it('报错文案是给人看的，不是错误码', () => {
    const result = validateFileStem('a/b', '.jpg');
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.reason.length).toBeGreaterThan(4);
  });
});

describe('stripKnownExt', () => {
  it('用户把原扩展名一起打进来时剥掉，避免 a.jpg.jpg', () => {
    expect(stripKnownExt('abc.jpg', '.jpg')).toBe('abc');
    expect(stripKnownExt('abc.JPG', '.jpg')).toBe('abc');
  });

  it('只剥原扩展名这一种：名字里的其它点保留', () => {
    expect(stripKnownExt('2024.01.01 照片', '.jpg')).toBe('2024.01.01 照片');
    expect(stripKnownExt('abc.png', '.jpg')).toBe('abc.png');
    expect(stripKnownExt('abc', '.jpg')).toBe('abc');
  });

  it('没有扩展名的文件原样返回', () => {
    expect(stripKnownExt('无后缀', '')).toBe('无后缀');
  });
});

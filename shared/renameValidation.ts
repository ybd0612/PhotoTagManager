/**
 * 文件名校验：主进程是权威（渲染层拿到的字符串一律不可信），渲染层也复用同一份做即时反馈，
 * 免得"看着能提交、点下去才报错"。
 *
 * 只校验**主体**（不含扩展名）：扩展名由主进程沿用原文件的，界面里那一截是只读后缀。
 * 为什么要锁扩展名：把 a.jpg 改成 a.png 不会转换内容，只会让后缀和实际编码对不上，
 * 之后任何按后缀分流的逻辑（缩略图、系统预览、别人的工具）都会踩坑。
 */

/** Windows 保留设备名：这些名字（无论带什么扩展名）都不能作为文件名 */
const RESERVED_NAMES = new Set([
  'con',
  'prn',
  'aux',
  'nul',
  ...Array.from({ length: 9 }, (_, i) => `com${i + 1}`),
  ...Array.from({ length: 9 }, (_, i) => `lpt${i + 1}`),
]);

/** Windows 文件名里不许出现的字符：路径分隔符 + 保留符号 + 控制字符 */
const ILLEGAL = /[\\/:*?"<>|\u0000-\u001f]/;

/** 文件名总长上限（Windows 按 UTF-16 码元计，含扩展名） */
const MAX_NAME_LENGTH = 255;

export type StemCheck = { ok: true; value: string } | { ok: false; reason: string };

/**
 * 校验并规范化文件名主体。
 * 两端空白一律去掉：结尾空格与结尾句点在 Windows 上会被静默吃掉，
 * 允许它们只会让"我输的名字"和"磁盘上的名字"悄悄不一致。
 */
export function validateFileStem(rawStem: string, ext: string): StemCheck {
  const value = (rawStem ?? '').trim();
  const suffix = (ext ?? '').toLowerCase();

  if (value.length === 0) return { ok: false, reason: '文件名不能为空' };
  if (value === '.' || value === '..') return { ok: false, reason: '文件名不能是 . 或 ..' };
  if (ILLEGAL.test(value)) {
    return { ok: false, reason: '文件名不能包含 \\ / : * ? " < > | 这些字符' };
  }
  // 保留名判主体本身：`CON` 与 `CON.jpg` 一样打不开
  if (RESERVED_NAMES.has(value.toLowerCase())) {
    return { ok: false, reason: `「${value}」是 Windows 保留名，换一个` };
  }
  if (value.length + suffix.length > MAX_NAME_LENGTH) {
    return { ok: false, reason: `文件名太长（含扩展名最多 ${MAX_NAME_LENGTH} 个字符）` };
  }
  return { ok: true, value };
}

/**
 * 界面与主进程共用的宽容处理：用户把扩展名一起打进来时（`abc.jpg`）不当作文件名的一部分。
 * 只剥**原扩展名**这一种，`2024.01.01 照片` 里的点照旧保留。
 */
export function stripKnownExt(input: string, ext: string): string {
  const text = input ?? '';
  const suffix = ext ?? '';
  if (!suffix) return text;
  return text.toLowerCase().endsWith(suffix.toLowerCase()) ? text.slice(0, text.length - suffix.length) : text;
}

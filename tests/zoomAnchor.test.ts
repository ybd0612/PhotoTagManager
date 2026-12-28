import { describe, expect, it } from 'vitest';
import { zoomOffsetAtCursor } from '../src/utils/zoomAnchor';

/**
 * 缩放不变量：鼠标下的那个图片点在缩放前后应停在同一个屏幕位置。
 * 变换公式 P_screen = origin + offset + zoom * p（p 为图片点相对舞台中心的坐标），
 * 由此反推鼠标下的 p，再验证缩放后的 P_screen 仍等于鼠标坐标。
 */
function screenPoint(
  p: { x: number; y: number },
  zoom: number,
  offset: { x: number; y: number },
  origin: { x: number; y: number }
): { x: number; y: number } {
  return { x: origin.x + offset.x + zoom * p.x, y: origin.y + offset.y + zoom * p.y };
}

/** 由当前屏幕坐标反推鼠标下的图片点 p */
function imagePointAt(
  cursor: { x: number; y: number },
  zoom: number,
  offset: { x: number; y: number },
  origin: { x: number; y: number }
): { x: number; y: number } {
  return { x: (cursor.x - origin.x - offset.x) / zoom, y: (cursor.y - origin.y - offset.y) / zoom };
}

const origin = { x: 500, y: 400 };

describe('以鼠标为锚点的缩放', () => {
  it('在舞台中心缩放：平移量保持 0', () => {
    const next = zoomOffsetAtCursor({ x: 0, y: 0 }, 1, 1.15, origin, origin);
    expect(next).toEqual({ x: 0, y: 0 });
  });

  it('在偏离中心处放大：鼠标下的图片点屏幕位置不变', () => {
    const cursor = { x: 700, y: 250 };
    const offset = { x: 0, y: 0 };
    const zoom = 1;
    const zoomNext = 1.15;
    const p = imagePointAt(cursor, zoom, offset, origin);
    const nextOffset = zoomOffsetAtCursor(offset, zoom, zoomNext, cursor, origin);
    expect(screenPoint(p, zoomNext, nextOffset, origin)).toEqual(cursor);
  });

  it('已有平移与缩放时继续缩小：锚点依然稳定', () => {
    const cursor = { x: 320, y: 610 };
    const offset = { x: -120, y: 80 };
    const zoom = 2.3;
    const zoomNext = 2.0;
    const p = imagePointAt(cursor, zoom, offset, origin);
    const nextOffset = zoomOffsetAtCursor(offset, zoom, zoomNext, cursor, origin);
    const after = screenPoint(p, zoomNext, nextOffset, origin);
    expect(after.x).toBeCloseTo(cursor.x, 6);
    expect(after.y).toBeCloseTo(cursor.y, 6);
  });

  it('长图连续多次滚动放大：每步锚定，累计不漂移', () => {
    let offset = { x: 0, y: 0 };
    let zoom = 1;
    const cursor = { x: 520, y: 720 }; // 长图下方某处
    const p = imagePointAt(cursor, zoom, offset, origin);
    for (let i = 0; i < 12; i++) {
      const zoomNext = zoom * 1.15;
      offset = zoomOffsetAtCursor(offset, zoom, zoomNext, cursor, origin);
      zoom = zoomNext;
      const after = screenPoint(p, zoom, offset, origin);
      expect(after.x).toBeCloseTo(cursor.x, 6);
      expect(after.y).toBeCloseTo(cursor.y, 6);
    }
  });
});

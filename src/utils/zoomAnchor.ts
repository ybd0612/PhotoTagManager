/**
 * 以鼠标位置为锚点的缩放平移计算。
 *
 * 图片用 `transform: translate(offset) scale(zoom)`，CSS 的 transform-origin 默认在
 * 图片自身中心（居中时即舞台中心 origin）。设图片上某点相对 origin 的坐标为 p，
 * 变换后屏幕坐标为 `origin + offset + zoom * p`。要让鼠标下的那个图片点在缩放前后
 * 停在原地，解出：
 *
 *   offsetNext = d - (d - offset) * (zoomNext / zoom)
 *
 * 其中 d = cursor - origin（鼠标相对舞台中心的位置）。
 * 注意 anchor 必须取舞台**中心**，若误取左上角就会差半个舞台宽高，长图连续滚动时
 * 表现为整图往一侧漂移。
 */
export function zoomOffsetAtCursor(
  offset: { x: number; y: number },
  zoom: number,
  zoomNext: number,
  cursor: { x: number; y: number },
  origin: { x: number; y: number }
): { x: number; y: number } {
  const ratio = zoomNext / zoom;
  const dx = cursor.x - origin.x;
  const dy = cursor.y - origin.y;
  return {
    x: dx - (dx - offset.x) * ratio,
    y: dy - (dy - offset.y) * ratio,
  };
}

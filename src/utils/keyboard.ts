/**
 * 键盘路由的公共判断。全局监听（window keydown）最容易被输入框里的正常输入误伤——
 * 在标签输入框里按 ← / → 应该是移光标，不是翻页；按 F2 应该是输入，不是重命名。
 *
 * 之所以收成一处：AppLayout（`?` / Ctrl+B）、PreviewOverlay（←/→/F2）、网格（方向键）
 * 三处都要判同一件事，各写一份迟早漏一处。
 */
export function isEditableTarget(target: EventTarget | null): boolean {
  const el = target as HTMLElement | null;
  if (!el) return false;
  const tag = el.tagName;
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || el.isContentEditable === true;
}

/** 只认不带 Alt/Meta 的 Ctrl：给 Ctrl+A / Ctrl+1 这类组合键用，避免和系统级组合撞车 */
export function isPlainCtrl(e: KeyboardEvent | React.KeyboardEvent): boolean {
  return e.ctrlKey && !e.altKey && !e.metaKey;
}

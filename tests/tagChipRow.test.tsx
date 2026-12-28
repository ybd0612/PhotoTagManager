// @vitest-environment jsdom
// 标签筛选行：隐藏横滚，按可视宽度显示前 N 个，末尾「更多」弹出全标签面板。
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { render, fireEvent, cleanup, screen } from '@testing-library/react';
import { TagChipRow } from '../src/components/TagFilterBar';

/** 固定给 1000px 可视宽度，触发 useLayoutEffect 里的 ResizeObserver 回调 */
class FixedResizeObserver {
  constructor(private cb: (entries: { contentRect: { width: number; height: number } }[]) => void) {}
  observe(): void {
    this.cb([{ contentRect: { width: 1000, height: 40 } }]);
  }
  unobserve(): void {}
  disconnect(): void {}
}

const tags: [string, number][] = Array.from({ length: 30 }, (_, i) => [`标签${String(i + 1).padStart(2, '0')}`, 4]);

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', FixedResizeObserver);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function visibleChips(): HTMLElement[] {
  const row = screen.getByTestId('tag-chip-row');
  return Array.from(row.querySelectorAll('.MuiChip-root')) as HTMLElement[];
}

describe('TagChipRow · 可视标签与「更多」面板', () => {
  it('只显示可视宽度内的前几个标签，末尾给「更多」，且不出现横向滚动条', () => {
    render(<TagChipRow tags={tags} selectedTags={[]} onToggle={vi.fn()} onClear={vi.fn()} />);
    const group = screen.getByRole('group', { name: '常用标签' });
    expect(group.className).not.toContain('overflow-x-auto');
    expect(group.className).toContain('overflow-hidden');

    const chips = visibleChips();
    expect(chips.length).toBeGreaterThan(0);
    expect(chips.length).toBeLessThan(tags.length);
    const more = screen.getByTestId('tag-more-btn');
    expect(more.textContent).toContain(`更多（${tags.length - chips.length}）`);
  });

  it('点「更多」弹出全部标签面板，可搜索且不关面板地连续点选', async () => {
    const onToggle = vi.fn();
    render(<TagChipRow tags={tags} selectedTags={[]} onToggle={onToggle} onClear={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tag-more-btn'));

    const panel = await screen.findByTestId('tag-more-panel');
    const allChips = Array.from(panel.querySelectorAll('.MuiChip-root')) as HTMLElement[];
    expect(allChips.length).toBe(tags.length);

    const search = screen.getByRole('textbox', { name: '在面板中搜索标签' });
    fireEvent.change(search, { target: { value: '标签15' } });
    const filtered = Array.from(panel.querySelectorAll('.MuiChip-root')) as HTMLElement[];
    expect(filtered.length).toBe(1);
    expect(filtered[0].textContent).toContain('标签15');

    fireEvent.click(filtered[0]);
    expect(onToggle).toHaveBeenCalledWith('标签15');
    // 面板保持打开，方便连续选择
    expect(screen.getByTestId('tag-more-panel')).toBeTruthy();
  });

  it('已选标签置顶显示，且面板里保留「清除」入口', async () => {
    const onClear = vi.fn();
    render(<TagChipRow tags={tags} selectedTags={['标签20']} onToggle={vi.fn()} onClear={onClear} />);
    expect(visibleChips()[0].textContent).toContain('标签20');

    fireEvent.click(screen.getByTestId('tag-more-btn'));
    await screen.findByTestId('tag-more-panel');
    const clear = screen.getByRole('button', { name: '清除（1）' });
    fireEvent.click(clear);
    expect(onClear).toHaveBeenCalledTimes(1);
  });

  it('所有标签都放得下时不显示「更多」，有筛选时行尾显示「清除」', () => {
    render(
      <TagChipRow
        tags={[
          ['空压机', 4],
          ['手机截图', 3],
        ]}
        selectedTags={['空压机']}
        onToggle={vi.fn()}
        onClear={vi.fn()}
      />
    );
    expect(screen.queryByTestId('tag-more-btn')).toBeNull();
    expect(visibleChips().length).toBe(2);
    expect(screen.getByRole('button', { name: '清除（1）' })).toBeTruthy();
  });
});

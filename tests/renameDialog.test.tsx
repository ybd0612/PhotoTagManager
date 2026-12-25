// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, cleanup } from '@testing-library/react';
import { RenameImageDialog } from '../src/components/RenameImageDialog';
import type { ImageFile } from '../shared/types';

/**
 * 重命名对话框。钉住三条用户明确要求的行为：
 * ① 默认填好文件名主体（不含扩展名）；② 扩展名是只读后缀，不参与编辑；
 * ③ Enter / 点确定提交，Esc 取消，非法名字不提交且就地给原因。
 */

const image: ImageFile = {
  id: 'id-1',
  absPath: 'C:\\Photos\\全家福.jpg',
  relPath: '全家福.jpg',
  name: '全家福.jpg',
  ext: '.jpg',
  size: 1024,
  mtimeMs: 1,
  dirRelPath: '',
  tags: [],
};

function setup(overrides: Partial<React.ComponentProps<typeof RenameImageDialog>> = {}) {
  const onSubmit = vi.fn();
  const onCancel = vi.fn();
  const onClearError = vi.fn();
  render(
    <RenameImageDialog
      image={image}
      busy={false}
      error={null}
      onSubmit={onSubmit}
      onCancel={onCancel}
      onClearError={onClearError}
      {...overrides}
    />
  );
  const input = screen.getByRole('textbox') as HTMLInputElement;
  return { input, onSubmit, onCancel, onClearError };
}

beforeEach(() => {
  // MUI Dialog 的焦点陷阱在 jsdom 里会抱怨找不到可聚焦元素，静音即可
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe('重命名对话框', () => {
  it('默认填好文件名主体，扩展名只作只读后缀', () => {
    const { input } = setup();
    expect(input.value).toBe('全家福');
    // 后缀在输入框右侧，且不在 input 的 value 里（改不到）
    expect(screen.getByText('.jpg')).toBeTruthy();
    expect(screen.getByText('扩展名 .jpg 保持不变')).toBeTruthy();
  });

  it('只有点而不是扩展名：2024.01.01 这种名字不会被截成 2024', () => {
    const { input } = setup({
      image: { ...image, name: '2024.01.01 照片.jpg' },
    });
    expect(input.value).toBe('2024.01.01 照片');
  });

  it('Enter 提交新名字', () => {
    const { input, onSubmit } = setup();
    fireEvent.change(input, { target: { value: '新名字' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(onSubmit).toHaveBeenCalledWith('新名字');
  });

  it('点「确定」同样提交，且两端空白被去掉', () => {
    const { input, onSubmit } = setup();
    fireEvent.change(input, { target: { value: '  新名字  ' } });
    fireEvent.click(screen.getByRole('button', { name: '确定' }));
    expect(onSubmit).toHaveBeenCalledWith('新名字');
  });

  it('非法名字不提交，就地显示原因', () => {
    const { input, onSubmit } = setup();
    fireEvent.change(input, { target: { value: 'a/b' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(onSubmit).not.toHaveBeenCalled();
    expect(screen.getByText(/不能包含/)).toBeTruthy();
  });

  it('空名字不许提交，确定按钮也是禁用的', () => {
    const { input, onSubmit } = setup();
    fireEvent.change(input, { target: { value: '   ' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(onSubmit).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: '确定' })).toHaveProperty('disabled', true);
  });

  it('Esc 取消', () => {
    const { onCancel } = setup();
    // MUI Modal 把 Esc 处理挂在对话框容器上，不是 document
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(onCancel).toHaveBeenCalled();
  });

  it('提交中禁用两个按钮，防重复提交', () => {
    setup({ busy: true });
    expect(screen.getByRole('button', { name: '处理中…' })).toHaveProperty('disabled', true);
    expect(screen.getByRole('button', { name: '取消' })).toHaveProperty('disabled', true);
  });

  it('主进程回来的错误直接显示（同名已存在这类只能由磁盘判断）', () => {
    setup({ error: '同名文件已存在：新名字.jpg' });
    expect(screen.getByText(/同名文件已存在/)).toBeTruthy();
  });

  it('改动输入时清掉上一次的错误，不让旧红字赖着', () => {
    const { input, onClearError } = setup({ error: '同名文件已存在：新名字.jpg' });
    fireEvent.change(input, { target: { value: '另一个名字' } });
    expect(onClearError).toHaveBeenCalled();
  });
});

// @vitest-environment jsdom
// 图片详情「AI 打标签」：请求建议 → 弹确认框 → 确认才写 XMP，取消不写。
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { render, screen, fireEvent, waitFor, within } from '@testing-library/react';

import { PreviewOverlay } from '../src/components/PreviewOverlay';
import { useAppStore } from '../src/store/useAppStore';
import { DEFAULT_UI_PREFS, DEFAULT_AI_SETTINGS, DEFAULT_AI_TAG_SETTINGS } from '../shared/types';
import type { ImageFile } from '../shared/types';

function ok<T>(data: T): { ok: true; data: T } {
  return { ok: true, data };
}
function fail(message: string): { ok: false; error: { code: string; message: string } } {
  return { ok: false, error: { code: 'AI_REQUEST_FAILED', message } };
}

const api = {
  getImageInfo: vi.fn(),
  aiTagImage: vi.fn(),
  writeImageTags: vi.fn(),
  copyFileToClipboard: vi.fn(),
  revealFileInExplorer: vi.fn(),
  trashFiles: vi.fn(),
  renameFile: vi.fn(),
};

const img: ImageFile = {
  id: 'a',
  absPath: 'C:/Photos/a.jpg',
  relPath: 'a.jpg',
  name: 'a.jpg',
  ext: '.jpg',
  size: 1000,
  mtimeMs: 1,
  dirRelPath: '',
  tags: ['已有标签'],
};

beforeEach(() => {
  vi.stubGlobal('api', api);
  api.getImageInfo.mockReset().mockResolvedValue(ok({ absPath: img.absPath, ok: true }));
  api.aiTagImage.mockReset().mockResolvedValue(ok(['工作记录', '空压机', '已有标签']));
  api.writeImageTags
    .mockReset()
    .mockImplementation((req: { absPath: string; add?: string[] }) =>
      Promise.resolve(ok({ absPath: req.absPath, subjects: ['已有标签', ...(req.add ?? [])], ok: true }))
    );
  api.copyFileToClipboard.mockReset().mockResolvedValue(ok(undefined));
  api.revealFileInExplorer.mockReset().mockResolvedValue(ok(undefined));
  api.trashFiles.mockReset().mockResolvedValue(ok({ trashed: [], failed: [] }));
  api.renameFile.mockReset().mockResolvedValue(ok({ ...img, name: 'b.jpg' }));
  useAppStore.setState({
    ...DEFAULT_UI_PREFS,
    aiSettings: { ...DEFAULT_AI_SETTINGS },
    aiTagSettings: { ...DEFAULT_AI_TAG_SETTINGS },
    tagCache: new Map([[img.absPath, ['已有标签']]]),
    preview: { image: img, index: 0, list: [img] },
    snackbar: null,
  });
});

describe('图片详情 · AI 打标签确认流程', () => {
  it('底栏有 AI 打标签按钮；点击后拉取建议并弹确认框，未确认时不写 XMP', async () => {
    render(<PreviewOverlay />);
    const btn = screen.getByTestId('preview-ai-tag');
    expect(btn.textContent).toContain('AI 打标签');
    fireEvent.click(btn);
    await waitFor(() => expect(api.aiTagImage).toHaveBeenCalledWith(img.absPath));
    const suggestions = await screen.findByTestId('ai-tag-suggestions');
    expect(within(suggestions).getByText('工作记录')).toBeTruthy();
    expect(within(suggestions).getByText('空压机')).toBeTruthy();
    expect(api.writeImageTags).not.toHaveBeenCalled();
  });

  it('取消关闭确认框，不写盘、标签不变', async () => {
    render(<PreviewOverlay />);
    fireEvent.click(screen.getByTestId('preview-ai-tag'));
    await screen.findByTestId('ai-tag-suggestions');
    fireEvent.click(screen.getByRole('button', { name: '取消' }));
    expect(api.writeImageTags).not.toHaveBeenCalled();
    expect(useAppStore.getState().tagCache.get(img.absPath)).toEqual(['已有标签']);
  });

  it('确认写入：只 add 差量里尚未存在的标签，保留已有标签', async () => {
    render(<PreviewOverlay />);
    fireEvent.click(screen.getByTestId('preview-ai-tag'));
    await screen.findByTestId('ai-tag-suggestions');
    fireEvent.click(screen.getByTestId('ai-tag-confirm'));
    await waitFor(() =>
      expect(api.writeImageTags).toHaveBeenCalledWith({
        absPath: img.absPath,
        add: ['工作记录', '空压机'],
      })
    );
    expect(useAppStore.getState().tagCache.get(img.absPath)).toEqual(['已有标签', '工作记录', '空压机']);
  });

  it('手动加标签时后端写失败（ok:false）回滚缓存，不把标签清空', async () => {
    api.writeImageTags.mockResolvedValueOnce({
      absPath: img.absPath,
      subjects: [],
      ok: false,
      error: 'READONLY_FILE',
    });
    render(<PreviewOverlay />);
    const input = screen.getByPlaceholderText('输入标签，回车添加');
    fireEvent.change(input, { target: { value: '新标签' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    await waitFor(() => expect(useAppStore.getState().snackbar).toContain('写入失败'));
    expect(useAppStore.getState().tagCache.get(img.absPath)).toEqual(['已有标签']);
  });

  it('建议标签全部已存在时提示未作改动，不写盘', async () => {
    api.aiTagImage.mockResolvedValueOnce(ok(['已有标签']));
    render(<PreviewOverlay />);
    fireEvent.click(screen.getByTestId('preview-ai-tag'));
    await screen.findByTestId('ai-tag-suggestions');
    fireEvent.click(screen.getByTestId('ai-tag-confirm'));
    expect(api.writeImageTags).not.toHaveBeenCalled();
    expect(useAppStore.getState().snackbar).toContain('未作改动');
  });

  it('后端返回错误时用 snackbar 反馈，不弹确认框', async () => {
    api.aiTagImage.mockResolvedValueOnce(fail('请先在「设置 → AI 模型」中填写 API 地址与模型名并保存'));
    render(<PreviewOverlay />);
    fireEvent.click(screen.getByTestId('preview-ai-tag'));
    await waitFor(() => expect(useAppStore.getState().snackbar).toContain('AI 模型'));
    expect(screen.queryByTestId('ai-tag-suggestions')).toBeNull();
    expect(api.writeImageTags).not.toHaveBeenCalled();
  });

  it('生成期间显示遮罩层 loading，并拦截键盘翻页；请求结束后遮罩消失', async () => {
    let release!: (v: { ok: true; data: string[] }) => void;
    api.aiTagImage.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          release = resolve;
        })
    );
    render(<PreviewOverlay />);
    fireEvent.click(screen.getByTestId('preview-ai-tag'));
    expect(screen.getByTestId('ai-tag-loading').textContent).toContain('AI 正在识别标签');
    // 遮罩期间键盘不穿透：←/→ 不翻页
    fireEvent.keyDown(window, { key: 'ArrowRight' });
    expect(screen.getByTestId('preview-ai-tag').textContent).toContain('识别中');

    release(ok(['工作记录', '空压机', '已有标签']));
    await screen.findByTestId('ai-tag-suggestions');
    expect(screen.queryByTestId('ai-tag-loading')).toBeNull();
  });
});

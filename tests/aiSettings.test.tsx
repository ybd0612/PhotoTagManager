// @vitest-environment jsdom
// 设置页「AI 模型」分区：OpenAI 兼容配置、小眼睛切换、拉模型列表、测试调用与保存。
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { render, screen, fireEvent, waitFor, within } from '@testing-library/react';

import { SettingsDialog } from '../src/components/settings/SettingsDialog';
import { updateStub } from './fixtures/updateStub';
import { useAppStore } from '../src/store/useAppStore';
import { DEFAULT_AI_SETTINGS, DEFAULT_UI_PREFS } from '../shared/types';

function ok<T>(data: T): { ok: true; data: T } {
  return { ok: true, data };
}
function fail(message: string): { ok: false; error: { code: string; message: string } } {
  return { ok: false, error: { code: 'AI_REQUEST_FAILED', message } };
}

const api = {
  getPrefs: vi.fn(),
  setPrefs: vi.fn(),
  aiGetSettings: vi.fn(),
  aiSaveSettings: vi.fn(),
  aiListModels: vi.fn(),
  aiTestApi: vi.fn(),
};

function openAiPane(): HTMLElement {
  render(<SettingsDialog open onClose={() => undefined} update={updateStub()} />);
  fireEvent.click(screen.getByRole('tab', { name: 'AI 模型' }));
  return screen.getByTestId('settings-ai');
}

beforeEach(() => {
  vi.stubGlobal('api', api);
  api.getPrefs.mockReset().mockResolvedValue(ok({ ...DEFAULT_UI_PREFS }));
  api.setPrefs.mockReset().mockResolvedValue(ok({ ...DEFAULT_UI_PREFS }));
  api.aiGetSettings.mockReset().mockResolvedValue(ok({ ...DEFAULT_AI_SETTINGS }));
  api.aiSaveSettings.mockReset().mockImplementation((s: typeof DEFAULT_AI_SETTINGS) => Promise.resolve(ok(s)));
  api.aiListModels.mockReset().mockResolvedValue(ok(['gpt-4o', 'gpt-4o-mini']));
  api.aiTestApi.mockReset().mockResolvedValue(ok({ ok: true, latencyMs: 128, message: '调用成功（128 ms）' }));
  useAppStore.setState({ ...DEFAULT_UI_PREFS, aiSettings: { ...DEFAULT_AI_SETTINGS } });
});

describe('设置 · AI 模型分区', () => {
  it('三个字段、小眼睛与三个动作按钮齐备；无改动时保存不可点', () => {
    const pane = openAiPane();
    expect(within(pane).getByLabelText('API 地址')).toBeTruthy();
    expect(within(pane).getByLabelText('API 密钥')).toBeTruthy();
    expect(within(pane).getByLabelText('模型')).toBeTruthy();
    expect(within(pane).getByRole('button', { name: '显示密钥' })).toBeTruthy();
    expect(within(pane).getByRole('button', { name: '获取模型列表' }).hasAttribute('disabled')).toBe(true);
    expect(within(pane).getByRole('button', { name: '测试调用' }).hasAttribute('disabled')).toBe(true);
    expect(within(pane).getByRole('button', { name: '保存' }).hasAttribute('disabled')).toBe(true);
  });

  it('小眼睛一键切换明文与密码占位符', () => {
    const pane = openAiPane();
    const keyInput = within(pane).getByLabelText('API 密钥') as HTMLInputElement;
    expect(keyInput.type).toBe('password');
    fireEvent.click(within(pane).getByRole('button', { name: '显示密钥' }));
    expect(keyInput.type).toBe('text');
    fireEvent.click(within(pane).getByRole('button', { name: '隐藏密钥' }));
    expect(keyInput.type).toBe('password');
  });

  it('填地址与密钥 → 获取模型列表 → 展示并可选中模型', async () => {
    const pane = openAiPane();
    fireEvent.change(within(pane).getByLabelText('API 地址'), { target: { value: 'https://api.openai.com/v1' } });
    fireEvent.change(within(pane).getByLabelText('API 密钥'), { target: { value: 'sk-demo' } });
    fireEvent.click(within(pane).getByRole('button', { name: '获取模型列表' }));
    await waitFor(() => expect(api.aiListModels).toHaveBeenCalledWith('https://api.openai.com/v1', 'sk-demo'));

    const list = await screen.findByTestId('ai-model-list');
    expect(within(list).getByText('gpt-4o')).toBeTruthy();
    expect((within(pane).getByLabelText('模型') as HTMLInputElement).value).toBe('gpt-4o');
    fireEvent.click(within(list).getByText('gpt-4o-mini'));
    expect((within(pane).getByLabelText('模型') as HTMLInputElement).value).toBe('gpt-4o-mini');
  });

  it('测试调用成功与失败都给出明确反馈', async () => {
    const pane = openAiPane();
    fireEvent.change(within(pane).getByLabelText('API 地址'), { target: { value: 'https://api.openai.com/v1' } });
    fireEvent.change(within(pane).getByLabelText('模型'), { target: { value: 'gpt-4o-mini' } });
    fireEvent.click(within(pane).getByRole('button', { name: '测试调用' }));
    await waitFor(() => expect(api.aiTestApi).toHaveBeenCalledWith('https://api.openai.com/v1', '', 'gpt-4o-mini'));
    expect((await screen.findByTestId('ai-feedback')).textContent).toContain('调用成功');

    api.aiTestApi.mockResolvedValueOnce(fail('鉴权失败（401）：API 密钥无效'));
    fireEvent.click(within(pane).getByRole('button', { name: '测试调用' }));
    await waitFor(() => expect(screen.getByTestId('ai-feedback').textContent).toContain('鉴权失败'));
  });

  it('保存把三项落盘并更新 store；控件初值从 store 读回', async () => {
    useAppStore.setState({
      aiSettings: { baseUrl: 'https://api.deepseek.com/v1', apiKey: 'sk-saved', model: 'deepseek-chat' },
    });
    const pane = openAiPane();
    expect((within(pane).getByLabelText('API 地址') as HTMLInputElement).value).toBe('https://api.deepseek.com/v1');
    expect((within(pane).getByLabelText('API 密钥') as HTMLInputElement).value).toBe('sk-saved');
    expect((within(pane).getByLabelText('模型') as HTMLInputElement).value).toBe('deepseek-chat');

    fireEvent.change(within(pane).getByLabelText('模型'), { target: { value: 'deepseek-reasoner' } });
    fireEvent.click(within(pane).getByRole('button', { name: '保存' }));
    await waitFor(() =>
      expect(api.aiSaveSettings).toHaveBeenCalledWith({
        baseUrl: 'https://api.deepseek.com/v1',
        apiKey: 'sk-saved',
        model: 'deepseek-reasoner',
      })
    );
    expect(useAppStore.getState().aiSettings.model).toBe('deepseek-reasoner');
    expect(screen.getByTestId('ai-feedback').textContent).toContain('已保存');
  });

  it('启动读回 aiGetSettings，漏了 loadAiSettings 就会在这里红', async () => {
    api.aiGetSettings.mockResolvedValue(ok({ baseUrl: 'http://127.0.0.1:11434/v1', apiKey: '', model: 'qwen2.5' }));
    await useAppStore.getState().loadAiSettings();
    expect(useAppStore.getState().aiSettings).toEqual({
      baseUrl: 'http://127.0.0.1:11434/v1',
      apiKey: '',
      model: 'qwen2.5',
    });
  });
});

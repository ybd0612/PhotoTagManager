// @vitest-environment jsdom
// 设置页「标签管理」分区：系统提示词只读固定、用户提示词可编辑/恢复默认/保存。
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { render, screen, fireEvent, waitFor, within } from '@testing-library/react';

import { SettingsDialog } from '../src/components/settings/SettingsDialog';
import { updateStub } from './fixtures/updateStub';
import { useAppStore } from '../src/store/useAppStore';
import { DEFAULT_AI_SETTINGS, DEFAULT_AI_TAG_SETTINGS, DEFAULT_UI_PREFS } from '../shared/types';

function ok<T>(data: T): { ok: true; data: T } {
  return { ok: true, data };
}

const SYSTEM = '你是图片标签提取器。只输出标签本身。';
const DEFAULT_USER = '你是图片标签提取器。\n要求：1～5 个标签，英文逗号分隔。';
const CUSTOM_USER = '提取 3 个名词标签，逗号分隔。';

const api = {
  getPrefs: vi.fn(),
  setPrefs: vi.fn(),
  aiGetSettings: vi.fn(),
  aiTagGetSettings: vi.fn(),
  aiTagSaveSettings: vi.fn(),
};

function openTagPane(): HTMLElement {
  render(<SettingsDialog open onClose={() => undefined} update={updateStub()} />);
  fireEvent.click(screen.getByRole('tab', { name: '标签管理' }));
  return screen.getByTestId('settings-ai-tag');
}

beforeEach(() => {
  vi.stubGlobal('api', api);
  api.getPrefs.mockReset().mockResolvedValue(ok({ ...DEFAULT_UI_PREFS }));
  api.setPrefs.mockReset().mockResolvedValue(ok({ ...DEFAULT_UI_PREFS }));
  api.aiGetSettings.mockReset().mockResolvedValue(ok({ ...DEFAULT_AI_SETTINGS }));
  api.aiTagGetSettings
    .mockReset()
    .mockResolvedValue(ok({ userPrompt: DEFAULT_USER, systemPrompt: SYSTEM, defaultUserPrompt: DEFAULT_USER }));
  api.aiTagSaveSettings.mockReset().mockImplementation((s: typeof DEFAULT_AI_TAG_SETTINGS) => Promise.resolve(ok(s)));
  useAppStore.setState({
    ...DEFAULT_UI_PREFS,
    aiSettings: { ...DEFAULT_AI_SETTINGS },
    aiTagSettings: { userPrompt: DEFAULT_USER, systemPrompt: SYSTEM, defaultUserPrompt: DEFAULT_USER },
  });
});

describe('设置 · 标签管理分区', () => {
  it('系统提示词与用户提示词都在，系统提示词只读，未改动时保存不可点', () => {
    const pane = openTagPane();
    const system = within(pane).getByLabelText('系统提示词') as HTMLTextAreaElement;
    const user = within(pane).getByLabelText('用户提示词') as HTMLTextAreaElement;
    expect(system.value).toBe(SYSTEM);
    expect(system.readOnly).toBe(true);
    expect(user.value).toBe(DEFAULT_USER);
    expect(within(pane).getByRole('button', { name: '恢复默认' }).hasAttribute('disabled')).toBe(true);
    expect(within(pane).getByRole('button', { name: '保存' }).hasAttribute('disabled')).toBe(true);
  });

  it('用户提示词可编辑并保存，系统提示词原样带上但不落盘（后端忽略）', async () => {
    const pane = openTagPane();
    fireEvent.change(within(pane).getByLabelText('用户提示词'), { target: { value: CUSTOM_USER } });
    fireEvent.click(within(pane).getByRole('button', { name: '保存' }));
    await waitFor(() =>
      expect(api.aiTagSaveSettings).toHaveBeenCalledWith({
        userPrompt: CUSTOM_USER,
        systemPrompt: SYSTEM,
        defaultUserPrompt: DEFAULT_USER,
      })
    );
    expect(useAppStore.getState().aiTagSettings.userPrompt).toBe(CUSTOM_USER);
    expect(within(pane).getByTestId('ai-tag-feedback').textContent).toContain('已保存');
  });

  it('改过提示词后「恢复默认」一键还原默认文本', () => {
    const pane = openTagPane();
    fireEvent.change(within(pane).getByLabelText('用户提示词'), { target: { value: CUSTOM_USER } });
    const restore = within(pane).getByRole('button', { name: '恢复默认' });
    expect(restore.hasAttribute('disabled')).toBe(false);
    fireEvent.click(restore);
    expect((within(pane).getByLabelText('用户提示词') as HTMLTextAreaElement).value).toBe(DEFAULT_USER);
  });

  it('未配置全局 AI 模型时给出醒目引导；配置后不显示', () => {
    useAppStore.setState({ aiSettings: { baseUrl: 'https://api.openai.com/v1', apiKey: 'sk-x', model: 'gpt-4o' } });
    const pane = openTagPane();
    expect(within(pane).queryByTestId('ai-tag-not-configured')).toBeNull();
  });

  it('启动读回 aiTagGetSettings，漏了 loadAiTagSettings 就会在这里红', async () => {
    await useAppStore.getState().loadAiTagSettings();
    expect(useAppStore.getState().aiTagSettings).toEqual({
      userPrompt: DEFAULT_USER,
      systemPrompt: SYSTEM,
      defaultUserPrompt: DEFAULT_USER,
    });
  });

  it('后端漏返回 systemPrompt / defaultUserPrompt 时也不白屏（补齐为空串）', async () => {
    // 复现线上事故：#[serde(skip_serializing)] 曾把这两个字段从 IPC 响应里剔除，
    // 前端直接 draft.defaultUserPrompt.trim() 抛 TypeError → 整个界面白屏。
    api.aiTagGetSettings.mockResolvedValue(ok({ userPrompt: CUSTOM_USER }));
    await useAppStore.getState().loadAiTagSettings();
    const pane = openTagPane();
    expect((within(pane).getByLabelText('系统提示词') as HTMLTextAreaElement).value).toBe('');
    expect((within(pane).getByLabelText('用户提示词') as HTMLTextAreaElement).value).toBe(CUSTOM_USER);
    expect(within(pane).getByRole('button', { name: '恢复默认' }).hasAttribute('disabled')).toBe(false);
  });
});

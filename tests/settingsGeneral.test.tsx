// @vitest-environment jsdom
// 批次3 · G8 —— 设置对话框「常规」分区做实。
// 全局约束里最硬的一条：只允许出现真的接上行为的控件。
// 2026-12-29：按用户要求移除「扫描完成后弹出提示」与「减少动画效果」两个开关，
// 行为固定为「不弹提示 + 完整动画」（仅系统 prefers-reduced-motion 兜底）。
// 本文件钉死它们不再回来，同时保留网络代理与排序/缩略图不重复的回归检查。
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { render, screen, fireEvent, within, waitFor } from '@testing-library/react';

import { SettingsDialog } from '../src/components/settings/SettingsDialog';
import { updateStub } from './fixtures/updateStub';
import { useAppStore } from '../src/store/useAppStore';
import { useScanSubscriptions } from '../src/hooks/useScan';
import { DEFAULT_UI_PREFS } from '../shared/types';
import type { ScanStats } from '../shared/types';

function ok<T>(data: T): { ok: true; data: T } {
  return { ok: true, data };
}

const api = {
  getPrefs: vi.fn(),
  setPrefs: vi.fn(),
  onScanDone: vi.fn(),
  onScanError: vi.fn(),
  onScanProgress: vi.fn(),
  listHiddenFolders: vi.fn(async () => ok([])),
};

/** 由 onScanDone 捕获的回调，用于在测试里模拟一次扫描完成事件 */
let fireScanDone: ((p: { rootId: string; scanId: string; stats: ScanStats }) => void) | null = null;

function ScanProbe(): JSX.Element | null {
  useScanSubscriptions();
  return null;
}

const stats = (over: Partial<ScanStats> = {}): ScanStats => ({
  scannedFiles: 3392,
  imageCount: 3392,
  totalFiles: 3392,
  done: true,
  ...over,
});

beforeEach(() => {
  vi.stubGlobal('api', api);
  api.getPrefs.mockReset().mockResolvedValue(ok({ ...DEFAULT_UI_PREFS }));
  api.setPrefs
    .mockReset()
    .mockImplementation((patch: Record<string, unknown>) => Promise.resolve(ok({ ...DEFAULT_UI_PREFS, ...patch })));
  fireScanDone = null;
  api.onScanDone.mockReset().mockImplementation((cb: (p: never) => void) => {
    fireScanDone = cb as never;
    return () => undefined;
  });
  api.onScanError.mockReset().mockReturnValue(() => undefined);
  api.onScanProgress.mockReset().mockReturnValue(() => undefined);
  useAppStore.setState({ ...DEFAULT_UI_PREFS, snackbar: null });
});

describe('设置对话框 · 常规分区', () => {
  it('只留网络代理：扫描完成提示与减少动画效果两个开关已移除，且不再写"暂无常规设置项"', () => {
    render(<SettingsDialog open onClose={() => undefined} update={updateStub()} />);
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).queryByText(/暂无常规设置/)).toBeNull();
    expect(within(dialog).queryAllByRole('checkbox')).toHaveLength(0);
    expect(within(dialog).queryByText(/扫描完成后弹出提示/)).toBeNull();
    expect(within(dialog).queryByText(/减少动画效果/)).toBeNull();
    expect(within(dialog).getByRole('textbox', { name: '网络代理地址' })).toBeTruthy();
  });

  it('两个已移除的偏好不再出现在 DEFAULT_UI_PREFS 中（防止开关与死字段复活）', () => {
    expect('scanDoneToast' in DEFAULT_UI_PREFS).toBe(false);
    expect('reducedMotion' in DEFAULT_UI_PREFS).toBe(false);
    expect('scanDoneToast' in useAppStore.getState()).toBe(false);
    expect('reducedMotion' in useAppStore.getState()).toBe(false);
  });

  it('排序与缩略图不在设置里重复：主界面工具条已有同一套控件，同一事实只允许一处可改', () => {
    render(<SettingsDialog open onClose={() => undefined} update={updateStub()} />);
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).queryByText('默认排序')).toBeNull();
    expect(within(dialog).queryByText('缩略图')).toBeNull();
    for (const label of ['名称', '时间', '大小', '小', '中', '大']) {
      expect(within(dialog).queryByRole('button', { name: label })).toBeNull();
    }
  });

  it('解释型长句收进问号图标，悬浮才展开正文', async () => {
    render(<SettingsDialog open onClose={() => undefined} update={updateStub()} />);
    const dialog = screen.getByRole('dialog');
    // 正文一开始不在 DOM 里，才说明它真被收起来了而不是只是变小
    expect(within(dialog).queryByText(/默认关闭：状态栏已常驻/)).toBeNull();
    const hints = within(dialog).getAllByRole('button', { name: '说明' });
    // 常规分区只剩网络代理一条说明
    expect(hints).toHaveLength(1);
    fireEvent.mouseOver(hints[0]);
    await waitFor(() => expect(screen.getByRole('tooltip')).toBeTruthy());
    expect(screen.getByRole('tooltip').textContent).toContain('代理只用于应用的网络请求');
  });
});

describe('扫描完成不弹提示 —— 状态栏已常驻计数，不再重复播报', () => {
  it('扫描完成一次，一条 snackbar 都不发', () => {
    useAppStore.getState().resetScan('r1', 's1');
    render(<ScanProbe />);
    useAppStore.getState().setSnackbar(null);
    fireScanDone!({ rootId: 'r1', scanId: 's1', stats: stats() });
    expect(useAppStore.getState().snackbar).toBeNull();
  });

  it('扫描未走完（被取消/换根）：不发提示，也不能抛', () => {
    useAppStore.getState().resetScan('r1', 's1');
    render(<ScanProbe />);
    useAppStore.getState().setSnackbar(null);
    expect(() => fireScanDone!({ rootId: 'r1', scanId: '其他扫描', stats: stats() })).not.toThrow();
    expect(useAppStore.getState().snackbar).toBeNull();
  });
});

describe('网络代理设置', () => {
  it('有一行代理输入框；没改动时「应用」不可点（每敲一个字就 setProxy 会反复重建连接）', () => {
    render(<SettingsDialog open onClose={() => undefined} />);
    expect(screen.getByRole('textbox', { name: '网络代理地址' })).toBeTruthy();
    expect(screen.getByRole('button', { name: '应用' }).hasAttribute('disabled')).toBe(true);
  });

  it('填合法地址点应用 → store 改值并落盘', () => {
    render(<SettingsDialog open onClose={() => undefined} />);
    fireEvent.change(screen.getByRole('textbox', { name: '网络代理地址' }), { target: { value: '127.0.0.1:7890' } });
    const btn = screen.getByRole('button', { name: '应用' });
    expect(btn.hasAttribute('disabled')).toBe(false);
    fireEvent.click(btn);
    expect(useAppStore.getState().proxyRules).toBe('127.0.0.1:7890');
    expect(api.setPrefs).toHaveBeenCalledWith({ proxyRules: '127.0.0.1:7890' });
  });

  it('不该发生：带账号密码仍给应用，或不说明原因就静默存空值', () => {
    render(<SettingsDialog open onClose={() => undefined} />);
    fireEvent.change(screen.getByRole('textbox', { name: '网络代理地址' }), {
      target: { value: 'http://u:p@127.0.0.1:7890' },
    });
    expect(screen.getByRole('button', { name: '应用' }).hasAttribute('disabled')).toBe(true);
    expect(screen.getByTestId('proxy-hint').textContent).toContain('账号密码');
  });

  it('留空说的是"跟随系统默认"，不写会误导的"直连"', () => {
    render(<SettingsDialog open onClose={() => undefined} />);
    expect(screen.getByTestId('proxy-hint').textContent).toContain('跟随系统默认');
  });
});

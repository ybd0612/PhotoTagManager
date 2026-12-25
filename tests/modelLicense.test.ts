// 历史模型资料已清理，当前发行声明与 MIT 许可保持一致且不误入安装包。
import { describe, it, expect } from 'vitest';
import { readFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';

const read = (file: string): string => readFileSync(file, 'utf8');

describe('历史模型资料清理与当前发行声明', () => {
  it('历史模型许可卷宗与设计档案已从仓库移除', () => {
    for (const path of ['LICENSES/third-party', 'docs/models', 'docs/design', 'docs/plans']) {
      expect(existsSync(path), `${path} 应已清理`).toBe(false);
    }
  });

  it('当前 NOTICE 不再宣称模型推理、下载或 ONNX 运行时', () => {
    const notice = read('NOTICE');
    expect(notice).toContain('scripts/gen-notice.cjs');
    expect(notice).not.toContain('onnxruntime-node');
    expect(notice).not.toContain('U²-Netp');
    expect(notice).not.toContain('MODNet');
    expect(notice).not.toContain('capabilityCatalog.ts');
    expect(notice).not.toContain('LICENSES/third-party');
    expect(notice).not.toContain('docs/models');
  });

  it('项目 MIT 许可与发行包白名单保持一致', () => {
    const license = read('LICENSE');
    expect(license).toContain('MIT License');
    expect(license).toContain('Copyright (c) 2026 Ybond');
    expect(license).toContain('Permission is hereby granted, free of charge');
    expect(license).toContain('and/or sell copies of the Software');
    expect(license).toContain('THE SOFTWARE IS PROVIDED "AS IS"');
    expect(license).not.toContain('<year>');
    expect(license).not.toContain('<copyright holders>');

    const pkg = JSON.parse(read('package.json'));
    expect(pkg.license).toBe('MIT');
    expect(pkg.author).toBe('Ybond');

    // 发行包白名单迁移到 Tauri：LICENSE/NOTICE 必须随安装包分发，历史模型许可不入包
    const tauri = JSON.parse(read(join('src-tauri', 'tauri.conf.json')));
    expect(tauri.bundle.active).toBe(true);
    const resources = Array.isArray(tauri.bundle.resources) ? tauri.bundle.resources : [];
    expect(resources).toContain('../LICENSE');
    expect(resources).toContain('../NOTICE');
    expect(resources.join(',')).not.toContain('LICENSES');

    const surfaces: Record<string, string> = {
      'README.md': read('README.md'),
      NOTICE: read('NOTICE'),
      '设置·关于与更新': read(join('src', 'components', 'settings', 'AboutUpdatePane.tsx')),
    };
    const banned = ['严禁用于商业用途', '24 小时之内删除', '仅供学习交流使用', '源码公开非商业使用许可'];
    for (const [name, text] of Object.entries(surfaces)) {
      for (const phrase of banned) {
        expect(text, `${name} 里还留着与 MIT 冲突的「${phrase}」`).not.toContain(phrase);
      }
    }
  });
});

// @vitest-environment node
// 守卫检查清单（Tauri v2 版）：数据目录与缓存分离、Electron 旧依赖清理、UiPrefs 落盘白名单、
// 自绘窗口控件与拖拽区、品牌图唯一来源。
// 共同点：这些事在真机上都"看不见"——目录换了只是数据凭空消失、字段读错只是界面少个数字、
// 拖拽区漏挂只是标题栏拖不动。不在测试里钉死，下次改动就会静默复发。
import { describe, it, expect } from 'vitest';
import { existsSync, readFileSync } from 'fs';
import { join } from 'path';

const root = process.cwd();
const read = (p: string) => readFileSync(join(root, p), 'utf8');
/** 判代码用法，不判注释 */
const codeOf = (p: string): string =>
  read(p)
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '');

interface TauriConf {
  identifier: string;
  app: { windows: Array<Record<string, unknown>>; security: Record<string, unknown> };
  bundle: { active: boolean; resources?: string[] | Record<string, string>; icon?: string[] };
}
const tauriConf = (): TauriConf => JSON.parse(read(join('src-tauri', 'tauri.conf.json')));

/**
 * Tauri v2 默认 dragDropEnabled=true，原生层注册 IDropTarget 接管文件拖放，
 * 会让 WebView 内的 dragover/drop 不再触发——左栏目录行的 HTML5 拖拽排序因此失效。
 * 本项目不使用系统文件拖放（无 tauri://drag-drop 监听），关掉即可让目录排序恢复。
 */
describe('WebView2 目录拖拽排序不被原生文件拖放拦截', () => {
  it('主窗口 dragDropEnabled 必须为 false，否则 dragover/drop 不触发、目录拖不动', () => {
    const win = tauriConf().app.windows[0];
    expect(win.dragDropEnabled, '默认 true 会让 WebView 收不到 dragover/drop，目录拖拽排序失效').toBe(false);
  });
});

/**
 * 真机实测 2026-12-25：Cell 若内联在 ThumbnailGrid 函数体内，每次 store 更新都是新函数引用，
 * react-window 据此卸载重建 cell DOM；卡片 onMouseDown 写游标进 store，于是 mousedown→mouseup
 * 之间卡片节点被换掉，click 被派发到共同祖先，Ctrl/Shift 多选甚至普通单击全部失效。
 * jsdom 的 fireEvent.click 直接派发、绕过了这条链，单测查不出来，只能靠结构钉死。
 */
describe('网格 Cell 顶层稳定，mousedown 更新游标不重建 DOM', () => {
  it('GridCell 必须是模块顶层组件且走 itemData，不许内联回组件体内', () => {
    const grid = codeOf(join('src', 'components', 'ThumbnailGrid.tsx'));
    expect(grid, 'GridCell 应为模块顶层函数组件').toMatch(/function GridCell\(/);
    expect(grid, 'FixedSizeGrid 必须走 itemData 传参').toContain('itemData={cellData}');
    expect(grid, 'children 必须传稳定的 GridCell 引用').toMatch(/>\s*\{GridCell\}\s*<\/FixedSizeGrid>/);
    expect(grid, '内联 const Cell = (...) 会让每次 store 更新重建 cell DOM，真机多选失效').not.toMatch(
      /const Cell\s*=/
    );
  });
});

describe('数据目录与缓存分离（Tauri identifier + Electron 旧目录补齐）', () => {
  it('identifier 是 com.ybd0612.phototagmanager，配置走 Roaming、缩略图缓存走 LocalAppData', () => {
    expect(tauriConf().identifier).toBe('com.ybd0612.phototagmanager');
    const lib = codeOf(join('src-tauri', 'src', 'lib.rs'));
    expect(lib).toContain('app_data_dir()');
    expect(lib).toContain('app_cache_dir()');
  });

  it('首次启动从 Electron 旧目录 photo-tag-manager 补齐缺失配置，只复制不删除旧目录', () => {
    const paths = codeOf(join('src-tauri', 'src', 'paths.rs'));
    for (const name of ['roots.json', 'settings.json', 'hiddenFolders.json']) {
      expect(paths).toContain(name);
    }
    expect(paths).toContain('fn warn_legacy');
    expect(paths).toContain('std::fs::copy');
    expect(paths).not.toContain('remove_dir_all');
  });
});

describe('Electron 时代依赖已清理', () => {
  const pkg = JSON.parse(read('package.json')) as {
    dependencies?: Record<string, string>;
    devDependencies?: Record<string, string>;
    scripts?: Record<string, string>;
  };
  const all = { ...(pkg.dependencies ?? {}), ...(pkg.devDependencies ?? {}) };

  it('package.json 不再含 electron / sharp / exiftool-vendored / electron-updater / electron-log', () => {
    for (const dep of [
      'electron',
      'electron-builder',
      'electron-vite',
      'electron-updater',
      'electron-log',
      'exiftool-vendored',
      'sharp',
    ]) {
      expect(all, `${dep} 应从依赖清单移除`).not.toHaveProperty(dep);
    }
    expect(all).toHaveProperty('@tauri-apps/api');
    expect(pkg.scripts?.dev).toBe('tauri dev');
    expect(pkg.scripts?.build).toBe('tauri build');
    expect(existsSync(join(root, 'src-tauri', 'Cargo.toml'))).toBe(true);
  });

  it('渲染层与共享层不再引用 electron 运行时代码', () => {
    for (const f of ['src/api.ts', 'src/store/useAppStore.ts', 'src/hooks/useScan.ts', 'src/hooks/useThumbnails.ts']) {
      const src = codeOf(f);
      expect(src, `${f} 还在引用 electron`).not.toMatch(/from ['"]electron/);
      expect(src, `${f} 还在直连 ipcRenderer`).not.toMatch(/ipcRenderer/);
    }
  });
});

/**
 * 新增偏好字段时最容易漏的一步：Rust `prefs_set` 是**逐字段白名单**，
 * 没写进 `let next = UiPrefs { … }` 的字段每次落盘都被丢掉，
 * 表现是"这个开关重启就恢复默认"，且没有任何报错。
 */
describe('UiPrefs 落盘白名单不许漏字段', () => {
  it('shared/types.ts 里每个 UiPrefs 字段都要出现在 Rust prefs_set 的白名单构造里', () => {
    const types = read(join('shared', 'types.ts'));
    const body = types.match(/export interface UiPrefs \{([\s\S]*?)\n\}/)?.[1] ?? '';
    const fields = [...body.matchAll(/^\s{2}(\w+)\??:/gm)].map((m) => m[1]);
    expect(fields.length).toBeGreaterThan(0); // 一个都没匹配到就是这条检查在空转

    const ipc = read(join('src-tauri', 'src', 'ipc.rs'));
    const block = ipc.match(/let next = UiPrefs \{([\s\S]*?)\n    \};/)?.[1] ?? '';
    expect(block, '没找到 prefs_set 的 UiPrefs 白名单块，这条检查得跟着改').not.toBe('');
    for (const f of fields) {
      const snake = f.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
      expect(block, `prefs_set 白名单漏了 ${f}（${snake}），这个偏好永远存不进 settings.json`).toContain(`${snake}:`);
      expect(ipc, `prefs_set 没读取入参 ${f}`).toContain(`"${f}"`);
    }
  });
});

/**
 * 右上角三个窗口控件由渲染层自绘（tauri.conf.json decorations:false）：
 * ① 系统标题栏覆盖层不许回来——它画在网页之上，预览遮不住、对话框压不住；
 * ② 层叠顺序：控件要高于 MUI 模态（1300~1600），预览靠显式隐藏让位，不许把预览层抬到控件之上；
 * ③ 拖拽区在 WebView2 下不认 -webkit-app-region，改走 Tauri 的 data-tauri-drag-region。
 */
describe('窗口控件自绘、拖拽区走 data-tauri-drag-region', () => {
  it('tauri.conf.json 主窗 decorations:false，且不声明系统标题栏覆盖层', () => {
    const conf = tauriConf();
    const win = conf.app.windows.find((w) => w.label === 'main') ?? conf.app.windows[0];
    expect(win, '找不到主窗口定义').toBeTruthy();
    expect(win.decorations, '主窗必须无边框，标题栏由渲染层自绘').toBe(false);
    expect(win.titleBarStyle ?? win.titleBarOverlay, '系统标题栏覆盖层一回来，预览右上角就盖不住了').toBeUndefined();
  });

  it('顶栏让位的宽度就是控件的宽度（齿轮被压在关闭按钮底下的回归）', () => {
    const css = read(join('src', 'styles', 'index.css'));
    const pad = css.match(/\.ptm-titlebar\s*\{[^}]*padding-right:\s*([^;]+);/)?.[1] ?? '';
    expect(pad, '读不到顶栏的 padding-right，这条断言在空转').not.toBe('');
    expect(pad, '顶栏必须按控件整条宽度让位，不能退回固定值').toContain('--ptm-wc-width');
    expect(css, '控件宽度必须来自同一个变量，否则让位宽度和实际宽度各漂各的').toMatch(
      /\.ptm-window-controls button\s*\{[^}]*width:\s*var\(--ptm-wc-btn-width\)/
    );
  });

  it('z-index 顺序：窗口控件高于 MUI 模态带，但预览覆盖层不许高于模态带', () => {
    const css = read(join('src', 'styles', 'index.css'));
    const controls = Number(css.match(/\.ptm-window-controls\s*\{[\s\S]*?z-index:\s*(\d+)/)?.[1]);
    expect(controls, '读不到 .ptm-window-controls 的 z-index，这条断言在空转').toBeGreaterThan(0);
    expect(controls, '控件必须高于 MUI 对话框与菜单（1300~1600）').toBeGreaterThan(1600);

    const preview = codeOf(join('src', 'components', 'PreviewOverlay.tsx'));
    const explicit = [...preview.matchAll(/zIndex:\s*(\d+)/g)].map((m) => Number(m[1]));
    for (const z of explicit) {
      expect(z, `预览覆盖层写了 z-index ${z}，会盖住预览自己弹出的浮层（模态带是 1300）`).toBeLessThanOrEqual(1300);
    }
    expect(preview, '预览覆盖层必须挂在 MUI 模态带上（zIndex.modal），否则它和弹出浮层的先后就没人管').toMatch(
      /zIndex:[^\n]*\.zIndex\.modal/
    );
  });

  it('拖拽区走 data-tauri-drag-region 且只挂在标题栏上，CSS 不再用 -webkit-app-region', () => {
    const layout = codeOf(join('src', 'components', 'AppLayout.tsx'));
    expect(layout, '标题栏没挂 data-tauri-drag-region，WebView2 下窗口拖不动').toMatch(/data-tauri-drag-region/);
    const preview = codeOf(join('src', 'components', 'PreviewOverlay.tsx'));
    expect(preview, '预览覆盖层不该挂拖拽区属性').not.toMatch(/data-tauri-drag-region/);
    expect(preview, 'WebkitAppRegion 在 WebView2 下无效，别再写').not.toMatch(/WebkitAppRegion/);
    expect(read(join('src', 'styles', 'index.css')), 'WebView2 不认 -webkit-app-region').not.toContain(
      '-webkit-app-region'
    );
  });
});

/**
 * 品牌 mark 的画稿只有一份：shared/brand-mark.svg。
 * Tauri 下系统图标由 `npm run icon`（tauri icon）从同一张 SVG 生成到 src-tauri/icons，
 * 界面顶栏 BrandLogo 也 import 它——两处各存一份必然漂移成两张脸。
 */
describe('品牌图唯一来源，界面与系统图标不许分家', () => {
  it('画稿文件在，图标生成脚本与界面组件都指向它', () => {
    expect(existsSync(join(root, 'shared', 'brand-mark.svg')), '画稿文件没了就是分家第一步').toBe(true);
    expect(read(join('shared', 'brand-mark.svg'))).toContain('<svg');
    const pkg = JSON.parse(read('package.json')) as { scripts?: Record<string, string> };
    expect(pkg.scripts?.icon, '图标脚本必须从品牌画稿生成').toContain('shared/brand-mark.svg');
    expect(pkg.scripts?.icon).toContain('src-tauri/icons');
    expect(codeOf(join('src', 'components', 'BrandLogo.tsx'))).toMatch(/shared\/brand-mark\.svg/);
  });

  it('Tauri 打包所需的图标资源已生成', () => {
    for (const f of ['32x32.png', '128x128.png', '128x128@2x.png', 'icon.ico']) {
      expect(existsSync(join(root, 'src-tauri', 'icons', f)), `缺图标 src-tauri/icons/${f}`).toBe(true);
    }
    expect(tauriConf().bundle.icon?.length ?? 0).toBeGreaterThan(0);
  });

  it('顶栏品牌位用 BrandLogo，不许再用 MUI 通用图标', () => {
    const layout = codeOf(join('src', 'components', 'AppLayout.tsx'));
    expect(layout, '顶栏没挂 BrandLogo，界面和任务栏又是两张脸').toMatch(/<BrandLogo\s*\/>/);
    expect(layout, '顶栏再挂 color="primary" 的 PhotoLibrary 就是回到两张脸').not.toMatch(
      /<PhotoLibraryIcon[^>]*color="primary"/
    );
  });
});

#!/usr/bin/env node
/**
 * 生成仓库根 NOTICE，声明本项目及第三方组件许可归属。
 *
 * 用法：
 *   node scripts/gen-notice.cjs          重新生成 NOTICE
 *   node scripts/gen-notice.cjs --check  只比对，不一致就退出码 1
 */
const fs = require('node:fs');
const path = require('node:path');

const CHECK = process.argv.includes('--check');
const ROOT = path.resolve(__dirname, '..');
const OUT = path.join(ROOT, 'NOTICE');

function build() {
  const now = new Date();
  const stamp = `${now.getUTCFullYear()}-${String(now.getUTCMonth() + 1).padStart(2, '0')}-${String(now.getUTCDate()).padStart(2, '0')}`;
  return [
    'PhotoTagManager（图片管家）— 第三方组件许可与归属声明（NOTICE）',
    '',
    '本文件由 scripts/gen-notice.cjs 生成，请勿手改。',
    `生成日期：${stamp}`,
    '',
    '1. 本项目自己的代码',
    '',
    '   源代码与可执行程序按仓库根 LICENSE 文件所列的 MIT License 提供。该许可不覆盖下面',
    '   列出的第三方组件；它们各自保持原始许可。',
    '',
    '2. 代码依赖',
    '',
    '   Tauri v2、WebView2、React、Material UI、animate.css、SpinKit、pattern.css、',
    '   RemixIcon（图标字体，Apache-2.0）、以及 Rust 侧依赖（image、kamadak-exif、',
    '   trash、filetime、rayon 等）保持各自的原始许可。界面配色参考 Nord（nordtheme/nord，',
    '   MIT）色值，仅取色值未引入其包。发行包内各依赖的许可信息与正文按项目',
    '   打包规则一并分发（根目录 LICENSE 与 NOTICE 随安装包分发）。',
    '   本项目的代码许可不改变、也不收紧它们授予你的权利。',
    '',
  ].join('\n');
}

(() => {
  const text = build();
  if (CHECK) {
    const current = fs.existsSync(OUT) ? fs.readFileSync(OUT, 'utf8') : '';
    const normalize = (value) => value.replace(/生成日期：\d{4}-\d{2}-\d{2}/g, '生成日期：—');
    if (normalize(current) !== normalize(text)) {
      console.error('NOTICE 与生成内容不一致，请运行：node scripts/gen-notice.cjs');
      process.exit(1);
    }
    console.log('NOTICE 与生成内容一致');
    return;
  }
  fs.writeFileSync(OUT, text, 'utf8');
  console.log(`已生成 NOTICE（${text.split('\n').length} 行）`);
})();

import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

/**
 * Tauri v2 壳下的渲染层构建配置（由 tauri.conf.json 的 beforeDevCommand / beforeBuildCommand 调用）。
 * - dev 端口沿用 51783，与 tauri.conf.json 的 devUrl 对齐
 * - 产物输出 dist-web/，与 Rust 侧 target 目录互不干扰
 */
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 51783,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
  build: {
    outDir: 'dist-web',
    emptyOutDir: true,
  },
});

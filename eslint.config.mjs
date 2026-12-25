import js from '@eslint/js';
import tseslint from 'typescript-eslint';
import reactHooks from 'eslint-plugin-react-hooks';

/**
 * 前端 ESLint 扁平配置（ESLint 9）。
 * 仅检查源码与测试，配合 tsconfig 的 strict 模式统一代码质量口径。
 */
export default tseslint.config(
  {
    ignores: [
      'dist-web/**',
      'out/**',
      'node_modules/**',
      'src-tauri/**',
      '.qoder/**',
      '.workbuddy/**',
      '.neuralmemory/**',
      '.scratch/**',
    ],
  },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ['src/**/*.{ts,tsx}', 'tests/**/*.{ts,tsx}'],
    plugins: {
      'react-hooks': reactHooks,
    },
    rules: {
      ...reactHooks.configs.recommended.rules,
      '@typescript-eslint/no-explicit-any': 'error',
      '@typescript-eslint/no-unused-vars': ['error', { argsIgnorePattern: '^_', varsIgnorePattern: '^_' }],
    },
  },
  {
    // Node 侧配置文件与脚本：允许 CommonJS 全局符号
    files: ['*.config.js', 'scripts/**/*.cjs'],
    languageOptions: {
      globals: {
        module: 'readonly',
        require: 'readonly',
        process: 'readonly',
        __dirname: 'readonly',
        console: 'readonly',
      },
    },
    rules: {
      '@typescript-eslint/no-require-imports': 'off',
    },
  },
  {
    // 路径/文件名校验需检测非法控制字符；结构钉死测试里的正则空格是刻意匹配源码文本
    files: ['shared/renameValidation.ts', 'tests/structuralPins.test.ts'],
    rules: {
      'no-control-regex': 'off',
      'no-regex-spaces': 'off',
    },
  }
);

# 贡献指南

感谢参与图片管家 PhotoTagManager。本项目采用 Tauri v2 + Rust + React 架构，欢迎 Issue 反馈与 Pull Request。

## 分支与流程

| 分支                          | 用途                                     |
| ----------------------------- | ---------------------------------------- |
| `master`                      | 稳定分支，只接纳已验证的发布或修复       |
| `feat/*` / `fix/*` / `docs/*` | 从 `master` 切出的开发分支，一分支一主题 |

1. 在 [GitHub Issues](https://github.com/ybd0612/PhotoTagManager/issues) 认领或新建问题，明确复现步骤与预期行为。
2. 从 `master` 切分支开发，保持改动聚焦，不顺手重构无关代码。
3. 提交前跑完下述检查，按约定式中文提交（如 `feat: 支持批量重命名`、`fix: 修复越界路径未拦截`）。
4. 发起 PR，说明改动动机、影响范围与验证结果；CI 全部通过后再合并。

## 架构约定

- **职责分离**：React 只负责 UI，Rust 承担本地能力、文件系统、系统交互与业务核心，IPC 是唯一边界。
- **最小权限**：需要新的系统能力时在 `src-tauri/capabilities/` 按需声明，禁止全局开放权限；优先由 Rust command 承接，前端不直接持有插件权限。
- **信任边界**：永远不信任前端传入参数；所有路径先过 `is_inside_root` 守卫，外链与代理走白名单，枚举与布尔偏好逐字段校验。
- **类型统一**：跨边界数据结构只放 `shared/types.ts`，Rust 侧对应结构在 `src-tauri/src/shared/types.rs`；新增偏好字段时须同步更新 Rust `prefs_set` 白名单（`tests/structuralPins.test.ts` 会校验）。
- **命令层薄**：`#[tauri::command]` 只做入参校验与调用服务，业务逻辑放 `src-tauri/src/services/`（脱离 Tauri 上下文可测）；统一经 `PtmError` + `IpcResult<T>` 返回，不让异常穿透前端。

## 界面与特效规范

前端 UI 写法默认遵循 [docs/UI_STANDARDS.md](docs/UI_STANDARDS.md)，核心约定：

- **组件分工**：交互组件用 MUI 5，布局间距用 Tailwind，配色/圆角/动效只在 `src/theme/tokens.ts` 一处维护；进场动效用 animate.css、加载态用 SpinKit、空状态底纹用 pattern.css、装饰图标用 RemixIcon，Nord 色值与 hyperui 片段按「借」引入（不装包）。
- **默认带特效**：新增弹层、空状态、卡片、加载态时默认配以进场/悬停/呼吸动效，日常可见，不必逐次提醒。
- **特效必须有开关**：任何动画、过渡、加载态都要能被设置「常规」分区的「减少动画效果」（`reducedMotion`）与系统 `prefers-reduced-motion` 一键降级（`html[data-reduce-motion]`）；新增偏好字段须同步 TS/Rust 白名单与 `structuralPins` 测试。
- **许可**：引入新的视觉依赖时同步更新 `scripts/gen-notice.cjs` 与 `NOTICE`。

## 开发环境

见 [README.md](README.md) 的「环境依赖」与「快速开始」。

## 提交前检查

```bash
npm run typecheck
npm run test
npm run lint
npm run format:check
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
```

CI（`.github/workflows/ci.yml`）会在 PR 与 push 时自动执行上述检查；新增公共工具、核心服务或异常分支时请配套单测。

## 许可与归属

- 提交即表示同意你的贡献以项目 [MIT License](LICENSE) 发布。
- 引入第三方依赖时确认许可兼容（MIT / Apache-2.0 / BSD 等宽松许可），并在 [NOTICE](NOTICE) 或 `scripts/gen-notice.cjs` 中补充归属；避免引入 copyleft 或来源不明的依赖。
- 不要提交凭据、个人路径或运行时用户数据；缓存与配置目录已在 `.gitignore` 中排除。

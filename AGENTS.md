# AGENTS.md

## 编码约定（改代码前必读）

- **界面与特效标准**：[docs/UI_STANDARDS.md](docs/UI_STANDARDS.md) —— 前端默认用 MUI + Tailwind + animate.css / SpinKit / pattern.css / RemixIcon，配色只在 `src/theme/tokens.ts` 一处改；新增界面默认配进场/悬停/加载动效，动画固定完整，仅受系统级 `prefers-reduced-motion` 降级（不设应用内手动降档开关，2026-12-29 按用户要求移除）。详见 [CONTRIBUTING.md](CONTRIBUTING.md)。
- **每次改动即提交**：任何代码/配置/文档改动完成并验证通过后，立即按约定式中文提交，保持工作区干净；提交前跑 `CONTRIBUTING.md` 的「提交前检查」。
- **已踩坑清单**：见 `docs/UI_STANDARDS.md` 第 4 节（列表项渲染函数不可内联在组件体内、修饰键在 mousedown 捕获、`dragDropEnabled: false`、底纹勿用 opacity 等）。

## Agent skills

### Issue tracker

Issues are tracked in this repo's GitHub Issues (`ybd0612/PhotoTagManager`); read and write them via the `deck_*` tools. See `docs/agents/issue-tracker.md`.

### Triage labels

Default five canonical roles (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`), plus the wayfinder labels. See `docs/agents/triage-labels.md`.

### Domain docs

multi-context — 子项目各一份 `CONTEXT.md`，根目录一份 `CONTEXT-MAP.md`（懒建）。 See `docs/agents/domain.md`.

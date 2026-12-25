# 界面与特效编码标准

前端 UI 写法的默认标准：新增或修改界面时**默认遵循**，无需逐次提醒。配色、圆角、字号、动效数值的唯一事实源是 `src/theme/tokens.ts`（同时驱动 MUI 主题与 CSS 变量 `--ptm-*`）。

## 1. 组件与库分工

| 层次            | 用什么                                           | 约定                                                                                                                                               |
| --------------- | ------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| 交互组件        | MUI 5（`@mui/material` + `@mui/icons-material`） | 按钮、对话框、菜单、输入框等一律 MUI；走 `sx=` / `startIcon` 与主题打通，不引入第二套整站 UI 框架                                                  |
| 布局与间距      | Tailwind CSS 3                                   | 只管 flex / grid / 间距 / 尺寸；颜色走 `tokens` 语义类或 `var(--ptm-*)`                                                                            |
| 进场 / 强调动效 | animate.css 4                                    | 弹层、空状态、批量条用 `animate__animated animate__fadeIn` / `fadeInUp` / `slideInDown`；节奏统一 `0.36s`（`index.css` 覆写 `--animate-duration`） |
| 加载态          | SpinKit 2                                        | 缩略图 / 异步占位用 `sk-pulse`，不写「加载中…」文字占位                                                                                            |
| 空状态底纹      | pattern.css 1                                    | `pattern-dots-md` 等，用 `currentColor` 随主题着色                                                                                                 |
| 装饰图标        | RemixIcon 4                                      | 空状态 / 大图标等装饰性入口用 `<i className="ri-..." />`；功能性小图标仍用 MUI                                                                     |
| 配色            | Nord 色值（借，不装包）                          | 只改 `tokens.ts` 一处；主色北极蓝 `#5e81ac`、focus `#81a1c1`                                                                                       |
| 空状态版式      | hyperui 片段（借，不装包）                       | 卡片式布局，颜色对齐 `tokens.ts` 语义变量                                                                                                          |

四个真 npm 包（`animate.css` / `spinkit` / `pattern.css` / `remixicon`）的 CSS 统一在 `src/main.tsx` 引入。`nord` / `hyperui` 无官方「装了即生效」的运行时包，只借色值 / 片段，不装包。

## 2. 新增界面时的默认写法

1. **不硬编码颜色**：新颜色先加到 `tokens.ts`，用 `var(--ptm-*)` 或 MUI `theme.palette` / `sx` 引用；换肤只改这一处。
2. **进场动效**：弹层、对话框、空状态、新出现的区块默认带 animate.css 进场类名，节奏跟随全局 `--animate-duration`。
3. **悬停反馈**：可点击的卡片 / 列表项给轻抬升 + 阴影或主色指示条，过渡走 `var(--ptm-t-base) var(--ptm-ease)`（快档用 `--ptm-t-fast`）。
4. **加载态与空状态**：等待态用 `sk-pulse`；空状态用卡片 + `pattern-*` 底纹 + `ri-*` 装饰图标 + hyperui 版式。
5. **图标**：功能性小图标用 MUI，装饰性大图标用 RemixIcon，不混搭同一组操作。
6. **特效必须可降级**：任何新增动画 / 过渡 / 加载态都要落在第 3 节开关的覆盖范围内。全局 CSS 已覆盖 `animation` / `transition` 与 `.animate__animated` / `.sk-pulse`；若引入自定义 `@keyframes` 或 JS 定时器动画，须显式读取 `html[data-reduce-motion]` 与 `prefers-reduced-motion` 并停播。

## 3. 特效开关（硬约束）

- 设置「常规」分区提供「减少动画效果」（`reducedMotion`）开关，默认关 = 全特效；打开 = 低性能设备瞬时渲染。
- 偏好字段贯通 4 处：`shared/types.ts` `DEFAULT_UI_PREFS` → Rust `UiPrefs`（`src-tauri/src/shared/types.rs`）→ `ipc.rs` `prefs_set` 白名单 → `useAppStore` → `SettingsDialog`；`tests/structuralPins.test.ts` 校验一致性，新增偏好字段时同步补齐。
- `App.tsx` 把偏好同步到 `document.documentElement.dataset.reduceMotion`。
- `src/styles/index.css` 对 `@media (prefers-reduced-motion: reduce)` 与 `html[data-reduce-motion='true']` **取并集**，全站退回瞬时（`0.001ms`，保留 `transitionend` 可触发），并停用 `.animate__animated` / `.sk-pulse`。

## 4. 已踩过的坑（勿重犯）

- **不要把列表项渲染函数内联在组件体内**（如 `Cell` 定义在 `ThumbnailGrid` 内）：每次重渲染都是新函数引用，react-window 会卸载重建 cell DOM，`mousedown → mouseup` 之间节点被换掉，`click` 按 DOM 规范派发到共同祖先，卡片 `onClick` 收不到——真机多选失效而单测（`fireEvent.click` 直接派发）测不出。要提到模块顶层并用 `itemData` 传参。
- **修饰键选择**：在 `onMouseDown` 捕获 `ctrlKey` / `shiftKey` / `metaKey`，`onClick` 取并集，兼容「先松修饰键再松鼠标」；Shift 区间选复用 `applyFocus(index, true)`，锚点不漂移。
- **不要用 `opacity` 给带底纹的容器调色**：`opacity` 作用于整个子树，会连卡片和按钮一起半透明；应给低透明 `color`，靠 `currentColor` 上色。
- **不要引入与 MUI 并存的整站 CSS 框架**（daisyUI / Bootstrap / layui 等）：双事实源导致风格割裂，本项目保持 MUI + `tokens.ts`。
- **Tauri 窗口拖拽**：`src-tauri/tauri.conf.json` 主窗口设 `dragDropEnabled: false`，否则原生 `IDropTarget` 吞掉 WebView 内 HTML5 `dragover` / `drop`，目录拖拽排序失效（`structuralPins.test.ts` 钉死）。
- **第三方视觉库许可**：引入新依赖时确认 MIT / Apache-2.0 等宽松许可，并在 `scripts/gen-notice.cjs` 补归属、重生成 `NOTICE`（`npm run notice:check` 校验）；动效库还需确认能被第 3 节降级规则覆盖。
- **虚拟化大列表的按需资源（缩略图等）必须「视口优先 + 批内有序」，用批量 IPC 一次交一屏**：4000+ 张大目录往下滚时，若请求队列先进先出，新一屏排在几百张已滚过去的旧图后面，等轮到时用户早走了，表现为整片灰底占位。但「新请求插队头 + 前端 `Promise.all` 逐张单发 IPC」是错的：一屏 ~40 个并发单发到达后端顺序随机，逐个 `push_front` 把队列打成到达顺序逆序 → 出图乱序，且 IPC 往返多。正确做法（2026-12-25 二次修正）：前端一次批量 IPC 把按屏幕顺序的 `absPaths` 整批交后端（`thumb_get_bulk` / `getThumbnails`）；后端未命中项按传入顺序**整批替换** `pending`（`VecDeque`，旧屏任务直接丢弃 = 视口优先），worker 从队头 FIFO 取 = 从前往后按序出图；并发用常驻 worker 自循环（`pump` 钉在 `MAX_CONCURRENCY`），不要每请求 `pool.spawn` 灌爆池。缩略图生成提速：缩放用 `Triangle` 而非 `Lanczos3`（320px 缩略图肉眼无差但快数倍）、`into_rgb8` 免拷贝、非 JPEG 跳过 EXIF Orientation 读取、并发 8。见 `thumbnail_service.rs` 与 `useThumbnails.ts`。

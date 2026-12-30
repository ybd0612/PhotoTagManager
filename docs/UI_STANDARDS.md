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
6. **特效默认完整、可随系统降级**：任何新增动画 / 过渡 / 加载态都要落在第 3 节系统级 `prefers-reduced-motion` 的覆盖范围内。全局 CSS 已覆盖 `animation` / `transition` 与 `.animate__animated` / `.sk-pulse`；若引入自定义 `@keyframes` 或 JS 定时器动画，须显式读取 `prefers-reduced-motion` 并停播。

## 3. 动效降级（硬约束）

- 应用内**不提供**手动「减少动画效果」开关：默认展示完整动画（2026-12-29 按用户要求移除 `reducedMotion` 与 `scanDoneToast` 两个开关）。
- 仅保留系统级 `prefers-reduced-motion` 无障碍兜底；`src/styles/index.css` 在 `@media (prefers-reduced-motion: reduce)` 下全站退回瞬时（`0.001ms`，保留 `transitionend` 可触发），并停用 `.animate__animated` / `.sk-pulse`。
- 其余偏好字段贯通 4 处：`shared/types.ts` `DEFAULT_UI_PREFS` → Rust `UiPrefs`（`src-tauri/src/shared/types.rs`）→ `ipc.rs` `prefs_set` 白名单 → `useAppStore` → `SettingsDialog`；`tests/structuralPins.test.ts` 校验一致性，新增偏好字段时同步补齐。

## 4. 已踩过的坑（勿重犯）

- **不要把列表项渲染函数内联在组件体内**（如 `Cell` 定义在 `ThumbnailGrid` 内）：每次重渲染都是新函数引用，react-window 会卸载重建 cell DOM，`mousedown → mouseup` 之间节点被换掉，`click` 按 DOM 规范派发到共同祖先，卡片 `onClick` 收不到——真机多选失效而单测（`fireEvent.click` 直接派发）测不出。要提到模块顶层并用 `itemData` 传参。
- **修饰键选择**：在 `onMouseDown` 捕获 `ctrlKey` / `shiftKey` / `metaKey`，`onClick` 取并集，兼容「先松修饰键再松鼠标」；Shift 区间选复用 `applyFocus(index, true)`，锚点不漂移。
- **不要用 `opacity` 给带底纹的容器调色**：`opacity` 作用于整个子树，会连卡片和按钮一起半透明；应给低透明 `color`，靠 `currentColor` 上色。
- **不要引入与 MUI 并存的整站 CSS 框架**（daisyUI / Bootstrap / layui 等）：双事实源导致风格割裂，本项目保持 MUI + `tokens.ts`。
- **Tauri 窗口拖拽**：`src-tauri/tauri.conf.json` 主窗口设 `dragDropEnabled: false`，否则原生 `IDropTarget` 吞掉 WebView 内 HTML5 `dragover` / `drop`，目录拖拽排序失效（`structuralPins.test.ts` 钉死）。
- **第三方视觉库许可**：引入新依赖时确认 MIT / Apache-2.0 等宽松许可，并在 `scripts/gen-notice.cjs` 补归属、重生成 `NOTICE`（`npm run notice:check` 校验）；动效库还需确认能被第 3 节降级规则覆盖。
- **虚拟化大列表的按需资源（缩略图等）必须「视口优先 + 批内有序」，用批量 IPC 一次交一屏**（2026-12-25 三次迭代定稿）：
  - 后端：一次批量 IPC 按屏幕顺序交 `absPaths`（`thumb_get_bulk` / `getThumbnails`），未命中项按序**整批替换** `pending`（`VecDeque`，旧屏任务直接丢弃 = 视口优先），worker 从队头 FIFO 取 = 从前往后按序出图；用**固定 8 个常驻 `std::thread` worker 阻塞在 `Condvar` 上**，新一屏替换 pending 后 `notify_all` 唤醒，单张生成用 `catch_unwind` 兜底，worker 永不退出、并发名额恒定（规划队列拆纯函数 `plan_batch_items` 供单测，避免常驻 worker 抢测试队列）。忌「FIFO + per-request spawn」（旧屏排队致灰底）、「插队头 + 逐张单发 IPC」（到达顺序随机致乱序）、以及「`running` 原子计数 + `pool.spawn`」（worker 因畸形图 panic 时不执行 `fetch_sub`，名额永久泄漏、并发逐次塌缩至卡死）。
  - **前端去重语义必须与后端「替换式队列」匹配**（第三次踩坑）：绝不能用 `requestedThumbs`「请求过」永久挡重复——拖滚动条快速跳到很下面时，沿途被后端替换丢弃的批次会被误认为已请求，停稳后最终视口再也不发请求 → 永久灰底只剩零星旧缓存（实测 83 秒零生成）。正确做法：只记「真正就绪（拿到缩略图或 `thumb:ready`）」的路径 + 版本，视口停稳 90ms 防抖后整批提交当前视口**全部未就绪项**（后端 `request_batch` 幂等，重复提交安全）。
  - 生成提速（实测 dev 单张 PNG 458ms→~100ms，大图 400ms→99ms）：缩放用 `imageops::thumbnail`（盒式面积采样、精确等比，比 `resize(Triangle)` 再快 2.8 倍）、`into_rgb8` 免拷贝、非 JPEG 跳过 EXIF Orientation、并发 8；**dev profile 必须给「泛型缩放调用方 + PNG 解码传递依赖」都开优化**（`tauri dev` 跑 debug profile）：
    - `[profile.dev.package.image] opt-level=3` + `[profile.dev.package.photo-tag-manager] opt-level=2`：`resize/thumbnail` 是泛型函数、循环在调用方 crate 单态化，只给 `image` 开吃不到（resize 240ms→35ms）；
    - **`[profile.dev.package.png/fdeflate/flate2/miniz_oxide] opt-level=3`**（第四次踩坑）：只优化 `image` 包时 PNG inflate 解码仍跑在 opt-level=0 的传递依赖里，9.76MB 大图 decode 348ms、8 并发吞吐塌方「用着用着卡住」；给解码链开 O3 后 decode 348ms→52ms（6.7x）、总 400ms→99ms（4x）。
    - **`[profile.dev.package.zune-jpeg/zune-core] opt-level=3`**（第五次踩坑）：JPEG 解码走 `zune-jpeg`（image 0.25 默认），手机照片目录 3036 张 JPG 中 1707 张 ≥6MB（含 25MB/4200 万像素），opt-level=0 下 25MB decode 13.4s、1.5MB 竖拍 6.0s；开 O3 后 516ms（26x）/94ms（64x）。**判断 dev 慢要先定位热循环落在哪个 crate（泛型看调用方、编解码看传递依赖），按实际目录格式把对应解码链都开 O3，别只优化顶层依赖或只顾一种格式**。
    - **EXIF 转正放到缩略图缩放之后**（先缩后转正）：iPhone 竖拍 6048×8064 全图旋转 ~205ms，缩到 320px 级再旋转近零；旋转类 orientation 5–8 互换宽高，须按「旋转后宽 320」反算缩放目标（抽 `plan_thumb_dims` 纯函数 + 回归测试），保证输出尺寸与「先转正再等比缩放」一致。
    - 见 `thumbnail_service.rs`、`useThumbnails.ts`、`Cargo.toml`、`tests/useThumbnails.test.tsx`。
- **外部 API 请求（如设置「AI 模型」分区的 OpenAI 兼容端点）一律走主进程 reqwest，不经 WebView fetch**：避开自建/本地端点（Ollama、vLLM 等）的 CORS 问题，并复用「常规」分区 `proxyRules`（`ai_service.rs` 的 `build_client`）；请求基地址先过 `normalize_base_url`（只放行 http/https、拒绝 userinfo、去尾斜杠），密钥只进 Authorization 头，**`friendly_error` 绝不回显原始报文或请求头**（未知错误给固定中文提示），避免把密钥泄进界面或日志。配置存 settings.json 的 `ai` 段（全局整体配置，与 `ui` 段分开，不进 `UiPrefs` 白名单），密钥小眼睛用 MUI `InputAdornment` + `IconButton`（Visibility/VisibilityOff）切换明文/密码。
- **启动读标签性能（定向探测 + 元数据索引，`xmp_service.rs` / `tag_index.rs`）**：4000+ 张图时若 `read_packet` 用 `fs::read` 整文件读入内存找 `<x:xmpmeta`，会把几 MB~几十 MB 像素数据全量读一遍拖慢启动。改为**只读头/尾各 256 KiB 窗口**（JPEG XMP 在 SOI 后 APP1 = 头部，PNG iTXt 在 IEND 前 = 尾部），两窗口都无 `<x:xmpmeta` 直接判无 XMP、不读全文件；仅当出现起始标记但 packet 未闭合才整文件兜底。再叠一层 `services/tag_index.rs` 元数据索引（`absPath → {size, mtimeMs, tags, label}`，存 LocalAppData、原子写、损坏自愈）：读标签先按 `(size, mtimeMs)` 命中内存索引则零文件读，未命中才定向读并回填；**写标签成功后 write-through 同步索引**（含 `write_tags` 恢复后的 mtime，故本应用写入不被 mtime 校验误判为过期）；扫描完成按当前图片集合 `prune` 清孤儿，标签重命名清空索引。这样「看到所有标签」（`loadRootTags` 全量预热）得以保留且第二次起近乎零读图，全自动无需手动同步。**边界**：外部工具改 XMP 却连 size/mtime 都不变则 stat 检测不到，正常写文件必改 mtime，可接受不检测。
- **找图搜索框只搜标签、不搜文件名**（`viewFilters.ts:matchTag`）：空格分隔多关键词按 AND，每词匹配该图 `tagCache`（优先）或 `image.tags` 中任一标签的子串，大小写不敏感、支持中文；与已选 chips 的精确筛选叠加。占位符/aria-label/Ctrl+F 文案均为「搜索标签」。
- **标签筛选行不放横向滚动条**（`TagFilterBar.tsx:TagChipRow`）：Windows 鼠标滚轮默认只滚纵向、横滚条又细，用户明确否决横滚/拖拽方案。改为容器 `overflow-hidden` + `ResizeObserver` 量可视宽、离屏同款测量行读每个 Chip 真实宽度（jsdom 无布局时按字符估算兜底），贪心算 `visibleCount` 只渲染前 N 个，末尾「更多（N）」按钮弹 MUI `Popover` 展示全部标签（可搜索、点选不关面板连续多选、面板内带「清除」）。已选标签置顶防选中后滚出视野，面板内保持计数降序不跳动；放得下时不显示「更多」，行尾保留「清除」。`ResizeObserver` effect 依赖 `hasTags`，避免首帧无标签时 rowRef 未挂载导致补绑不上。
- **AI 自动打标签（设置「标签管理」分区 + 图片详情「AI 打标签」按钮）**：端点复用 `ai` 段全局配置，提示词存 settings.json 的 `aiTag` 段（仅 `userPrompt` 落盘）。**系统提示词 `SYSTEM_TAG_PROMPT` 由主程序固定**（不落盘、忽略前端传值、随 IPC 下发只读展示），独占「输出格式契约」——把模型输出钉死成「英文逗号分隔、1～5 个、只输出标签」供 `parse_tag_response` 稳定解析；**用户提示词 `DEFAULT_USER_TAG_PROMPT` 只放语义规则（优先级/粒度/相关性）与参考风格**，可编辑、可恢复默认，随 IPC 下发 `defaultUserPrompt` 避免前后端两份常量漂移。两份提示词**职责分离、不重复格式/数量约束**（见 `ai_service` 单测 `system_and_user_prompts_do_not_overlap_on_output_format`），用户怎么改提示词都不会破坏解析。图片编码 `encode_vision_image` 复用缩略图的 `decode_limited`/`read_orientation`/`apply_orientation`，长边压到 1568px、JPEG 82 后编 `data:image/jpeg;base64,...`（`base64 = "0.23"` 已在 lock 中，无新传递依赖），走标准 `image_url` 消息体；视觉请求超时 90s，400 错误专门提示「换用视觉模型」。**打标签只返回建议标签给前端确认框，用户点「确认写入」才交给后端 `ai_tags_apply` 做替换式写入、取消绝不写盘**，翻页时清掉待确认建议避免写错图；请求期间 `disabled` + 文案「识别中…」，并叠一层 `sk-pulse` 遮罩（随系统 `prefers-reduced-motion` 降级）接管键盘防穿透，错误走 snackbar。按钮放底栏标签行最右，内层标签 Stack 自身 `flex-1` 才能把按钮推到最右（见 flex 靠右布局坑）。**网格多选右键菜单另有「AI 一键生成标签」**：右键选中集逐张调 `ai_tag_image`、收集建议后一次 `ai_tags_apply_batch` 替换式写 XMP **不弹确认**，限并发 3、单张失败不中断其余，**不设遮罩**（不挡浏览），队列进度以全局 `useAppStore.aiBatchProgress` 为单一来源（`null`=空闲，非 `null` 即锁住防重入）：顶栏「设置」按钮旁显示 `LinearProgress` + `done/total`，右键菜单项 `disabled`，`handleAiBatchTag` 从 `getState()` 读实时值防连点；结束/异常置 `null`。最后 `readBulkTags` 回填缓存并 snackbar 汇总。只有详情单张生成保留 `ai-tag-loading` 遮罩。**替换式写入（解决「多次生成标签累积、一直变动、超 5 个」）**：`TagIndexEntry.ai_tags` 存每张图上一次 AI 写入的标签集合（随原子落盘索引持久化、元数据 `(size,mtimeMs)` 校验，人工写标签走 `put_keep_ai` 保留它、外部改动/回填走 `put` 清空）；`plan_ai_tag_replace` 算差量 `remove = ai_tags ∩ current \ suggested`、`add = suggested \ current`，只移除「本次不再建议」的旧 AI 标签、人工标签绝不替换，最终 = 人工 ∪ 本次建议；`normalize_suggested` 去重截断 5 个兜底。同一图多次生成不再累积；提示词追加「按显著性稳定排序、固定选最典型一组保持一致」+ 请求 `top_p: 1` 降漂移（模型端仍非 100% 确定，属可接受边界）。

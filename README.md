# 图片管家 PhotoTagManager

一款 Windows **本机图片管理工具**：把散落在下载目录、项目资料、移动硬盘和历史文件夹里的图片挂进来，就能浏览、搜索、打标和清理。标签直接写进图片文件自身的 XMP 元数据——**不搬文件、不建数据库**，图片被复制或移动后，标签跟着文件走。

> 中文显示名「图片管家」只用于界面；程序实体（安装目录、进程、快捷方式、exe 文件名）仍是 `PhotoTagManager`，配置文件夹是 `%APPDATA%\com.ybd0612.phototagmanager`。为什么这些标识不能跟着改名，见「发布与更新」的最后一条。

## 它是什么，不是什么

|          | 说明                                                                                                                                                   |
| -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **是**   | 面向**已有文件**的图片浏览、查找、标签整理和可逆清理工具。应用重新扫描任何目录，就能重新读出图片携带的标签。                                           |
| **不是** | 不替用户重新安排文件位置——不提供移动、按相册归档这类操作（仅支持就地重命名文件名）；不建"每张图片一条记录"的中心数据库；不上传照片，也没有任何云同步。 |
| **边界** | 标签写入图片 XMP 元数据，不改动图片像素；删除动作只做"移到系统回收站"，不做物理删除。                                                                  |

## 核心原则：文件是主数据，应用是管理界面

不把图片复制进应用专属仓库，也不为每张图片建一条必须长期维护的记录，而是把分类信息写进文件自身的 XMP 元数据：

- **先发现，再整理**：添加若干目录作为扫描根，应用递归扫描，只展示实际包含图片的目录。
- **标签跟随文件**：分类标签和图片一起保存，复制、备份、移动、重命名后仍在。
- **不依赖稳定文件身份**：绝对路径、文件名和哈希都不作为跨会话业务主键，只用于本次扫描、展示和访问文件。
- **配置与图片数据分离**：根目录别名、隐藏目录、缩略图缓存和界面偏好属于本机使用偏好，存在应用配置里；标签属于文件自身元数据。
- **按需读取标签**：扫描阶段只做文件发现和目录构建，浏览到图片时才读 XMP，避免大批量扫描被元数据读取拖慢。

## 功能

### 浏览

- **多根目录 + 别名**：可添加多个图片根（如 A 目录起名「照片」、B 目录起名「资料」），根列表持久化，重启自动恢复
- **自动扫描**：启动后自动扫描全部根目录（优先选中根，其余串行后台扫），扫描中可随时取消，懒加载不打断浏览
- **目录树**：只显示含图片的目录；右键可隐藏/恢复（支持整个子树全部恢复与逐项恢复）、在资源管理器中打开；悬浮显示完整名称
- **缩略图网格**：虚拟滚动、列宽自适应，小/中/大三档（与设置里同一个开关），GIF/WebP 直接原图预览
- **大图预览**：滚轮缩放（光标为中心）、拖动平移、双击还原、`←/→` 翻页、`Ctrl+C` 把文件复制到剪贴板、双色显示绝对路径
- **界面细节**：顶栏由应用自绘（与原生标题栏无色差）、左栏折叠改成贴在左右分界线上的箭头把手（`Ctrl + B` 同样可折叠/展开）、系统托盘常驻；当前目录的名称与绝对路径常驻底部状态栏，点一下即复制完整路径
- **视觉与性能档位**：Nord 北极蓝配色 + 卡片 hover 抬升与光泽扫过 + 切图淡入 + 预览/空状态进场 + 多选条滑入 + 目录树悬停指示 + 空状态点阵底纹 + 缩略图加载呼吸点；设置「常规」分区可开「减少动画效果」供低性能设备关闭全部动效，与系统「减少动态效果」取并集

### 整理

- **打标**：预览中增删标签、`Ctrl/⌘` 单击逐张多选 + `Shift` 单击/方向键区间多选后批量添加，全部直接写回源文件 XMP
- **标签治理**：「标签管理」面板列出全量已用标签与计数，支持**重命名/合并**——把原标签在所有图片的 XMP 中替换为目标标签
- **找图**：常用标签（按当前目录上下文统计）+ 高级筛选全量列表 + AND/OR 组合，再叠加**文件名搜索**与**名称/时间/大小排序**（升/降序），三段管道依次过滤
- **清理**：右键或批量「移到回收站」，走系统回收站可找回、一次显式确认；Rust 侧只放行落在已添加根目录内的路径，越界逐条拒绝并给原因

### 交付与维护

- **自动更新**：应用启动时静默检查，发现新版本只在右下角给一条非阻塞提示（不打断操作）；检查、下载、安装都在设置「关于与更新」分区就地完成，支持留空时跟随 Windows 系统代理
- **开源与作者**：设置「关于与更新」分区提供 GitHub 仓库和作者网站 `https://yangbang.de`，点击后经系统默认浏览器打开
- **许可**：MIT License（全文见 [`LICENSE`](LICENSE)）。可自由使用、复制、修改与再分发，**包括商用**，唯一条件是分发时保留版权声明与许可正文。第三方组件许可归属见 [`NOTICE`](NOTICE)

## 支持的图片格式

JPG / JPEG / PNG / WebP / GIF / BMP / TIFF / HEIC / HEIF / RAW / CR2 / CR3 / NEF / ARW / DNG / ORF / RW2（扩展名白名单见 `src-tauri/src/shared/guards.rs` 与 `shared/pathGuard.ts`）。

## 技术栈

Tauri v2 + Rust（edition 2021）+ React 18 + TypeScript（Vite + MUI + Tailwind CSS + zustand + react-window）+ Vitest

- **Rust 后端**：`tauri` 插件（single-instance / log / dialog / opener / updater）、`image`（Lanczos3）、`kamadak-exif`、`rayon`、`trash`、`windows`、`serde`、`thiserror`
- **WebView 前端**：React 18、MUI 5、Tailwind CSS 3、zustand 4、react-window 1.8；视觉库 animate.css（进场动画）、SpinKit（缩略图加载指示）、pattern.css（空状态底纹）、RemixIcon（图标字体），配色参考 Nord 色值
- **构建与测试**：Vite 5、TypeScript 5.5、Vitest 2、Testing Library；Rust `cargo fmt` / `cargo clippy` / `cargo test`

架构与安全边界详见 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)。

## 环境依赖

| 依赖             | 版本 / 说明                                                          |
| ---------------- | -------------------------------------------------------------------- |
| Node.js          | 22.x（含 npm）                                                       |
| Rust 工具链      | 稳定版 ≥ 1.94（`rustup`，含 `rustfmt`、`clippy`）                    |
| Windows 构建环境 | Visual Studio C++ Build Tools、WebView2（Win10/11 自带）、PowerShell |
| 网络             | 首次 `npm install` 与 `cargo build` 需联网下载依赖                   |

## 快速开始

```bash
npm install        # 安装前端依赖
npm run dev        # 启动 Tauri 开发模式（dev server 端口 51783）
```

## 常用脚本

| 命令                                      | 说明                                                                   |
| ----------------------------------------- | ---------------------------------------------------------------------- |
| `npm run dev`                             | 开发模式（Tauri + Vite HMR），端口 **51783**（非默认，冲突时直接报错） |
| `npm run dev:web`                         | 仅启动前端 Vite 开发服务                                               |
| `npm run build`                           | Tauri 生产构建（`tauri build`，产出 NSIS 安装包）                      |
| `npm run build:web`                       | 仅构建前端到 `dist-web/`                                               |
| `npm run typecheck`                       | TypeScript 全量类型检查（node + web 双工程）                           |
| `npm run test`                            | Vitest 单元与集成测试                                                  |
| `npm run lint`                            | 前端 ESLint 检查                                                       |
| `npm run format:check`                    | 前端 Prettier 格式检查                                                 |
| `npm run icon`                            | 从 `shared/brand-mark.svg` 生成 Tauri 系统图标                         |
| `npm run notice` / `npm run notice:check` | 生成 / 校验 `NOTICE`                                                   |

Rust 侧检查在 `src-tauri/` 下执行：

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## 目录结构

```
src-tauri/           Rust 后端（lib.rs 入口、ipc.rs 命令层、services/ 服务层、capabilities/ 权限）
shared/              前后端共享类型与纯逻辑工具、品牌画稿
src/                 WebView 前端（components / hooks / store / api / utils）
tests/               Vitest 单元、渲染冒烟与结构钉死测试
scripts/             辅助脚本（NOTICE 生成等）
docs/                架构设计与 PRD
dist-web/            前端构建产物（gitignore）
```

## 标签存储设计

| 项           | 说明                                                              |
| ------------ | ----------------------------------------------------------------- |
| 存储位置     | 图片源文件 XMP 的 **`XMP-ptm:Tags`**（自定义命名空间，JSON 数组） |
| Windows 表现 | 属性面板"标记"不显示（普通图片与 GIF 一致，属有意设计）           |
| 第三方兼容   | Lightroom 等不识别 `ptm` 命名空间 → 标签仅应用内可见              |
| 旧数据迁移   | 读取兼容旧 `dc:subject`；写入新标签时自动清空旧字段（渐进迁移）   |

## 发布与更新

- **发版流程**：本地打包后手动建 Release（不再由 GitHub Actions 自动发版）：
  ```bash
  npm run build   # 产出 src-tauri/target/release/bundle/nsis/ 下的 NSIS 安装包 + latest.json
  ```
  将安装包与 `latest.json` 上传至 GitHub Release（`ybd0612/PhotoTagManager`）。`latest.json` 是自动更新的清单入口，由 `tauri.conf.json` 的 `plugins.updater.endpoints` 指向，缺它装机版就查不到新版本。
- **不要改的标识符**：`src-tauri/tauri.conf.json` 的 `identifier`（`com.ybd0612.phototagmanager`）决定配置目录与更新身份；`productName` 决定安装目录与快捷方式。改动其中任何一个，老用户看到的就是"根目录和应用偏好凭空消失"或更新链路断裂——真要改名，得连数据目录迁移和更新链路一起做。
- **当前版本**：`package.json` / `src-tauri/Cargo.toml` / `src-tauri/tauri.conf.json` 三处保持一致，变更记录见 [`CHANGELOG.md`](CHANGELOG.md)。

## 测试

```bash
npm run typecheck && npm run test
cargo test --manifest-path src-tauri/Cargo.toml
```

覆盖范围：路径守卫、扫描统计、XMP 读写、目录树与回收站守卫、标签筛选与排序管道、偏好白名单、渲染冒烟与界面行为用例。

## 已知限制

1. **程序名与界面中文名不一致**：界面叫「图片管家」，而安装目录、进程、配置文件夹和 exe 文件名是 `PhotoTagManager`。这是有意冻结的——改名代价见「发布与更新」最后一条，设置「关于与更新」分区里也向用户说明了这一点。
2. **`ptm` 命名空间仅本应用识别**：其他图片软件与 Windows 属性面板不会显示这些标签（有意为之）。
3. **部分 RAW/HEIC 写回 XMP 可能不被支持** → 返回错误提示，不阻塞队列。

## 贡献

见 [`CONTRIBUTING.md`](CONTRIBUTING.md)。许可见 [`LICENSE`](LICENSE)，第三方组件归属见 [`NOTICE`](NOTICE)。

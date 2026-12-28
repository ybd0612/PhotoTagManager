# 图片管家 PhotoTagManager 系统架构设计（ARCHITECTURE）

> 当前架构：Tauri v2 + Rust + React 18，版本以 `package.json` / `src-tauri/Cargo.toml` / `src-tauri/tauri.conf.json` 为准（三处一致）。
> 本文描述现行文件管理、标签管理、扫描、缩略图、代理与自动更新架构；一切以源码为准。

## 1. 技术架构总览

### 1.1 架构一句话

Rust 侧（`src-tauri/`）持有文件系统 / XMP / 缩略图 / 回收站 / 持久化 / 代理 / 更新等全部本地能力并做入参校验与路径守卫，WebView 侧（`src/`）只做 React UI 与内存状态（zustand），两者通过 Tauri IPC（command + event）单一边界协作。

### 1.2 执行体职责划分

| 执行体           | 位置                                                | 职责                                                                                                                                                                                                                                    | 边界                                                                                                         |
| ---------------- | --------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| **Rust 后端**    | `src-tauri/src/`（`lib.rs` 入口，`main.rs` 仅转发） | 注册全部 `#[tauri::command]`；目录扫描编排；XMP 读写（自研，无外部 exiftool 进程）；缩略图生成线程池 + 磁盘缓存；回收站/重命名/剪贴板；`roots.json` / `hiddenFolders.json` / `settings.json` 持久化；托盘与窗口生命周期；代理与自动更新 | `capabilities/default.json` 仅授予 `core:default` + `core:window:allow-start-dragging`，插件只在 Rust 侧调用 |
| **WebView 前端** | `src/`（React + MUI + Tailwind + zustand）          | 顶栏（自绘标题栏）+ 左目录树 + 右网格；虚拟滚动缩略图网格；预览覆盖层与 EXIF 信息面板；标签筛选、标签搜索与排序；设置对话框；通过 `src/api.ts` 调用后端                                                                                 | 无 Node / 文件系统权限，仅经 `invoke` 与事件订阅通信                                                         |

### 1.3 进程间通信（IPC）设计

- **请求-响应**：`src/api.ts` 的 `invokeCmd` 统一封装 `@tauri-apps/api/core` 的 `invoke`，命令名 = Rust 函数名（snake_case），参数名由 Tauri 宏转 camelCase；`shared/types.ts` 的 `PhotoTagApi` 定义前端契约。
- **后端→前端推送**：`src-tauri/src/events.rs` 定义事件名，`Emitter::emit` 推送，前端 `onEvent` 封装 `listen` 并返回同步取消函数。
- **统一响应信封**：命令一律返回 `IpcResult<T>` = `{ ok: true, data }` | `{ ok: false, error: { code, message } }`；Tauri 宏要求带生命周期的 async 命令返回 `Result`，故外层包 `Ok(IpcResult<T>)`，序列化后前端仍是同一信封；`invokeCmd` 也把 invoke 自身异常兜成信封。
- **重活不占主线程**：磁盘/解码/批量写入经 `tauri::async_runtime::spawn_blocking`；扫描与缩略图线程池（`rayon`）独立，避免与扫描抢线程导致内存尖峰。

### 1.4 安全模型

- **能力最小权限**：`capabilities/default.json` 限定 `windows: ["main"]`，仅 `core:default` 与 `core:window:allow-start-dragging`；`dialog` / `opener` / `updater` / `log` / `single-instance` 插件只在 Rust 侧使用。
- **路径信任边界**：所有来自前端的路径一律经 `shared/guards.rs::is_inside_root` 校验（统一分隔符与大小写、比到路径分隔符、root 自身不算在内）；越界逐条拒绝并给 `OUTSIDE_ROOT`，不静默。
- **白名单**：外链仅 HTTPS + 精确主机名（`github.com`、`yangbang.de`）；代理规则仅收 `host:port` 且拒绝带认证；`prefs_set` 逐字段白名单校验枚举与布尔值。
- **统一错误**：`PtmError` + `to_code` 映射到前端错误码（`FILE_NOT_FOUND` / `READONLY_FILE` / `UNSUPPORTED_FORMAT` / `OUTSIDE_ROOT` / `SCAN_CANCELLED` / `IPC_ERROR`），异常不穿透前端。
- **缩略图加载**：`asset://` 协议（`protocol-asset`）流式读取缓存 JPEG，用户根目录在 `roots_list` / `roots_add` 时由 Rust 动态放行 asset scope，绝不传 Base64 过 IPC。
- **窗口文件拖放关闭**：`tauri.conf.json` 主窗口设 `dragDropEnabled: false`。Tauri v2 默认在原生层注册 `IDropTarget` 接管系统文件拖放，会吞掉 WebView 内的 `dragover`/`drop`，导致左栏目录行的 HTML5 拖拽排序失效；本项目不使用系统文件拖放，故关闭（`tests/structuralPins.test.ts` 钉死）。

## 2. 模块划分与文件列表

### 2.1 配置文件

| 文件                                                         | 说明                                                                                                                                          |
| ------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------- |
| `package.json`                                               | 前端依赖与脚本（`tauri dev` / `tauri build` / `dev:web` / `build:web` / `typecheck` / `test` / `lint` / `icon` / `notice`）                   |
| `src-tauri/tauri.conf.json`                                  | 应用标识 `com.ybd0612.phototagmanager`、窗口（`decorations: false` 自绘标题栏）、CSP 与 asset scope、NSIS 打包、updater 端点（`latest.json`） |
| `src-tauri/Cargo.toml`                                       | Rust 依赖与 release 配置（`opt-level=3` / `lto=thin` / `strip=true`）                                                                         |
| `src-tauri/capabilities/default.json`                        | 主窗口最小权限声明                                                                                                                            |
| `vite.config.mts` / `vitest.config.mts`                      | 前端构建（dev 端口 51783，产物 `dist-web/`）与单测                                                                                            |
| `tsconfig.json` + `tsconfig.node.json` + `tsconfig.web.json` | 严格 TS 双工程引用                                                                                                                            |

### 2.2 共享模块

| 文件                                                                                                   | 说明                                                                                                                               |
| ------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------- |
| `shared/types.ts`                                                                                      | 一切跨边界类型（`ImageFile` / `FolderNode` / `RootEntry` / `IpcResult<T>` / `UiPrefs` / `PhotoTagApi` 等），不得 import 运行时模块 |
| `shared/pathGuard.ts` / `shared/proxyRule.ts` / `shared/renameValidation.ts` / `shared/updateError.ts` | 与 Rust 侧口径一致的纯逻辑工具（路径守卫、代理规则、重命名校验、更新错误）                                                         |
| `shared/brand-mark.svg`                                                                                | 品牌画稿唯一来源：`npm run icon` 生成系统图标，界面 `BrandLogo` 直接引用                                                           |

### 2.3 Rust 后端（`src-tauri/src/`）

| 文件                                                | 说明                                                                                                          |
| --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| `lib.rs` / `main.rs`                                | 插件装配、托盘、单实例、窗口事件（关闭收进托盘、尺寸变化推最大化状态）、`AppState` 初始化与旧目录补齐         |
| `ipc.rs`                                            | 全部 `#[tauri::command]`：入参校验 → 调服务 → 包 `IpcResult`，`build_handler()` 注册；重活走 `spawn_blocking` |
| `events.rs`                                         | 事件名常量                                                                                                    |
| `state.rs` / `paths.rs`                             | `AppState` 与目录布局（Roaming 存配置，`app_cache_dir()` 存缓存，首次启动从 Electron 旧目录只复制不删除）     |
| `shared/{error,guards,types}.rs`                    | 统一错误、路径守卫、Rust 侧数据结构（`serde` 与前端 `shared/types.ts` 对齐）                                  |
| `services/scan_service.rs`                          | 自实现迭代栈 DFS 扫描，批推送，支持取消与代际隔离                                                             |
| `services/xmp_service.rs`                           | XMP 标签读写（`XMP-ptm:Tags` 自定义命名空间，兼容旧 `dc:subject`）、EXIF 信息读取、标签重命名/批量写          |
| `services/thumbnail_service.rs`                     | `image` 解码 + Lanczos3 缩放，独立 `rayon` 线程池，SHA1 缓存键与超限清理，就绪经 `thumb:ready` 回推           |
| `services/{root_store,folder_store,prefs_store}.rs` | 根目录、隐藏目录、偏好持久化                                                                                  |
| `services/file_ops.rs`                              | 回收站（`trash`）、重命名、Windows 剪贴板（`windows` CF_HDROP）                                               |
| `services/updater_service.rs`                       | 自动更新（检查/下载/安装，支持系统代理）                                                                      |
| `services/zh_sort.rs`                               | 中文排序                                                                                                      |

### 2.4 WebView 前端（`src/`）

- `api.ts`：IPC 桥接层（`getApi()` / `call()` / `toFileUrl()` / `invokeCmd()` / `onEvent()`）。
- `store/useAppStore.ts` + `store/removeImages.ts`：共享状态集中收口，按 `rootId` 分桶。
- `hooks/`：扫描、缩略图、根目录操作、重命名、回收站、更新的业务 hooks。
- `components/`：界面组件；`components/settings/`：设置对话框与「关于与更新」分区。
- `utils/`：纯逻辑工具（目录树行、筛选、快捷键、状态格式化等）。

### 2.5 测试

- `tests/`：Vitest 单元、渲染冒烟与结构钉死测试（`structuralPins.test.ts`、`uiPins.test.ts` 钉目录布局、白名单、窗口控件、品牌图等"改回去也照样能跑但用户会看出不对"的约束）。
- Rust 侧服务层 `#[cfg(test)]` 单测（14 处）。

## 3. 关键契约

### 3.1 统一响应信封与事件

```ts
type IpcResult<T> = { ok: true; data: T } | { ok: false; error: { code: string; message: string } };
```

事件名：`scan:progress`、`scan:done`、`scan:error`、`tags:batch-progress`、`thumb:ready`、`window:maximized-changed`、`update:status`。

### 3.2 IPC 命令清单

命令名 = `ipc.rs` 中 `#[tauri::command]` 函数名（34 个），按域分组：

- 根目录：`roots_list` / `roots_add` / `roots_remove` / `roots_rename` / `roots_reorder`
- 扫描：`scan_start` / `scan_cancel`
- 文件夹：`folder_hide` / `folder_unhide` / `folder_list_hidden` / `folder_open_in_explorer`
- 文件：`file_reveal_in_explorer` / `file_trash` / `file_rename` / `clipboard_copy_file` / `clipboard_copy_text`
- 标签：`tags_read_image` / `tags_read_bulk` / `tags_write_image` / `tags_write_batch` / `tags_rename`
- 缩略图与信息：`thumb_get` / `image_info`
- 偏好：`prefs_get` / `prefs_set`
- 窗口：`window_minimize` / `window_toggle_maximize` / `window_close` / `window_is_maximized`
- 系统：`dialog_pick_directory` / `shell_open_external` / `app_get_user_data`
- 更新：`update_check` / `update_download` / `update_install`

### 3.3 类型统一

一切跨边界类型只放 `shared/types.ts`，Rust 侧对应结构在 `src-tauri/src/shared/types.rs`。目前手写并对齐，由 `tests/structuralPins.test.ts` 校验 `UiPrefs` 字段与 Rust `prefs_set` 白名单不漏字段；后续可引入 `ts-rs` 等自动生成 TS 类型以消除手工同步。

## 4. 关键流程

### 4.1 目录扫描

`scan_start`（校验 rootId/rootPath/scanId 与目录存在）→ `ScanService::start` 起迭代栈 DFS → 每批 `ScanEvent::Batch` 经 `emit("scan:progress")` 推送 → 完成推 `scan:done`、异常推 `scan:error`；`scan_cancel` 取消并做代际隔离，避免旧扫描消息覆盖新扫描。

### 4.2 标签读写

读取按需触发：`tags_read_image` / `tags_read_bulk` → 守卫过滤越界路径 → `spawn_blocking` 先按 `(size, mtimeMs)` 查内存标签索引 `services/tag_index.rs`（命中零文件读），未命中再走 `xmp_service::read_tags`（头/尾 256 KiB 定向探测）并回填索引。写入 `tags_write_image` / `tags_write_batch` 同理并 write-through 同步索引，批量写经 `tags:batch-progress` 推进度；`tags_rename` 在已扫描图片路径内替换标签并清空索引；扫描完成按当前图片集合 `prune` 索引，删除/移走的图片自动清理。索引存 LocalAppData（原子写、损坏自愈）。

### 4.3 缩略图生成

`thumb_get` 命中缓存直接返回文件路径；未命中时服务入池异步生成，完成后经 `thumb:ready` 回推；前端 `convertFileSrc` 走 `asset://` 加载，绝不传 Base64。

## 5. 目录布局与数据分离

- 配置（Roaming，`app_data_dir()`）：`roots.json`、`hiddenFolders.json`、`settings.json`
- 缓存（LocalAppData，`app_cache_dir()`）：缩略图缓存、日志、更新包
- 首次启动从 Electron 旧目录 `%APPDATA%/photo-tag-manager` 补齐缺失配置（只复制不删除），遗留大写目录只告警

## 6. 共享知识（跨文件约定）

- 一切跨进程类型只放 `shared/types.ts`；`shared/` 内文件不得 import 运行时模块。
- 写操作路径不可信，一律先过 `is_inside_root`；越界逐条拒绝并给原因，不静默、不回退为永久删除。
- 命令只做入参校验与服务调用，业务放 `services/`（脱离 Tauri 上下文可测）。
- 品牌画稿唯一来源 `shared/brand-mark.svg`；系统图标与界面顶栏不得分家。

## 7. 风险与待办

| 项           | 说明                                                                   |
| ------------ | ---------------------------------------------------------------------- |
| 类型自动生成 | 当前 TS/Rust 共享类型手写对齐，靠结构测试兜底；可引入 `ts-rs` 自动生成 |
| 发布安全     | 已配 updater（`latest.json`），签名、哈希校验与回滚流程标准化待补      |
| 测试覆盖     | Rust 服务层单测数量偏少，核心服务（XMP、缩略图、扫描、守卫）可继续补测 |

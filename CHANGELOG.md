# 变更日志

本项目遵循 [语义化版本](https://semver.org/lang/zh-CN/)（MAJOR.MINOR.PATCH）。版本变更按「新增 / 修复 / 破坏性变更」分类记录。

## 0.1.6

### 破坏性变更

- 桌面壳由 Electron 迁移至 **Tauri v2 + Rust**，后端能力（扫描、XMP 读写、缩略图、回收站、持久化、代理与自动更新）全部改由 Rust 服务层实现，不再依赖 `electron`、`sharp`、`exiftool-vendored`、`electron-updater`、`electron-log`。
- 配置目录从 `%APPDATA%\photo-tag-manager` 迁移至 `%APPDATA%\com.ybd0612.phototagmanager`（Roaming 存配置、LocalAppData 存缓存）；首次启动从旧目录**只复制补齐缺失配置，不删除旧目录**。
- 安装包与自动更新清单元数据从 `latest.yml` 切换为 Tauri updater 的 `latest.json`。

### 新增

- 已扫描图片支持就地重命名（`file_rename`），目标已存在时拒绝覆盖。
- 目录选择、窗口控制、剪贴板、外链打开等能力通过 Rust command 统一承接，前端仅保留最小 capability 权限。

### 修复

- 扫描、缩略图与批量标签写入经 `spawn_blocking` / 独立线程池执行，避免阻塞主线程与内存尖峰。
- 所有来自前端的路径统一经 `is_inside_root` 守卫，越界逐条拒绝并给出原因。
- 修复真机 `Ctrl/Shift` 单击多选失效：将网格 `Cell` 提到模块顶层并走 `itemData`，避免 `onMouseDown` 更新游标时重建 cell DOM 吞掉 `click`；同时在 `mousedown` 捕获修饰键，兼容「先松修饰键再松鼠标」。

## 0.1.5

### 修复

- 清理历史 AI 抠图/模型推理运行时及其许可档案，收敛为纯本机图片管理、标签与文件整理工具。

## 0.1.2

### 新增

- 顶部目录提示改为单行显示「目录名 · 完整绝对路径」；新增「关于」对话框；外链仅允许 HTTPS 与白名单域名。

## 0.1.1

### 新增

- 更新下载防重复触发、后台下载与进度显示；目录树、缩略图与预览层键盘操作与基础 ARIA 语义；缩略图/大图加载失败重试与跳过。

## 0.1.0

### 新增

- 首个可用版本：多根目录浏览、目录树、缩略图网格、大图预览、XMP 自由标签读写、标签筛选与排序、移到回收站、自动更新。

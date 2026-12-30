//! IPC 命令层：`shared/types.ts` 里 PhotoTagApi 的全部通道在此落地。
//!
//! 约定（与 Electron 版对齐，前端 store 不重写）：
//! - 返回值一律 `IpcResult<T>`：`{ok:true,data}` / `{ok:false,error:{code,message}}`。
//! - 命令名 = Rust 函数名（snake_case）；Step 4 在 `src/api.ts` 桥接层做一对一映射。
//! - 写操作路径不可信（来自渲染层），一律先过 `is_inside_root`。
//! - 磁盘/解码类重活扔进 `spawn_blocking`，不占主线程（同步命令默认跑主线程，会卡窗口）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

use crate::events::{EV_BATCH_PROGRESS, EV_SCAN_DONE, EV_SCAN_ERROR, EV_SCAN_PROGRESS};
use crate::services::ai_service;
use crate::services::file_ops;
use crate::services::scan_service::{ScanEvent, ScanSink};
use crate::services::tag_index::{self, TagIndex};
use crate::services::xmp_service;
use crate::shared::error::{to_code, PtmError};
use crate::shared::guards::is_inside_root;
use crate::shared::types::*;
use crate::state::AppState;

// Tauri 宏要求：带生命周期参数（如 `State<'_, AppState>`）的 async 命令必须返回 `Result`。
// 但前端契约要的是 `IpcResult<T>` 信封（`{ok,data}` / `{ok,error}`），所以外层统一包一层 `Ok(..)`：
// Tauri 会把内层的 `IpcResult<T>` 原样序列化成 JSON 交给前端 `invoke()`，前端拿到仍是同一个信封。
type CmdResult<T> = Result<IpcResult<T>, String>;

fn okv<T>(data: T) -> CmdResult<T> {
    Ok(IpcResult::Ok(data))
}

fn errv<T>(code: &str, message: impl Into<String>) -> CmdResult<T> {
    Ok(IpcResult::Err {
        code: code.to_string(),
        message: message.into(),
    })
}

fn map_err<T>(err: PtmError) -> CmdResult<T> {
    let code = to_code(&err);
    log::warn!("命令失败 [{code}] {err}");
    errv(code, err.to_string())
}

fn blocking_err<T>(context: &str, err: tauri::Error) -> CmdResult<T> {
    log::error!("{context}：{err}");
    errv("IPC_ERROR", format!("{context}：{err}"))
}

// ───────────────────────────── 目录选择 ─────────────────────────────

/// 收系统目录选择框的结果。异步命令不占主线程；对话框回调在插件线程里，用 channel 回传。
#[tauri::command]
pub async fn dialog_pick_directory(app: AppHandle) -> CmdResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog()
        .file()
        .set_title("选择图片根目录")
        .pick_folder(move |folder| {
            let _ = tx.send(folder);
        });
    let picked = tauri::async_runtime::spawn_blocking(move || rx.recv().ok().flatten())
        .await
        .ok()
        .flatten();
    let path = picked
        .and_then(|fp| fp.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned());
    okv(path)
}

// ───────────────────────────── 根目录 ─────────────────────────────

#[tauri::command]
pub fn roots_list(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Vec<RootEntry>> {
    let roots = match state.roots.lock().unwrap().list() {
        Ok(v) => v,
        Err(e) => return map_err(PtmError::Io(e)),
    };
    // asset:// 动态放行：配置文件里静态 scope 只覆盖缓存目录，用户根目录在运行时放行
    for r in &roots {
        let _ = app.asset_protocol_scope().allow_directory(&r.path, true);
    }
    okv(roots)
}

#[tauri::command]
pub fn roots_add(
    path: String,
    alias: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<RootEntry> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return errv("INVALID_INPUT", "目录路径不能为空");
    }
    if !Path::new(trimmed).is_dir() {
        return errv("INVALID_INPUT", format!("目录不存在：{trimmed}"));
    }
    let entry = match state.roots.lock().unwrap().add(trimmed, alias.as_deref()) {
        Ok(e) => e,
        Err(e) => return map_err(PtmError::Io(e)),
    };
    let _ = app
        .asset_protocol_scope()
        .allow_directory(&entry.path, true);
    okv(entry)
}

#[tauri::command]
pub fn roots_remove(root_id: String, state: State<'_, AppState>) -> CmdResult<()> {
    let removed = match state.roots.lock().unwrap().remove(&root_id) {
        Ok(r) => r,
        Err(e) => return map_err(PtmError::Io(e)),
    };
    if removed {
        // 删根即清该根的隐藏记录，避免"孤儿隐藏目录"
        if let Err(e) = state.folders.lock().unwrap().remove_by_root(&root_id) {
            return map_err(PtmError::Io(e));
        }
    }
    okv(())
}

#[tauri::command]
pub fn roots_rename(
    root_id: String,
    alias: String,
    state: State<'_, AppState>,
) -> CmdResult<Option<RootEntry>> {
    match state.roots.lock().unwrap().rename(&root_id, &alias) {
        Ok(entry) => okv(entry),
        Err(e) => map_err(PtmError::Io(e)),
    }
}

#[tauri::command]
pub fn roots_reorder(ordered_ids: Vec<String>, state: State<'_, AppState>) -> CmdResult<()> {
    match state.roots.lock().unwrap().reorder(&ordered_ids) {
        Ok(_) => okv(()),
        Err(e) => map_err(PtmError::Io(e)),
    }
}

// ───────────────────────────── 扫描 ─────────────────────────────

#[tauri::command]
pub fn scan_start(
    root_id: String,
    root_path: String,
    scan_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<ScanStartPayload> {
    if root_id.trim().is_empty() {
        return errv("INVALID_INPUT", "rootId 不能为空");
    }
    if root_path.trim().is_empty() {
        return errv("INVALID_INPUT", "rootPath 不能为空");
    }
    if scan_id.trim().is_empty() {
        return errv("INVALID_INPUT", "scanId 不能为空");
    }
    if !Path::new(&root_path).is_dir() {
        return errv("FILE_NOT_FOUND", format!("根目录不存在：{root_path}"));
    }

    let sink_app = app.clone();
    let done_root_id = root_id.clone();
    let done_root_path = root_path.clone();
    let done_scan_id = scan_id.clone();
    let done_tag_index = state.tag_index.clone();
    let done_scan = state.scan.clone();
    let sink: ScanSink = Arc::new(move |event: ScanEvent| match event {
        ScanEvent::Batch(batch) => {
            let _ = sink_app.emit(EV_SCAN_PROGRESS, batch);
        }
        ScanEvent::Done(stats) => {
            // 扫描完成：按当前全部已扫描图片修剪标签索引，删除/移走的图片缓存自动清理
            let alive_index = done_tag_index.clone();
            let alive_paths: std::collections::HashSet<String> =
                done_scan.all_image_paths().into_iter().collect();
            tauri::async_runtime::spawn_blocking(move || {
                alive_index.prune(&alive_paths);
                alive_index.flush();
            });
            let _ = sink_app.emit(
                EV_SCAN_DONE,
                ScanDonePayload {
                    root_id: done_root_id.clone(),
                    root_path: done_root_path.clone(),
                    scan_id: done_scan_id.clone(),
                    stats,
                },
            );
        }
        ScanEvent::Error { code, message } => {
            let _ = sink_app.emit(
                EV_SCAN_ERROR,
                ScanErrorPayload {
                    code,
                    message,
                    root_id: done_root_id.clone(),
                    scan_id: done_scan_id.clone(),
                },
            );
        }
    });

    state
        .scan
        .start(root_id.clone(), scan_id.clone(), root_path.clone(), sink);
    okv(ScanStartPayload {
        root_id,
        root_path,
        scan_id,
    })
}

#[tauri::command]
pub fn scan_cancel(state: State<'_, AppState>) -> CmdResult<()> {
    state.scan.cancel();
    okv(())
}

// ───────────────────────────── 文件夹隐藏 ─────────────────────────────

#[tauri::command]
pub fn folder_hide(root_id: String, rel_path: String, state: State<'_, AppState>) -> CmdResult<()> {
    match state.folders.lock().unwrap().hide(&root_id, &rel_path) {
        Ok(()) => okv(()),
        Err(e) => map_err(PtmError::Io(e)),
    }
}

#[tauri::command]
pub fn folder_unhide(
    root_id: String,
    rel_path: String,
    state: State<'_, AppState>,
) -> CmdResult<()> {
    match state.folders.lock().unwrap().unhide(&root_id, &rel_path) {
        Ok(()) => okv(()),
        Err(e) => map_err(PtmError::Io(e)),
    }
}

#[tauri::command]
pub fn folder_list_hidden(
    root_id: String,
    state: State<'_, AppState>,
) -> CmdResult<Vec<HiddenFolderRecord>> {
    match state.folders.lock().unwrap().list(&root_id) {
        Ok(v) => okv(v),
        Err(e) => map_err(PtmError::Io(e)),
    }
}

// ───────────────────────────── 系统操作 ─────────────────────────────

/// 在资源管理器里打开目录（R11）：不要求落在根目录内——用户可能想开外部目录
#[tauri::command]
pub fn folder_open_in_explorer(abs_path: String, app: AppHandle) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    if abs_path.trim().is_empty() {
        return errv("INVALID_INPUT", "absPath 不能为空");
    }
    if !Path::new(&abs_path).is_dir() {
        return errv("FILE_NOT_FOUND", format!("目录不存在：{abs_path}"));
    }
    app.opener()
        .open_path(abs_path, None::<&str>)
        .map(|_| ())
        .map(okv)
        .unwrap_or_else(|e| errv("IPC_ERROR", e.to_string()))
}

/// 打开外链：仅 https + 域名白名单（与 Electron 同一份名单）
#[tauri::command]
pub fn shell_open_external(url: String, app: AppHandle) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let parsed = match tauri::Url::parse(&url) {
        Ok(p) => p,
        Err(_) => return errv("INVALID_INPUT", "链接格式不正确"),
    };
    if parsed.scheme() != "https" {
        return errv("INVALID_INPUT", "仅允许打开 HTTPS 链接");
    }
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    const ALLOWED: &[&str] = &["github.com", "yangbang.de"];
    // 精确匹配主机名：子域名（evil.github.com.attacker.tld）不算命中
    if !ALLOWED.iter().any(|h| h.eq_ignore_ascii_case(&host)) {
        return errv("INVALID_INPUT", "链接域名不在白名单中");
    }
    app.opener()
        .open_url(parsed.to_string(), None::<&str>)
        .map(|_| ())
        .map(okv)
        .unwrap_or_else(|e| errv("IPC_ERROR", e.to_string()))
}

/// 在资源管理器中定位文件
#[tauri::command]
pub fn file_reveal_in_explorer(
    abs_path: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    if abs_path.trim().is_empty() {
        return errv("INVALID_INPUT", "absPath 不能为空");
    }
    if !is_inside_root(&abs_path, &state.root_paths()) {
        return errv("OUTSIDE_ROOT", "不在任何已添加的根目录内，已拒绝");
    }
    if !Path::new(&abs_path).exists() {
        return errv("FILE_NOT_FOUND", format!("文件不存在：{abs_path}"));
    }
    app.opener()
        .reveal_item_in_dir(&abs_path)
        .map(|_| ())
        .map(okv)
        .unwrap_or_else(|e| errv("IPC_ERROR", e.to_string()))
}

/// 移到回收站：逐条给失败原因，部分失败绝不静默（不回退成永久删除）
#[tauri::command]
pub async fn file_trash(
    abs_paths: Vec<String>,
    state: State<'_, AppState>,
) -> CmdResult<TrashResult> {
    let roots = state.root_paths();
    let thumbs = state.thumbs.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        // 进回收站前先算好缓存文件位置（之后源文件不存在就查不到键了）
        let cache_paths: HashMap<String, PathBuf> = abs_paths
            .iter()
            .filter_map(|p| thumbs.cache_path_for(p).map(|c| (p.clone(), c)))
            .collect();
        let result = file_ops::trash(&abs_paths, &roots);
        for p in &result.trashed {
            if let Some(c) = cache_paths.get(p) {
                let _ = std::fs::remove_file(c);
            }
        }
        result
    })
    .await;
    match result {
        Ok(r) => okv(r),
        Err(e) => blocking_err("移到回收站失败", e),
    }
}

/// 重命名（只改文件名主体，扩展名沿用原文件；目标已存在拒绝覆盖）
#[tauri::command]
pub fn file_rename(
    req: RenameFileRequest,
    state: State<'_, AppState>,
) -> CmdResult<RenameFileResult> {
    let roots = state.root_paths();
    match file_ops::rename_file(&req, &roots) {
        Ok(r) => okv(r),
        Err(e) => map_err(e),
    }
}

// ───────────────────────────── 窗口控制 ─────────────────────────────

#[tauri::command]
pub fn window_minimize(window: WebviewWindow) -> CmdResult<()> {
    window
        .minimize()
        .map(okv)
        .unwrap_or_else(|e| errv("IPC_ERROR", e.to_string()))
}

#[tauri::command]
pub fn window_toggle_maximize(window: WebviewWindow) -> CmdResult<()> {
    let result = if window.is_maximized().unwrap_or(false) {
        window.unmaximize()
    } else {
        window.maximize()
    };
    result
        .map(okv)
        .unwrap_or_else(|e| errv("IPC_ERROR", e.to_string()))
}

/// close 走窗口关闭事件（经过"非退出即藏进托盘"的拦截逻辑），不是直接 destroy
#[tauri::command]
pub fn window_close(window: WebviewWindow) -> CmdResult<()> {
    window
        .close()
        .map(okv)
        .unwrap_or_else(|e| errv("IPC_ERROR", e.to_string()))
}

#[tauri::command]
pub fn window_is_maximized(window: WebviewWindow) -> CmdResult<bool> {
    okv(window.is_maximized().unwrap_or(false))
}

// ───────────────────────────── 剪贴板 ─────────────────────────────

#[tauri::command]
pub fn clipboard_copy_file(abs_path: String, state: State<'_, AppState>) -> CmdResult<()> {
    if abs_path.trim().is_empty() {
        return errv("INVALID_INPUT", "absPath 不能为空");
    }
    let roots = state.root_paths();
    match file_ops::copy_files(std::slice::from_ref(&abs_path), &roots) {
        Ok(0) => errv("OUTSIDE_ROOT", "文件不在已添加的根目录内或不存在"),
        Ok(_) => okv(()),
        Err(e) => map_err(e),
    }
}

#[tauri::command]
pub fn clipboard_copy_text(text: String) -> CmdResult<()> {
    if text.is_empty() {
        return errv("INVALID_INPUT", "text 不能为空");
    }
    file_ops::copy_text(&text).map(okv).unwrap_or_else(map_err)
}

// ───────────────────────────── 标签 ─────────────────────────────

/// 读单张标签：先按 (size, mtime) 查内存索引，命中直接返回（零文件读）；
/// 未命中走 xmp_service 定向读并回填索引。
fn read_tag_cached(abs_path: &str, index: &TagIndex) -> TagInfo {
    if let Some((size, mtime_ms)) = tag_index::file_meta(Path::new(abs_path)) {
        if let Some((tags, label)) = index.get_valid(abs_path, size, mtime_ms) {
            return TagInfo {
                abs_path: abs_path.to_string(),
                subjects: tags,
                label,
                ok: true,
                error: None,
            };
        }
        let info = xmp_service::read_tags(abs_path);
        if info.ok {
            index.put(
                abs_path,
                size,
                mtime_ms,
                info.subjects.clone(),
                info.label.clone(),
            );
        }
        return info;
    }
    xmp_service::read_tags(abs_path)
}

/// 写成功后 write-through 同步索引：取写后真实元数据（write_tags 已恢复 mtime）
/// 与返回的新标签写入索引，避免本应用自己的写入被 mtime 校验误判为过期。
/// 用 put_keep_ai：人工增删标签不清除上次 AI 标签记忆，下次 AI 仍可精确替换。
fn sync_index_after_write(index: &TagIndex, info: &TagInfo) {
    if !info.ok {
        return;
    }
    if let Some((size, mtime_ms)) = tag_index::file_meta(Path::new(&info.abs_path)) {
        index.put_keep_ai(
            &info.abs_path,
            size,
            mtime_ms,
            info.subjects.clone(),
            info.label.clone(),
        );
    }
}

/// AI 标签替换写入：读当前标签 + 上次 AI 标签（元数据校验一致才有效），
/// 算差量只替换 AI 部分、保留人工标签，写成功后同步索引并记下本次 AI 建议。
fn apply_ai_tags_one(abs_path: &str, suggested: &[String], index: &TagIndex) -> TagInfo {
    let suggested = ai_service::normalize_suggested(suggested);
    let Some((size, mtime_ms)) = tag_index::file_meta(Path::new(abs_path)) else {
        return xmp_service::read_tags(abs_path);
    };
    let (current, old_ai) = match index.get_valid_with_ai(abs_path, size, mtime_ms) {
        Some((tags, _label, ai)) => (tags, ai),
        None => {
            let info = xmp_service::read_tags(abs_path);
            if info.ok {
                index.put(
                    abs_path,
                    size,
                    mtime_ms,
                    info.subjects.clone(),
                    info.label.clone(),
                );
            }
            (info.subjects, Vec::new())
        }
    };
    let (add, remove) = ai_service::plan_ai_tag_replace(&current, &old_ai, &suggested);
    let info = xmp_service::write_tags(&TagWriteRequest {
        abs_path: abs_path.to_string(),
        add,
        remove,
        set_label: None,
    });
    if info.ok {
        if let Some((size2, mtime2)) = tag_index::file_meta(Path::new(&info.abs_path)) {
            index.put_with_ai(
                &info.abs_path,
                size2,
                mtime2,
                info.subjects.clone(),
                info.label.clone(),
                suggested,
            );
        }
    }
    info
}

#[tauri::command]
pub async fn tags_read_image(abs_path: String, state: State<'_, AppState>) -> CmdResult<TagInfo> {
    let roots = state.root_paths();
    if !is_inside_root(&abs_path, &roots) {
        return okv(TagInfo {
            abs_path,
            subjects: vec![],
            label: None,
            ok: false,
            error: Some("OUTSIDE_ROOT".into()),
        });
    }
    let index = state.tag_index.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        let info = read_tag_cached(&abs_path, &index);
        index.flush();
        info
    })
    .await
    {
        Ok(info) => okv(info),
        Err(e) => blocking_err("读取标签失败", e),
    }
}

#[tauri::command]
pub async fn tags_read_bulk(
    abs_paths: Vec<String>,
    state: State<'_, AppState>,
) -> CmdResult<Vec<TagInfo>> {
    let roots = state.root_paths();
    let index = state.tag_index.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let out = abs_paths
            .into_iter()
            .map(|p| {
                if is_inside_root(&p, &roots) {
                    read_tag_cached(&p, &index)
                } else {
                    TagInfo {
                        abs_path: p,
                        subjects: vec![],
                        label: None,
                        ok: false,
                        error: Some("OUTSIDE_ROOT".into()),
                    }
                }
            })
            .collect::<Vec<_>>();
        index.flush();
        out
    })
    .await;
    match result {
        Ok(v) => okv(v),
        Err(e) => blocking_err("批量读取标签失败", e),
    }
}

#[tauri::command]
pub async fn tags_write_image(
    req: TagWriteRequest,
    state: State<'_, AppState>,
) -> CmdResult<TagInfo> {
    if !is_inside_root(&req.abs_path, &state.root_paths()) {
        return okv(TagInfo {
            abs_path: req.abs_path,
            subjects: vec![],
            label: None,
            ok: false,
            error: Some("OUTSIDE_ROOT".into()),
        });
    }
    let index = state.tag_index.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        let info = xmp_service::write_tags(&req);
        sync_index_after_write(&index, &info);
        index.flush();
        info
    })
    .await
    {
        Ok(info) => okv(info),
        Err(e) => blocking_err("写入标签失败", e),
    }
}

#[tauri::command]
pub async fn tags_write_batch(
    reqs: Vec<TagWriteRequest>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<BatchWriteResult> {
    let roots = state.root_paths();
    let app_for_cb = app.clone();
    let index = state.tag_index.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        // 越界路径直接剔除（不写盘）；合法请求逐张处理并推进度
        let allowed: Vec<TagWriteRequest> = reqs
            .into_iter()
            .filter(|r| is_inside_root(&r.abs_path, &roots))
            .collect();
        let idx = index.clone();
        let counts = xmp_service::write_tags_batch(
            &allowed,
            |done, total| {
                let _ = app_for_cb.emit(EV_BATCH_PROGRESS, BatchProgress { done, total });
            },
            |info| sync_index_after_write(&idx, info),
        );
        index.flush();
        counts
    })
    .await;
    match result {
        Ok((ok_count, fail_count)) => okv(BatchWriteResult {
            ok_count,
            fail_count,
        }),
        Err(e) => blocking_err("批量写入标签失败", e),
    }
}

#[tauri::command]
pub async fn tags_rename(from: String, to: String, state: State<'_, AppState>) -> CmdResult<u32> {
    let paths = state.scan.all_image_paths();
    let roots = state.root_paths();
    let index = state.tag_index.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let allowed: Vec<String> = paths
            .into_iter()
            .filter(|p| is_inside_root(p, &roots))
            .collect();
        let n = xmp_service::rename_tag(&from, &to, &allowed);
        // 重命名会改动一批文件的标签，索引整体失效，下次读取自动重建
        index.clear();
        index.flush();
        n
    })
    .await;
    match result {
        Ok(n) => okv(n),
        Err(e) => blocking_err("标签重命名失败", e),
    }
}

// ───────────────────────────── 缩略图 / 图片信息 ─────────────────────────────

/// 返回缓存 JPEG 的绝对路径（Step 4 前端 convertFileSrc 走 asset:// 加载），绝不传 Base64。
/// 未命中缓存时服务内部入池异步生成，完成后经 `thumb:ready` 事件回推（占位不推）。
#[tauri::command]
pub fn thumb_get(
    abs_path: String,
    state: State<'_, AppState>,
) -> CmdResult<Option<ThumbnailResult>> {
    if !is_inside_root(&abs_path, &state.root_paths()) {
        return okv(None);
    }
    okv(Some(state.thumbs.get(&abs_path)))
}

/// 批量请求一屏缩略图（按传入顺序 = 屏幕顺序）：命中缓存的立即返回，未命中的按序
/// 替换后端待生成队列并从队头 FIFO 出图，保证视口优先且从前往后有序，避免乱序与旧屏排队。
/// 未命中项的生成结果仍由 `thumb:ready` 事件逐个回推。
#[tauri::command]
pub fn thumb_get_bulk(
    abs_paths: Vec<String>,
    state: State<'_, AppState>,
) -> CmdResult<Vec<ThumbnailResult>> {
    let roots = state.root_paths();
    let allowed: Vec<String> = abs_paths
        .into_iter()
        .filter(|p| is_inside_root(p, &roots))
        .collect();
    okv(state.thumbs.request_batch(&allowed))
}

#[tauri::command]
pub async fn image_info(abs_path: String, state: State<'_, AppState>) -> CmdResult<ImageInfo> {
    if !is_inside_root(&abs_path, &state.root_paths()) {
        return okv(ImageInfo {
            abs_path,
            ok: false,
            error: Some("OUTSIDE_ROOT".into()),
            ..Default::default()
        });
    }
    match tauri::async_runtime::spawn_blocking(move || xmp_service::read_image_info(&abs_path))
        .await
    {
        Ok(info) => okv(info),
        Err(e) => blocking_err("读取图片信息失败", e),
    }
}

// ───────────────────────────── 偏好 ─────────────────────────────

#[tauri::command]
pub fn prefs_get(state: State<'_, AppState>) -> CmdResult<UiPrefs> {
    okv(state.prefs.get().ui.unwrap_or_default())
}

/// setPrefs 收 Partial：枚举按白名单校验、布尔按类型校验——
/// 存进一个拼错的值会让界面筛出空列表或让开关形同虚设。
#[tauri::command]
pub async fn prefs_set(patch: serde_json::Value, state: State<'_, AppState>) -> CmdResult<UiPrefs> {
    let base = state.prefs.get().ui.unwrap_or_default();
    let pick_enum = |key: &str, allowed: &[&str], current: &str| -> String {
        patch
            .get(key)
            .and_then(|v| v.as_str())
            .filter(|v| allowed.contains(v))
            .unwrap_or(current)
            .to_string()
    };
    let pick_bool = |key: &str, current: bool| -> bool {
        patch.get(key).and_then(|v| v.as_bool()).unwrap_or(current)
    };

    let proxy_input = patch
        .get("proxyRules")
        .and_then(|v| v.as_str())
        .unwrap_or(&base.proxy_rules)
        .to_string();
    let proxy = sanitize_proxy_rules(&proxy_input);

    let next = UiPrefs {
        sort_key: pick_enum("sortKey", &["name", "time", "size"], &base.sort_key),
        sort_dir: pick_enum("sortDir", &["asc", "desc"], &base.sort_dir),
        thumb_size: pick_enum("thumbSize", &["small", "medium", "large"], &base.thumb_size),
        tree_collapsed: pick_bool("treeCollapsed", base.tree_collapsed),
        filter_bar_visible: pick_bool("filterBarVisible", base.filter_bar_visible),
        exif_panel_expanded: pick_bool("exifPanelExpanded", base.exif_panel_expanded),
        // 不合法就保留原值：绝不把乱填的东西存进配置再交给代理设置
        proxy_rules: if proxy.ok {
            proxy.value.clone()
        } else {
            base.proxy_rules.clone()
        },
    };

    let prefs = state.prefs.clone();
    let next_for_write = next.clone();
    let write = tauri::async_runtime::spawn_blocking(move || {
        let mut all = prefs.get();
        all.ui = Some(next_for_write);
        prefs.set(all)
    })
    .await;
    match write {
        Ok(Ok(())) => {
            // 存完立刻生效，不等重启：否则填了代理、当场试一次下载还是失败，等于没有反馈
            if proxy.ok {
                state.updater.set_proxy_rules(&next.proxy_rules);
            }
            okv(next)
        }
        Ok(Err(e)) => map_err(PtmError::Io(e)),
        Err(e) => blocking_err("保存偏好失败", e),
    }
}

/// 代理规则规范化（移植 shared/proxyRule.ts）：只收 host:port，带认证的地址一律拒绝
fn sanitize_proxy_rules(raw: &str) -> ProxyRule {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ProxyRule {
            ok: true,
            value: String::new(),
            message: None,
        };
    }
    let mut body = trimmed.to_string();
    if let Some(idx) = body.find("://") {
        let scheme = body[..idx].to_ascii_lowercase();
        if scheme != "http" {
            return ProxyRule {
                ok: false,
                value: String::new(),
                message: Some("只支持 http 代理，请填形如 127.0.0.1:7890 的地址。".into()),
            };
        }
        body = body[idx + 3..].to_string();
    }
    if body.contains('@') {
        return ProxyRule {
            ok: false,
            value: String::new(),
            message: Some(
                "代理地址不要带账号密码（会明文存在配置文件里）。请填不带认证的地址，或改用系统代理。".into(),
            ),
        };
    }
    let Some(idx) = body.rfind(':') else {
        return ProxyRule {
            ok: false,
            value: String::new(),
            message: Some("请填写「地址:端口」，例如 127.0.0.1:7890。".into()),
        };
    };
    if idx == 0 || idx == body.len() - 1 {
        return ProxyRule {
            ok: false,
            value: String::new(),
            message: Some("请填写「地址:端口」，例如 127.0.0.1:7890。".into()),
        };
    }
    let host = &body[..idx];
    let port: u32 = match body[idx + 1..].parse() {
        Ok(p) => p,
        Err(_) => {
            return ProxyRule {
                ok: false,
                value: String::new(),
                message: Some("代理端口必须是 1–65535 之间的整数。".into()),
            }
        }
    };
    let host_ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !host.starts_with('-')
        && !host.ends_with('-');
    if !host_ok {
        return ProxyRule {
            ok: false,
            value: String::new(),
            message: Some(
                "代理地址只能包含字母、数字、点、短横，例如 127.0.0.1 或 proxy.example.com。"
                    .into(),
            ),
        };
    }
    if port == 0 || port > 65535 {
        return ProxyRule {
            ok: false,
            value: String::new(),
            message: Some("代理端口必须是 1–65535 之间的整数。".into()),
        };
    }
    ProxyRule {
        ok: true,
        value: format!("{host}:{port}"),
        message: None,
    }
}

struct ProxyRule {
    ok: bool,
    value: String,
    #[allow(dead_code)]
    message: Option<String>,
}

// ───────────────────────────── OpenAI 兼容配置 ─────────────────────────────

/// 读回设置页「AI 模型」分区的配置；老配置缺 ai 段时返回空值，不报错
#[tauri::command]
pub fn ai_get_settings(state: State<'_, AppState>) -> CmdResult<AiSettings> {
    okv(state.prefs.get().ai.unwrap_or_default())
}

/// 保存地址/密钥/模型。空地址 = 清空配置；非空地址先过 URL 校验，
/// 避免把带账号密码或畸形的地址存进配置里
#[tauri::command]
pub async fn ai_save_settings(
    settings: AiSettings,
    state: State<'_, AppState>,
) -> CmdResult<AiSettings> {
    let base_url = if settings.base_url.trim().is_empty() {
        String::new()
    } else {
        match ai_service::normalize_base_url(&settings.base_url) {
            Ok(v) => v,
            Err(e) => return errv("INVALID_INPUT", e),
        }
    };
    let next = AiSettings {
        base_url,
        api_key: settings.api_key.trim().to_string(),
        model: settings.model.trim().to_string(),
    };
    let prefs = state.prefs.clone();
    let next_for_write = next.clone();
    let write = tauri::async_runtime::spawn_blocking(move || {
        let mut all = prefs.get();
        all.ai = Some(next_for_write);
        prefs.set(all)
    })
    .await;
    match write {
        Ok(Ok(())) => okv(next),
        Ok(Err(e)) => map_err(PtmError::Io(e)),
        Err(e) => blocking_err("保存 AI 设置失败", e),
    }
}

/// 按当前填写的地址与密钥拉取模型列表（走 Rust 侧 reqwest，复用「常规」分区代理）
#[tauri::command]
pub async fn ai_list_models(
    base_url: String,
    api_key: String,
    state: State<'_, AppState>,
) -> CmdResult<Vec<String>> {
    let proxy = state.prefs.get().ui.unwrap_or_default().proxy_rules;
    match ai_service::fetch_models(&base_url, &api_key, &proxy).await {
        Ok(models) => okv(models),
        Err(e) => errv("AI_REQUEST_FAILED", e),
    }
}

/// 用当前填写的地址、密钥、模型发一次最小 chat 调用，验证是否可正常调用
#[tauri::command]
pub async fn ai_test_api(
    base_url: String,
    api_key: String,
    model: String,
    state: State<'_, AppState>,
) -> CmdResult<AiTestResult> {
    let proxy = state.prefs.get().ui.unwrap_or_default().proxy_rules;
    match ai_service::test_api(&base_url, &api_key, &model, &proxy).await {
        Ok(latency_ms) => okv(AiTestResult {
            ok: true,
            latency_ms,
            message: format!("调用成功（{latency_ms} ms）"),
        }),
        Err(e) => errv("AI_REQUEST_FAILED", e),
    }
}

// ───────────────────────────── AI 自动标签化 ─────────────────────────────

/// 读回「标签管理」分区配置：系统提示词固定由程序给，用户提示词空时回填默认值
#[tauri::command]
pub fn ai_tag_get_settings(state: State<'_, AppState>) -> CmdResult<AiTagSettings> {
    let user_prompt = state
        .prefs
        .get()
        .ai_tag
        .map(|t| t.user_prompt)
        .unwrap_or_default();
    okv(AiTagSettings {
        user_prompt: if user_prompt.trim().is_empty() {
            ai_service::DEFAULT_USER_TAG_PROMPT.to_string()
        } else {
            user_prompt
        },
        system_prompt: ai_service::SYSTEM_TAG_PROMPT.to_string(),
        default_user_prompt: ai_service::DEFAULT_USER_TAG_PROMPT.to_string(),
    })
}

/// 保存「标签管理」的用户提示词；system_prompt 一律忽略前端传值、由程序固定
#[tauri::command]
pub async fn ai_tag_save_settings(
    settings: AiTagSettings,
    state: State<'_, AppState>,
) -> CmdResult<AiTagSettings> {
    let user_prompt = settings.user_prompt.trim().to_string();
    if user_prompt.chars().count() > 8000 {
        return errv("INVALID_INPUT", "提示词不能超过 8000 字");
    }
    let user_prompt = if user_prompt.is_empty() {
        ai_service::DEFAULT_USER_TAG_PROMPT.to_string()
    } else {
        user_prompt
    };
    let prefs = state.prefs.clone();
    let next = AiTagSettings {
        user_prompt: user_prompt.clone(),
        system_prompt: ai_service::SYSTEM_TAG_PROMPT.to_string(),
        default_user_prompt: ai_service::DEFAULT_USER_TAG_PROMPT.to_string(),
    };
    let write = tauri::async_runtime::spawn_blocking(move || {
        let mut all = prefs.get();
        all.ai_tag = Some(AiTagSettings {
            user_prompt,
            system_prompt: String::new(),
            default_user_prompt: String::new(),
        });
        prefs.set(all)
    })
    .await;
    match write {
        Ok(Ok(())) => okv(next),
        Ok(Err(e)) => map_err(PtmError::Io(e)),
        Err(e) => blocking_err("保存 AI 标签设置失败", e),
    }
}

/// AI 自动打标签：用「AI 模型」里配的端点与模型 + 「标签管理」的用户提示词，
/// 把当前图片发视觉模型提取标签。只返回建议标签，绝不写盘——由用户确认后才写 XMP。
#[tauri::command]
pub async fn ai_tag_image(abs_path: String, state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    if !is_inside_root(&abs_path, &state.root_paths()) {
        return errv("OUTSIDE_ROOT", "不在任何已添加的根目录内，已拒绝");
    }
    let all = state.prefs.get();
    let ai = all.ai.unwrap_or_default();
    if ai.base_url.trim().is_empty() || ai.model.trim().is_empty() {
        return errv(
            "AI_NOT_CONFIGURED",
            "请先在「设置 → AI 模型」中填写 API 地址与模型名并保存",
        );
    }
    let user_prompt = all
        .ai_tag
        .map(|t| t.user_prompt)
        .unwrap_or_else(|| ai_service::DEFAULT_USER_TAG_PROMPT.to_string());
    let proxy = all.ui.unwrap_or_default().proxy_rules;
    match ai_service::generate_tags(
        &ai.base_url,
        &ai.api_key,
        &ai.model,
        &proxy,
        &abs_path,
        &user_prompt,
    )
    .await
    {
        Ok(tags) => okv(tags),
        Err(e) => errv("AI_REQUEST_FAILED", e),
    }
}

/// AI 标签替换写入（单张，预览确认框用）：只替换上一次 AI 写入的标签，保留人工标签。
#[tauri::command]
pub async fn ai_tags_apply(
    req: AiTagApplyRequest,
    state: State<'_, AppState>,
) -> CmdResult<TagInfo> {
    if !is_inside_root(&req.abs_path, &state.root_paths()) {
        return okv(TagInfo {
            abs_path: req.abs_path,
            subjects: vec![],
            label: None,
            ok: false,
            error: Some("OUTSIDE_ROOT".into()),
        });
    }
    let index = state.tag_index.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        let info = apply_ai_tags_one(&req.abs_path, &req.suggested, &index);
        index.flush();
        info
    })
    .await
    {
        Ok(info) => okv(info),
        Err(e) => blocking_err("写入 AI 标签失败", e),
    }
}

/// AI 标签替换写入（批量，多选右键用）：逐张按差量替换 AI 标签，写入后由前端回读刷新缓存。
#[tauri::command]
pub async fn ai_tags_apply_batch(
    reqs: Vec<AiTagApplyRequest>,
    state: State<'_, AppState>,
) -> CmdResult<BatchWriteResult> {
    let roots = state.root_paths();
    let index = state.tag_index.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut ok_count = 0u32;
        let mut fail_count = 0u32;
        for req in reqs {
            if !is_inside_root(&req.abs_path, &roots) {
                fail_count += 1;
                continue;
            }
            let info = apply_ai_tags_one(&req.abs_path, &req.suggested, &index);
            if info.ok {
                ok_count += 1;
            } else {
                fail_count += 1;
            }
        }
        index.flush();
        (ok_count, fail_count)
    })
    .await;
    match result {
        Ok((ok_count, fail_count)) => okv(BatchWriteResult {
            ok_count,
            fail_count,
        }),
        Err(e) => blocking_err("批量写入 AI 标签失败", e),
    }
}

// ───────────────────────────── 调试 / 更新 ─────────────────────────────

#[tauri::command]
pub fn app_get_user_data(state: State<'_, AppState>) -> CmdResult<String> {
    okv(state.paths.user_data.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn update_check(app: AppHandle, state: State<'_, AppState>) -> CmdResult<UpdateStatus> {
    okv(state.updater.check(app).await)
}

#[tauri::command]
pub async fn update_download(
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<UpdateStatus> {
    okv(state.updater.download(app).await)
}

#[tauri::command]
pub async fn update_install(app: AppHandle, state: State<'_, AppState>) -> CmdResult<UpdateStatus> {
    okv(state.updater.install(app).await)
}

/// 供 lib.rs 注册全部命令（命令名 = 函数名）。
#[allow(unused_mut)]
pub fn build_handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        dialog_pick_directory,
        roots_list,
        roots_add,
        roots_remove,
        roots_rename,
        roots_reorder,
        scan_start,
        scan_cancel,
        folder_hide,
        folder_unhide,
        folder_list_hidden,
        folder_open_in_explorer,
        shell_open_external,
        file_reveal_in_explorer,
        file_trash,
        file_rename,
        window_minimize,
        window_toggle_maximize,
        window_close,
        window_is_maximized,
        clipboard_copy_file,
        clipboard_copy_text,
        tags_read_image,
        tags_read_bulk,
        tags_write_image,
        tags_write_batch,
        tags_rename,
        thumb_get,
        thumb_get_bulk,
        image_info,
        prefs_get,
        prefs_set,
        ai_get_settings,
        ai_save_settings,
        ai_list_models,
        ai_test_api,
        ai_tag_get_settings,
        ai_tag_save_settings,
        ai_tag_image,
        ai_tags_apply,
        ai_tags_apply_batch,
        app_get_user_data,
        update_check,
        update_download,
        update_install,
    ]
}

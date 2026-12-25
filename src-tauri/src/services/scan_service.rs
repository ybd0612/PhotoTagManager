//! 目录扫描（替代 electron/services/scanWorker.ts + scanService.ts）。
//! - DFS 迭代栈（防深目录递归栈溢出），不跟随符号链接 / junction
//! - 扩展名过滤、后序累加 direct/total、空目录不进树（D1）
//! - 每 200 图一批、每 100 目录一批、进度消息 150ms 节流（与 Electron 同阈值）
//! - 取消用 AtomicBool；取消后只停线程、不发 done（等价 worker.terminate）
//! - 顶层目录节点携带完整子树下发一次：前端 setNodeSubtree 递归登记，载荷 O(节点数)

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::services::zh_sort::zh_cmp;
use crate::shared::guards::is_image_file;
use crate::shared::types::{BatchKind, FolderNode, ImageFile, ScanBatch, ScanStats};

const DEFAULT_BATCH_SIZE: usize = 200;
const FOLDER_BATCH_FLUSH: usize = 100;
const PROGRESS_EVERY_FILES: u64 = 100;
const PROGRESS_MIN_INTERVAL_MS: u64 = 150;

/// 扫描线程回抛的结果（IPC 层翻译成事件）
pub enum ScanEvent {
    Batch(ScanBatch),
    Done(ScanStats),
    Error { code: String, message: String },
}

pub type ScanSink = Arc<dyn Fn(ScanEvent) + Send + Sync + 'static>;

struct ScanRun {
    cancelled: Arc<AtomicBool>,
}

pub struct ScanService {
    runs: Mutex<Vec<ScanRun>>,
    /// 按根保存已扫描图片路径（tags_rename 用）
    image_paths: Arc<Mutex<HashMap<String, Vec<String>>>>,
}

impl ScanService {
    pub fn new() -> Self {
        Self {
            runs: Mutex::new(Vec::new()),
            image_paths: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn start(&self, root_id: String, scan_id: String, root_path: String, sink: ScanSink) {
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut runs = self.runs.lock().unwrap();
            // 新扫描顶掉所有旧扫描（与 Electron ScanService.startScan 先 cancel 一致）
            for r in runs.iter_mut() {
                r.cancelled.store(true, Ordering::Relaxed);
            }
            runs.clear();
            runs.push(ScanRun {
                cancelled: cancelled.clone(),
            });
        }
        self.image_paths
            .lock()
            .unwrap()
            .insert(root_id.clone(), Vec::new());

        let image_paths = self.image_paths.clone();
        let cancelled_thread = cancelled.clone();
        let root_id_thread = root_id;
        let scan_id_thread = scan_id;
        let sink_thread = sink.clone();

        let spawned = std::thread::Builder::new()
            .name("ptm-scan".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut paths: Vec<String> = Vec::new();
                    let stats = scan_tree(
                        Path::new(&root_path),
                        &root_id_thread,
                        &scan_id_thread,
                        &cancelled_thread,
                        &sink_thread,
                        &mut paths,
                    );
                    image_paths
                        .lock()
                        .unwrap()
                        .insert(root_id_thread.clone(), paths);
                    stats
                }));
                match outcome {
                    Ok(stats) => {
                        if !cancelled_thread.load(Ordering::Relaxed) {
                            sink_thread(ScanEvent::Done(stats));
                        }
                    }
                    Err(payload) => {
                        let detail = panic_message(payload);
                        log::error!("扫描线程 panic：{detail}");
                        sink_thread(ScanEvent::Error {
                            code: "SCAN_ERROR".into(),
                            message: format!("扫描异常：{detail}"),
                        });
                    }
                }
            });
        if let Err(e) = spawned {
            log::error!("无法启动扫描线程：{e}");
            sink(ScanEvent::Error {
                code: "SCAN_ERROR".into(),
                message: format!("无法启动扫描线程：{e}"),
            });
        }
    }

    pub fn cancel(&self) {
        for r in self.runs.lock().unwrap().iter_mut() {
            r.cancelled.store(true, Ordering::Relaxed);
        }
    }

    /// 全部根已发现图片的绝对路径（标签重命名/合并用）
    pub fn all_image_paths(&self) -> Vec<String> {
        let map = self.image_paths.lock().unwrap();
        map.values().flatten().cloned().collect()
    }
}

impl Default for ScanService {
    fn default() -> Self {
        Self::new()
    }
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "未知错误".to_string()
    }
}

// ───────────────────────────── 遍历 ─────────────────────────────

struct Frame {
    rel: String,
    name: String,
    direct: u32,
    child_total: u32,
    children: Vec<FolderNode>,
    /// 待进入的子目录 (绝对路径, 相对路径)
    subdirs: Vec<(PathBuf, String)>,
}

struct Emitter<'a> {
    root_id: &'a str,
    scan_id: &'a str,
    sink: &'a ScanSink,
    batch_index: u32,
    images: Vec<ImageFile>,
    folders: Vec<FolderNode>,
    scanned_files: u64,
    image_count: u64,
    total_files: u64,
    last_progress_ms: u64,
}

impl Emitter<'_> {
    fn stats(&self, done: bool) -> ScanStats {
        ScanStats {
            scanned_files: self.scanned_files,
            image_count: self.image_count,
            total_files: self.total_files,
            done,
        }
    }

    fn push_image(&mut self, image: ImageFile) {
        self.images.push(image);
        if self.images.len() >= DEFAULT_BATCH_SIZE {
            self.flush_data();
        }
    }

    fn push_folder(&mut self, node: FolderNode) {
        self.folders.push(node);
        if self.folders.len() >= FOLDER_BATCH_FLUSH {
            self.flush_data();
        }
    }

    fn flush_data(&mut self) {
        if self.images.is_empty() && self.folders.is_empty() {
            return;
        }
        self.batch_index += 1;
        let batch = ScanBatch {
            root_id: self.root_id.to_string(),
            scan_id: self.scan_id.to_string(),
            batch_kind: BatchKind::Data,
            batch_index: self.batch_index,
            folders: std::mem::take(&mut self.folders),
            images: std::mem::take(&mut self.images),
            stats: self.stats(false),
        };
        (self.sink)(ScanEvent::Batch(batch));
    }

    /// 纯进度消息：不携带挂起的图片/目录（前端会把 progress 带图当重复批丢弃）
    fn maybe_progress(&mut self) {
        if self.scanned_files == 0 || !self.scanned_files.is_multiple_of(PROGRESS_EVERY_FILES) {
            return;
        }
        let now = now_ms();
        if now.saturating_sub(self.last_progress_ms) < PROGRESS_MIN_INTERVAL_MS {
            return;
        }
        self.last_progress_ms = now;
        self.batch_index += 1;
        let batch = ScanBatch {
            root_id: self.root_id.to_string(),
            scan_id: self.scan_id.to_string(),
            batch_kind: BatchKind::Progress,
            batch_index: self.batch_index,
            folders: Vec::new(),
            images: Vec::new(),
            stats: self.stats(false),
        };
        (self.sink)(ScanEvent::Batch(batch));
    }
}

fn scan_tree(
    root: &Path,
    root_id: &str,
    scan_id: &str,
    cancelled: &Arc<AtomicBool>,
    sink: &ScanSink,
    paths: &mut Vec<String>,
) -> ScanStats {
    let mut emitter = Emitter {
        root_id,
        scan_id,
        sink,
        batch_index: 0,
        images: Vec::new(),
        folders: Vec::new(),
        scanned_files: 0,
        image_count: 0,
        total_files: 0,
        last_progress_ms: 0,
    };

    let mut root_frame = Frame {
        rel: String::new(),
        name: root
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        direct: 0,
        child_total: 0,
        children: Vec::new(),
        subdirs: Vec::new(),
    };
    open_dir(root, &mut root_frame, &mut emitter, cancelled, paths);

    let mut stack: Vec<Frame> = vec![root_frame];

    loop {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let next_sub = stack.last_mut().and_then(|f| f.subdirs.pop());
        if let Some((sub_path, sub_rel)) = next_sub {
            let name = sub_rel.rsplit('/').next().unwrap_or(&sub_rel).to_string();
            let mut frame = Frame {
                rel: sub_rel,
                name,
                direct: 0,
                child_total: 0,
                children: Vec::new(),
                subdirs: Vec::new(),
            };
            open_dir(&sub_path, &mut frame, &mut emitter, cancelled, paths);
            stack.push(frame);
            continue;
        }

        let frame = stack.pop().unwrap();
        if frame.rel.is_empty() {
            // 根框架：根行由 UI 从 rootPath 构造，自身不下发（D1）
            break;
        }
        let total_count = frame.direct + frame.child_total;
        if total_count == 0 {
            // 递归含图片数 0 的目录不进入树，也不计入父级
            continue;
        }
        let mut children = frame.children;
        children.sort_by(|a, b| zh_cmp(&a.name, &b.name));
        let is_top_level = stack.last().map(|p| p.rel.is_empty()).unwrap_or(false);
        let node = FolderNode {
            rel_path: frame.rel,
            name: frame.name,
            direct_count: frame.direct,
            total_count,
            hidden: false,
            children_loaded: true,
            children,
        };
        if let Some(parent) = stack.last_mut() {
            parent.child_total += total_count;
            if is_top_level {
                emitter.push_folder(node);
            } else {
                parent.children.push(node);
            }
        }
    }

    let done = !cancelled.load(Ordering::Relaxed);
    if done {
        emitter.total_files = emitter.scanned_files;
        emitter.flush_data();
    }
    emitter.stats(done)
}

/// 读取一层目录：文件即时入批，子目录入栈待遍历。
fn open_dir(
    dir: &Path,
    frame: &mut Frame,
    emitter: &mut Emitter,
    cancelled: &Arc<AtomicBool>,
    paths: &mut Vec<String>,
) {
    let entries: Vec<std::fs::DirEntry> = match std::fs::read_dir(dir) {
        Ok(rd) => rd.flatten().collect(),
        Err(_) => return, // 无权限 / 不存在：跳过该目录，不中断扫描
    };

    // 预估总文件数（供进度百分比估算，与 Electron 同口径）
    let file_count = entries
        .iter()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .count() as u64;
    emitter.total_files += file_count;

    let dir_rel = frame.rel.clone();
    for entry in entries {
        if cancelled.load(Ordering::Relaxed) {
            return;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        // 不跟随符号链接 / junction：Windows 系统盘存在自循环 junction
        if is_reparse_or_symlink(&entry, &ft) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            let rel = if dir_rel.is_empty() {
                name
            } else {
                format!("{dir_rel}/{name}")
            };
            frame.subdirs.push((entry.path(), rel));
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        emitter.scanned_files += 1;
        emitter.maybe_progress();
        if !is_image_file(&name) {
            continue;
        }
        emitter.image_count += 1;
        frame.direct += 1;

        let abs_path = entry.path().to_string_lossy().into_owned();
        let rel = if dir_rel.is_empty() {
            name.clone()
        } else {
            format!("{dir_rel}/{name}")
        };
        let (size, mtime_ms) = match entry.metadata() {
            Ok(st) => (
                st.len(),
                st.modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0),
            ),
            Err(_) => (0, 0), // stat 失败保留 0（缓存键仍可用）
        };
        let image = ImageFile {
            id: image_id(&abs_path),
            abs_path: abs_path.clone(),
            rel_path: rel,
            name: name.clone(),
            ext: ext_of(&name),
            size,
            mtime_ms,
            dir_rel_path: dir_rel.clone(),
            tags: Vec::new(),
            label: None,
        };
        paths.push(abs_path);
        emitter.push_image(image);
    }
}

#[cfg(windows)]
fn is_reparse_or_symlink(entry: &std::fs::DirEntry, ft: &std::fs::FileType) -> bool {
    use std::os::windows::fs::MetadataExt;
    if ft.is_symlink() {
        return true;
    }
    if ft.is_dir() {
        // junction（MOUNT_POINT）不算 is_symlink，但同样是 reparse point；目录 reparse 一律跳过防循环。
        // 只对目录调用，避免把 OneDrive 占位文件（reparse 文件）误判跳过。
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if let Ok(md) = std::fs::symlink_metadata(entry.path()) {
            return md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        }
    }
    false
}

#[cfg(not(windows))]
fn is_reparse_or_symlink(_entry: &std::fs::DirEntry, ft: &std::fs::FileType) -> bool {
    ft.is_symlink()
}

/// sha1(absPath) 前 16 位十六进制（与 Electron 扫描器同一算法）
pub fn image_id(abs_path: &str) -> String {
    use sha1::{Digest, Sha1};
    let mut h = Sha1::new();
    h.update(abs_path.as_bytes());
    let out = h.finalize();
    let mut s = String::with_capacity(16);
    for b in out.iter().take(8) {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => name[i..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

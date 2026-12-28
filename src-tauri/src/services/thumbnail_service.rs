//! 缩略图生成（替代 sharp / nativeImage）。
//! - 磁盘缓存命中直接返回路径（key = sha1(absPath:mtimeMs:size)，与 Electron 同一算法）
//! - 解码 image、Lanczos3 缩放至 320px 宽，JPEG 质量 80
//! - 固定 8 个常驻 worker 线程 + 条件变量（不用全局池，避免与扫描抢线程；峰值内存 ≈ 8 × 单张解码量）。
//!   旧实现「running 原子计数 + 每请求 pool.spawn」有致命隐患：任一 worker 因畸形图 panic 时
//!   `running.fetch_sub` 不会执行，名额永久泄漏，并发逐次塌缩，表现为「用着用着突然卡住不出图」。
//!   常驻线程 + catch_unwind 单张兜底后，名额恒定、永不泄漏。
//! - **视口优先 + 批内有序队列（2026-12-25 修「滚动后乱序/慢」）**：
//!   前端把一屏按屏幕顺序的 absPaths 一次批量交来，后端用这批**替换**旧 pending 队列
//!   （已滚走的旧屏任务直接丢弃 = 视口优先），worker 从队头 FIFO 取 = 从前往后按序出图。
//!   旧实现「新请求插队头」虽保住了视口优先，但一屏 ~40 个并发 IPC 到达顺序随机，
//!   逐个插队头把队列打成了到达顺序的逆序 → 出图乱序；且逐张单发 IPC 往返多。
//! - 缩放用 imageops::thumbnail（盒式面积采样，内部 2 的幂粗降再精修）而非 resize(Lanczos3/Triangle)：
//!   实测比 resize(Triangle) 再快 ~2.8 倍且输出尺寸精确等比；配合 Cargo.toml 给 dev 的
//!   image/本 crate 开优化（resize 是泛型函数，循环在调用方单态化），单张从 ~458ms 降到 ~100ms。
//! - 禁止 Base64 过 IPC：返回缓存 JPEG 绝对路径，前端 convertFileSrc 走 asset://
//! - **必须手动应用 EXIF Orientation**：原实现走 nativeImage（Windows 下 WIC 自动转正），
//!   image crate 不会自动转——不补这一步，手机竖拍照片在网格里全是横躺的。
//! - 解码设 Limits（宽高/分配上限），防「解压炸弹」把内存打爆

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use crate::shared::types::{ThumbSource, ThumbnailResult};

pub const THUMB_SIZE: u32 = 320;
pub const THUMB_JPEG_QUALITY: u8 = 80;
/// 最大并发缩略图 worker 数（控制峰值内存：worker 数 × 单张解码峰值；PNG 平均 0.3MB，8 并发可控）
pub const MAX_CONCURRENCY: usize = 8;
/// 缓存条目上限（超出按 mtime 清理最旧一半）
pub const MAX_CACHE_ENTRIES: usize = 200_000;
/// 解码上限：超宽高/超分配的图直接放弃（避免恶意文件撑爆内存）
const MAX_IMAGE_EDGE: u32 = 30_000;
const MAX_DECODE_ALLOC: u64 = 512 * 1024 * 1024;

type ReadyCb = Arc<dyn Fn(ThumbnailResult) + Send + Sync + 'static>;

#[derive(Clone)]
pub struct ThumbnailService {
    queue: ThumbQueue,
}

/// 队列与 worker 调度的内核。字段全部 Arc 化：固定 MAX_CONCURRENCY 个常驻 worker 线程持有克隆体，
/// 阻塞在 condvar 上等任务；新一屏整批替换 pending 后 notify_all 唤醒，永不 spawn/退出、名额恒定。
#[derive(Clone)]
struct ThumbQueue {
    cache_dir: PathBuf,
    /// 待生成队列：新一屏按序**替换**旧队列，worker 从队头 FIFO 取（视口优先 + 批内有序，见文件头注释）
    pending: Arc<Mutex<VecDeque<String>>>,
    /// 队列非空 / 替换时唤醒常驻 worker
    cond: Arc<Condvar>,
    on_ready: Arc<Mutex<Option<ReadyCb>>>,
}

impl ThumbnailService {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        let queue = ThumbQueue {
            cache_dir: cache_dir.into(),
            pending: Arc::new(Mutex::new(VecDeque::new())),
            cond: Arc::new(Condvar::new()),
            on_ready: Arc::new(Mutex::new(None)),
        };
        // 固定常驻 worker：无 running 计数、无 panic 名额泄漏，任务到来即刻响应
        for i in 0..MAX_CONCURRENCY {
            let worker = queue.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("ptm-thumb-{i}"))
                .spawn(move || worker.run_worker_loop());
            if spawned.is_err() {
                log::warn!("启动常驻缩略图 worker {i} 失败");
            }
        }
        Self { queue }
    }

    #[allow(dead_code)]
    pub fn cache_dir(&self) -> &Path {
        &self.queue.cache_dir
    }

    /// 生成完成后回推给前端（替代原 Electron 的 thumb:ready 主动推送）
    pub fn set_on_ready<F>(&self, cb: F)
    where
        F: Fn(ThumbnailResult) + Send + Sync + 'static,
    {
        *self.queue.on_ready.lock().unwrap() = Some(Arc::new(cb));
    }

    /// 缓存文件路径（key 含 mtime+size，文件一改就换键，不会读到旧图）
    pub fn cache_path_for(&self, abs_path: &str) -> Option<PathBuf> {
        self.queue.cache_path_for(abs_path)
    }

    /// 单张请求（兼容旧 thumb_get）：命中返回 Cache；未命中入队尾异步生成并返回 Placeholder。
    /// 前端先显示占位，等 `thumb:ready` 事件换 src（与原语义一致）。
    pub fn get(&self, abs_path: &str) -> ThumbnailResult {
        let Some(cache_file) = self.queue.cache_path_for(abs_path) else {
            return placeholder_result(abs_path);
        };
        if let Some(result) = self.queue.read_cache(&cache_file, abs_path) {
            return result;
        }
        // 去重：同一文件在队列里只留一份（网格滚动会反复请求同一批）
        if self.queue.enqueue_back(abs_path) {
            self.queue.cond.notify_one();
        }
        placeholder_result(abs_path)
    }

    /// 批量请求一屏（按传入顺序 = 屏幕顺序）：
    /// - 命中缓存的立即返回，未命中的按序替换 pending 队列（视口优先 + 批内 FIFO 按序出图）
    /// - 已滚走的旧屏任务被整批丢弃，避免新一屏排在几百张旧图后面或乱序
    pub fn request_batch(&self, abs_paths: &[String]) -> Vec<ThumbnailResult> {
        self.queue.plan_batch(abs_paths)
    }
}

impl ThumbQueue {
    fn cache_path_for(&self, abs_path: &str) -> Option<PathBuf> {
        let st = fs::metadata(abs_path).ok()?;
        let key = thumb_key(abs_path, st.len(), stat_mtime(&st));
        Some(self.cache_dir.join(format!("{key}.jpg")))
    }

    fn read_cache(&self, cache_file: &Path, abs_path: &str) -> Option<ThumbnailResult> {
        let (width, height) = image::image_dimensions(cache_file).ok()?;
        Some(ThumbnailResult {
            abs_path: abs_path.to_string(),
            file_path: cache_file.to_string_lossy().into_owned(),
            width,
            height,
            source: ThumbSource::Cache,
        })
    }

    /// 规划一屏队列（纯计算，不碰 pending）：命中缓存的直接收集，未命中的按屏幕顺序去重返回。
    /// 与「替换 pending + 唤醒」分离，方便无副作用地单测队列顺序（常驻 worker 不会抢队列）。
    fn plan_batch_items(&self, abs_paths: &[String]) -> (Vec<ThumbnailResult>, VecDeque<String>) {
        let mut ready = Vec::new();
        let mut to_generate = VecDeque::new();
        let mut seen = HashSet::new();
        for abs_path in abs_paths {
            let Some(cache_file) = self.cache_path_for(abs_path) else {
                continue;
            };
            if let Some(result) = self.read_cache(&cache_file, abs_path) {
                ready.push(result);
            } else if seen.insert(abs_path.as_str()) {
                to_generate.push_back(abs_path.clone());
            }
        }
        (ready, to_generate)
    }

    /// 用规划结果整批替换 pending，并唤醒常驻 worker。
    fn plan_batch(&self, abs_paths: &[String]) -> Vec<ThumbnailResult> {
        let (ready, to_generate) = self.plan_batch_items(abs_paths);
        let has_work = !to_generate.is_empty();
        *self.pending.lock().unwrap() = to_generate;
        if has_work {
            // 新一屏已就位且已释放锁，唤醒所有空闲常驻 worker 立刻开干
            self.cond.notify_all();
        }
        ready
    }

    /// 单张请求入队尾（去重）：只用于兼容 thumb_get；视口批量走 request_batch 直接替换队列。
    /// 返回 true 表示本次真正入队。
    fn enqueue_back(&self, abs_path: &str) -> bool {
        let mut q = self.pending.lock().unwrap();
        if q.iter().any(|p| p == abs_path) {
            return false;
        }
        q.push_back(abs_path.to_string());
        true
    }

    /// 常驻 worker 主循环：队列空就阻塞等待，有任务就从队头取一个生成并回推。
    /// catch_unwind 兜住单张异常（畸形图解码 panic 等），worker 绝不退出、并发名额恒定。
    fn run_worker_loop(&self) {
        loop {
            let abs_path = {
                let mut q = self.pending.lock().unwrap();
                loop {
                    match q.pop_front() {
                        Some(p) => break p,
                        None => q = self.cond.wait(q).unwrap(),
                    }
                }
            };
            let _ = catch_unwind(AssertUnwindSafe(|| self.generate_one(&abs_path)));
        }
    }

    /// 生成单张并回推。cache_path_for 此刻重算，键以当前磁盘状态为准
    /// （入队后文件被改过 mtime 也没关系：新键新缓存，旧键条目交给 evict 清理）。
    fn generate_one(&self, abs_path: &str) {
        let Some(cache_file) = self.cache_path_for(abs_path) else {
            return; // 文件已删除/移走：静默跳过，不推事件
        };
        let Some(buf) = generate_thumbnail(abs_path) else {
            // 解码失败（RAW/HEIC 等）：回推 placeholder，让前端显示「无预览」而不是一直转圈
            let cb = self.on_ready.lock().unwrap().clone();
            if let Some(cb) = cb {
                cb(placeholder_result(abs_path));
            }
            return;
        };
        if write_cache_file(&cache_file, &buf).is_err() {
            return;
        }
        // 生成成功：带上真实尺寸回推，前端替换占位
        if let Ok((width, height)) = image::image_dimensions(&cache_file) {
            let cb = self.on_ready.lock().unwrap().clone();
            if let Some(cb) = cb {
                cb(ThumbnailResult {
                    abs_path: abs_path.to_string(),
                    file_path: cache_file.to_string_lossy().into_owned(),
                    width,
                    height,
                    source: ThumbSource::Native,
                });
            }
        }
    }
}

impl ThumbnailService {
    /// 启动时清理超限缓存（按 mtime 删除最旧一半）
    pub fn evict_if_overflow(&self) {
        let mut entries: Vec<(PathBuf, std::time::SystemTime)> =
            match fs::read_dir(&self.queue.cache_dir) {
                Ok(rd) => rd
                    .flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        if p.extension().and_then(|x| x.to_str()) != Some("jpg") {
                            return None;
                        }
                        e.metadata()
                            .ok()
                            .and_then(|m| m.modified().ok())
                            .map(|t| (p, t))
                    })
                    .collect(),
                Err(_) => return,
            };
        if entries.len() <= MAX_CACHE_ENTRIES {
            return;
        }
        entries.sort_by_key(|(_, t)| *t); // 最旧在前
        let cut = entries.len() / 2;
        for (p, _) in entries.into_iter().take(cut) {
            let _ = fs::remove_file(&p);
        }
    }
}

/// 先写 .tmp 再 rename：避免并发读到半截文件
fn write_cache_file(cache_file: &Path, buf: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = cache_file.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = cache_file.with_extension("jpg.tmp");
    fs::write(&tmp, buf)?;
    fs::rename(&tmp, cache_file)?;
    Ok(())
}

/// 解码（带 Limits）→ 按 EXIF 转正 → 缩到 320 宽 → JPEG 80。返回 None 表示失败。
fn generate_thumbnail(abs_path: &str) -> Option<Vec<u8>> {
    let path = Path::new(abs_path);
    // 只有 JPEG 才可能带 EXIF Orientation；PNG/WebP/GIF 等直接跳过，省掉每张一次开文件 + EXIF 解析
    // （本目录 4177 张全是 PNG，这一步原先每张都要白读一次）。
    let extension = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let orientation = if matches!(extension.as_str(), "jpg" | "jpeg") {
        read_orientation(path).unwrap_or(1)
    } else {
        1
    };
    let img = decode_limited(path)?;
    // 先把 EXIF 转正放到「缩略图缩放之后」：iPhone 竖拍 6048×8064 全图旋转要 ~205ms，
    // 缩到 320px 级别再旋转几乎零成本。plan_thumb_dims 按「旋转后的宽高」反算缩放目标，
    // 保证最终尺寸与「先转正再等比缩放」完全一致（旋转类 5–8 会互换宽高）。
    let (pre_w, pre_h) = plan_thumb_dims(img.width(), img.height(), orientation);
    let rgb = img.into_rgb8();
    // into_rgb8 直接消费原图缓冲，避免 to_rgb8 的整图拷贝。
    // thumbnail() 是 image 专为缩略图做的盒式面积采样（内部先 2 的幂粗降再精修），
    // 实测比 resize(Triangle) 再快 ~2.8 倍且输出尺寸精确等比，320px 缩略图画质足够。
    let scaled: image::RgbImage = if (rgb.width(), rgb.height()) != (pre_w, pre_h) {
        image::imageops::thumbnail(&rgb, pre_w, pre_h)
    } else {
        rgb
    };
    let scaled = apply_orientation(image::DynamicImage::ImageRgb8(scaled), orientation).into_rgb8();

    let mut out: Vec<u8> = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, THUMB_JPEG_QUALITY);
    enc.encode(
        scaled.as_raw(),
        scaled.width(),
        scaled.height(),
        image::ExtendedColorType::Rgb8,
    )
    .ok()?;
    Some(out)
}

/// 计算「先缩后转正」时缩放阶段的目标尺寸 (pre_w, pre_h)。
/// 旋转类 orientation（5–8）会互换宽高，所以按旋转后宽 320 等比反算，
/// 再把宽高换回来作为缩放目标，旋转后即得 (320, dst_h) 或 (dst_w, 320)。
fn plan_thumb_dims(w: u32, h: u32, orientation: u32) -> (u32, u32) {
    let rotates = matches!(orientation, 5..=8);
    let (rot_w, rot_h) = if rotates { (h, w) } else { (w, h) };
    let (dst_w, dst_h) = if rot_w > THUMB_SIZE {
        (
            THUMB_SIZE,
            (((rot_h as u64) * (THUMB_SIZE as u64)) / (rot_w as u64)).max(1) as u32,
        )
    } else {
        (rot_w, rot_h)
    };
    if rotates {
        (dst_h, dst_w)
    } else {
        (dst_w, dst_h)
    }
}

/// 受限解码：超宽高或超分配的图直接放弃，避免瞬时内存尖峰（AI 打标签编码图片时复用）
pub(crate) fn decode_limited(path: &Path) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    // Limits 是 #[non_exhaustive]，不能外部用结构体字面量构造，改用 Default + 逐字段赋值
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    reader.decode().ok()
}

pub(crate) fn read_orientation(path: &Path) -> Option<u32> {
    use exif::{In, Reader, Tag, Value};
    let file = fs::File::open(path).ok()?;
    let mut reader = std::io::BufReader::new(file);
    let exif = Reader::new().read_from_container(&mut reader).ok()?;
    exif.get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|f| match &f.value {
            Value::Short(v) => v.first().map(|x| *x as u32),
            Value::Long(v) => v.first().copied(),
            _ => None,
        })
        .filter(|o| (1..=8).contains(o))
}

/// EXIF Orientation 1–8 → 像素变换。
/// 注意 image 的 rotate90/270 是**顺时针**方向；5/7 是转置类，必须先旋转再水平翻转
/// （顺序反了会变成 7/5 的结果，竖图会歪）。
pub(crate) fn apply_orientation(img: image::DynamicImage, orientation: u32) -> image::DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img, // 1 或非法值：原样
    }
}

fn stat_mtime(st: &fs::Metadata) -> u64 {
    st.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// sha1(`${absPath}:${mtimeMs}:${size}`)，与前端/原实现缓存键算法一致
fn thumb_key(abs_path: &str, size: u64, mtime_ms: u64) -> String {
    use sha1::{Digest, Sha1};
    let mut h = Sha1::new();
    h.update(format!("{abs_path}:{mtime_ms}:{size}").as_bytes());
    hex(&h.finalize())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn placeholder_result(abs_path: &str) -> ThumbnailResult {
    ThumbnailResult {
        abs_path: abs_path.to_string(),
        file_path: String::new(),
        width: THUMB_SIZE,
        height: THUMB_SIZE,
        source: ThumbSource::Placeholder,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_key_is_stable_and_sensitive_to_mtime_size() {
        let a = thumb_key("C:\\P\\a.jpg", 100, 1);
        assert_eq!(a, thumb_key("C:\\P\\a.jpg", 100, 1), "同参数必须同键");
        assert_ne!(a, thumb_key("C:\\P\\a.jpg", 100, 2), "mtime 变化必须换键");
        assert_ne!(a, thumb_key("C:\\P\\a.jpg", 101, 1), "size 变化必须换键");
        assert_eq!(a.len(), 40);
    }

    #[test]
    fn placeholder_carries_no_path() {
        let p = placeholder_result("C:\\P\\a.jpg");
        assert_eq!(p.source, ThumbSource::Placeholder);
        assert!(
            p.file_path.is_empty(),
            "占位不能带路径，否则前端会加载到空 src"
        );
    }

    #[test]
    fn orientation_swaps_dimensions_where_expected() {
        // 5–8 是 90° 旋转类（含转置），宽高互换；1–4 不换
        let img = image::DynamicImage::new_rgb8(4, 2);
        for o in [5u32, 6, 7, 8] {
            let r = apply_orientation(img.clone(), o);
            assert_eq!(
                (r.width(), r.height()),
                (2, 4),
                "orientation {o} 必须互换宽高"
            );
        }
        for o in [1u32, 2, 3, 4] {
            let r = apply_orientation(img.clone(), o);
            assert_eq!(
                (r.width(), r.height()),
                (4, 2),
                "orientation {o} 不应换宽高"
            );
        }
    }

    #[test]
    fn enqueues_once_per_path() {
        let dir = std::env::temp_dir().join(format!("ptm-thumb-test-{}", std::process::id()));
        let svc = ThumbnailService::new(dir.clone());
        let probe = dir.join("probe.jpg");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&probe, b"\x89PNG\r\n\x1a\n-not-really").unwrap();
        let p = probe.to_string_lossy().into_owned();
        assert!(svc.queue.enqueue_back(&p), "首次入队应返回 true");
        assert!(!svc.queue.enqueue_back(&p), "重复入队必须被挡掉");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn request_batch_replaces_pending_in_order() {
        // 视口优先 + 批内有序回归（2026-12-25 修「滚动后乱序/慢」）：
        // 新一屏必须整批替换已滚走的旧屏任务，且按屏幕顺序从队头 FIFO 出图（不能乱序）。
        let dir = std::env::temp_dir().join(format!("ptm-thumb-order-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let svc = ThumbnailService::new(dir.clone());
        // 造真实文件（未生成缓存）以走 request_batch 的入队分支
        let make = |name: &str| {
            let p = dir.join(name);
            fs::write(&p, b"not-an-image").unwrap();
            p.to_string_lossy().into_owned()
        };
        let _old_a = make("old_a.png");
        let _old_b = make("old_b.png");
        let c = make("c.png");
        let d = make("d.png");
        // 新一屏按屏幕顺序 c、d 批量请求，并故意重复一次 c
        let (ready, drained) = svc
            .queue
            .plan_batch_items(&[c.clone(), d.clone(), c.clone()]);
        assert!(ready.is_empty(), "未生成缓存的文件不应立即返回 Cache");
        assert_eq!(
            Vec::<String>::from(drained),
            vec![c, d],
            "新一屏必须按屏幕顺序排列且去重"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn generate_thumbnail_png_keeps_aspect_ratio() {
        // 提速改造（Triangle + into_rgb8 + PNG 跳过 EXIF）后，验证 PNG 缩略图仍按宽等比缩放
        let dir = std::env::temp_dir().join(format!("ptm-thumb-gen-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("sample.png");
        let img = image::RgbImage::from_fn(640, 320, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        img.save(&p).unwrap();
        let buf = generate_thumbnail(&p.to_string_lossy()).expect("应能生成 PNG 缩略图");
        let decoded = image::load_from_memory(&buf).expect("生成的缩略图应可解码");
        assert_eq!(
            (decoded.width(), decoded.height()),
            (THUMB_SIZE, THUMB_SIZE / 2),
            "缩略图应按宽等比缩放"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_thumb_dims_matches_orientation() {
        // 「先缩后转正」必须与「先转正再等比缩放」输出同尺寸，尤其旋转类(5–8)互换宽高。
        // 例：8064x6048 + orientation=6（顺时针 90°）→ 转正后 6048x8064 → 缩到 320x426；
        // 反推缩放目标 (426, 320)，旋转后正好 320x426。
        assert_eq!(plan_thumb_dims(8064, 6048, 6), (426, 320));
        assert_eq!(plan_thumb_dims(8064, 6048, 1), (320, 240));
        assert_eq!(plan_thumb_dims(640, 320, 1), (320, 160));
        // 小图不放大：返回原尺寸（旋转类之后靠 apply_orientation 换成 100x200）
        assert_eq!(plan_thumb_dims(200, 100, 6), (200, 100));
        assert_eq!(plan_thumb_dims(200, 100, 1), (200, 100));
    }
}

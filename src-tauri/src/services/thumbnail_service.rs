//! 缩略图生成（替代 sharp / nativeImage）。
//! - 磁盘缓存命中直接返回路径（key = sha1(absPath:mtimeMs:size)，与 Electron 同一算法）
//! - 解码 image、Lanczos3 缩放至 320px 宽，JPEG 质量 80
//! - 独立 rayon 池限 8 并发 worker（不用全局池，避免与扫描抢线程；峰值内存 ≈ 8 × 单张解码量）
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
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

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

/// 队列与 worker 调度的内核。字段全部 Arc 化：worker 线程持有克隆体自循环取任务，
/// 不需要每次都从 ThumbnailService 重新派发（旧实现每请求 spawn 一个任务，瞬间灌爆池）。
#[derive(Clone)]
struct ThumbQueue {
    cache_dir: PathBuf,
    pool: Arc<rayon::ThreadPool>,
    /// 待生成队列：新一屏按序**替换**旧队列，worker 从队头 FIFO 取（视口优先 + 批内有序，见文件头注释）
    pending: Arc<Mutex<VecDeque<String>>>,
    /// 存活 worker 数：pump 用它把并发钉在 MAX_CONCURRENCY
    running: Arc<AtomicUsize>,
    on_ready: Arc<Mutex<Option<ReadyCb>>>,
}

impl ThumbnailService {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(MAX_CONCURRENCY)
            .build()
            .expect("构建缩略图线程池失败");
        Self {
            queue: ThumbQueue {
                cache_dir: cache_dir.into(),
                pool: Arc::new(pool),
                pending: Arc::new(Mutex::new(VecDeque::new())),
                running: Arc::new(AtomicUsize::new(0)),
                on_ready: Arc::new(Mutex::new(None)),
            },
        }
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
            self.queue.pump();
        }
        placeholder_result(abs_path)
    }

    /// 批量请求一屏（按传入顺序 = 屏幕顺序）：
    /// - 命中缓存的立即返回，未命中的按序替换 pending 队列（视口优先 + 批内 FIFO 按序出图）
    /// - 已滚走的旧屏任务被整批丢弃，避免新一屏排在几百张旧图后面或乱序
    pub fn request_batch(&self, abs_paths: &[String]) -> Vec<ThumbnailResult> {
        let ready = self.queue.plan_batch(abs_paths);
        self.queue.pump();
        ready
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

    /// 规划一屏队列：命中缓存的直接收集，未命中的按屏幕顺序整批替换 pending（去重）。
    /// 与 pump 分离，方便无副作用地单测队列顺序。
    fn plan_batch(&self, abs_paths: &[String]) -> Vec<ThumbnailResult> {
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
        *self.pending.lock().unwrap() = to_generate;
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

    /// 队列非空且没有满编 worker 时，拉起一个。
    /// worker 在**干活前**才从队头 pop（而不是派发时 pop），这样新一屏替换队列后，待命 worker 会立刻取到新任务。
    fn pump(&self) {
        // 快速闸门：满编直接返回；未满编才尝试抢占名额
        if self.running.load(Ordering::Acquire) >= MAX_CONCURRENCY {
            return;
        }
        if self.pending.lock().unwrap().is_empty() {
            return;
        }
        loop {
            let current = self.running.load(Ordering::Acquire);
            if current >= MAX_CONCURRENCY {
                return;
            }
            if self
                .running
                .compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        }
        let worker = self.clone();
        self.pool.spawn(move || worker.run_worker());
    }

    /// worker 主循环：取一个、生成一个、回推一个；取空即退出并让出名额。
    fn run_worker(&self) {
        loop {
            let Some(abs_path) = self.pending.lock().unwrap().pop_front() else {
                break;
            };
            self.generate_one(&abs_path);
        }
        self.running.fetch_sub(1, Ordering::AcqRel);
        // 让出名额的窗口里可能有新请求入队且没人拉 worker——补一次泵，队列不会被搁置
        self.pump();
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
    let img = apply_orientation(img, orientation);

    // into_rgb8 直接消费原图缓冲，避免 to_rgb8 的整图拷贝
    let rgb = img.into_rgb8();
    let scaled: image::RgbImage = if rgb.width() > THUMB_SIZE {
        // 只按宽缩放，高度按比例——与 sharp 的 resize({width:320}) 一致。
        // thumbnail() 是 image 专为缩略图做的盒式面积采样（内部先 2 的幂粗降再精修），
        // 实测比 resize(Triangle) 再快 ~2.8 倍（11ms vs 31ms），输出尺寸精确等比，
        // 320px 缩略图画质足够。配合 Cargo.toml 给 dev 的 image/本 crate 开优化，
        // 是纯 PNG 大目录吞吐提上去的关键。
        let new_h =
            (((rgb.height() as u64) * (THUMB_SIZE as u64)) / (rgb.width() as u64)).max(1) as u32;
        image::imageops::thumbnail(&rgb, THUMB_SIZE, new_h)
    } else {
        rgb
    };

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

/// 受限解码：超宽高或超分配的图直接放弃，避免瞬时内存尖峰
fn decode_limited(path: &Path) -> Option<image::DynamicImage> {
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

fn read_orientation(path: &Path) -> Option<u32> {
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
fn apply_orientation(img: image::DynamicImage, orientation: u32) -> image::DynamicImage {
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
        // 先把旧屏塞进队列（模拟已滚走的旧任务）
        *svc.queue.pending.lock().unwrap() = VecDeque::from(vec![_old_a.clone(), _old_b.clone()]);
        // 新一屏按屏幕顺序 c、d 批量请求，并故意重复一次 c
        let ready = svc.queue.plan_batch(&[c.clone(), d.clone(), c.clone()]);
        assert!(ready.is_empty(), "未生成缓存的文件不应立即返回 Cache");
        let drained: Vec<String> = {
            let mut q = svc.queue.pending.lock().unwrap();
            std::iter::from_fn(|| q.pop_front()).collect()
        };
        assert_eq!(
            drained,
            vec![c, d],
            "新一屏必须整批替换旧队列、按屏幕顺序排列且去重"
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
}

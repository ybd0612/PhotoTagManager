//! 缩略图生成（替代 sharp / nativeImage）。
//! - 磁盘缓存命中直接返回路径（key = sha1(absPath:mtimeMs:size)，与 Electron 同一算法）
//! - 解码 image、Lanczos3 缩放至 320px 宽，JPEG 质量 80
//! - 独立 rayon 池限 2 并发（不用全局池，避免与扫描抢线程、内存尖峰）
//! - 禁止 Base64 过 IPC：返回缓存 JPEG 绝对路径，前端 convertFileSrc 走 asset://
//! - **必须手动应用 EXIF Orientation**：原实现走 nativeImage（Windows 下 WIC 自动转正），
//!   image crate 不会自动转——不补这一步，手机竖拍照片在网格里全是横躺的。
//! - 解码设 Limits（宽高/分配上限），防「解压炸弹」把内存打爆

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use image::imageops::FilterType;

use crate::shared::types::{ThumbSource, ThumbnailResult};

pub const THUMB_SIZE: u32 = 320;
pub const THUMB_JPEG_QUALITY: u8 = 80;
/// 最大并发缩略图任务数（控制峰值内存）
pub const MAX_CONCURRENCY: usize = 2;
/// 缓存条目上限（超出按 mtime 清理最旧一半）
pub const MAX_CACHE_ENTRIES: usize = 200_000;
/// 解码上限：超宽高/超分配的图直接放弃（避免恶意文件撑爆内存）
const MAX_IMAGE_EDGE: u32 = 30_000;
const MAX_DECODE_ALLOC: u64 = 512 * 1024 * 1024;

type ReadyCb = Arc<dyn Fn(ThumbnailResult) + Send + Sync + 'static>;

#[derive(Clone)]
pub struct ThumbnailService {
    cache_dir: PathBuf,
    pool: Arc<rayon::ThreadPool>,
    pending: Arc<Mutex<Vec<String>>>,
    on_ready: Arc<Mutex<Option<ReadyCb>>>,
}

impl ThumbnailService {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(MAX_CONCURRENCY)
            .build()
            .expect("构建缩略图线程池失败");
        Self {
            cache_dir: cache_dir.into(),
            pool: Arc::new(pool),
            pending: Arc::new(Mutex::new(Vec::new())),
            on_ready: Arc::new(Mutex::new(None)),
        }
    }

    #[allow(dead_code)]
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// 生成完成后回推给前端（替代原 Electron 的 thumb:ready 主动推送）
    pub fn set_on_ready<F>(&self, cb: F)
    where
        F: Fn(ThumbnailResult) + Send + Sync + 'static,
    {
        *self.on_ready.lock().unwrap() = Some(Arc::new(cb));
    }

    /// 缓存文件路径（key 含 mtime+size，文件一改就换键，不会读到旧图）
    pub fn cache_path_for(&self, abs_path: &str) -> Option<PathBuf> {
        let st = fs::metadata(abs_path).ok()?;
        let key = thumb_key(abs_path, st.len(), stat_mtime(&st));
        Some(self.cache_dir.join(format!("{key}.jpg")))
    }

    /// 请求缩略图：命中返回 Cache；未命中入池异步生成并返回 Placeholder。
    /// 前端先显示占位，等 `thumb:ready` 事件换 src（与原语义一致）。
    pub fn get(&self, abs_path: &str) -> ThumbnailResult {
        let Some(cache_file) = self.cache_path_for(abs_path) else {
            return placeholder_result(abs_path);
        };
        if let Some(result) = self.read_cache(&cache_file, abs_path) {
            return result;
        }
        // 去重：同一文件只入一次队（网格滚动会反复请求同一批）
        if self.enqueue_once(abs_path) {
            self.spawn_generate(cache_file, abs_path.to_string());
        }
        placeholder_result(abs_path)
    }

    /// 批量请求（一屏可见缩略图）
    #[allow(dead_code)]
    pub fn get_bulk(&self, abs_paths: &[String]) -> Vec<ThumbnailResult> {
        abs_paths.iter().map(|p| self.get(p)).collect()
    }

    /// 返回 true 表示本次真正入队（调用方需要去生成）
    fn enqueue_once(&self, abs_path: &str) -> bool {
        let mut q = self.pending.lock().unwrap();
        if q.iter().any(|p| p == abs_path) {
            return false;
        }
        q.push(abs_path.to_string());
        true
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

    fn spawn_generate(&self, cache_file: PathBuf, abs_path: String) {
        let pool = self.pool.clone();
        let pending = self.pending.clone();
        let on_ready = self.on_ready.clone();
        pool.spawn(move || {
            let bytes = generate_thumbnail(&abs_path);
            pending.lock().unwrap().retain(|p| p != &abs_path);
            let Some(buf) = bytes else {
                // 解码失败（RAW/HEIC 等）：回推 placeholder，让前端显示「无预览」而不是一直转圈
                let cb = on_ready.lock().unwrap().clone();
                if let Some(cb) = cb {
                    cb(placeholder_result(&abs_path));
                }
                return;
            };
            if write_cache_file(&cache_file, &buf).is_err() {
                return;
            }
            // 生成成功：带上真实尺寸回推，前端替换占位
            if let Ok((width, height)) = image::image_dimensions(&cache_file) {
                let cb = on_ready.lock().unwrap().clone();
                if let Some(cb) = cb {
                    cb(ThumbnailResult {
                        abs_path,
                        file_path: cache_file.to_string_lossy().into_owned(),
                        width,
                        height,
                        source: ThumbSource::Native,
                    });
                }
            }
        });
    }

    /// 启动时清理超限缓存（按 mtime 删除最旧一半）
    pub fn evict_if_overflow(&self) {
        let mut entries: Vec<(PathBuf, std::time::SystemTime)> = match fs::read_dir(&self.cache_dir)
        {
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
    let orientation = read_orientation(path).unwrap_or(1);
    let img = decode_limited(path)?;
    let img = apply_orientation(img, orientation);

    let rgb = img.to_rgb8();
    let scaled: image::RgbImage = if rgb.width() > THUMB_SIZE {
        // 只按宽缩放，高度按比例——与 sharp 的 resize({width:320}) 一致
        let new_h =
            (((rgb.height() as u64) * (THUMB_SIZE as u64)) / (rgb.width() as u64)).max(1) as u32;
        image::imageops::resize(&rgb, THUMB_SIZE, new_h, FilterType::Lanczos3)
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
        assert!(svc.enqueue_once(&p), "首次入队应返回 true");
        assert!(!svc.enqueue_once(&p), "重复入队必须被挡掉");
        let _ = fs::remove_dir_all(&dir);
    }
}

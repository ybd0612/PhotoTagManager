//! 标签元数据索引（cache 目录，原子落盘）。
//!
//! 设计目标：**自动校验 + 极少 IO + 无需手动同步**。
//! - 每条缓存记录 `absPath → { size, mtimeMs, tags, label }`。
//! - 校验只看元数据 `(size, mtimeMs)`：命中直接返回内存里的标签，零文件读；
//!   不一致（外部改了图或改了标签）则丢弃旧条目，下次读走 `xmp_service::read_tags` 的定向探测后回填。
//! - 写标签成功后由 IPC 层 write-through 同步本索引（含 `write_tags` 恢复后的 mtime），
//!   因此本应用自己的写入不依赖 mtime 校验，绝不会读到旧标签。
//! - 扫描完成后按当次扫描到的图片集合 `prune`，删除/移走的图片缓存自动清理，不留孤儿。
//! - 索引文件损坏按空索引自愈，不报错、不需用户干预；写入用「临时文件 + rename」原子落盘。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct TagIndexEntry {
    size: u64,
    mtime_ms: u64,
    tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

#[derive(Default)]
struct IndexInner {
    loaded: bool,
    dirty: bool,
    entries: HashMap<String, TagIndexEntry>,
}

pub struct TagIndex {
    file_path: PathBuf,
    inner: Mutex<IndexInner>,
}

impl TagIndex {
    pub fn new(file_path: PathBuf) -> Self {
        Self {
            file_path,
            inner: Mutex::new(IndexInner::default()),
        }
    }

    fn ensure_loaded(inner: &mut IndexInner, file_path: &Path) {
        if inner.loaded {
            return;
        }
        inner.loaded = true;
        if let Ok(raw) = fs::read_to_string(file_path) {
            if let Ok(entries) = serde_json::from_str::<HashMap<String, TagIndexEntry>>(&raw) {
                inner.entries = entries;
                return;
            }
        }
        // 文件缺失或损坏：当空索引用，首个写入时原子覆盖自愈
        inner.dirty = true;
    }

    /// 元数据一致才返回缓存标签；不一致或缺失返回 None（调用方需重读 XMP）。
    pub fn get_valid(
        &self,
        abs_path: &str,
        size: u64,
        mtime_ms: u64,
    ) -> Option<(Vec<String>, Option<String>)> {
        let mut inner = self.inner.lock().unwrap();
        Self::ensure_loaded(&mut inner, &self.file_path);
        inner
            .entries
            .get(abs_path)
            .filter(|e| e.size == size && e.mtime_ms == mtime_ms)
            .map(|e| (e.tags.clone(), e.label.clone()))
    }

    /// 写入/回填一条缓存并标脏（落盘由 flush 统一做，避免逐张写文件）。
    pub fn put(
        &self,
        abs_path: &str,
        size: u64,
        mtime_ms: u64,
        tags: Vec<String>,
        label: Option<String>,
    ) {
        let mut inner = self.inner.lock().unwrap();
        Self::ensure_loaded(&mut inner, &self.file_path);
        inner.entries.insert(
            abs_path.to_string(),
            TagIndexEntry {
                size,
                mtime_ms,
                tags,
                label,
            },
        );
        inner.dirty = true;
    }

    /// 扫描完成后修剪已不在磁盘上的图片条目（删除/移走自动同步）。
    pub fn prune(&self, alive: &HashSet<String>) {
        let mut inner = self.inner.lock().unwrap();
        Self::ensure_loaded(&mut inner, &self.file_path);
        let before = inner.entries.len();
        inner.entries.retain(|k, _| alive.contains(k));
        if inner.entries.len() != before {
            inner.dirty = true;
        }
    }

    /// 清空索引（标签批量重命名后整体失效，下次读取自动重建）。
    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap();
        Self::ensure_loaded(&mut inner, &self.file_path);
        if !inner.entries.is_empty() {
            inner.entries.clear();
            inner.dirty = true;
        }
    }

    /// 仅在有改动时原子落盘。调用方应放在 spawn_blocking 里，不占主线程。
    pub fn flush(&self) {
        let mut inner = self.inner.lock().unwrap();
        Self::ensure_loaded(&mut inner, &self.file_path);
        if !inner.dirty {
            return;
        }
        let payload = match serde_json::to_vec(&inner.entries) {
            Ok(p) => p,
            Err(e) => {
                log::warn!("标签索引序列化失败：{e}");
                return;
            }
        };
        if let Err(e) = atomic_write(&self.file_path, &payload) {
            log::warn!("标签索引落盘失败：{e}");
            return;
        }
        inner.dirty = false;
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// 文件元数据键（size + mtime 毫秒），与 scan_service 口径一致。
pub fn file_meta(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Some((meta.len(), mtime_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_index(tag: &str) -> (PathBuf, TagIndex) {
        let path =
            std::env::temp_dir().join(format!("ptm-tag-index-{}-{}.json", std::process::id(), tag));
        let _ = fs::remove_file(&path);
        (path.clone(), TagIndex::new(path))
    }

    #[test]
    fn hit_only_when_meta_matches() {
        let (path, idx) = temp_index("hit");
        idx.put("C:\\a.jpg", 100, 1000, vec!["猫".into()], None);
        assert_eq!(
            idx.get_valid("C:\\a.jpg", 100, 1000),
            Some((vec!["猫".into()], None))
        );
        // 外部改了标签/图片 → mtime 变了 → 缓存自动失效
        assert_eq!(idx.get_valid("C:\\a.jpg", 100, 2000), None);
        assert_eq!(idx.get_valid("C:\\a.jpg", 120, 1000), None);
        idx.flush();
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn persists_and_self_heals_on_corrupt_file() {
        let (path, idx) = temp_index("persist");
        idx.put("C:\\b.jpg", 42, 7, vec!["海".into()], Some("蓝".into()));
        idx.flush();

        let reloaded = TagIndex::new(path.clone());
        assert_eq!(
            reloaded.get_valid("C:\\b.jpg", 42, 7),
            Some((vec!["海".into()], Some("蓝".into())))
        );

        // 损坏文件当空索引自愈
        fs::write(&path, b"{not json").unwrap();
        let healed = TagIndex::new(path.clone());
        assert_eq!(healed.get_valid("C:\\b.jpg", 42, 7), None);
        healed.put("C:\\c.jpg", 1, 1, vec!["新".into()], None);
        healed.flush();
        let after = TagIndex::new(path.clone());
        assert_eq!(
            after.get_valid("C:\\c.jpg", 1, 1),
            Some((vec!["新".into()], None))
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn prune_removes_deleted_images() {
        let (path, idx) = temp_index("prune");
        idx.put("C:\\a.jpg", 1, 1, vec!["甲".into()], None);
        idx.put("C:\\b.jpg", 1, 1, vec!["乙".into()], None);
        let alive: HashSet<String> = ["C:\\a.jpg".to_string()].into_iter().collect();
        idx.prune(&alive);
        assert_eq!(
            idx.get_valid("C:\\a.jpg", 1, 1),
            Some((vec!["甲".into()], None))
        );
        assert_eq!(idx.get_valid("C:\\b.jpg", 1, 1), None);
        idx.flush();
        let _ = fs::remove_file(&path);
    }
}

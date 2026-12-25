//! 根目录列表持久化（与 `electron/services/rootStore.ts` 语义一致）。
//! 同路径去重（忽略大小写/尾分隔符）、sortOrder 升序、老数据按 addedAt 补齐、临时文件 + rename 原子写。

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::shared::types::RootEntry;

fn normalize_path(p: &str) -> String {
    p.replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

pub struct RootStore {
    file_path: std::path::PathBuf,
    cache: HashMap<String, RootEntry>,
    loaded: bool,
}

impl RootStore {
    pub fn new(file_path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            file_path: file_path.into(),
            cache: HashMap::new(),
            loaded: false,
        }
    }

    pub fn list(&mut self) -> Result<Vec<RootEntry>, std::io::Error> {
        if !self.loaded {
            self.load()?;
        }
        Ok(self.sorted())
    }

    /// 按 id 获取（与 Electron RootStore.get 对齐，供后续按根取元信息）
    #[allow(dead_code)]
    pub fn get(&mut self, id: &str) -> Option<RootEntry> {
        if !self.loaded {
            let _ = self.load();
        }
        self.cache.get(id).cloned()
    }

    pub fn add(&mut self, path: &str, alias: Option<&str>) -> Result<RootEntry, std::io::Error> {
        if !self.loaded {
            self.load()?;
        }
        let norm = normalize_path(path);
        if let Some(entry) = self
            .cache
            .values()
            .find(|e| normalize_path(&e.path) == norm)
        {
            return Ok(entry.clone());
        }
        let id = sha1_hex(path)[..8].to_string();
        let default_alias = std::path::Path::new(&path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| path.to_string());
        let entry = RootEntry {
            id: id.clone(),
            path: path.to_string(),
            alias: match alias.map(str::trim).filter(|a| !a.is_empty()) {
                Some(a) => a.to_string(),
                None => default_alias,
            },
            added_at: now_ms(),
            sort_order: Some(self.sorted().len() as u32),
        };
        self.cache.insert(id, entry.clone());
        self.persist()?;
        Ok(entry)
    }

    pub fn reorder(&mut self, ordered_ids: &[String]) -> Result<bool, std::io::Error> {
        if !self.loaded {
            self.load()?;
        }
        let known: Vec<String> = ordered_ids
            .iter()
            .filter(|id| self.cache.contains_key(*id))
            .cloned()
            .collect();
        if known.is_empty() {
            return Ok(false);
        }
        let before = self
            .sorted()
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>();
        if known.len() == before.len() && known.iter().zip(&before).all(|(a, b)| a == b) {
            return Ok(false);
        }
        known.iter().enumerate().for_each(|(idx, id)| {
            if let Some(entry) = self.cache.get_mut(id) {
                entry.sort_order = Some(idx as u32);
            }
        });
        self.persist()?;
        Ok(true)
    }

    pub fn remove(&mut self, id: &str) -> Result<bool, std::io::Error> {
        if !self.loaded {
            self.load()?;
        }
        let existed = self.cache.remove(id).is_some();
        if existed {
            self.persist()?;
        }
        Ok(existed)
    }

    pub fn rename(&mut self, id: &str, alias: &str) -> Result<Option<RootEntry>, std::io::Error> {
        if !self.loaded {
            self.load()?;
        }
        match self.cache.get_mut(id) {
            Some(entry) => {
                let alias = alias.trim();
                entry.alias = alias.to_string();
                let out = entry.clone();
                self.persist()?;
                Ok(Some(out))
            }
            None => Ok(None),
        }
    }

    /// 删根即清该根的隐藏记录（与 Electron 侧联动一致）
    pub fn root_paths(&mut self) -> Vec<String> {
        if !self.loaded {
            let _ = self.load();
        }
        self.sorted().iter().map(|e| e.path.clone()).collect()
    }

    fn load(&mut self) -> Result<(), std::io::Error> {
        if self.loaded {
            return Ok(());
        }
        if let Ok(raw) = fs::read_to_string(&self.file_path) {
            if let Ok(records) = serde_json::from_str::<Vec<RootEntry>>(&raw) {
                for record in records {
                    if !record.id.is_empty() && !record.path.is_empty() {
                        let alias = if record.alias.trim().is_empty() {
                            std::path::Path::new(&record.path)
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| record.path.clone())
                        } else {
                            record.alias.clone()
                        };
                        self.cache.insert(
                            record.id.clone(),
                            RootEntry {
                                id: record.id.clone(),
                                path: record.path.clone(),
                                alias,
                                added_at: record.added_at,
                                sort_order: record.sort_order,
                            },
                        );
                    }
                }
            }
        }
        // 老数据缺 sortOrder：就地按视图顺序补齐
        self.sorted().iter().enumerate().for_each(|(idx, entry)| {
            if entry.sort_order != Some(idx as u32) {
                self.cache.insert(
                    entry.id.clone(),
                    RootEntry {
                        sort_order: Some(idx as u32),
                        ..entry.clone()
                    },
                );
            }
        });
        self.loaded = true;
        Ok(())
    }

    fn sorted(&self) -> Vec<RootEntry> {
        let mut out: Vec<RootEntry> = self.cache.values().cloned().collect();
        out.sort_by(|a, b| {
            a.sort_order
                .unwrap_or(u32::MAX)
                .cmp(&b.sort_order.unwrap_or(u32::MAX))
                .then(a.added_at.cmp(&b.added_at))
        });
        out
    }

    fn persist(&self) -> Result<(), std::io::Error> {
        let dir = self.file_path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(dir)?;
        let tmp = self.file_path.with_extension("json.tmp");
        let payload = serde_json::to_string_pretty(&self.sorted())?;
        fs::write(&tmp, payload)?;
        fs::rename(&tmp, &self.file_path)?;
        Ok(())
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// sha1(text) 十六进制（与前端 `createHash('sha1')` 一致）
pub(crate) fn sha1_hex(text: &str) -> String {
    use sha1::{Digest, Sha1};
    let mut h = Sha1::new();
    h.update(text.as_bytes());
    let out = h.finalize();
    let mut s = String::with_capacity(40);
    for b in out {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

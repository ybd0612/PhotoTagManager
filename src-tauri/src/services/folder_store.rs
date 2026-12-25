//! 隐藏文件夹持久化（与 `electron/services/folderStore.ts` 语义一致）。
//! key = `${rootId}\0${relPath}`，写临时文件 + rename 原子落盘。

use std::collections::HashMap;
use std::fs;

use crate::shared::types::HiddenFolderRecord;

fn key_of(root_id: &str, rel_path: &str) -> String {
    format!("{root_id}\u{0}{rel_path}")
}

pub struct FolderStore {
    file_path: std::path::PathBuf,
    cache: HashMap<String, HiddenFolderRecord>,
    loaded: bool,
}

impl FolderStore {
    pub fn new(file_path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            file_path: file_path.into(),
            cache: HashMap::new(),
            loaded: false,
        }
    }

    pub fn list(&mut self, root_id: &str) -> Result<Vec<HiddenFolderRecord>, std::io::Error> {
        if !self.loaded {
            self.load()?;
        }
        let mut out: Vec<HiddenFolderRecord> = self
            .cache
            .values()
            .filter(|r| r.root_id == root_id)
            .cloned()
            .collect();
        out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        Ok(out)
    }

    pub fn hide(&mut self, root_id: &str, rel_path: &str) -> Result<(), std::io::Error> {
        if !self.loaded {
            self.load()?;
        }
        let key = key_of(root_id, rel_path);
        if let std::collections::hash_map::Entry::Vacant(e) = self.cache.entry(key) {
            e.insert(HiddenFolderRecord {
                root_id: root_id.to_string(),
                rel_path: rel_path.to_string(),
                hidden_at: now_ms(),
            });
            self.persist()?;
        }
        Ok(())
    }

    pub fn unhide(&mut self, root_id: &str, rel_path: &str) -> Result<(), std::io::Error> {
        if !self.loaded {
            self.load()?;
        }
        if self.cache.remove(&key_of(root_id, rel_path)).is_some() {
            self.persist()?;
        }
        Ok(())
    }

    pub fn remove_by_root(&mut self, root_id: &str) -> Result<(), std::io::Error> {
        if !self.loaded {
            self.load()?;
        }
        let prefix = format!("{root_id}\u{0}");
        let keys: Vec<String> = self
            .cache
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        for k in keys {
            self.cache.remove(&k);
        }
        self.persist()?;
        Ok(())
    }

    fn load(&mut self) -> Result<(), std::io::Error> {
        if self.loaded {
            return Ok(());
        }
        if let Ok(raw) = fs::read_to_string(&self.file_path) {
            if let Ok(records) = serde_json::from_str::<Vec<HiddenFolderRecord>>(&raw) {
                for record in records {
                    if !record.root_id.is_empty() {
                        self.cache
                            .insert(key_of(&record.root_id, &record.rel_path), record);
                    }
                }
            }
        }
        self.loaded = true;
        Ok(())
    }

    fn persist(&self) -> Result<(), std::io::Error> {
        let dir = self
            .file_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        fs::create_dir_all(dir)?;
        let tmp = self.file_path.with_extension("json.tmp");
        let payload =
            serde_json::to_string_pretty(&self.cache.values().cloned().collect::<Vec<_>>())?;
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

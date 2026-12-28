//! 应用偏好持久化（替代 electron 主进程里 settings.json 的读写）。
//! settings.json 结构：{ ui: {...}, window: {...}, ...未知键 }。
//! **未知顶层键必须原样保留**（老配置里有 aiDefaults 等，写 ui 时不能把它们冲掉），
//! 所以用 `#[serde(flatten)] extra` 兜住。

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::shared::types::{AiSettings, AiTagSettings, UiPrefs};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<UiPrefs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<AiSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_tag: Option<AiTagSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<serde_json::Value>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

pub struct PrefsStore {
    file_path: PathBuf,
    cache: Mutex<Option<Settings>>,
}

impl PrefsStore {
    pub fn new(file_path: impl Into<PathBuf>) -> Self {
        Self {
            file_path: file_path.into(),
            cache: Mutex::new(None),
        }
    }

    pub fn get(&self) -> Settings {
        let mut c = self.cache.lock().unwrap();
        if c.is_none() {
            *c = Some(
                fs::read_to_string(&self.file_path)
                    .ok()
                    .and_then(|raw| serde_json::from_str::<Settings>(&raw).ok())
                    .unwrap_or_default(),
            );
        }
        c.clone().unwrap_or_default()
    }

    pub fn set(&self, s: Settings) -> Result<(), std::io::Error> {
        let dir = self
            .file_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        fs::create_dir_all(dir)?;
        let tmp = self.file_path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(&s).unwrap_or_else(|_| "{}".into());
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &self.file_path)?;
        *self.cache.lock().unwrap() = Some(s);
        Ok(())
    }
}

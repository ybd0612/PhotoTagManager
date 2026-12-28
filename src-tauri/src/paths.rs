//! 应用目录布局。
//! 按用户确认：配置与缓存都改用 Tauri 默认目录（`%APPDATA%\com.ybd0612.phototagmanager` / LocalAppData 同级），
//! 首次启动从 Electron 时代的 `%APPDATA%\photo-tag-manager` 补齐缺失的配置文件（只复制不删除）。
//! 缩略图缓存放在 LocalAppData，避免 Roaming 被 OneDrive / 域策略同步几百 MB 图片。

use std::path::{Path, PathBuf};

pub struct AppPaths {
    pub user_data: PathBuf, // Roaming：roots / settings / hiddenFolders
    pub cache: PathBuf,     // LocalAppData：缩略图缓存
}

impl AppPaths {
    pub fn new(user_data: PathBuf, cache: PathBuf) -> Self {
        Self { user_data, cache }
    }

    pub fn roots_file(&self) -> PathBuf {
        self.user_data.join("roots.json")
    }

    pub fn hidden_folders_file(&self) -> PathBuf {
        self.user_data.join("hiddenFolders.json")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.user_data.join("settings.json")
    }

    pub fn thumb_cache_dir(&self) -> PathBuf {
        self.cache.join("thumbnails")
    }

    /// 标签元数据索引（LocalAppData，避免进 Roaming 被 OneDrive 同步）
    pub fn tag_index_file(&self) -> PathBuf {
        self.cache.join("tag_index.json")
    }
}

/// 旧 Electron 数据目录若存在，只告警并把「新目录缺失的配置文件」复制一份过去：
/// - 不覆盖新目录已有文件（避免把用户在新版里的改动冲掉）
/// - 不删除旧目录（回退 Electron 版仍可用）
///
/// 返回实际迁移的文件名列表。
pub fn warn_legacy(new_root: &Path, legacy_root: &Path) -> Vec<String> {
    if legacy_root == new_root || !legacy_root.exists() {
        return Vec::new();
    }
    log::warn!(
        "检测到遗留数据目录 {}，当前使用 {}；仅补齐缺失配置，不合并、不删除旧数据",
        legacy_root.display(),
        new_root.display()
    );
    let _ = std::fs::create_dir_all(new_root);

    let mut migrated = Vec::new();
    for name in ["roots.json", "settings.json", "hiddenFolders.json"] {
        let from = legacy_root.join(name);
        let to = new_root.join(name);
        if from.exists() && !to.exists() && std::fs::copy(&from, &to).is_ok() {
            migrated.push(name.to_string());
        }
    }
    if !migrated.is_empty() {
        log::info!("已从遗留目录复制缺失配置：{}", migrated.join(", "));
    }
    migrated
}

//! 全局应用状态：服务实例 + 路径。命令层通过 `State<AppState>` 取用。
//! 各服务自带内部同步（Mutex / 线程池），这里不再包一层大锁，避免扫描阻塞标签写入。
//! 持久层用 Arc 包裹：命令层会把 Arc 克隆进 spawn_blocking 闭包，避免阻塞主线程。

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use tauri::tray::TrayIcon;

use crate::paths::AppPaths;
use crate::services::folder_store::FolderStore;
use crate::services::prefs_store::PrefsStore;
use crate::services::root_store::RootStore;
use crate::services::scan_service::ScanService;
use crate::services::tag_index::TagIndex;
use crate::services::thumbnail_service::ThumbnailService;
use crate::services::updater_service::UpdaterService;

pub struct AppState {
    pub paths: AppPaths,
    pub roots: Arc<Mutex<RootStore>>,
    pub folders: Arc<Mutex<FolderStore>>,
    pub prefs: Arc<PrefsStore>,
    pub scan: Arc<ScanService>,
    pub thumbs: Arc<ThumbnailService>,
    pub tag_index: Arc<TagIndex>,
    pub updater: Arc<UpdaterService>,
    /// 托盘句柄：必须持有，drop 会把图标从任务栏移除（Tauri 的 TrayIcon 是 RAII 资源）
    pub tray: Mutex<Option<TrayIcon>>,
    /// 上一次通知前端的最大化状态（Resized 事件里比对变化）
    pub maximized: AtomicBool,
}

impl AppState {
    /// 用真实路径重建持久层（setup 阶段拿到 app_data_dir / app_cache_dir 后才能解析平台目录）
    pub fn with_paths(paths: AppPaths) -> Self {
        let roots_file = paths.roots_file();
        let folders_file = paths.hidden_folders_file();
        let settings_file = paths.settings_file();
        let thumbs = ThumbnailService::new(paths.thumb_cache_dir());
        let tag_index = TagIndex::new(paths.tag_index_file());
        Self {
            roots: Arc::new(Mutex::new(RootStore::new(roots_file))),
            folders: Arc::new(Mutex::new(FolderStore::new(folders_file))),
            prefs: Arc::new(PrefsStore::new(settings_file)),
            paths,
            scan: Arc::new(ScanService::new()),
            thumbs: Arc::new(thumbs),
            tag_index: Arc::new(tag_index),
            updater: Arc::new(UpdaterService::default()),
            tray: Mutex::new(None),
            maximized: AtomicBool::new(false),
        }
    }

    pub fn set_tray(&self, icon: TrayIcon) {
        *self.tray.lock().unwrap() = Some(icon);
    }

    /// 当前所有根目录绝对路径（写操作守卫用）。RootStore::root_paths 需要 &mut，取锁后先快照。
    pub fn root_paths(&self) -> Vec<String> {
        self.roots.lock().unwrap().root_paths()
    }
}

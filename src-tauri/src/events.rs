//! 前后端事件名（与 Electron 版 webContents.send 的通道名逐字一致，前端订阅代码不用改）。
//! 高频数据流（扫描批次 / 缩略图就绪 / 批量进度）走事件；全局单例状态（更新 / 最大化）同样走事件。

pub const EV_SCAN_PROGRESS: &str = "scan:progress";
pub const EV_SCAN_DONE: &str = "scan:done";
pub const EV_SCAN_ERROR: &str = "scan:error";
pub const EV_BATCH_PROGRESS: &str = "tags:batch-progress";
pub const EV_THUMB_READY: &str = "thumb:ready";
pub const EV_WINDOW_MAXIMIZED: &str = "window:maximized-changed";
pub const EV_UPDATE_STATUS: &str = "update:status";

//! 自动更新（替代 electron-updater）。
//! 状态机语义逐条对齐 `electron/services/updaterService.ts`：
//! - 在途标志（checkInFlight / downloadInFlight / installInFlight）挡并发
//! - downloading / downloaded 时忽略重复 check
//! - 事件统一推 `update:status`
//! - 开发模式（`tauri::is_dev()`）直接回 dev-mode，不碰网络
//! - 下载与安装分两步：安装包落盘到缓存目录，避免上百 MB 常驻内存
//! - 代理：只作用于更新/下载这类外网请求；留空 = 跟随系统代理，填写 host:port = 经该 HTTP 代理

use std::path::PathBuf;
use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, Url};
use tauri_plugin_updater::{UpdaterBuilder, UpdaterExt};

use crate::events::EV_UPDATE_STATUS;
use crate::shared::types::{UpdateState, UpdateStatus};

#[derive(Default)]
pub struct UpdaterService {
    status: Mutex<UpdateStatus>,
    check_in_flight: Mutex<bool>,
    download_in_flight: Mutex<bool>,
    install_in_flight: Mutex<bool>,
    proxy: Mutex<Option<Url>>,
    pending_file: Mutex<Option<PathBuf>>,
}

impl UpdaterService {
    pub fn snapshot(&self) -> UpdateStatus {
        self.status.lock().unwrap().clone()
    }

    /// 设置代理（设置里那个输入框；空 = 跟随系统）。只作用于 Rust 侧外网请求。
    pub fn set_proxy_rules(&self, rules: &str) {
        let trimmed = rules.trim();
        let url = if trimmed.is_empty() {
            None
        } else {
            Url::parse(&format!("http://{trimmed}")).ok()
        };
        *self.proxy.lock().unwrap() = url;
    }

    fn set_status(&self, app: &AppHandle, next: UpdateStatus) {
        *self.status.lock().unwrap() = next.clone();
        let _ = app.emit(EV_UPDATE_STATUS, next);
    }

    fn build_updater(
        &self,
        app: &AppHandle,
    ) -> Result<tauri_plugin_updater::Updater, tauri_plugin_updater::Error> {
        let builder: UpdaterBuilder = app.updater_builder();
        let builder = match self.proxy.lock().unwrap().clone() {
            Some(url) => builder.proxy(url),
            None => builder,
        };
        builder.build()
    }

    pub async fn check(&self, app: AppHandle) -> UpdateStatus {
        if tauri::is_dev() {
            let status = UpdateStatus {
                state: UpdateState::DevMode,
                version: None,
                percent: None,
                message: Some("当前为开发版，不检查更新".into()),
            };
            self.set_status(&app, status.clone());
            return status;
        }
        if *self.check_in_flight.lock().unwrap() {
            return self.snapshot();
        }
        {
            let cur = self.status.lock().unwrap().state;
            if matches!(cur, UpdateState::Downloading | UpdateState::Downloaded) {
                return self.snapshot();
            }
        }
        *self.check_in_flight.lock().unwrap() = true;
        self.set_status(
            &app,
            UpdateStatus {
                state: UpdateState::Checking,
                version: None,
                percent: None,
                message: None,
            },
        );

        let result = match self.build_updater(&app) {
            Ok(updater) => updater.check().await,
            Err(err) => Err(err),
        };
        *self.check_in_flight.lock().unwrap() = false;

        match result {
            Ok(Some(update)) => {
                let status = UpdateStatus {
                    state: UpdateState::Available,
                    version: Some(update.version),
                    percent: None,
                    message: None,
                };
                self.set_status(&app, status.clone());
                status
            }
            Ok(None) => {
                let status = UpdateStatus {
                    state: UpdateState::NotAvailable,
                    ..empty()
                };
                self.set_status(&app, status.clone());
                status
            }
            Err(err) => self.fail(&app, &err.to_string()),
        }
    }

    pub async fn download(&self, app: AppHandle) -> UpdateStatus {
        if tauri::is_dev() {
            return self.snapshot();
        }
        if *self.download_in_flight.lock().unwrap() {
            return self.snapshot();
        }
        {
            let cur = self.status.lock().unwrap().state;
            if matches!(cur, UpdateState::Downloading | UpdateState::Downloaded) {
                return self.snapshot();
            }
            if cur != UpdateState::Available {
                return self.snapshot();
            }
        }
        *self.download_in_flight.lock().unwrap() = true;
        let version = self.status.lock().unwrap().version.clone();
        self.set_status(
            &app,
            UpdateStatus {
                state: UpdateState::Downloading,
                percent: Some(0),
                version: version.clone(),
                message: None,
            },
        );

        let updater = match self.build_updater(&app) {
            Ok(u) => u,
            Err(err) => return self.fail(&app, &err.to_string()),
        };
        let found = match updater.check().await {
            Ok(Some(u)) => u,
            Ok(None) => return self.fail(&app, "更新源没有返回可下载的新版本"),
            Err(err) => return self.fail(&app, &err.to_string()),
        };

        let app_for_cb = app.clone();
        let version_for_cb = version.clone();
        let mut downloaded: u64 = 0;
        let mut last_percent: u8 = 0;
        let bytes = found
            .download(
                |chunk_len, total| {
                    downloaded += chunk_len as u64;
                    if let Some(total) = total {
                        if total > 0 {
                            let percent =
                                ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 99.0) as u8;
                            if percent != last_percent {
                                last_percent = percent;
                                let _ = app_for_cb.emit(
                                    EV_UPDATE_STATUS,
                                    UpdateStatus {
                                        state: UpdateState::Downloading,
                                        percent: Some(percent),
                                        version: version_for_cb.clone(),
                                        message: None,
                                    },
                                );
                            }
                        }
                    }
                },
                || {},
            )
            .await;

        match bytes {
            Ok(bytes) => {
                // 落盘到缓存目录，随后释放内存中的下载缓冲
                let saved: Result<PathBuf, String> = (|| {
                    let dir = app
                        .path()
                        .app_cache_dir()
                        .map_err(|e| e.to_string())?
                        .join("updates");
                    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    let file = dir.join(format!(
                        "pending-{}.bin",
                        version.clone().unwrap_or_else(|| "update".into())
                    ));
                    std::fs::write(&file, &bytes).map_err(|e| e.to_string())?;
                    Ok(file)
                })();
                drop(bytes);
                match saved {
                    Ok(file) => {
                        *self.pending_file.lock().unwrap() = Some(file);
                        *self.download_in_flight.lock().unwrap() = false;
                        let status = UpdateStatus {
                            state: UpdateState::Downloaded,
                            percent: Some(100),
                            version,
                            message: None,
                        };
                        self.set_status(&app, status.clone());
                        status
                    }
                    Err(e) => self.fail(&app, &format!("写入更新包缓存失败：{e}")),
                }
            }
            Err(err) => self.fail(&app, &err.to_string()),
        }
    }

    /// 安装已下载的更新包。Windows 成功时插件会启动安装器并退出本进程。
    pub async fn install(&self, app: AppHandle) -> UpdateStatus {
        if tauri::is_dev() {
            let status = UpdateStatus {
                state: UpdateState::DevMode,
                message: Some("当前为开发版，不安装更新".into()),
                ..empty()
            };
            self.set_status(&app, status.clone());
            return status;
        }
        if *self.install_in_flight.lock().unwrap() {
            return self.snapshot();
        }
        if self.status.lock().unwrap().state != UpdateState::Downloaded {
            return self.snapshot();
        }
        *self.install_in_flight.lock().unwrap() = true;

        let pending = self.pending_file.lock().unwrap().clone();
        let Some(file) = pending else {
            *self.install_in_flight.lock().unwrap() = false;
            return self.fail(&app, "更新包缓存不存在，请重新下载");
        };
        let bytes = match std::fs::read(&file) {
            Ok(b) => b,
            Err(e) => {
                *self.install_in_flight.lock().unwrap() = false;
                return self.fail(&app, &format!("读取更新包失败：{e}"));
            }
        };
        let updater = match self.build_updater(&app) {
            Ok(u) => u,
            Err(err) => {
                *self.install_in_flight.lock().unwrap() = false;
                return self.fail(&app, &err.to_string());
            }
        };
        let found = match updater.check().await {
            Ok(Some(u)) => u,
            _ => {
                *self.install_in_flight.lock().unwrap() = false;
                return self.fail(&app, "更新源不可用，无法安装");
            }
        };
        // install 内部会重验签名；返回 Err 才是失败（Windows 成功会直接退出进程）
        match found.install(&bytes) {
            Ok(()) => {
                let _ = std::fs::remove_file(&file);
                self.snapshot()
            }
            Err(err) => {
                *self.install_in_flight.lock().unwrap() = false;
                self.fail(&app, &err.to_string())
            }
        }
    }

    fn fail(&self, app: &AppHandle, detail: &str) -> UpdateStatus {
        *self.check_in_flight.lock().unwrap() = false;
        *self.download_in_flight.lock().unwrap() = false;
        *self.install_in_flight.lock().unwrap() = false;
        log::error!("更新失败：{detail}");
        let status = UpdateStatus {
            state: UpdateState::Error,
            message: Some(friendly_error(detail)),
            ..empty()
        };
        self.set_status(app, status.clone());
        status
    }
}

fn empty() -> UpdateStatus {
    UpdateStatus {
        state: UpdateState::Idle,
        version: None,
        percent: None,
        message: None,
    }
}

/// 把插件/网络层交回的内部错误翻译成人话（原文已完整写进日志），口径对齐 shared/updateError.ts
fn friendly_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("endpoints") {
        return "本机缺少更新源配置，自动更新不可用。请用安装包装一遍，或到 GitHub Releases 页手动下载。".into();
    }
    if lower.contains("signature") || lower.contains("minisign") || lower.contains("pubkey") {
        return "更新包签名校验失败，已取消安装。请到 GitHub Releases 页重新下载安装包。".into();
    }
    if lower.contains("error sending request")
        || lower.contains("connection")
        || lower.contains("timed out")
        || lower.contains("dns")
        || lower.contains("tls")
        || lower.contains("network")
        || lower.contains("proxy")
        || lower.contains("reqwest")
    {
        return "连不上更新服务器（GitHub），本机照片与标签不受影响。可稍后点「重试」；若这台电脑必须经代理上网，请到「常规」分区填代理地址。".into();
    }
    let detail: String = raw.chars().take(160).collect();
    format!("更新没有成功：{detail}。可点「重试」再查一次。")
}

mod events;
mod ipc;
mod paths;
mod services;
mod shared;
mod state;

use std::sync::atomic::Ordering;

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WindowEvent,
};

use crate::events::{EV_THUMB_READY, EV_WINDOW_MAXIMIZED};
use crate::paths::{warn_legacy, AppPaths};
use crate::state::AppState;

/// 把主窗口从托盘/最小化状态拉回前台（单实例二次启动、托盘左键共用同一动作）。
fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// 托盘图标：必须把结果存进 AppState，TrayIcon 是 RAII 资源，drop 掉图标会从任务栏消失
fn setup_tray(app: &tauri::App, state: &AppState) -> Result<(), Box<dyn std::error::Error>> {
    let quit_item = MenuItem::with_id(
        app,
        "quit",
        "退出 图片管家（PhotoTagManager）",
        true,
        None::<&str>,
    )?;
    let tray_menu = Menu::with_items(app, &[&quit_item])?;
    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or("缺少默认窗口图标")?;

    let tray = TrayIconBuilder::with_id("main-tray")
        .icon(icon)
        .tooltip("图片管家")
        .menu(&tray_menu)
        // 左键只负责唤回窗口，菜单走右键，避免误触
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            if event.id.as_ref() == "quit" {
                app.exit(0);
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    state.set_tray(tray);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // 单实例：与 Electron 的 requestSingleInstanceLock 对齐，二次启动只唤醒已开窗口
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            show_main_window(app);
        }))
        // 日志插件替代 electron-log（默认落 LocalAppData/<identifier>/logs，与配置分离）
        .plugin(tauri_plugin_log::Builder::new().build())
        // 对话框与系统打开：只由 Rust command 调用，前端不直接持有插件权限
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        // 自动更新：订阅/下载/安装全部走自有 command，插件只在 Rust 侧使用
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // 目录布局：Roaming 存配置，LocalAppData 存缓存（缩略图/日志/更新包），
            // 避免 Roaming 被 OneDrive / 域策略同步几百 MB 缓存
            let user_data = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from("photo-tag-manager"));
            let cache = app
                .path()
                .app_cache_dir()
                .unwrap_or_else(|_| user_data.join("cache"));

            // 首次启动从 Electron 时代目录补齐缺失配置（只复制不删；遗留大写目录只告警）
            if let Some(parent) = user_data.parent() {
                warn_legacy(&user_data, &parent.join("photo-tag-manager"));
                let upper = parent.join("PhotoTagManager");
                if upper.exists() && upper != user_data {
                    log::warn!(
                        "检测到遗留数据目录 {}（大写形式），只告警不合并；当前使用 {}",
                        upper.display(),
                        user_data.display()
                    );
                }
            }

            let state = AppState::with_paths(AppPaths::new(user_data, cache));

            // 缩略图生成完成后经事件回推前端（替代原 Electron 的 thumb:ready 主动推送）
            let emit_handle = app.handle().clone();
            state.thumbs.set_on_ready(move |thumb| {
                let _ = emit_handle.emit(EV_THUMB_READY, thumb);
            });

            // 启动即应用「常规」里保存的代理（只作用于 Rust 侧外网请求：更新/下载）
            if let Some(ui) = state.prefs.get().ui {
                state.updater.set_proxy_rules(&ui.proxy_rules);
            }

            // 启动时清理超限缩略图缓存（后台，不阻塞首屏）
            let thumbs_cleanup = state.thumbs.clone();
            tauri::async_runtime::spawn_blocking(move || thumbs_cleanup.evict_if_overflow());

            app.manage(state);

            let state_ref = app.state::<AppState>();
            setup_tray(app, &state_ref)?;
            Ok(())
        })
        .invoke_handler(ipc::build_handler())
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    // 关闭即收进托盘；真正退出走托盘菜单。与 Electron 主进程既有语义一致
                    let _ = window.hide();
                    api.prevent_close();
                }
                WindowEvent::Resized(_) => {
                    // 自绘标题栏的最大化按钮要跟着换图标：拖边、Win+↑、双击标题栏都要覆盖
                    let app = window.app_handle();
                    if let Some(state) = app.try_state::<AppState>() {
                        let now = window.is_maximized().unwrap_or(false);
                        let prev = state.maximized.swap(now, Ordering::Relaxed);
                        if prev != now {
                            let _ = window.emit(EV_WINDOW_MAXIMIZED, now);
                        }
                    }
                }
                _ => {}
            }
        })
        .run(tauri::generate_context!())
        .expect("启动 PhotoTagManager 失败");
}

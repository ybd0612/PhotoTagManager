// release 下不额外弹出控制台窗口（与 Electron 的 GUI 进程体验对齐）
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    photo_tag_manager_lib::run()
}

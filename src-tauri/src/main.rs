//! main.rs —— Q账房 Tauri 入口（单实例守卫 + 模块装配）

#![windows_subsystem = "windows"]

mod commands;
mod state;

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64};
use std::sync::{Arc, Condvar, Mutex};

use qqwallet_core::engine::Manager;
use qqwallet_core::store::Store;
use tauri::Manager as TauriManager;

use state::AppState;

fn single_instance_guard(base: &std::path::Path) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(base);
    let f = std::fs::OpenOptions::new().create(true).read(true).write(true).open(base.join("app.lock")).ok()?;
    f.try_lock().ok().map(|()| f)
}

fn main() {
    let store = Arc::new(Store::new(None));
    let Some(_lock) = single_instance_guard(&store.base) else {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Info)
            .set_title("Q账房 · 已在运行")
            .set_description("Q账房 已经在运行了。\n\n请到任务栏右下角的托盘图标上点一下，就能把窗口叫出来。")
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
        return;
    };
    let app_state = AppState {
        mgr: Arc::new(Manager::new(store)),
        quit_flag: Arc::new(AtomicBool::new(false)),
        login_gen: Arc::new(AtomicU64::new(0)),
        query_running: Arc::new(AtomicBool::new(false)),
        last_keepalive_ts: Arc::new(AtomicI64::new(0)),
        keepalive_cv: Arc::new((Mutex::new(0), Condvar::new())),
    };

    tauri::Builder::default()
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap, commands::account_detail, commands::account_chart, commands::query_all,
            commands::query_one, commands::query_issues, commands::cancel_query,
            commands::remove_account, commands::update_account, commands::save_config,
            commands::open_data_dir, commands::clear_cache, commands::export_data,
            commands::import_data, commands::start_qr_login, commands::cancel_qr_login,
        ])
        .setup(|app| {
            if qqwallet_core::store::is_test_edition() {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.set_title("Q账房 · Q币与信用度统计（测试版）");
                }
            }
            state::setup_tray(app.handle().clone())?;
            state::setup_window_close(app.handle().clone());
            state::spawn_keepalive_loop(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Q账房启动失败");
}

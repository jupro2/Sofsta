mod autostart;
mod commands;
mod config;
mod desktop;
mod desktop_native;
mod installed_apps;
mod launcher;
mod processes;
mod runtime;

use std::env;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let login = env::args().any(|arg| arg == "--login" || arg == "--silent");
    let Some(instance) = desktop::Instance::acquire(login).expect("无法初始化 Sofsta 单实例")
    else {
        return;
    };

    // 正常模式：显示 GUI
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| desktop::setup(app.handle(), instance, login))
        .invoke_handler(tauri::generate_handler![
            // 配置
            commands::get_config,
            commands::set_exit_delay,
            commands::set_auto_start,
            desktop::desktop_session,
            desktop::desktop_actions,
            desktop::keep_desktop_open,
            desktop::watch_desktop_fullscreen,
            desktop::exit_desktop,
            desktop::refresh_tray,
            desktop::set_desktop_preferences,
            desktop::list_config_backups,
            desktop::restore_config_backup,
            desktop_native::fullscreen_on_panel_monitor,
            desktop_native::get_app_icon,
            // 模式管理
            commands::add_mode,
            commands::update_mode,
            commands::remove_mode,
            commands::set_mode_auto_start,
            // 程序管理
            commands::add_app_to_mode,
            commands::get_installed_apps,
            commands::remove_app,
            commands::toggle_app,
            commands::update_delay,
            // 启动
            commands::launch_mode,
            commands::switch_mode,
            commands::get_runtime_status,
            commands::launch_app_now,
            commands::pick_executable,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

pub mod commands;
pub mod database;
pub mod security;
pub mod services;

use std::sync::Arc;
use tokio::sync::Mutex;

use database::Database;
use services::download_manager::DownloadManager;

pub struct AppState {
    pub db: Arc<Mutex<Database>>,
    pub download_manager: Arc<Mutex<DownloadManager>>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    env_logger::init();

    let db = match Database::new() {
        Ok(db) => Arc::new(Mutex::new(db)),
        Err(e) => {
            log::error!("Failed to initialize SQLite database: {e}");
            panic!("Failed to initialize database: {e}");
        }
    };

    let download_manager = Arc::new(Mutex::new(DownloadManager::new()));

    // Handles captured by the setup and exit hooks.
    let dm_for_setup = download_manager.clone();
    let db_for_setup = db.clone();
    let dm_for_exit = download_manager.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            db: db.clone(),
            download_manager: download_manager.clone(),
        })
        .setup(move |app| {
            // Restore the persisted download queue and auto-start any queued jobs.
            let app_handle = app.handle().clone();
            let dm = dm_for_setup.clone();
            let db2 = db_for_setup.clone();
            tauri::async_runtime::spawn(async move {
                DownloadManager::restore_queue(&dm, &db2, &app_handle).await;
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Video commands
            commands::video::get_video_info,
            commands::video::get_playlist_info,
            // Download commands
            commands::download::start_download,
            commands::download::cancel_download,
            commands::download::pause_download,
            commands::download::resume_download,
            commands::download::retry_download,
            commands::download::remove_job,
            commands::download::clear_finished,
            commands::download::get_queue,
            // History commands
            commands::history::get_history,
            commands::history::delete_history_item,
            commands::history::clear_history,
            // Settings commands
            commands::settings::get_settings,
            commands::settings::save_settings,
            // System commands
            commands::system::open_folder,
            commands::system::check_binaries,
            commands::system::select_folder,
            commands::system::select_cookie_file,
            // Setup commands
            commands::setup::check_setup,
            commands::setup::download_ytdlp,
            commands::setup::download_ffmpeg,
            // Updater commands
            commands::updater::check_app_update,
            commands::updater::check_ytdlp_update,
            commands::updater::open_release_page,
            commands::updater::update_ytdlp,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |_app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                tauri::async_runtime::block_on(DownloadManager::shutdown_all(dm_for_exit.clone()));
            }
        });
}

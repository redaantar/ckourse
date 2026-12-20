mod commands;
mod db;
mod drive_protocol;
mod google;
mod parser;
mod playback;
mod remote;
mod remote_protocol;
mod search;
mod stream_cache;
mod subtitle;
mod video_protocol;

use db::DbState;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol(video_protocol::SCHEME, video_protocol::handle)
        .register_asynchronous_uri_scheme_protocol(drive_protocol::SCHEME, drive_protocol::handle)
        .register_asynchronous_uri_scheme_protocol(remote_protocol::SCHEME, remote_protocol::handle)
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .expect("failed to resolve app data dir");

            let conn = db::init_db(&app_data_dir).expect("failed to initialize database");

            // Warm the Google credentials cache from SQLite so auth works without
            // touching the keychain.
            if let (Ok(Some(id)), Ok(Some(secret)), Ok(Some(key))) = (
                db::get_setting(&conn, "google_drive_client_id"),
                db::get_setting(&conn, "google_drive_client_secret"),
                db::get_setting(&conn, "google_drive_api_key"),
            ) {
                if !id.is_empty() && !secret.is_empty() && !key.is_empty() {
                    google::init_credentials(id, secret, key);
                }
            }

            // Warm the saved-server cache the same way: the `srv://` protocol
            // handler resolves servers without access to managed state.
            let servers = db::get_servers(&conn).unwrap_or_default();

            app.manage(DbState {
                conn: std::sync::Mutex::new(conn),
            });

            remote::init(app.handle().clone(), servers);

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            playback::prepare_local_video,
            playback::cancel_local_video_preparation,
            commands::parse_course_folder,
            commands::import_course,
            commands::get_courses,
            commands::get_course,
            commands::get_course_detail,
            commands::toggle_lesson_completed,
            commands::set_last_watched,
            commands::save_lesson_position,
            commands::update_course,
            commands::reset_course_progress,
            commands::delete_course,
            commands::get_all_notes,
            commands::get_course_notes,
            commands::add_note,
            commands::update_note,
            commands::delete_note,
            commands::update_lesson_duration,
            commands::get_lesson_subtitles,
            commands::get_subtitle_vtt,
            commands::read_resource,
            commands::open_resource,
            commands::toggle_bookmark,
            commands::toggle_favorite,
            commands::get_bookmarked_courses,
            commands::get_all_favorites,
            commands::get_dashboard_stats,
            commands::get_progress_data,
            commands::delete_all_data,
            commands::get_all_settings,
            commands::set_setting,
            commands::get_library_stats,
            commands::get_custom_categories,
            commands::add_custom_category,
            commands::delete_custom_category,
            commands::search_content,
            commands::drive_set_credentials,
            commands::drive_credentials_status,
            commands::drive_clear_credentials,
            commands::drive_connect,
            commands::drive_access_token,
            commands::drive_pick_folder,
            commands::parse_drive_folder,
            commands::drive_auth_status,
            commands::drive_disconnect,
            commands::drive_playback_diagnostics,
            commands::drive_acknowledge_abuse,
            commands::get_servers,
            commands::save_server,
            commands::delete_server,
            commands::count_server_courses,
            commands::test_server,
            commands::browse_server,
            commands::parse_server_folder,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

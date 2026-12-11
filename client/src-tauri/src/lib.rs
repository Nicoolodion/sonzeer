//! Sonzeer client entry point.
//!
//! The Rust core owns auth, SSE, covers and playback. The Svelte layer is a
//! view over this state and never receives a credential.

mod api;
mod audio;
mod commands;
mod config;
mod error;
#[cfg(target_os = "android")]
mod mobile_media;
mod platform;
mod state;
mod store;

use tauri::Manager;

fn init_logging(app: &tauri::AppHandle) {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;

    let dirs = match crate::config::AppDirs::resolve(app) {
        Ok(dirs) => dirs,
        Err(_) => {
            tracing_subscriber::fmt()
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| "info".into()),
                )
                .init();
            return;
        }
    };
    let appender = tracing_appender::rolling::daily(&dirs.logs, "sonzeer-client.log");
    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(appender)
        .with_ansi(false);
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sonzeer_core=debug".into()),
        )
        .with(file_layer)
        .with(tracing_subscriber::fmt::layer())
        .init();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        "Sonzeer client starting"
    );
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_notification::init())
        // No-op on desktop; Android/iOS lock-screen controls.
        .plugin(tauri_plugin_media_session::init());

    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));

    // window-state is a desktop-only crate (empty on Android/iOS).
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_window_state::Builder::default().build());

    builder
        .setup(|app| {
            let handle = app.handle().clone();
            init_logging(&handle);
            let state = crate::state::AppState::new(&handle)?;
            app.manage(state);
            platform::deep_link::register(&handle);
            #[cfg(target_os = "android")]
            mobile_media::install(&handle);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::api::api_request,
            commands::auth::auth_connect,
            commands::auth::auth_login,
            commands::auth::auth_register,
            commands::auth::auth_status,
            commands::auth::auth_me,
            commands::auth::auth_logout,
            commands::auth::auth_change_password,
            commands::profiles::profile_list,
            commands::profiles::profile_active,
            commands::profiles::profile_switch,
            commands::profiles::profile_rename,
            commands::profiles::profile_update_url,
            commands::profiles::profile_remove,
            commands::prefs::prefs_get,
            commands::prefs::prefs_set,
            commands::prefs::cache_stats,
            commands::prefs::cache_clear_covers,
            commands::covers::cover_cache,
            commands::covers::cover_prefetch,
            commands::player::player_snapshot,
            commands::player::player_set_queue,
            commands::player::player_enqueue,
            commands::player::player_play_next,
            commands::player::player_next,
            commands::player::player_previous,
            commands::player::player_jump,
            commands::player::player_toggle_shuffle,
            commands::player::player_set_repeat,
            commands::player::player_remove,
            commands::player::player_move,
            commands::player::player_clear,
            commands::player::player_play,
            commands::player::player_pause,
            commands::player::player_toggle,
            commands::player::player_seek,
            commands::player::player_set_volume,
            commands::player::player_stop,
            commands::player::player_set_quality,
            commands::player::player_set_fade,
            commands::player::player_audio_devices,
            commands::playlists::playlist_reorder,
            commands::spotify::spotify_open_authorize,
            commands::app::app_info,
            commands::app::app_diagnostics,
            commands::system::open_external,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Sonzeer");
}

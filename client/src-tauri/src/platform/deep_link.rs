//! `sonzeer://` deep links. On desktop Tauri registers the scheme; the Spotify
//! flow still polls `/spotify/status` because AppImage cannot rely on it.

use tauri::AppHandle;

#[cfg(desktop)]
pub fn register(app: &AppHandle) {
    use tauri::Emitter;
    use tauri_plugin_deep_link::DeepLinkExt;

    if let Err(error) = app.deep_link().register("sonzeer") {
        tracing::debug!(%error, "deep link registration failed");
    }
    let handle = app.clone();
    app.deep_link().on_open_url(move |event| {
        for url in event.urls() {
            if url.scheme() == "sonzeer" {
                let _ = handle.emit("app:deep_link", url.to_string());
            }
        }
    });
}

#[cfg(not(desktop))]
pub fn register(_app: &AppHandle) {}

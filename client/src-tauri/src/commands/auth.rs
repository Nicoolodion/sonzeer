//! Connect, login, register, logout and session restore.

use std::sync::Arc;

use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use sonzeer_core::api::{auth_manager, ApiClient, ConnectResponse};
use sonzeer_core::auth::{AuthUser, TokenResponse};
use sonzeer_core::error::ApiError;
use sonzeer_core::profiles::{
    normalize_base_url, secret_key, Profile, ProfileUser, SECRET_INSTANCE_PASSWORD,
    SECRET_REFRESH_TOKEN,
};
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

use crate::api::sse;
use crate::state::{AppState, Session};

#[derive(Debug, Serialize)]
pub struct SessionView {
    pub authenticated: bool,
    pub profile: Option<Profile>,
    pub user: Option<AuthUser>,
    pub error: Option<ApiError>,
}

fn view(profile: Option<Profile>, user: Option<AuthUser>, error: Option<ApiError>) -> SessionView {
    let authenticated = error.is_none() && user.is_some();
    SessionView {
        authenticated,
        profile,
        user,
        error,
    }
}

fn profile_user(user: &AuthUser) -> ProfileUser {
    ProfileUser {
        id: user.id.clone(),
        username: user.username.clone(),
        display_name: user.display_name.clone(),
        email: user.email.clone(),
        role: user.role.clone(),
    }
}

fn server_name_from_url(base_url: &str) -> String {
    base_url
        .split("://")
        .nth(1)
        .unwrap_or(base_url)
        .split('/')
        .next()
        .unwrap_or(base_url)
        .to_string()
}

async fn make_client(
    state: &AppState,
    base_url: &str,
    profile_id: &str,
    instance_password: Option<String>,
) -> (Arc<ApiClient>, Arc<sonzeer_core::auth::AuthManager>) {
    let auth = auth_manager(
        state.http.clone(),
        base_url,
        profile_id,
        state.secure.clone(),
    );
    let client = ApiClient::new(state.http.clone(), base_url, auth.clone());
    if let Some(password) = instance_password {
        client.set_instance_password(Some(password)).await;
    }
    (Arc::new(client), auth)
}

pub(crate) async fn probe_server(client: &ApiClient) -> Option<(String, String)> {
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        client.request("GET", "/api/v1/info", None, None),
    )
    .await;
    match response {
        Ok(Ok(response)) => {
            let name = response.body.get("name")?.as_str()?.to_string();
            let version = response.body.get("version")?.as_str()?.to_string();
            Some((name, version))
        }
        Ok(Err(error)) => {
            tracing::debug!(%error, "cannot refresh server name and version");
            None
        }
        Err(_) => {
            tracing::debug!("server name and version probe timed out");
            None
        }
    }
}

/// Reuse the instance password saved with an existing profile pointing at the
/// same server. After a restart the login form cannot know it, but the keyring
/// can, and the server requires it on login/register.
async fn existing_instance_password(state: &AppState, base_url: &str) -> Option<String> {
    let profile_id = {
        let store = state.profiles.lock().await;
        store
            .profiles()
            .iter()
            .find(|profile| profile.base_url == base_url && profile.remember_instance_password)
            .map(|profile| profile.id.clone())
    };
    let profile_id = profile_id?;
    state
        .secure
        .get(&secret_key(&profile_id, SECRET_INSTANCE_PASSWORD))
        .await
        .ok()
        .flatten()
}

async fn remember_instance_password(
    state: &AppState,
    profile_id: &str,
    password: Option<&str>,
    remember: bool,
) -> Result<(), ApiError> {
    let key = secret_key(profile_id, SECRET_INSTANCE_PASSWORD);
    if remember {
        if let Some(password) = password {
            state
                .secure
                .set(&key, password)
                .await
                .map_err(|e| ApiError::new(0, "store_error", "Secure storage", e.to_string()))?;
        }
    } else {
        let _ = state.secure.delete(&key).await;
    }
    Ok(())
}

async fn install_session(
    app: &AppHandle,
    state: &AppState,
    profile: Profile,
    client: Arc<ApiClient>,
    auth: Arc<sonzeer_core::auth::AuthManager>,
    tokens: &TokenResponse,
) -> Result<SessionView, ApiError> {
    let mut profile = profile;
    if let Some(user) = &tokens.user {
        profile.user = Some(profile_user(user));
        profile.role = user.role.clone();
    }
    profile.last_used_at = Some(Utc::now());

    {
        let mut store = state.profiles.lock().await;
        store
            .upsert(profile.clone())
            .map_err(|e| ApiError::new(0, "profile_store_error", "Profiles", e.to_string()))?;
        store
            .set_active(&profile.id)
            .map_err(|e| ApiError::new(0, "profile_store_error", "Profiles", e.to_string()))?;
    }
    {
        let mut prefs = state.prefs.lock().await;
        prefs.active_profile = Some(profile.id.clone());
        if let Err(error) = prefs.save(&state.dirs.config) {
            tracing::warn!(%error, "cannot save preferences");
        }
    }

    let session = Arc::new(Session {
        profile: profile.clone(),
        client: client.clone(),
        auth: auth.clone(),
    });
    state.set_session(Some(session.clone())).await;

    let prefs = state.prefs.lock().await.clone();
    if let Err(error) = state
        .player
        .attach_session(app, &client, &state.streaming, &prefs)
    {
        tracing::warn!(%error, "cannot attach audio player");
    }
    sse::start(app.clone(), state, session).await;
    let _ = app.emit(
        "profile:changed",
        serde_json::json!({ "profile_id": profile.id }),
    );
    Ok(view(Some(profile), tokens.user.clone(), None))
}

#[tauri::command]
pub async fn auth_connect(
    state: State<'_, AppState>,
    base_url: String,
    instance_password: Option<String>,
) -> Result<ConnectResponse, ApiError> {
    let base_url = normalize_base_url(&base_url).map_err(ApiError::validation)?;
    let profile_id = "connect-probe";
    let (client, _auth) = make_client(&state, &base_url, profile_id, instance_password).await;
    client.connect().await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn auth_login(
    app: AppHandle,
    state: State<'_, AppState>,
    base_url: String,
    username: String,
    password: String,
    instance_password: Option<String>,
    remember_password: bool,
    server_name: Option<String>,
    server_version: Option<String>,
) -> Result<SessionView, ApiError> {
    let base_url = normalize_base_url(&base_url).map_err(ApiError::validation)?;
    let profile_id = Uuid::now_v7().to_string();
    let instance_password = match instance_password {
        Some(password) => Some(password),
        None => existing_instance_password(&state, &base_url).await,
    };
    let (client, auth) =
        make_client(&state, &base_url, &profile_id, instance_password.clone()).await;
    let tokens = client.login(&username, &password).await?;
    auth.set_session(tokens.clone()).await?;
    remember_instance_password(
        &state,
        &profile_id,
        instance_password.as_deref(),
        remember_password,
    )
    .await?;

    let profile = Profile {
        id: profile_id.clone(),
        base_url: base_url.clone(),
        server_name: server_name.unwrap_or_else(|| server_name_from_url(&base_url)),
        server_version,
        user: tokens.user.as_ref().map(profile_user),
        role: tokens
            .user
            .as_ref()
            .map(|u| u.role.clone())
            .unwrap_or_else(|| "user".to_string()),
        last_used_at: Some(Utc::now()),
        remember_instance_password: remember_password,
    };
    install_session(&app, &state, profile, client, auth, &tokens).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn auth_register(
    app: AppHandle,
    state: State<'_, AppState>,
    base_url: String,
    username: String,
    password: String,
    display_name: Option<String>,
    email: Option<String>,
    instance_password: Option<String>,
    remember_password: bool,
    server_name: Option<String>,
    server_version: Option<String>,
) -> Result<SessionView, ApiError> {
    let base_url = normalize_base_url(&base_url).map_err(ApiError::validation)?;
    let profile_id = Uuid::now_v7().to_string();
    let instance_password = match instance_password {
        Some(password) => Some(password),
        None => existing_instance_password(&state, &base_url).await,
    };
    let (client, auth) =
        make_client(&state, &base_url, &profile_id, instance_password.clone()).await;
    let tokens = client
        .register(
            &username,
            &password,
            display_name.as_deref(),
            email.as_deref(),
        )
        .await?;
    auth.set_session(tokens.clone()).await?;
    remember_instance_password(
        &state,
        &profile_id,
        instance_password.as_deref(),
        remember_password,
    )
    .await?;

    let profile = Profile {
        id: profile_id.clone(),
        base_url: base_url.clone(),
        server_name: server_name.unwrap_or_else(|| server_name_from_url(&base_url)),
        server_version,
        user: tokens.user.as_ref().map(profile_user),
        role: tokens
            .user
            .as_ref()
            .map(|u| u.role.clone())
            .unwrap_or_else(|| "user".to_string()),
        last_used_at: Some(Utc::now()),
        remember_instance_password: remember_password,
    };
    install_session(&app, &state, profile, client, auth, &tokens).await
}

/// Restore the last profile, refreshing the stored session.
pub async fn restore_active(app: &AppHandle, state: &AppState) -> SessionView {
    let (profile, instance_password) = {
        let store = state.profiles.lock().await;
        let Some(profile) = store.active().cloned() else {
            return view(None, None, None);
        };
        let password = if profile.remember_instance_password {
            state
                .secure
                .get(&secret_key(&profile.id, SECRET_INSTANCE_PASSWORD))
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        (profile, password)
    };

    let (client, auth) =
        make_client(state, &profile.base_url, &profile.id, instance_password).await;
    match auth.bootstrap().await {
        Ok(user) => {
            let server = probe_server(&client).await;
            let mut profile = profile;
            if let Some((name, version)) = &server {
                profile.server_name = name.clone();
                profile.server_version = Some(version.clone());
            }
            let updated = {
                let mut store = state.profiles.lock().await;
                store.find(&profile.id).cloned().map(|existing| {
                    let mut updated = existing;
                    updated.user = Some(profile_user(&user));
                    updated.role = user.role.clone();
                    updated.last_used_at = Some(Utc::now());
                    if let Some((name, version)) = &server {
                        updated.server_name = name.clone();
                        updated.server_version = Some(version.clone());
                    }
                    let _ = store.upsert(updated.clone());
                    let _ = store.set_active(&profile.id);
                    updated
                })
            };
            if let Some(updated) = updated {
                let session = Arc::new(Session {
                    profile: updated.clone(),
                    client: client.clone(),
                    auth: auth.clone(),
                });
                state.set_session(Some(session.clone())).await;
                let prefs = state.prefs.lock().await.clone();
                if let Err(error) =
                    state
                        .player
                        .attach_session(app, &client, &state.streaming, &prefs)
                {
                    tracing::warn!(%error, "cannot attach audio player");
                }
                sse::start(app.clone(), state, session).await;
                return view(Some(updated), Some(user), None);
            }
            view(Some(profile), Some(user), None)
        }
        Err(error) => view(Some(profile), None, Some(error)),
    }
}

#[tauri::command]
pub async fn auth_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SessionView, ApiError> {
    if let Some(session) = state.session().await {
        if let Some(user) = session.auth.user().await {
            let profile = match probe_server(&session.client).await {
                Some((name, version))
                    if session.profile.server_name != name
                        || session.profile.server_version.as_deref() != Some(version.as_str()) =>
                {
                    let mut profile = session.profile.clone();
                    profile.server_name = name;
                    profile.server_version = Some(version);
                    {
                        let mut store = state.profiles.lock().await;
                        let _ = store.upsert(profile.clone());
                    }
                    let refreshed = Arc::new(Session {
                        profile: profile.clone(),
                        client: session.client.clone(),
                        auth: session.auth.clone(),
                    });
                    state.set_session(Some(refreshed)).await;
                    profile
                }
                _ => session.profile.clone(),
            };
            return Ok(view(Some(profile), Some(user), None));
        }
    }
    Ok(restore_active(&app, &state).await)
}

#[tauri::command]
pub async fn auth_me(state: State<'_, AppState>) -> Result<Value, ApiError> {
    let session = state.require_session().await?;
    if let Some(user) = session.auth.user().await {
        return serde_json::to_value(user).map_err(crate::error::internal);
    }
    let response = session
        .client
        .request("GET", "/api/v1/auth/me", None, None)
        .await?;
    Ok(response.body)
}

#[tauri::command]
pub async fn auth_logout(app: AppHandle, state: State<'_, AppState>) -> Result<(), ApiError> {
    sse::stop(&state).await;
    state.player.detach();
    if let Some(session) = state.session().await {
        let _ = session.client.logout().await;
        let _ = session.auth.clear_all().await;
    }
    state.set_session(None).await;
    let _ = app.emit("auth:logged_out", serde_json::json!({}));
    Ok(())
}

#[tauri::command]
pub async fn auth_change_password(
    app: AppHandle,
    state: State<'_, AppState>,
    current_password: String,
    new_password: String,
) -> Result<Value, ApiError> {
    let session = state.require_session().await?;
    let response = session
        .client
        .request(
            "POST",
            "/api/v1/auth/password",
            None,
            Some(&serde_json::json!({
                "current_password": current_password,
                "new_password": new_password,
            })),
        )
        .await?;
    sse::stop(&state).await;
    state.player.detach();
    let _ = session.auth.clear_all().await;
    state.set_session(None).await;
    let _ = app.emit(
        "auth:expired",
        serde_json::json!({ "profile_id": session.profile.id }),
    );
    Ok(response.body)
}

/// Delete secrets for a removed profile.
pub async fn forget_secrets(state: &AppState, profile_id: &str) {
    for name in [SECRET_REFRESH_TOKEN, SECRET_INSTANCE_PASSWORD] {
        let _ = state.secure.delete(&secret_key(profile_id, name)).await;
    }
}

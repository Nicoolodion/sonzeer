//! Sonzeer server entrypoint: serve | worker | migrate | admin | doctor.
//!
//! Some helpers are part of the documented provider/provider-surface but not
//! exercised by the built-in jobs yet (e.g. optional fingerprinting); keep
//! them compiled so the contract stays stable between releases.
#![allow(dead_code)]

mod acquisition;
mod admin;
mod app;
mod audit;
mod auth;
mod catalog;
mod config;
mod error;
mod fuzzy;
mod jobs;
mod library;
mod lyrics;
mod openapi;
mod playlists;
mod previews;
mod rate_limit;
mod spotify;
mod state;
mod storage;
mod streaming;
mod telemetry;
mod web;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

use crate::auth::password::hash_password;
use crate::config::Config;
use crate::state::AppState;
use crate::storage::LocalStorage;

#[derive(Parser)]
#[command(name = "sonzeer", version, about = "Sonzeer music server")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the HTTP API and (by default) the worker pool.
    Serve {
        /// api | worker | all
        #[arg(long, default_value = "all")]
        role: String,
    },
    /// Run workers only.
    Worker,
    /// Apply database migrations.
    Migrate,
    /// Administrative utilities.
    Admin {
        #[command(subcommand)]
        command: AdminCommand,
    },
    /// Check configuration, database, storage and external tools.
    Doctor,
    /// Print the OpenAPI document and exit.
    Openapi,
}

#[derive(Subcommand)]
enum AdminCommand {
    /// Hash a password with argon2id.
    HashPassword {
        /// Password on the command line (avoid in shared shells).
        #[arg(long)]
        password: Option<String>,
    },
    /// Create an administrator account.
    Create {
        #[arg(long)]
        username: String,
        #[arg(long)]
        password: Option<String>,
        #[arg(long, default_value = "admin")]
        role: String,
    },
}

fn main() -> Result<()> {
    // Self-hosted runs often start the binary directly instead of compose;
    // loading .env keeps those setups consistent with the Docker path.
    let _ = dotenvy::dotenv();
    let cli = Cli::parse();
    let command = cli.command.unwrap_or(Command::Serve {
        role: "all".to_string(),
    });

    // Password hashing does not need a runtime or configuration.
    if let Command::Admin {
        command: AdminCommand::HashPassword { password },
    } = &command
    {
        let password = match password {
            Some(p) => p.clone(),
            None => read_password("Password to hash: ")?,
        };
        println!("{}", hash_password(&password)?);
        return Ok(());
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(run(command))
}

fn read_password(prompt: &str) -> Result<String> {
    use std::io::Write;
    eprint!("{prompt}");
    std::io::stderr().flush().ok();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

async fn connect_db(cfg: &Config) -> Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&cfg.database_url)
        .await
        .with_context(|| "cannot connect to PostgreSQL (check SONZEER_DATABASE_URL)")
}

async fn migrate(pool: &PgPool) -> Result<()> {
    let mut conn = pool.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock(hashtextextended('sonzeer_migrations', 0))")
        .execute(&mut *conn)
        .await?;
    let result = sqlx::migrate!("./migrations").run(pool).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock(hashtextextended('sonzeer_migrations', 0))")
        .execute(&mut *conn)
        .await;
    result.context("migration failed")?;
    tracing::info!("database migrations applied");
    Ok(())
}

async fn run(command: Command) -> Result<()> {
    let cfg = Config::from_env()?;

    // Machine-readable output must not be mixed with logs.
    if matches!(&command, Command::Openapi) {
        println!(
            "{}",
            serde_json::to_string_pretty(&openapi::document(&cfg))?
        );
        return Ok(());
    }

    telemetry::init(&cfg.log_format, "info");
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting sonzeer");
    cfg.ensure_dirs()?;

    match command {
        Command::Openapi => unreachable!(),
        Command::Doctor => doctor(cfg).await,
        Command::Admin { command } => {
            let pool = connect_db(&cfg).await?;
            if cfg.auto_migrate {
                migrate(&pool).await?;
            }
            match command {
                AdminCommand::HashPassword { .. } => unreachable!(),
                AdminCommand::Create {
                    username,
                    password,
                    role,
                } => {
                    let password = match password {
                        Some(p) => p,
                        None => read_password("Password: ")?,
                    };
                    if !(8..=128).contains(&password.len()) {
                        anyhow::bail!("password must be 8-128 characters");
                    }
                    if role != "admin" && role != "user" {
                        anyhow::bail!("role must be admin or user");
                    }
                    let hash = hash_password(&password)?;
                    let id = uuid::Uuid::now_v7();
                    sqlx::query(
                        "INSERT INTO users (id, username, display_name, password_hash, role)
                         VALUES ($1, $2::text::citext, $2, $3, $4)",
                    )
                    .bind(id)
                    .bind(&username)
                    .bind(hash)
                    .bind(&role)
                    .execute(&pool)
                    .await
                    .with_context(|| format!("cannot create user {username}"))?;
                    println!("created {role} {username} ({id})");
                    Ok(())
                }
            }
        }
        Command::Migrate => {
            let pool = connect_db(&cfg).await?;
            migrate(&pool).await
        }
        Command::Worker => {
            let pool = connect_db(&cfg).await?;
            if cfg.auto_migrate {
                migrate(&pool).await?;
            }
            let state = build_state(cfg, pool).await?;
            spawn_background(&state);
            jobs::worker::spawn_workers(state);
            tracing::info!("worker-only mode; waiting for shutdown");
            shutdown_signal().await;
            Ok(())
        }
        Command::Serve { role } => {
            if role != "api" && role != "worker" && role != "all" {
                anyhow::bail!("--role must be api, worker or all");
            }
            let pool = connect_db(&cfg).await?;
            if cfg.auto_migrate {
                migrate(&pool).await?;
            }
            let state = build_state(cfg, pool).await?;
            spawn_background(&state);
            if role != "api" {
                jobs::worker::spawn_workers(state.clone());
            }
            if role == "worker" {
                shutdown_signal().await;
                return Ok(());
            }
            let router = app::build(state.clone());
            let bind = state.cfg.bind.clone();
            let listener = tokio::net::TcpListener::bind(&bind)
                .await
                .with_context(|| format!("cannot bind {bind}"))?;
            tracing::info!(address = %bind, "HTTP API listening");
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .with_graceful_shutdown(shutdown_signal())
            .await?;
            Ok(())
        }
    }
}

async fn build_state(cfg: Config, pool: PgPool) -> Result<AppState> {
    let storage = Arc::new(LocalStorage::new(cfg.data_dir.clone()));
    let state = AppState::new(cfg, pool, storage)?;
    bootstrap_admin(&state).await?;
    Ok(state)
}

fn spawn_background(state: &AppState) {
    let db = state.db.clone();
    let bus = state.events.clone();
    tokio::spawn(async move { jobs::events::run_listener(db, bus).await });

    // Periodic Spotify pull for linked playlists.
    if state.cfg.spotify_sync_interval_hours > 0 {
        let sync_state = state.clone();
        tokio::spawn(async move {
            let interval = sync_state.cfg.spotify_sync_interval_hours.max(1) as u64;
            loop {
                tokio::time::sleep(Duration::from_secs(interval * 3600)).await;
                let due: Vec<(uuid::Uuid, Option<uuid::Uuid>)> = sqlx::query_as(
                    "SELECT id, owner_user_id FROM playlists
                     WHERE source = 'spotify' AND sync_enabled
                       AND spotify_playlist_id IS NOT NULL
                       AND (last_synced_at IS NULL OR last_synced_at < now() - make_interval(hours => $1))
                     LIMIT 50",
                )
                .bind(interval as f64)
                .fetch_all(&sync_state.db)
                .await
                .unwrap_or_default();
                for (playlist_id, owner) in due {
                    let _ = jobs::queue::enqueue(
                        &sync_state.db,
                        jobs::kinds::JobKind::SyncSpotifyPlaylist,
                        owner,
                        serde_json::json!({"playlist_id": playlist_id}),
                        Some(150),
                    )
                    .await;
                }
            }
        });
    }

    // Expired previews are cleaned hourly; the job is idempotent.
    let preview_state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            let _ = jobs::queue::enqueue(
                &preview_state.db,
                jobs::kinds::JobKind::CleanupPreviews,
                None,
                serde_json::json!({}),
                None,
            )
            .await;
        }
    });

    // Periodic housekeeping: prune old job events once a day.
    let cleanup_state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
            let _ =
                sqlx::query("DELETE FROM job_events WHERE created_at < now() - interval '30 days'")
                    .execute(&cleanup_state.db)
                    .await;
            let _ = sqlx::query(
                "DELETE FROM jobs WHERE status IN ('succeeded','failed','cancelled')
                   AND finished_at < now() - interval '30 days'",
            )
            .execute(&cleanup_state.db)
            .await;
        }
    });
}

/// Ensure the env-provisioned admin exists and has the admin role.
async fn bootstrap_admin(state: &AppState) -> Result<()> {
    let Some(username) = state.cfg.admin_username.clone() else {
        return Ok(());
    };
    let existing: Option<(uuid::Uuid, String)> =
        sqlx::query_as("SELECT id, role FROM users WHERE username = $1::text::citext")
            .bind(&username)
            .fetch_optional(&state.db)
            .await?;

    match existing {
        Some((id, role)) => {
            if role != "admin" {
                sqlx::query("UPDATE users SET role = 'admin', updated_at = now() WHERE id = $1")
                    .bind(id)
                    .execute(&state.db)
                    .await?;
                tracing::info!(%username, "promoted env-configured admin user");
            }
            if state.cfg.admin_sync_password {
                if let Some(hash) = &state.cfg.admin_password_hash {
                    sqlx::query(
                        "UPDATE users SET password_hash = $2, token_version = token_version + 1,
                                          updated_at = now() WHERE id = $1",
                    )
                    .bind(id)
                    .bind(hash)
                    .execute(&state.db)
                    .await?;
                    tracing::warn!(%username, "admin password re-synchronized from env");
                }
            }
        }
        None => {
            let hash = if let Some(hash) = &state.cfg.admin_password_hash {
                hash.clone()
            } else if let Some(password) = &state.cfg.admin_password {
                tracing::warn!(
                    "SONZEER_ADMIN_PASSWORD is set; hashing it now. Prefer \
                     SONZEER_ADMIN_PASSWORD_HASH in production."
                );
                hash_password(password)?
            } else {
                tracing::warn!(
                    %username,
                    "admin user does not exist and no password hash is configured; skipping"
                );
                return Ok(());
            };
            let id = uuid::Uuid::now_v7();
            sqlx::query(
                "INSERT INTO users (id, username, display_name, password_hash, role)
                 VALUES ($1, $2::text::citext, $2, $3, 'admin')
                 ON CONFLICT (username) DO NOTHING",
            )
            .bind(id)
            .bind(&username)
            .bind(hash)
            .execute(&state.db)
            .await?;
            tracing::info!(%username, "created env-configured admin user");
        }
    }
    Ok(())
}

async fn doctor(cfg: Config) -> Result<()> {
    use serde_json::json;

    let mut report = serde_json::Map::new();
    report.insert("version".into(), json!(env!("CARGO_PKG_VERSION")));

    match PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&cfg.database_url)
        .await
    {
        Ok(pool) => {
            let version: Option<String> = sqlx::query_scalar("SELECT version()")
                .fetch_optional(&pool)
                .await
                .ok()
                .flatten();
            report.insert("database".into(), json!({"ok": true, "version": version}));
        }
        Err(e) => {
            report.insert(
                "database".into(),
                json!({"ok": false, "error": e.to_string()}),
            );
        }
    }

    let probe = cfg.data_dir.join(".doctor-probe");
    let storage_ok = tokio::fs::write(&probe, b"ok").await.is_ok();
    if storage_ok {
        let _ = tokio::fs::remove_file(&probe).await;
    }
    let db_ok = report
        .get("database")
        .and_then(|v| v.get("ok"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    report.insert(
        "storage".into(),
        json!({"ok": storage_ok, "data_dir": cfg.data_dir}),
    );

    let slskd = acquisition::providers::soulseek_pool::SoulseekPool::from_config(&cfg);
    match slskd {
        Ok(pool) => {
            let health = pool.health().await;
            report.insert(
                "slskd".into(),
                json!({"ok": health.iter().any(|n| n.logged_in), "nodes": health}),
            );
            if let Some(reported) = pool.downloads_dir().await {
                let configured = cfg
                    .slskd_downloads_dir
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string());
                report.insert(
                    "downloads_dir".into(),
                    json!({"slskd_reports": reported, "configured": configured}),
                );
            }
        }
        Err(e) => {
            report.insert("slskd".into(), json!({"ok": false, "error": e.to_string()}));
        }
    }

    for (name, binary) in [("ffmpeg", &cfg.ffmpeg), ("ffprobe", &cfg.ffprobe)] {
        let output = tokio::process::Command::new(binary)
            .arg("-version")
            .output()
            .await;
        report.insert(
            name.into(),
            json!({
                "ok": output.as_ref().map(|o| o.status.success()).unwrap_or(false),
                "path": binary,
            }),
        );
    }
    let yt = tokio::process::Command::new("yt-dlp")
        .arg("--version")
        .output()
        .await;
    report.insert(
        "yt-dlp".into(),
        json!({"ok": yt.as_ref().map(|o| o.status.success()).unwrap_or(false)}),
    );
    report.insert(
        "spotify".into(),
        json!({"configured": cfg.spotify_enabled(), "encryption_key": cfg.encryption_key.is_some()}),
    );
    report.insert(
        "instance_gate".into(),
        json!({"enabled": cfg.instance_gate_enabled()}),
    );

    println!("{}", serde_json::to_string_pretty(&report)?);
    if !db_ok || !storage_ok {
        anyhow::bail!("doctor found problems: database or storage is not ready");
    }
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown requested");
}

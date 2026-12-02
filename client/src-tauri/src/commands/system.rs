//! Small OS helpers that are not covered by the opener plugin on every
//! desktop (notably Flatpak/headless Linux where `xdg-open` exits 4).

use sonzeer_core::error::ApiError;

/// Open an http(s) URL in the user's browser, trying several launchers.
///
/// The Tauri opener plugin only invokes `xdg-open` on Linux. When that fails
/// (no default browser, missing portal, minimal session) the Spotify link flow
/// would otherwise be stuck with an opaque `ExitStatus(1024)` error.
#[tauri::command]
pub async fn open_external(url: String) -> Result<(), ApiError> {
    let parsed = url::Url::parse(&url)
        .map_err(|_| ApiError::validation("open_external received an invalid URL"))?;
    if parsed.scheme() != "https" && parsed.scheme() != "http" {
        return Err(ApiError::validation("only http(s) links can be opened"));
    }
    tokio::task::spawn_blocking(move || try_open(&url))
        .await
        .map_err(|e| {
            ApiError::new(
                500,
                "internal",
                "Browser launcher failed",
                format!("browser launcher task failed: {e}"),
            )
        })?
        .map_err(|detail| {
            ApiError::new(
                502,
                "open_failed",
                "Could not open a browser",
                format!("{detail}. Open the link manually."),
            )
        })
}

fn try_open(url: &str) -> Result<(), String> {
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    let _ = url;
    #[cfg(target_os = "linux")]
    {
        let kde = std::env::var("XDG_CURRENT_DESKTOP")
            .map(|value| value.to_ascii_lowercase().contains("kde"))
            .unwrap_or(false)
            || std::env::var_os("KDE_FULL_SESSION").is_some();
        let flatpak = std::path::Path::new("/.flatpak-info").exists();
        let mut candidates: Vec<Vec<String>> = Vec::new();
        if kde {
            for program in ["kde-open6", "kde-open5", "kde-open"] {
                candidates.push(vec![program.into(), "--".into(), url.into()]);
            }
            if flatpak {
                for program in ["kde-open6", "kde-open5", "kde-open"] {
                    candidates.push(vec![
                        "flatpak-spawn".into(),
                        "--host".into(),
                        program.into(),
                        "--".into(),
                        url.into(),
                    ]);
                }
            }
        }
        if let Ok(browser) = std::env::var("BROWSER") {
            for entry in browser.split(':').filter(|entry| !entry.trim().is_empty()) {
                let mut parts = entry.split_whitespace();
                if let Some(program) = parts.next() {
                    let mut command = vec![program.to_string()];
                    command.extend(parts.map(str::to_string));
                    if command.iter().any(|part| part == "%s") {
                        for part in &mut command {
                            if part == "%s" {
                                *part = url.to_string();
                            }
                        }
                    } else {
                        command.push(url.to_string());
                    }
                    candidates.push(command);
                }
            }
        }
        candidates.extend([
            vec!["xdg-open".into(), url.into()],
            vec!["gio".into(), "open".into(), url.into()],
            vec!["sensible-browser".into(), url.into()],
            vec!["x-www-browser".into(), url.into()],
            vec!["www-browser".into(), url.into()],
        ]);
        return run_first(candidates);
    }
    #[cfg(target_os = "macos")]
    {
        let candidates = vec![vec!["open".into(), url.into()]];
        return run_first(candidates);
    }
    #[cfg(target_os = "windows")]
    {
        let candidates = vec![vec![
            "cmd".into(),
            "/C".into(),
            "start".into(),
            "".into(),
            url.into(),
        ]];
        return run_first(candidates);
    }
    #[allow(unreachable_code)]
    Err("opening a browser is not supported on this platform".into())
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn run_first(candidates: Vec<Vec<String>>) -> Result<(), String> {
    let mut last_error = String::from("no browser launcher found");
    for command in candidates {
        let Some(program) = command.first() else {
            continue;
        };
        let mut child = match std::process::Command::new(program)
            .args(&command[1..])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                last_error = format!("{program}: {error}");
                continue;
            }
        };
        // xdg-open and gio report failure within a moment; browser processes
        // stay alive, which means the launcher worked.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2000);
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => {
                    last_error = format!("{program} exited with {status}");
                    break;
                }
                Ok(None) if std::time::Instant::now() >= deadline => return Ok(()),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                Err(error) => {
                    last_error = format!("{program}: {error}");
                    break;
                }
            }
        }
    }
    Err(last_error)
}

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
        let default_desktop = default_https_desktop();
        let mut candidates = default_browser_candidates(url, default_desktop.as_deref());
        if kde {
            for program in ["kde-open6", "kde-open5", "kde-open"] {
                candidates.push(vec![program.into(), "--".into(), url.into()]);
            }
        }
        if flatpak {
            if let Some(desktop) = default_desktop.as_deref() {
                let app_id = desktop.trim_end_matches(".desktop");
                if app_id.contains('.') {
                    candidates.push(vec![
                        "flatpak-spawn".into(),
                        "--host".into(),
                        "flatpak".into(),
                        "run".into(),
                        app_id.into(),
                        url.into(),
                    ]);
                }
            }
            if kde {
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
            candidates.push(vec![
                "flatpak-spawn".into(),
                "--host".into(),
                "xdg-open".into(),
                url.into(),
            ]);
            candidates.push(vec![
                "flatpak-spawn".into(),
                "--host".into(),
                "gio".into(),
                "open".into(),
                url.into(),
            ]);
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
        candidates.extend([
            vec!["vivaldi".into(), url.into()],
            vec!["vivaldi-stable".into(), url.into()],
            vec!["brave-browser".into(), url.into()],
            vec!["chromium".into(), url.into()],
            vec!["google-chrome".into(), url.into()],
            vec!["firefox".into(), url.into()],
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

#[cfg(target_os = "linux")]
fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(std::path::PathBuf::from)
}

#[cfg(target_os = "linux")]
fn config_home() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".config")))
}

#[cfg(target_os = "linux")]
fn data_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home_dir() {
        dirs.push(
            std::env::var_os("XDG_DATA_HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| home.join(".local/share")),
        );
        dirs.push(home.join(".local/share/flatpak/exports/share"));
    }
    match std::env::var_os("XDG_DATA_DIRS") {
        Some(value) => dirs.extend(std::env::split_paths(&value)),
        None => {
            dirs.push("/usr/local/share".into());
            dirs.push("/usr/share".into());
        }
    }
    dirs.push("/var/lib/flatpak/exports/share".into());
    dirs.push("/var/lib/snapd/desktop".into());
    dirs
}

#[cfg(target_os = "linux")]
fn mimeapps_files() -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    if let Some(config) = config_home() {
        files.push(config.join("mimeapps.list"));
    }
    if let Some(home) = home_dir() {
        files.push(home.join(".local/share/applications/mimeapps.list"));
    }
    match std::env::var_os("XDG_CONFIG_DIRS") {
        Some(value) => {
            files.extend(std::env::split_paths(&value).map(|dir| dir.join("mimeapps.list")));
        }
        None => files.push("/etc/xdg/mimeapps.list".into()),
    }
    for dir in data_dirs() {
        files.push(dir.join("applications/mimeapps.list"));
    }
    files
}

#[cfg(target_os = "linux")]
fn default_https_desktop() -> Option<String> {
    for file in mimeapps_files() {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let mut in_defaults = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') && line.ends_with(']') {
                in_defaults = line == "[Default Applications]";
                continue;
            }
            if !in_defaults {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if key.trim() != "x-scheme-handler/https" {
                continue;
            }
            if let Some(desktop) = value
                .split(';')
                .map(str::trim)
                .find(|entry| !entry.is_empty())
            {
                return Some(desktop.to_string());
            }
        }
    }
    let kdeglobals = config_home()?.join("kdeglobals");
    let text = std::fs::read_to_string(kdeglobals).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line
            .strip_prefix("BrowserApplication[$e]=")
            .or_else(|| line.strip_prefix("BrowserApplication="))
        {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn desktop_file_path(desktop: &str) -> Option<std::path::PathBuf> {
    let name = if desktop.ends_with(".desktop") {
        desktop.to_string()
    } else {
        format!("{desktop}.desktop")
    };
    for dir in data_dirs() {
        let path = dir.join("applications").join(&name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn desktop_exec(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().find_map(|line| {
        line.trim_start()
            .strip_prefix("Exec=")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    })
}

#[cfg(target_os = "linux")]
fn split_exec(value: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for character in value.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            character if character.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    arguments.push(std::mem::take(&mut current));
                }
            }
            character => current.push(character),
        }
    }
    if !current.is_empty() {
        arguments.push(current);
    }
    arguments
}

#[cfg(target_os = "linux")]
fn strip_field_codes(value: &str) -> String {
    let mut output = String::new();
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character == '%' {
            match characters.next() {
                Some('%') => output.push('%'),
                Some(_) => {}
                None => output.push('%'),
            }
        } else {
            output.push(character);
        }
    }
    output
}

#[cfg(target_os = "linux")]
fn exec_command(exec: &str, url: &str) -> Option<Vec<String>> {
    let mut command = Vec::new();
    let mut replaced = false;
    for argument in split_exec(exec) {
        if argument.contains("%u") || argument.contains("%U") {
            command.push(argument.replace("%u", url).replace("%U", url));
            replaced = true;
        } else if argument.starts_with('%') && argument.len() == 2 {
            if argument == "%%" {
                command.push("%".into());
            }
        } else {
            let cleaned = strip_field_codes(&argument);
            if !cleaned.is_empty() {
                command.push(cleaned);
            }
        }
    }
    if !replaced {
        command.push(url.to_string());
    }
    if command.is_empty() {
        return None;
    }
    let program = command[0].rsplit(['/', '\\']).next().unwrap_or(&command[0]);
    let shell = matches!(
        program,
        "sh" | "bash" | "dash" | "zsh" | "ksh" | "fish" | "csh" | "tcsh"
    );
    if shell && command.iter().any(|argument| argument == "-c") {
        return None;
    }
    Some(command)
}

#[cfg(target_os = "linux")]
fn default_browser_candidates(url: &str, desktop: Option<&str>) -> Vec<Vec<String>> {
    let Some(desktop) = desktop else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    let is_desktop = desktop.ends_with(".desktop");
    if !is_desktop && !desktop.contains('.') {
        let mut command: Vec<String> = desktop.split_whitespace().map(str::to_string).collect();
        command.push(url.to_string());
        candidates.push(command);
        return candidates;
    }
    let app_id = desktop.trim_end_matches(".desktop");
    if is_desktop && app_id.contains('.') {
        candidates.push(vec![
            "flatpak".into(),
            "run".into(),
            app_id.into(),
            url.into(),
        ]);
    }
    if let Some(path) = desktop_file_path(desktop) {
        candidates.push(vec![
            "gio".into(),
            "launch".into(),
            path.to_string_lossy().into_owned(),
            url.into(),
        ]);
        if let Some(exec) = desktop_exec(&path) {
            if let Some(command) = exec_command(&exec, url) {
                candidates.push(command);
            }
        }
    }
    candidates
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn exec_replaces_url_placeholder() {
        let command = exec_command(
            "/usr/bin/flatpak run com.vivaldi.Vivaldi %U",
            "https://example.com/a?b=1",
        )
        .unwrap();
        assert_eq!(
            command,
            vec![
                "/usr/bin/flatpak",
                "run",
                "com.vivaldi.Vivaldi",
                "https://example.com/a?b=1"
            ]
        );
    }

    #[test]
    fn exec_drops_field_codes_without_touching_url_encoding() {
        let command = exec_command("browser --flag %i %u", "https://example.com/a%20b").unwrap();
        assert_eq!(
            command,
            vec!["browser", "--flag", "https://example.com/a%20b"]
        );
    }

    #[test]
    fn exec_appends_the_url_when_no_placeholder_exists() {
        let command = exec_command("browser --new-tab", "https://example.com").unwrap();
        assert_eq!(command, vec!["browser", "--new-tab", "https://example.com"]);
    }
}

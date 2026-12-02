use crate::security::path_validator::validate_binary_override;
use std::path::{Path, PathBuf};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

fn platform_binary_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

/// Configure a synchronous `std::process::Command` to suppress console windows on Windows.
pub fn configure_std_command(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Configure an async `tokio::process::Command` to suppress console windows on Windows.
pub fn configure_tokio_command(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Resolve a binary (`"yt-dlp"`, `"ffmpeg"`, `"ffprobe"`) using:
/// 1. Explicit `override_path` (validated via `validate_binary_override`; invalid overrides
///    are logged and return `None` rather than silently falling back).
/// 2. App data `bin` directory (`get_app_bin_dir()`).
/// 3. System `PATH` (`where` / `which`).
pub fn resolve_binary(stem: &str, override_path: Option<&str>) -> Option<String> {
    if let Some(raw) = override_path {
        if !raw.trim().is_empty() {
            return match validate_binary_override(raw, stem) {
                Ok(Some(validated)) => Some(validated.to_string_lossy().to_string()),
                Ok(None) => None,
                Err(e) => {
                    log::warn!("Ignoring invalid {} override '{}': {}", stem, raw, e);
                    None
                }
            };
        }
    }

    let binary_name = platform_binary_name(stem);

    // Tier 1: App data bin directory
    if let Some(app_data) = get_app_bin_dir() {
        let local = app_data.join(&binary_name);
        if local.is_file() {
            return Some(local.to_string_lossy().to_string());
        }
    }

    // Tier 2: System PATH
    which_binary(&binary_name)
}

/// Resolve `ffprobe`, checking next to a configured `ffmpeg` binary first before
/// falling back to standard `resolve_binary("ffprobe", None)` lookup.
pub fn resolve_ffprobe_for(
    ffmpeg_path: Option<&str>,
    ffmpeg_override: Option<&str>,
) -> Option<String> {
    if ffmpeg_override.is_some_and(|o| !o.trim().is_empty()) {
        if let Some(ff) = ffmpeg_path {
            if let Some(parent) = Path::new(ff).parent() {
                let sibling = parent.join(platform_binary_name("ffprobe"));
                if sibling.is_file() {
                    return Some(sibling.to_string_lossy().to_string());
                }
            }
        }
    }
    resolve_binary("ffprobe", None)
}

/// Returns the app-local bin directory (creates it if needed).
pub fn get_app_bin_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| {
        let bin = d.join("com.mrtracker.ytdownloader").join("bin");
        let _ = std::fs::create_dir_all(&bin);
        bin
    })
}

/// Find a binary in system PATH.
fn which_binary(name: &str) -> Option<String> {
    let mut cmd = std::process::Command::new(if cfg!(windows) { "where" } else { "which" });
    cmd.arg(name);
    configure_std_command(&mut cmd);
    let output = cmd.output().ok()?;

    if output.status.success() {
        let path = String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if !path.is_empty() {
            Some(path)
        } else {
            None
        }
    } else {
        None
    }
}

/// Get the version string of a binary by running it with version flags.
/// Returns `None` if the process fails or exits non-zero.
pub fn get_binary_version(path: &str, args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new(path);
    cmd.args(args);
    configure_std_command(&mut cmd);
    let output = cmd.output().ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    let version = if !stdout.is_empty() { stdout } else { stderr };
    if version.is_empty() {
        None
    } else {
        Some(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn resolve_binary_handles_valid_and_invalid_overrides() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("ytdl_resolver_test_{nanos}"));
        std::fs::create_dir_all(&temp_dir).unwrap();
        // Normalize 8.3 short names (e.g. RUNNER~1 on GitHub Actions) and symlinks (/var -> /private/var).
        let canonical_dir = crate::security::path_validator::strip_verbatim_prefix(
            temp_dir.canonicalize().unwrap(),
        );

        let fake_ytdlp = temp_dir.join(platform_binary_name("yt-dlp"));
        let fake_ffmpeg = temp_dir.join(platform_binary_name("ffmpeg"));
        let fake_ffprobe = temp_dir.join(platform_binary_name("ffprobe"));
        let wrong_bin = temp_dir.join(platform_binary_name("other"));
        for f in [&fake_ytdlp, &fake_ffmpeg, &fake_ffprobe, &wrong_bin] {
            std::fs::write(f, b"").unwrap();
        }

        let expected_ytdlp = canonical_dir.join(platform_binary_name("yt-dlp"));
        let expected_ffprobe = canonical_dir.join(platform_binary_name("ffprobe"));

        let resolved = resolve_binary("yt-dlp", Some(&fake_ytdlp.to_string_lossy())).unwrap();
        assert_eq!(PathBuf::from(&resolved), expected_ytdlp);

        // Wrong stem / UNC override must return None (must not silently fall back)
        assert!(resolve_binary("yt-dlp", Some(&wrong_bin.to_string_lossy())).is_none());
        assert!(resolve_binary("yt-dlp", Some(r"\\attacker\share\yt-dlp.exe")).is_none());

        // Custom ffmpegPath override resolves sibling ffprobe
        let resolved_ff = resolve_binary("ffmpeg", Some(&fake_ffmpeg.to_string_lossy()));
        let resolved_probe =
            resolve_ffprobe_for(resolved_ff.as_deref(), Some(&fake_ffmpeg.to_string_lossy()));
        assert_eq!(resolved_probe.map(PathBuf::from), Some(expected_ffprobe));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn get_binary_version_checks_exit_status() {
        #[cfg(windows)]
        {
            assert!(get_binary_version("cmd", &["/C", "echo fail 1>&2 & exit /b 1"]).is_none());
            assert_eq!(
                get_binary_version("cmd", &["/C", "echo 2026.01.01"]).as_deref(),
                Some("2026.01.01")
            );
        }
        #[cfg(unix)]
        {
            assert!(get_binary_version("sh", &["-c", "echo fail >&2; exit 1"]).is_none());
            assert_eq!(
                get_binary_version("sh", &["-c", "echo 2026.01.01"]).as_deref(),
                Some("2026.01.01")
            );
        }
    }
}

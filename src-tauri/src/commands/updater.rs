use crate::commands::setup::HTTP_CLIENT;
use crate::database::run_db;
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

const APP_REPO: &str = "Mrtracker-new/YT_Download";
const YTDLP_REPO: &str = "yt-dlp/yt-dlp";
const RELEASES_PAGE: &str = "https://github.com/Mrtracker-new/YT_Download/releases";
const CHECK_TIMEOUT_SECS: u64 = 8;

// ── Types ────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    pub available: bool,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_notes: Option<String>, // first 500 chars of body
    pub pub_date: Option<String>,
    pub release_url: String, // HTML URL — opened in browser on click
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct YtdlpUpdateInfo {
    pub available: bool,
    pub current_version: String, // from `yt-dlp --version`
    pub latest_version: String,  // from GitHub releases API tag_name
}

/// Subset of the GitHub releases API payload we care about.
#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
}

// ── Helpers ──────────────────────────────────────────────────

/// Validate that a release URL points strictly to HTTPS GitHub releases for this repository.
/// Empty strings fall back to `RELEASES_PAGE`.
fn validate_release_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Ok(RELEASES_PAGE.to_string());
    }

    let parsed = url::Url::parse(trimmed).map_err(|_| "Invalid release URL".to_string())?;
    if parsed.scheme() != "https" {
        return Err("Release URL must use HTTPS".to_string());
    }
    if parsed.host_str() != Some("github.com") || parsed.port().is_some() {
        return Err("Release URL must point to github.com".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Release URL must not contain credentials".to_string());
    }

    let expected_prefix = format!("/{APP_REPO}/releases");
    let path = parsed.path();
    if path != expected_prefix && !path.starts_with(&format!("{expected_prefix}/")) {
        return Err("Release URL must belong to the application repository releases".to_string());
    }

    Ok(parsed.to_string())
}

/// Strip a leading `v` from a tag (`v1.2.0` → `1.2.0`).
fn strip_v(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// Compare two prerelease identifier segments per SemVer 2.0 rules:
/// numeric identifiers compare numerically and sort before alphanumeric ones.
fn cmp_prerelease_id(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(na), Ok(nb)) => na.cmp(&nb),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

/// Split a version tag into its core numeric segments and optional prerelease suffix.
/// Build metadata (`+...`) is ignored per SemVer 2.0.
fn split_version(tag: &str) -> (Vec<u64>, Option<&str>) {
    let without_build = tag.split('+').next().unwrap_or(tag);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p)),
        Some((c, _)) => (c, None),
        None => (without_build, None),
    };

    let nums = core
        .split('.')
        .map(|seg| {
            let digits: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().unwrap_or(0)
        })
        .collect();

    (nums, pre)
}

/// Compare two dotted version strings numerically segment by segment, with SemVer 2.0
/// prerelease precedence when numeric core versions match (`1.2.0-rc.1 < 1.2.0`).
/// Works for semver (`1.2.0`) and yt-dlp date tags (`2024.12.13`).
/// Returns true when `latest` is strictly newer than `current`.
fn is_newer(latest: &str, current: &str) -> bool {
    let (l, l_pre) = split_version(latest);
    let (c, c_pre) = split_version(current);
    let len = l.len().max(c.len());

    for i in 0..len {
        let lv = l.get(i).copied().unwrap_or(0);
        let cv = c.get(i).copied().unwrap_or(0);
        if lv != cv {
            return lv > cv;
        }
    }

    match (l_pre, c_pre) {
        (None, Some(_)) => true, // stable release supersedes matching prerelease
        (Some(lp), Some(cp)) => {
            let l_parts: Vec<&str> = lp.split('.').collect();
            let c_parts: Vec<&str> = cp.split('.').collect();
            for (li, ci) in l_parts.iter().zip(c_parts.iter()) {
                let ord = cmp_prerelease_id(li, ci);
                if ord != std::cmp::Ordering::Equal {
                    return ord == std::cmp::Ordering::Greater;
                }
            }
            l_parts.len() > c_parts.len()
        }
        _ => false,
    }
}

/// Fetch the latest release of a GitHub repo. GitHub requires a User-Agent
/// header; without it the API returns 403.
async fn fetch_latest_release(repo: &str) -> Result<GithubRelease, String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");

    let response = HTTP_CLIENT
        .get(&url)
        .timeout(std::time::Duration::from_secs(CHECK_TIMEOUT_SECS))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Network error: {e}"))?;

    if !response.status().is_success() {
        return Err(format!("GitHub API returned HTTP {}", response.status()));
    }

    response
        .json::<GithubRelease>()
        .await
        .map_err(|e| format!("Failed to parse release JSON: {e}"))
}

// ── Commands ─────────────────────────────────────────────────

/// Check whether a newer app release exists on GitHub.
/// Fails silently (returns Err) on any network/parse error — the frontend
/// treats a rejected promise as "no update" and shows no UI.
#[tauri::command]
pub async fn check_app_update() -> Result<AppUpdateInfo, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_string();

    let release = fetch_latest_release(APP_REPO).await?;
    let latest = strip_v(&release.tag_name).to_string();
    let available = is_newer(&latest, &current_version);

    let release_notes = release.body.map(|b| {
        let mut notes: String = b.chars().take(500).collect();
        if b.chars().count() > 500 {
            notes.push('…');
        }
        notes
    });

    let release_url = release
        .html_url
        .as_deref()
        .and_then(|u| validate_release_url(u).ok())
        .unwrap_or_else(|| RELEASES_PAGE.to_string());

    Ok(AppUpdateInfo {
        available,
        current_version,
        latest_version: Some(latest),
        release_notes,
        pub_date: release.published_at,
        release_url,
    })
}

/// Check whether a newer yt-dlp release exists vs the locally installed binary.
#[tauri::command]
pub async fn check_ytdlp_update(state: State<'_, AppState>) -> Result<YtdlpUpdateInfo, String> {
    use crate::services::binary_resolver::{get_binary_version, resolve_binary};

    let ytdlp_override = run_db(&state.db, |db| db.get_setting("ytdlpPath"))
        .await
        .unwrap_or_default();

    // Resolve the local binary and read its version. A missing binary is not an
    // error here — we return `available: false` with an "unknown" version so the
    // startup check stays silent rather than surfacing noise.
    let current_version = resolve_binary("yt-dlp", ytdlp_override.as_deref())
        .and_then(|path| get_binary_version(&path, &["--version"]))
        .map(|v| strip_v(v.trim()).to_string())
        .unwrap_or_else(|| "unknown".to_string());

    if current_version == "unknown" {
        return Ok(YtdlpUpdateInfo {
            available: false,
            current_version,
            latest_version: String::new(),
        });
    }

    let release = fetch_latest_release(YTDLP_REPO).await?;
    let latest_version = strip_v(&release.tag_name).to_string();
    let available = is_newer(&latest_version, &current_version);

    Ok(YtdlpUpdateInfo {
        available,
        current_version,
        latest_version,
    })
}

/// Open a release page in the user's default browser.
/// Falls back to the repo releases page when the given URL is empty.
#[tauri::command]
pub async fn open_release_page(app_handle: AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;

    let target = validate_release_url(&url)?;

    app_handle
        .opener()
        .open_url(target, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Update yt-dlp by re-downloading the latest binary.
/// On Windows, blocks if any downloads are active so the running `yt-dlp.exe`
/// isn't locked during atomic replacement.
#[tauri::command]
pub async fn update_ytdlp(
    app_handle: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    #[cfg(windows)]
    {
        let mgr = state.download_manager.lock().await;
        if mgr.active_count() > 0 {
            return Err(
                "Cannot update yt-dlp while downloads are active. Pause or wait for downloads to finish first."
                    .to_string(),
            );
        }
    }
    let _ = &state;
    crate::commands::setup::download_ytdlp(app_handle).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_url_validation_accepts_repo_releases() {
        assert_eq!(validate_release_url("").unwrap(), RELEASES_PAGE);
        assert_eq!(validate_release_url("   ").unwrap(), RELEASES_PAGE);
        assert_eq!(
            validate_release_url(
                "https://github.com/Mrtracker-new/YT_Download/releases/tag/v1.2.0"
            )
            .unwrap(),
            "https://github.com/Mrtracker-new/YT_Download/releases/tag/v1.2.0"
        );
    }

    #[test]
    fn release_url_validation_rejects_unsafe_schemes_and_hosts() {
        assert!(validate_release_url("file:///C:/Windows/System32/calc.exe").is_err());
        assert!(
            validate_release_url("http://github.com/Mrtracker-new/YT_Download/releases").is_err()
        );
        assert!(
            validate_release_url("https://evil.com/Mrtracker-new/YT_Download/releases").is_err()
        );
        assert!(validate_release_url("https://github.com/other/repo/releases").is_err());
        assert!(validate_release_url("ms-msdt:/id").is_err());
        assert!(validate_release_url(r"\\attacker\share\file").is_err());
    }

    #[test]
    fn version_comparison_handles_semver_dates_and_v_prefix() {
        assert_eq!(strip_v("v1.2.0"), "1.2.0");
        assert_eq!(strip_v("1.2.0"), "1.2.0");

        // Semver comparisons
        assert!(is_newer("1.2.1", "1.2.0"));
        assert!(is_newer("2.0.0", "1.9.9"));
        assert!(is_newer("1.2.0.1", "1.2.0"));
        assert!(!is_newer("1.2.0", "1.2.0"));
        assert!(!is_newer("1.2", "1.2.0"));
        assert!(!is_newer("1.1.9", "1.2.0"));

        // yt-dlp calendar version tags & suffix handling
        assert!(is_newer("2025.01.02", "2024.12.31"));
        assert!(is_newer("2025.02.01", "2025.1.15"));
        assert!(!is_newer("2025.01.05", "2025.1.5"));
        assert!(is_newer("1.2.1-rc1", "1.2.0"));

        // SemVer 2.0 prerelease & build metadata ordering
        assert!(is_newer("1.2.0", "1.2.0-rc.1"));
        assert!(!is_newer("1.2.0-rc.1", "1.2.0"));
        assert!(is_newer("1.2.0-beta.2", "1.2.0-alpha.9"));
        assert!(is_newer("1.2.0-rc.10", "1.2.0-rc.2"));
        assert!(is_newer("1.2.0-rc.1.1", "1.2.0-rc.1"));
        assert!(!is_newer("1.2.0+build.2", "1.2.0+build.1"));
    }
}

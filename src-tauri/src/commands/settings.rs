use crate::database::run_db;
use crate::security::path_validator::{
    validate_binary_override, validate_cookie_browser, validate_cookie_file, validate_download_dir,
    validate_filename_template,
};
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppSettings {
    pub download_dir: String,
    pub max_concurrent_downloads: u32,
    pub file_name_template: String,
    pub ytdlp_path: String,
    pub ffmpeg_path: String,
    pub theme: String,
    pub show_notifications: bool,
    pub auto_update_binaries: bool,
    pub keep_history: bool,
    pub history_retention_days: u32,
    /// Browser to use for cookie extraction on sites that require login (e.g. instagram, twitter).
    /// Passed to yt-dlp's --cookies-from-browser. Supported: chrome, edge, firefox, brave, opera, safari
    pub cookie_browser: String,
    /// Path to a Netscape-format cookies.txt file. Passed to yt-dlp's --cookies.
    /// Takes precedence over cookie_browser when non-empty. Bulletproof on Windows
    /// where browser cookie decryption can fail (Chrome/Edge App-Bound Encryption).
    pub cookie_file: String,
    /// App version the user chose to skip (e.g. "1.2.0"). When the latest release
    /// matches this, the update banner stays hidden. Empty = never skipped.
    pub skipped_app_version: String,
    /// ISO timestamp of the last yt-dlp update check. Not used for throttling
    /// (checks are startup-only) — kept for future use.
    pub last_ytdlp_update_check: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            download_dir: String::new(),
            max_concurrent_downloads: 2,
            file_name_template: "%(title)s.%(ext)s".to_string(),
            ytdlp_path: String::new(),
            ffmpeg_path: String::new(),
            theme: "dark".to_string(),
            show_notifications: true,
            auto_update_binaries: false,
            keep_history: true,
            history_retention_days: 30,
            cookie_browser: "none".to_string(),
            cookie_file: String::new(),
            skipped_app_version: String::new(),
            last_ytdlp_update_check: String::new(),
        }
    }
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    run_db(&state.db, |db| db.get_settings())
        .await
        .map_err(|e| {
            log::error!("Failed to load settings: {e}");
            e.to_string()
        })
}

#[tauri::command]
pub async fn save_settings(
    mut settings: AppSettings,
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<(), String> {
    validate_filename_template(&settings.file_name_template).map_err(|e| e.to_string())?;
    settings.max_concurrent_downloads = settings.max_concurrent_downloads.clamp(1, 10);
    settings.download_dir = validate_download_dir(&settings.download_dir)
        .map_err(|e| e.to_string())?
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    settings.ytdlp_path = validate_binary_override(&settings.ytdlp_path, "yt-dlp")
        .map_err(|e| e.to_string())?
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    settings.ffmpeg_path = validate_binary_override(&settings.ffmpeg_path, "ffmpeg")
        .map_err(|e| e.to_string())?
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    settings.cookie_browser =
        validate_cookie_browser(&settings.cookie_browser).map_err(|e| e.to_string())?;
    settings.cookie_file = validate_cookie_file(&settings.cookie_file)
        .map_err(|e| e.to_string())?
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let max_concurrent = settings.max_concurrent_downloads;
    run_db(&state.db, move |db| db.save_settings(&settings))
        .await
        .map_err(|e| e.to_string())?;

    let mut mgr = state.download_manager.lock().await;
    mgr.set_max_concurrent(
        max_concurrent,
        &app_handle,
        state.db.clone(),
        state.download_manager.clone(),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_json_deserializes_with_defaults() {
        let parsed: AppSettings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
        assert_eq!(parsed.theme, "light");
        assert_eq!(parsed.max_concurrent_downloads, 2);
        assert_eq!(parsed.file_name_template, "%(title)s.%(ext)s");
        assert!(parsed.show_notifications);
        assert!(parsed.keep_history);
        assert_eq!(parsed.history_retention_days, 30);
        assert_eq!(parsed.cookie_browser, "none");
        assert!(parsed.skipped_app_version.is_empty());
    }
}

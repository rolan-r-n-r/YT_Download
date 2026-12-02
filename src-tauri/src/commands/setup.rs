use crate::database::run_db;
use crate::AppState;
use futures_util::StreamExt;
use once_cell::sync::Lazy;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Write;
#[cfg(not(target_os = "macos"))]
use std::path::Path;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Mutex as AsyncMutex;

pub(crate) static HTTP_CLIENT: Lazy<reqwest::Client> = Lazy::new(|| {
    reqwest::Client::builder()
        .user_agent(concat!("YT-Downloader-Tauri/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("Failed to initialize shared HTTP client")
});

static YTDLP_SETUP_LOCK: Lazy<AsyncMutex<()>> = Lazy::new(|| AsyncMutex::new(()));
static FFMPEG_SETUP_LOCK: Lazy<AsyncMutex<()>> = Lazy::new(|| AsyncMutex::new(()));

const YTDLP_SHA256SUMS_URL: &str =
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS";

struct TempFileGuard {
    path: Option<PathBuf>,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.path {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Parse a `SHA2-256SUMS` text manifest (`<hex>  <filename>` or `<hex> *<filename>`)
/// and return the expected lowercase 64-char hex digest for `asset_name`.
fn parse_sha256_sums(manifest: &str, asset_name: &str) -> Option<String> {
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let file = parts.next()?.trim().trim_start_matches('*');
        if file == asset_name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

async fn fetch_ytdlp_expected_sha256(asset_name: &str) -> Result<String, String> {
    let response = HTTP_CLIENT
        .get(YTDLP_SHA256SUMS_URL)
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("Failed to fetch yt-dlp SHA2-256SUMS: {e}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Failed to fetch yt-dlp SHA2-256SUMS: HTTP {}",
            response.status()
        ));
    }

    let manifest = response
        .text()
        .await
        .map_err(|e| format!("Failed to read yt-dlp SHA2-256SUMS: {e}"))?;

    parse_sha256_sums(&manifest, asset_name)
        .ok_or_else(|| format!("Checksum entry for '{asset_name}' not found in SHA2-256SUMS"))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupProgress {
    pub name: String,
    pub progress: f64,
    pub status: String, // "downloading" | "complete" | "error"
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryCheckResult {
    pub ytdlp_found: bool,
    pub ffmpeg_found: bool,
    pub ffprobe_found: bool,
    pub ytdlp_path: Option<String>,
    pub ffmpeg_path: Option<String>,
    pub needs_setup: bool,
}

fn emit_progress(app: &AppHandle, name: &str, progress: f64, status: &str, message: &str) {
    let _ = app.emit(
        "setup://progress",
        SetupProgress {
            name: name.to_string(),
            progress,
            status: status.to_string(),
            message: message.to_string(),
        },
    );
}

/// Check which binaries are available without downloading anything.
#[tauri::command]
pub async fn check_setup(state: State<'_, AppState>) -> Result<BinaryCheckResult, String> {
    use crate::services::binary_resolver::{resolve_binary, resolve_ffprobe_for};

    let (ytdlp_override, ffmpeg_override) = run_db(&state.db, |db| {
        Ok((
            db.get_setting("ytdlpPath").unwrap_or_default(),
            db.get_setting("ffmpegPath").unwrap_or_default(),
        ))
    })
    .await
    .map_err(|e| e.to_string())?;

    let ytdlp = resolve_binary("yt-dlp", ytdlp_override.as_deref());
    let ffmpeg = resolve_binary("ffmpeg", ffmpeg_override.as_deref());
    let ffprobe = resolve_ffprobe_for(ffmpeg.as_deref(), ffmpeg_override.as_deref());
    // A partial ffmpeg install (ffmpeg present but ffprobe missing — e.g. older
    // app versions that only extracted ffmpeg.exe) breaks SponsorBlock cutting.
    // Treat it as needing setup so the ffmpeg bundle is re-downloaded with both.
    let partial_ffmpeg = ffmpeg.is_some() && ffprobe.is_none();
    let needs_setup = ytdlp.is_none() || partial_ffmpeg;
    Ok(BinaryCheckResult {
        ytdlp_found: ytdlp.is_some(),
        ffmpeg_found: ffmpeg.is_some() && ffprobe.is_some(),
        ffprobe_found: ffprobe.is_some(),
        ytdlp_path: ytdlp,
        ffmpeg_path: ffmpeg,
        needs_setup,
    })
}

/// Download yt-dlp binary from GitHub releases with progress events,
/// single-flight locking, atomic staging, and SHA-256 verification.
#[tauri::command]
pub async fn download_ytdlp(app_handle: AppHandle) -> Result<String, String> {
    let _guard = YTDLP_SETUP_LOCK.lock().await;
    match download_ytdlp_inner(&app_handle).await {
        Ok(path) => Ok(path),
        Err(err) => {
            emit_progress(&app_handle, "yt-dlp", 0.0, "error", &err);
            Err(err)
        }
    }
}

async fn download_ytdlp_inner(app_handle: &AppHandle) -> Result<String, String> {
    use crate::services::binary_resolver::get_app_bin_dir;

    let bin_dir =
        get_app_bin_dir().ok_or_else(|| "Cannot determine app data directory".to_string())?;

    let (url, asset_name, binary_name) = if cfg!(windows) {
        (
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
            "yt-dlp.exe",
            "yt-dlp.exe",
        )
    } else if cfg!(target_os = "macos") {
        (
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos",
            "yt-dlp_macos",
            "yt-dlp",
        )
    } else {
        (
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp",
            "yt-dlp",
            "yt-dlp",
        )
    };

    let dest = bin_dir.join(binary_name);
    let tmp_path = bin_dir.join(format!("{binary_name}.tmp"));
    let mut tmp_guard = TempFileGuard::new(tmp_path.clone());

    emit_progress(
        app_handle,
        "yt-dlp",
        0.0,
        "downloading",
        "Starting download...",
    );

    let response = HTTP_CLIENT
        .get(url)
        .timeout(std::time::Duration::from_secs(300))
        .send()
        .await
        .map_err(|e| format!("Network error: {}. Check your internet connection.", e))?;

    if !response.status().is_success() {
        return Err(format!("Download failed: HTTP {}", response.status()));
    }

    let total = response.content_length().unwrap_or(0);
    let mut stream = response.bytes_stream();

    let mut file = std::fs::File::create(&tmp_path)
        .map_err(|e| format!("Cannot create staging file at {:?}: {}", tmp_path, e))?;

    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;

    while let Some(chunk_result) = stream.next().await {
        let chunk = chunk_result.map_err(|e| format!("Download interrupted: {}", e))?;
        file.write_all(&chunk)
            .map_err(|e| format!("Write error: {}", e))?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;

        if total > 0 {
            let progress = (downloaded as f64 / total as f64) * 95.0;
            let mb_done = downloaded as f64 / 1_048_576.0;
            let mb_total = total as f64 / 1_048_576.0;
            emit_progress(
                app_handle,
                "yt-dlp",
                progress,
                "downloading",
                &format!("{:.1} MB / {:.1} MB", mb_done, mb_total),
            );
        }
    }

    file.flush().map_err(|e| format!("Flush error: {}", e))?;
    drop(file);

    if downloaded == 0 {
        return Err("Downloaded yt-dlp binary was empty".to_string());
    }

    emit_progress(
        app_handle,
        "yt-dlp",
        97.0,
        "downloading",
        "Verifying SHA-256 checksum...",
    );

    let actual_sha = sha256_hex(&hasher.finalize());
    let expected_sha = fetch_ytdlp_expected_sha256(asset_name).await?;
    if actual_sha != expected_sha {
        return Err(format!(
            "yt-dlp checksum verification failed (expected {expected_sha}, got {actual_sha})"
        ));
    }

    // On Unix, make executable before atomic swap
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(&tmp_path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(&tmp_path, perms);
        }
    }

    std::fs::rename(&tmp_path, &dest)
        .map_err(|e| format!("Failed to install yt-dlp at {:?}: {}", dest, e))?;
    tmp_guard.disarm();

    emit_progress(
        app_handle,
        "yt-dlp",
        100.0,
        "complete",
        "yt-dlp downloaded and verified!",
    );

    Ok(dest.to_string_lossy().to_string())
}

/// Download ffmpeg from a reliable source with progress events, single-flight
/// locking, RAII temp cleanup, and atomic staging.
#[tauri::command]
pub async fn download_ffmpeg(app_handle: AppHandle) -> Result<String, String> {
    let _guard = FFMPEG_SETUP_LOCK.lock().await;
    match download_ffmpeg_inner(&app_handle).await {
        Ok(path) => Ok(path),
        Err(err) => {
            emit_progress(&app_handle, "ffmpeg", 0.0, "error", &err);
            Err(err)
        }
    }
}

async fn download_ffmpeg_inner(app_handle: &AppHandle) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        let _ = app_handle;
        Err(
            "Automatic ffmpeg download is not supported on macOS. Please install ffmpeg via Homebrew (`brew install ffmpeg`) and restart."
                .to_string(),
        )
    }

    #[cfg(not(target_os = "macos"))]
    {
        use crate::services::binary_resolver::get_app_bin_dir;

        let bin_dir =
            get_app_bin_dir().ok_or_else(|| "Cannot determine app data directory".to_string())?;

        emit_progress(
            app_handle,
            "ffmpeg",
            0.0,
            "downloading",
            "Starting ffmpeg download...",
        );

        #[cfg(windows)]
        let url = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";
        #[cfg(target_os = "linux")]
        let url = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-linux64-gpl.tar.xz";

        let response = HTTP_CLIENT
            .get(url)
            .timeout(std::time::Duration::from_secs(600))
            .send()
            .await
            .map_err(|e| format!("Network error downloading ffmpeg: {}", e))?;

        if !response.status().is_success() {
            return Err(format!(
                "ffmpeg download failed: HTTP {}",
                response.status()
            ));
        }

        let total = response.content_length().unwrap_or(0);
        let archive_path = bin_dir.join(if cfg!(windows) {
            "ffmpeg.zip.tmp"
        } else {
            "ffmpeg.tar.xz.tmp"
        });
        let _archive_guard = TempFileGuard::new(archive_path.clone());

        let mut stream = response.bytes_stream();
        let mut file = std::fs::File::create(&archive_path).map_err(|e| e.to_string())?;
        let mut downloaded: u64 = 0;

        while let Some(chunk_result) = stream.next().await {
            let chunk = chunk_result.map_err(|e| format!("Download interrupted: {}", e))?;
            file.write_all(&chunk).map_err(|e| e.to_string())?;
            downloaded += chunk.len() as u64;

            if total > 0 {
                let progress = (downloaded as f64 / total as f64) * 90.0; // 90% for download
                let mb_done = downloaded as f64 / 1_048_576.0;
                let mb_total = total as f64 / 1_048_576.0;
                emit_progress(
                    app_handle,
                    "ffmpeg",
                    progress,
                    "downloading",
                    &format!("{:.1} MB / {:.1} MB", mb_done, mb_total),
                );
            }
        }

        file.flush().map_err(|e| format!("Flush error: {}", e))?;
        drop(file);

        if downloaded == 0 {
            return Err("Downloaded ffmpeg archive was empty".to_string());
        }

        emit_progress(
            app_handle,
            "ffmpeg",
            91.0,
            "extracting",
            "Extracting ffmpeg...",
        );

        #[cfg(windows)]
        {
            let archive = archive_path.clone();
            let dir = bin_dir.clone();
            tokio::task::spawn_blocking(move || extract_ffmpeg_windows(&archive, &dir))
                .await
                .map_err(|e| format!("Extraction task failed: {e}"))??;
        }
        #[cfg(target_os = "linux")]
        {
            let archive = archive_path.clone();
            let dir = bin_dir.clone();
            tokio::task::spawn_blocking(move || extract_ffmpeg_linux(&archive, &dir))
                .await
                .map_err(|e| format!("Extraction task failed: {e}"))??;
        }

        let binary_name = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        let ffmpeg_path = bin_dir.join(binary_name);

        emit_progress(
            app_handle,
            "ffmpeg",
            100.0,
            "complete",
            "ffmpeg downloaded successfully!",
        );

        Ok(ffmpeg_path.to_string_lossy().to_string())
    }
}

#[cfg(windows)]
fn extract_ffmpeg_windows(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;

    let ffmpeg_tmp = dest_dir.join("ffmpeg.exe.tmp");
    let ffprobe_tmp = dest_dir.join("ffprobe.exe.tmp");
    let mut ffmpeg_guard = TempFileGuard::new(ffmpeg_tmp.clone());
    let mut ffprobe_guard = TempFileGuard::new(ffprobe_tmp.clone());

    let mut got_ffmpeg = false;
    let mut got_ffprobe = false;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();

        let target = if name.ends_with("/bin/ffmpeg.exe") || name.ends_with("\\bin\\ffmpeg.exe") {
            Some((&ffmpeg_tmp, &mut got_ffmpeg))
        } else if name.ends_with("/bin/ffprobe.exe") || name.ends_with("\\bin\\ffprobe.exe") {
            Some((&ffprobe_tmp, &mut got_ffprobe))
        } else {
            None
        };

        if let Some((tmp_dest, flag)) = target {
            let mut out = std::fs::File::create(tmp_dest).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
            *flag = true;
            if got_ffmpeg && got_ffprobe {
                break;
            }
        }
    }

    if !got_ffmpeg {
        return Err(
            "ffmpeg.exe not found in the archive. The archive structure may have changed."
                .to_string(),
        );
    }
    if !got_ffprobe {
        return Err(
            "ffprobe.exe not found in the archive. The archive structure may have changed."
                .to_string(),
        );
    }

    std::fs::rename(&ffmpeg_tmp, dest_dir.join("ffmpeg.exe")).map_err(|e| e.to_string())?;
    ffmpeg_guard.disarm();
    std::fs::rename(&ffprobe_tmp, dest_dir.join("ffprobe.exe")).map_err(|e| e.to_string())?;
    ffprobe_guard.disarm();
    Ok(())
}

#[cfg(target_os = "linux")]
fn extract_ffmpeg_linux(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let ffmpeg_tmp = dest_dir.join("ffmpeg.tmp");
    let ffprobe_tmp = dest_dir.join("ffprobe.tmp");
    let mut ffmpeg_guard = TempFileGuard::new(ffmpeg_tmp.clone());
    let mut ffprobe_guard = TempFileGuard::new(ffprobe_tmp.clone());

    for (bin, tmp_dest) in [("ffmpeg", &ffmpeg_tmp), ("ffprobe", &ffprobe_tmp)] {
        let output = std::process::Command::new("tar")
            .args([
                "-xf",
                archive_path.to_str().unwrap_or(""),
                "--wildcards",
                &format!("*/bin/{bin}"),
                "-O",
            ])
            .output()
            .map_err(|e| e.to_string())?;

        if !output.status.success() {
            return Err(format!(
                "Failed to extract {bin}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }

        std::fs::write(tmp_dest, &output.stdout).map_err(|e| e.to_string())?;
        if let Ok(meta) = std::fs::metadata(tmp_dest) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(tmp_dest, perms);
        }
    }

    std::fs::rename(&ffmpeg_tmp, dest_dir.join("ffmpeg")).map_err(|e| e.to_string())?;
    ffmpeg_guard.disarm();
    std::fs::rename(&ffprobe_tmp, dest_dir.join("ffprobe")).map_err(|e| e.to_string())?;
    ffprobe_guard.disarm();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parse_sha256_sums_matches_exact_asset() {
        let manifest = "\
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  yt-dlp
fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 *yt-dlp.exe
ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789  yt-dlp_macos
";
        assert_eq!(
            parse_sha256_sums(manifest, "yt-dlp.exe").as_deref(),
            Some("fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210")
        );
        assert_eq!(
            parse_sha256_sums(manifest, "yt-dlp_macos").as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
        assert!(parse_sha256_sums(manifest, "yt-dlp_missing").is_none());
    }

    #[test]
    fn temp_file_guard_cleans_up_unless_disarmed() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!("ytdl_guard_test_{nanos}.tmp"));
        std::fs::write(&tmp, b"partial").unwrap();

        {
            let _guard = TempFileGuard::new(tmp.clone());
        }
        assert!(!tmp.exists());

        std::fs::write(&tmp, b"kept").unwrap();
        {
            let mut guard = TempFileGuard::new(tmp.clone());
            guard.disarm();
        }
        assert!(tmp.exists());
        let _ = std::fs::remove_file(&tmp);
    }
}

use crate::database::run_db;
use crate::security::path_validator::{has_unsafe_path_prefix, strip_verbatim_prefix};
use crate::services::binary_resolver::{get_binary_version, resolve_binary};
use crate::AppState;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryInfo {
    pub name: String,
    pub path: Option<String>,
    pub version: Option<String>,
    pub found: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryStatus {
    pub ytdlp: BinaryInfo,
    pub ffmpeg: BinaryInfo,
}

/// Validates that `raw_path` is a non-UNC local existing directory contained within
/// `allowed_roots` (configured/default download roots) or matching one of `known_dirs`.
fn validate_open_folder_target(
    raw_path: &str,
    allowed_roots: &[PathBuf],
    known_dirs: &[PathBuf],
) -> Result<PathBuf, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("Directory path cannot be empty".to_string());
    }
    if has_unsafe_path_prefix(trimmed) {
        return Err("Network or null-byte paths are not allowed".to_string());
    }

    let canonical_target = Path::new(trimmed)
        .canonicalize()
        .map_err(|_| "Directory does not exist".to_string())?;
    if canonical_target
        .to_string_lossy()
        .to_ascii_uppercase()
        .starts_with(r"\\?\UNC\")
    {
        return Err("Network UNC paths are not allowed".to_string());
    }
    if !canonical_target.is_dir() {
        return Err("Path is not a directory".to_string());
    }

    let in_allowed_root = allowed_roots.iter().any(|root| {
        root.canonicalize()
            .map(|cr| canonical_target.starts_with(cr))
            .unwrap_or(false)
    });

    let matches_known_dir = known_dirs.iter().any(|dir| {
        dir.canonicalize()
            .map(|cd| canonical_target == cd)
            .unwrap_or(false)
    });

    if !in_allowed_root && !matches_known_dir {
        return Err("Access denied: folder is outside allowed download directories".to_string());
    }

    Ok(strip_verbatim_prefix(canonical_target))
}

#[tauri::command]
pub async fn open_folder(path: String, state: State<'_, AppState>) -> Result<(), String> {
    // Reject UNC/null-byte paths before reading state or touching the filesystem.
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("Directory path cannot be empty".to_string());
    }
    if has_unsafe_path_prefix(trimmed) {
        return Err("Network or null-byte paths are not allowed".to_string());
    }

    let (download_dir, known_db_paths) = run_db(&state.db, |db| {
        Ok((
            db.get_setting("downloadDir")
                .unwrap_or_default()
                .unwrap_or_default(),
            db.get_known_download_paths().unwrap_or_default(),
        ))
    })
    .await
    .map_err(|e| e.to_string())?;

    let mut allowed_roots = Vec::new();
    if !download_dir.trim().is_empty() && !has_unsafe_path_prefix(download_dir.trim()) {
        allowed_roots.push(PathBuf::from(download_dir.trim()));
    } else if let Some(default_dl) = dirs::download_dir().or_else(dirs::home_dir) {
        allowed_roots.push(default_dl);
    }

    let mut known_dirs: Vec<PathBuf> = known_db_paths
        .into_iter()
        .filter(|p| !has_unsafe_path_prefix(p))
        .filter_map(|p| {
            let pb = PathBuf::from(&p);
            if pb.is_dir() {
                Some(pb)
            } else {
                pb.parent().map(Path::to_path_buf)
            }
        })
        .collect();

    // Include active/completed in-memory jobs (e.g. when keepHistory is disabled).
    {
        let mgr = state.download_manager.lock().await;
        for job in mgr.jobs.values() {
            if let Some(ref fp) = job.file_path {
                if !has_unsafe_path_prefix(fp) {
                    if let Some(parent) = Path::new(fp).parent() {
                        known_dirs.push(parent.to_path_buf());
                    }
                }
            }
        }
    }

    let safe_dir = validate_open_folder_target(trimmed, &allowed_roots, &known_dirs)?;

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&safe_dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("--")
            .arg(&safe_dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&safe_dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[tauri::command]
pub async fn check_binaries(state: State<'_, AppState>) -> Result<BinaryStatus, String> {
    let (ytdlp_override, ffmpeg_override) = run_db(&state.db, |db| {
        Ok((
            db.get_setting("ytdlpPath").unwrap_or_default(),
            db.get_setting("ffmpegPath").unwrap_or_default(),
        ))
    })
    .await
    .map_err(|e| e.to_string())?;

    let ytdlp_path = resolve_binary("yt-dlp", ytdlp_override.as_deref());
    let ffmpeg_path = resolve_binary("ffmpeg", ffmpeg_override.as_deref());

    let ytdlp_version = ytdlp_path
        .as_ref()
        .and_then(|p| get_binary_version(p, &["--version"]));
    let ffmpeg_version = ffmpeg_path.as_ref().and_then(|p| {
        get_binary_version(p, &["-version"]).map(|v| v.lines().next().unwrap_or("").to_string())
    });

    Ok(BinaryStatus {
        ytdlp: BinaryInfo {
            name: "yt-dlp".to_string(),
            found: ytdlp_path.is_some(),
            path: ytdlp_path,
            version: ytdlp_version,
        },
        ffmpeg: BinaryInfo {
            name: "ffmpeg".to_string(),
            found: ffmpeg_path.is_some(),
            path: ffmpeg_path,
            version: ffmpeg_version,
        },
    })
}

#[tauri::command]
pub async fn select_folder(app_handle: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tokio::task::spawn_blocking(move || {
        let folder = app_handle.dialog().file().blocking_pick_folder();
        folder.map(|p| p.to_string())
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn select_cookie_file(app_handle: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tokio::task::spawn_blocking(move || {
        let file = app_handle
            .dialog()
            .file()
            .add_filter("Cookies", &["txt"])
            .blocking_pick_file();
        file.map(|p| p.to_string())
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ytdl_sys_test_{}_{}", name, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn open_folder_rejects_unc_and_outside_dirs() {
        let root = make_temp_dir("allowed");
        let outside = make_temp_dir("outside");
        let sub = root.join("Creator");
        fs::create_dir_all(&sub).unwrap();

        assert!(
            validate_open_folder_target(r"\\attacker\share", std::slice::from_ref(&root), &[])
                .is_err()
        );
        assert!(
            validate_open_folder_target("//attacker/share", std::slice::from_ref(&root), &[])
                .is_err()
        );
        assert!(validate_open_folder_target(
            outside.to_str().unwrap(),
            std::slice::from_ref(&root),
            &[]
        )
        .is_err());
        assert!(validate_open_folder_target(
            sub.to_str().unwrap(),
            std::slice::from_ref(&root),
            &[]
        )
        .is_ok());
        assert!(validate_open_folder_target(
            outside.to_str().unwrap(),
            std::slice::from_ref(&root),
            std::slice::from_ref(&outside),
        )
        .is_ok());

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}

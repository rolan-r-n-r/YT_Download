use crate::database::run_db;
use crate::security::path_validator::{
    strip_verbatim_prefix, validate_download_dir, validate_filename_template, validate_job_id,
    validate_path, validate_path_before_create,
};
use crate::security::url_validator::validate_url;
use crate::services::download_manager::{DownloadManager, DownloadOptions};
use crate::AppState;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, State};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleOptions {
    pub enabled: bool,
    pub language: String,
    pub mode: String, // "embed" | "sidecar"
    pub include_auto: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvancedOptions {
    /// "auto" | "h264" | "vp9" | "av1"
    pub video_codec: String,
    /// "mp3" | "opus" | "m4a" | "flac" | "wav"
    pub audio_format: String,
    /// Bitrate in kbps for lossy audio (e.g. "192").
    pub audio_quality: String,
    /// Embed the thumbnail as cover art / poster.
    pub embed_thumbnail: bool,
    /// SponsorBlock categories to remove. Empty = disabled.
    pub sponsorblock_categories: Vec<String>,
}

impl Default for AdvancedOptions {
    fn default() -> Self {
        Self {
            video_codec: "auto".to_string(),
            audio_format: "mp3".to_string(),
            audio_quality: "192".to_string(),
            embed_thumbnail: false,
            sponsorblock_categories: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartDownloadOptions {
    pub url: String,
    pub quality: String,
    pub audio_only: bool,
    pub subtitle_options: SubtitleOptions,
    pub output_dir: Option<String>,
    /// Advanced format options. Optional for backward compatibility — defaults applied when absent.
    #[serde(default)]
    pub advanced: Option<AdvancedOptions>,
    // ── Display metadata from the frontend video-info fetch ────────────────────
    // Persisted so the queue shows real titles/thumbnails after a restart.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub uploader: Option<String>,
    #[serde(default)]
    pub duration: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadJobDto {
    pub job_id: String,
    pub url: String,
    pub title: String,
    pub thumbnail: Option<String>,
    pub uploader: Option<String>,
    pub duration: Option<u64>,
    pub quality: String,
    pub audio_only: bool,
    pub format: String,
    pub status: String,
    pub progress: f64,
    pub speed: String,
    pub eta: String,
    pub error: Option<String>,
    pub file_path: Option<String>,
    pub file_size: Option<u64>,
    pub created_at: i64,
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueStateDto {
    pub jobs: Vec<DownloadJobDto>,
    pub active_count: usize,
    pub max_concurrent: usize,
}

const ALLOWED_VIDEO_CODECS: &[&str] = &["", "auto", "h264", "avc", "avc1", "vp9", "av1", "av01"];
const ALLOWED_AUDIO_FORMATS: &[&str] = &["", "mp3", "opus", "m4a", "flac", "wav"];
const ALLOWED_SPONSORBLOCK_CATEGORIES: &[&str] = &[
    "sponsor",
    "intro",
    "outro",
    "selfpromo",
    "interaction",
    "music_offtopic",
    "preview",
    "filler",
];

fn validate_download_options(opts: &mut StartDownloadOptions) -> Result<(), String> {
    let q = match opts.quality.trim().to_ascii_lowercase().as_str() {
        "8k" => "4320p".to_string(),
        "4k" => "2160p".to_string(),
        "2k" => "1440p".to_string(),
        other => other.to_string(),
    };
    let valid_quality = q == "best"
        || q == "audio"
        || q.strip_suffix('p')
            .unwrap_or(&q)
            .parse::<u32>()
            .map(|h| (1..=16384).contains(&h))
            .unwrap_or(false);
    if !valid_quality {
        return Err(format!("Invalid quality value: '{}'", opts.quality));
    }
    opts.quality = q;

    let sub_mode = opts.subtitle_options.mode.trim().to_ascii_lowercase();
    if sub_mode != "embed" && sub_mode != "sidecar" {
        return Err(format!(
            "Invalid subtitle mode: '{}'",
            opts.subtitle_options.mode
        ));
    }
    opts.subtitle_options.mode = sub_mode;

    let sub_lang = opts.subtitle_options.language.trim();
    if sub_lang.is_empty() {
        if opts.subtitle_options.enabled {
            return Err("Subtitle language cannot be empty when subtitles are enabled".to_string());
        }
        opts.subtitle_options.language = "en".to_string();
    } else {
        let valid_lang = sub_lang.len() <= 32
            && !sub_lang.starts_with('-')
            && sub_lang
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if !valid_lang {
            return Err(format!(
                "Invalid subtitle language: '{}'",
                opts.subtitle_options.language
            ));
        }
        opts.subtitle_options.language = sub_lang.to_string();
    }

    if let Some(ref mut adv) = opts.advanced {
        let vcodec = adv.video_codec.trim().to_ascii_lowercase();
        if !ALLOWED_VIDEO_CODECS.contains(&vcodec.as_str()) {
            return Err(format!("Unsupported video codec: '{}'", adv.video_codec));
        }
        adv.video_codec = vcodec;

        let afmt = adv.audio_format.trim().to_ascii_lowercase();
        if !ALLOWED_AUDIO_FORMATS.contains(&afmt.as_str()) {
            return Err(format!("Unsupported audio format: '{}'", adv.audio_format));
        }
        adv.audio_format = afmt;

        let aq = adv.audio_quality.trim();
        let valid_aq = aq.is_empty()
            || aq == "0"
            || aq
                .parse::<u32>()
                .map(|kbps| (32..=512).contains(&kbps))
                .unwrap_or(false);
        if !valid_aq {
            return Err(format!("Invalid audio bitrate: '{}'", adv.audio_quality));
        }
        adv.audio_quality = aq.to_string();

        for cat in &mut adv.sponsorblock_categories {
            let norm = cat.trim().to_ascii_lowercase();
            if !ALLOWED_SPONSORBLOCK_CATEGORIES.contains(&norm.as_str()) {
                return Err(format!("Unsupported SponsorBlock category: '{}'", cat));
            }
            *cat = norm;
        }
    }

    Ok(())
}

#[tauri::command]
pub async fn start_download(
    mut opts: StartDownloadOptions,
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<String, String> {
    let validated_url = validate_url(&opts.url).map_err(|e| e.to_string())?;
    validate_download_options(&mut opts)?;

    let job_id = Uuid::new_v4().to_string();

    // Get settings for output directory, template, cookies, and concurrency limit
    let (download_dir, file_name_template, cookie_browser, cookie_file, max_concurrent) =
        run_db(&state.db, |db| {
            let download_dir = db
                .get_setting("downloadDir")
                .unwrap_or_default()
                .unwrap_or_default();
            let file_name_template = db
                .get_setting("fileNameTemplate")
                .unwrap_or_default()
                .unwrap_or_else(|| "%(title)s.%(ext)s".to_string());
            let cookie_browser = db
                .get_setting("cookieBrowser")
                .unwrap_or_default()
                .unwrap_or_else(|| "none".to_string());
            let cookie_file = db
                .get_setting("cookieFile")
                .unwrap_or_default()
                .unwrap_or_default();
            let max_concurrent = db
                .get_settings()
                .map(|s| s.max_concurrent_downloads as usize)
                .unwrap_or(2);
            Ok((
                download_dir,
                file_name_template,
                cookie_browser,
                cookie_file,
                max_concurrent,
            ))
        })
        .await
        .map_err(|e| e.to_string())?;
    // Defense-in-depth: reject traversal in template even for pre-existing DB rows.
    validate_filename_template(&file_name_template).map_err(|e| e.to_string())?;

    // Resolve and validate the trusted base download directory BEFORE creating directories.
    let base_dir: PathBuf = if !download_dir.trim().is_empty() {
        validate_download_dir(&download_dir)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Download directory cannot be empty".to_string())?
    } else {
        let default_dir =
            dirs::download_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_default());
        validate_download_dir(&default_dir.to_string_lossy())
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Cannot resolve default download directory".to_string())?
    };

    // Per-download override, if any; validated against base_dir BEFORE create_dir_all.
    let raw_output_dir = opts
        .output_dir
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| base_dir.to_string_lossy().to_string());
    let planned_output_dir =
        validate_path_before_create(&raw_output_dir, &base_dir).map_err(|e| e.to_string())?;

    // Only create directories after pre-validation confirms containment.
    std::fs::create_dir_all(&base_dir).map_err(|e| format!("Cannot create base dir: {}", e))?;
    std::fs::create_dir_all(&planned_output_dir)
        .map_err(|e| format!("Cannot create output dir: {}", e))?;

    // Post-creation canonical check (defense-in-depth against symlinks).
    let output_dir = strip_verbatim_prefix(
        validate_path(
            &planned_output_dir.to_string_lossy(),
            &base_dir.to_string_lossy(),
        )
        .map_err(|e| e.to_string())?,
    )
    .to_string_lossy()
    .to_string();

    let advanced = opts.advanced.unwrap_or_default();

    let download_opts = DownloadOptions {
        job_id: job_id.clone(),
        url: validated_url,
        quality: opts.quality,
        audio_only: opts.audio_only,
        subtitle_enabled: opts.subtitle_options.enabled,
        subtitle_language: opts.subtitle_options.language,
        subtitle_mode: opts.subtitle_options.mode,
        subtitle_include_auto: opts.subtitle_options.include_auto,
        output_dir,
        file_name_template,
        cookie_browser,
        cookie_file,
        video_codec: advanced.video_codec,
        audio_format: advanced.audio_format,
        audio_quality: advanced.audio_quality,
        embed_thumbnail: advanced.embed_thumbnail,
        sponsorblock_categories: advanced.sponsorblock_categories,
        title: opts.title,
        thumbnail: opts.thumbnail,
        uploader: opts.uploader,
        duration: opts.duration,
    };

    DownloadManager::add_download(
        &state.download_manager,
        download_opts,
        max_concurrent,
        app_handle,
        state.db.clone(),
    )
    .await
    .map_err(|e| e.to_string())?;

    Ok(job_id)
}

#[tauri::command]
pub async fn cancel_download(
    job_id: String,
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<(), String> {
    validate_job_id(&job_id).map_err(|e| e.to_string())?;
    DownloadManager::cancel_download(&state.download_manager, &state.db, &job_id, &app_handle)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn pause_download(
    job_id: String,
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<(), String> {
    validate_job_id(&job_id).map_err(|e| e.to_string())?;
    DownloadManager::pause_download(&state.download_manager, &state.db, &job_id, &app_handle)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn resume_download(
    job_id: String,
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<(), String> {
    validate_job_id(&job_id).map_err(|e| e.to_string())?;
    DownloadManager::resume_download(&state.download_manager, &state.db, &job_id, app_handle)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn retry_download(
    job_id: String,
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<(), String> {
    validate_job_id(&job_id).map_err(|e| e.to_string())?;
    DownloadManager::retry_download(&state.download_manager, &state.db, &job_id, app_handle)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn remove_job(
    job_id: String,
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<(), String> {
    validate_job_id(&job_id).map_err(|e| e.to_string())?;
    DownloadManager::remove_job(&state.download_manager, &state.db, &job_id, &app_handle)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn clear_finished(
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<(), String> {
    DownloadManager::clear_finished(&state.download_manager, &state.db, &app_handle).await;
    Ok(())
}

#[tauri::command]
pub async fn get_queue(state: State<'_, AppState>) -> Result<QueueStateDto, String> {
    let manager = state.download_manager.lock().await;
    let jobs = manager.get_all_jobs();
    let active_count = manager.active_count();
    let max_concurrent = manager.max_concurrent();

    let job_dtos = jobs
        .into_iter()
        .map(|j| DownloadJobDto {
            job_id: j.job_id,
            url: j.url,
            title: j.title,
            thumbnail: j.thumbnail,
            uploader: j.uploader,
            duration: j.duration,
            quality: j.quality,
            audio_only: j.audio_only,
            format: j.format,
            status: format!("{:?}", j.status).to_lowercase(),
            progress: j.progress,
            speed: j.speed,
            eta: j.eta,
            error: j.error,
            file_path: j.file_path,
            file_size: j.file_size,
            created_at: j.created_at,
            completed_at: j.completed_at,
        })
        .collect();

    Ok(QueueStateDto {
        jobs: job_dtos,
        active_count,
        max_concurrent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_opts() -> StartDownloadOptions {
        StartDownloadOptions {
            url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string(),
            quality: "1080p".to_string(),
            audio_only: false,
            subtitle_options: SubtitleOptions {
                enabled: true,
                language: "en-US".to_string(),
                mode: "embed".to_string(),
                include_auto: false,
            },
            output_dir: None,
            advanced: Some(AdvancedOptions::default()),
            title: None,
            thumbnail: None,
            uploader: None,
            duration: None,
        }
    }

    #[test]
    fn download_options_accepts_valid_and_normalizes_4k() {
        let mut opts = sample_opts();
        opts.quality = "4K".to_string();
        validate_download_options(&mut opts).unwrap();
        assert_eq!(opts.quality, "2160p");
    }

    #[test]
    fn download_options_rejects_injected_values() {
        let mut bad_quality = sample_opts();
        bad_quality.quality = "1080p]+bestaudio/best --exec calc".to_string();
        assert!(validate_download_options(&mut bad_quality).is_err());

        let mut bad_sub_lang = sample_opts();
        bad_sub_lang.subtitle_options.language = "--exec=evil".to_string();
        assert!(validate_download_options(&mut bad_sub_lang).is_err());

        let mut bad_sub_mode = sample_opts();
        bad_sub_mode.subtitle_options.mode = "raw".to_string();
        assert!(validate_download_options(&mut bad_sub_mode).is_err());

        let mut bad_sb = sample_opts();
        bad_sb.advanced.as_mut().unwrap().sponsorblock_categories = vec!["all".to_string()];
        assert!(validate_download_options(&mut bad_sb).is_err());

        let mut bad_codec = sample_opts();
        bad_codec.advanced.as_mut().unwrap().video_codec = "hevc]".to_string();
        assert!(validate_download_options(&mut bad_codec).is_err());
    }
}

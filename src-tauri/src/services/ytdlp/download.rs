use anyhow::{anyhow, Result};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Instant, SystemTime};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::watch;

use crate::security::path_validator::{
    has_unsafe_path_prefix, strip_verbatim_prefix, validate_cookie_browser, validate_cookie_file,
    validate_path,
};
use crate::security::url_validator::sanitize_for_logging;
use crate::services::binary_resolver::{configure_tokio_command, resolve_binary};
use crate::services::download_manager::job::ControlSignal;
use crate::services::ytdlp::progress::{parse_progress_line, ProgressTracker};

// ─── Event Payloads ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEventPayload {
    pub job_id: String,
    pub progress: f64,
    pub speed: String,
    pub eta: String,
    pub status: String,
    pub total_size: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteEventPayload {
    pub job_id: String,
    pub file_path: String,
    pub file_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorEventPayload {
    pub job_id: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelledEventPayload {
    pub job_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PausedEventPayload {
    pub job_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumedEventPayload {
    pub job_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetriedEventPayload {
    pub job_id: String,
}

// ─── Download Args ─────────────────────────────────────────────────────────────

pub struct DownloadArgs {
    pub job_id: String,
    pub url: String,
    pub quality: String,
    pub audio_only: bool,
    pub subtitle_enabled: bool,
    pub subtitle_language: String,
    pub subtitle_mode: String, // "embed" | "sidecar"
    pub subtitle_include_auto: bool,
    pub output_dir: String,
    pub file_name_template: String,
    /// Browser to pull cookies from (e.g. "chrome", "edge", "firefox"). Empty = none.
    pub cookie_browser: String,
    /// Path to a cookies.txt file. When non-empty, passed via `--cookies` and takes
    /// precedence over `cookie_browser` (bulletproof on Windows where browser cookie
    /// decryption can fail). Empty = fall back to browser extraction.
    pub cookie_file: String,
    /// Preferred video codec: "auto" | "h264" | "vp9" | "av1". Empty/"auto" = no constraint.
    pub video_codec: String,
    /// Audio output format for audio-only downloads: "mp3" | "opus" | "m4a" | "flac" | "wav".
    pub audio_format: String,
    /// Audio bitrate in kbps for lossy audio formats (e.g. "192"). Ignored for flac/wav.
    pub audio_quality: String,
    /// Embed the video thumbnail as cover art (audio) / poster (video).
    pub embed_thumbnail: bool,
    /// SponsorBlock categories to remove (e.g. ["sponsor", "intro"]). Empty = disabled.
    pub sponsorblock_categories: Vec<String>,
    /// Optional validated user override path for `yt-dlp`.
    pub ytdlp_override: Option<String>,
    /// Optional validated user override path for `ffmpeg`.
    pub ffmpeg_override: Option<String>,
    /// Shared set of canonicalized output file paths already claimed by completed jobs.
    pub claimed_paths: Arc<StdMutex<HashSet<PathBuf>>>,
}

const PRINT_FILEPATH_PREFIX: &str = "__YTDLP_FILEPATH__:";
const INACTIVITY_TIMEOUT_MS: u64 = 10 * 60 * 1000;
const WATCHDOG_POLL_INTERVAL_SECS: u64 = 15;

fn is_inactive_timed_out(elapsed_ms: u64, last_activity_ms: u64, limit_ms: u64) -> bool {
    elapsed_ms.saturating_sub(last_activity_ms) >= limit_ms
}

/// Build an output path template using `PathBuf::join` so drive roots like `D:\`
/// remain `D:\template` instead of turning into drive-relative `D:/template`.
#[cfg(all(test, windows))]
fn join_output_template(output_dir: &str, file_name_template: &str) -> PathBuf {
    PathBuf::from(output_dir).join(file_name_template)
}

pub(crate) fn normalize_claimed_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

impl DownloadArgs {
    /// True when a browser is configured for cookie extraction.
    fn has_cookie_browser(&self) -> bool {
        let b = self.cookie_browser.trim();
        !b.is_empty() && !b.eq_ignore_ascii_case("none")
    }
}

/// Map a user-facing codec choice to the yt-dlp `vcodec` prefix used in `-f` filters.
/// Returns None for "auto"/empty (no codec constraint).
fn vcodec_prefix(codec: &str) -> Option<&'static str> {
    match codec.trim().to_lowercase().as_str() {
        "h264" | "avc" | "avc1" => Some("avc1"),
        "vp9" => Some("vp9"),
        "av1" | "av01" => Some("av01"),
        _ => None, // "auto", "", or unknown → let yt-dlp pick the best
    }
}

/// Build the `--audio-quality` value for the chosen audio format.
/// Lossless formats (flac/wav) ignore bitrate → use yt-dlp's best ("0").
/// Lossy formats take a kbps value (e.g. "192" → "192K"); falls back to "192K".
fn audio_quality_arg(audio_format: &str, bitrate: &str) -> String {
    match audio_format.trim().to_lowercase().as_str() {
        "flac" | "wav" => "0".to_string(),
        _ => {
            let b = bitrate.trim();
            if b.is_empty() || !b.chars().all(|c| c.is_ascii_digit()) {
                "192K".to_string()
            } else {
                format!("{}K", b)
            }
        }
    }
}

// ─── Public entry point ────────────────────────────────────────────────────────

/// Executes a yt-dlp download, emitting Tauri events for progress.
///
/// # Control mechanism
/// `control_rx` is a `watch::Receiver<ControlSignal>` that the manager sends to:
///   - `ControlSignal::Pause`  → kill process, preserve partial files, return `Err("__paused__")`
///   - `ControlSignal::Cancel` → kill process, delete partial files, return `Err("__cancelled__")`
///
/// The watcher uses `tokio::select!` for immediate reaction (no polling delay).
///
/// # Process killing (Windows)
/// Instead of `taskkill /F /T` (which spawns a new process), we use Windows Job Objects:
/// the spawned yt-dlp process is immediately assigned to a Job Object. Calling
/// `TerminateJobObject` atomically kills yt-dlp and every child (e.g., ffmpeg) it spawned,
/// including processes that were forked after assignment. This is the correct OS-level approach.
///
/// # Process killing (Unix)
/// We send SIGKILL to the process group so ffmpeg children are killed along with yt-dlp.
pub async fn run_download(
    args: DownloadArgs,
    app_handle: AppHandle,
    control_rx: watch::Receiver<ControlSignal>,
) -> Result<String> {
    let ytdlp = resolve_binary("yt-dlp", args.ytdlp_override.as_deref())
        .ok_or_else(|| anyhow!("yt-dlp not found. Please go to Settings."))?;
    let ffmpeg = resolve_binary("ffmpeg", args.ffmpeg_override.as_deref());

    let mut cmd_args: Vec<String> = Vec::new();

    // ── Output format & quality ────────────────────────────────────────────────
    if args.audio_only {
        let audio_format = if args.audio_format.trim().is_empty() {
            "mp3".to_string()
        } else {
            args.audio_format.trim().to_string()
        };
        cmd_args.extend([
            "-x".to_string(),
            "--audio-format".to_string(),
            audio_format.clone(),
            "--audio-quality".to_string(),
            audio_quality_arg(&audio_format, &args.audio_quality),
        ]);
        // Cover art: embed the thumbnail into the audio container.
        // yt-dlp can only embed into certain containers — WAV has no standard
        // cover-art chunk, so requesting it there makes postprocessing fail.
        // Skip the flag for unsupported formats so the download still succeeds.
        const THUMB_AUDIO_OK: &[&str] = &["mp3", "m4a", "mka", "ogg", "opus", "flac"];
        if args.embed_thumbnail && THUMB_AUDIO_OK.contains(&audio_format.as_str()) {
            cmd_args.push("--embed-thumbnail".to_string());
        } else if args.embed_thumbnail {
            log::info!(
                "Skipping thumbnail embed: {} does not support cover art",
                audio_format
            );
        }
    } else {
        // Optional codec constraint (e.g. avc1/vp9/av01) injected into each video selector.
        let vcodec = vcodec_prefix(&args.video_codec);
        let vfilter = vcodec
            .map(|c| format!("[vcodec^={}]", c))
            .unwrap_or_default();

        let quality_height = args.quality.replace('p', "");
        let height_filter = if !quality_height.is_empty() && quality_height != "best" {
            format!("[height<={}]", quality_height)
        } else {
            String::new()
        };

        // bestvideo<codec><height>+bestaudio / fallbacks that progressively drop constraints.
        let format_selector = format!(
            "bestvideo{vf}{hf}+bestaudio/bestvideo{hf}+bestaudio/best{hf}/best",
            vf = vfilter,
            hf = height_filter,
        );
        cmd_args.extend(["-f".to_string(), format_selector]);

        // vp9/av1 don't mux cleanly into mp4 — use mkv so the merge never fails.
        let merge_format = match vcodec {
            Some("vp9") | Some("av01") => "mkv",
            _ => "mp4",
        };
        cmd_args.extend([
            "--merge-output-format".to_string(),
            merge_format.to_string(),
        ]);

        // Embed thumbnail as a poster/cover when requested.
        if args.embed_thumbnail {
            cmd_args.push("--embed-thumbnail".to_string());
        }
    }

    // ── SponsorBlock (applies to both audio and video) ──────────────────────────
    if !args.sponsorblock_categories.is_empty() {
        cmd_args.extend([
            "--sponsorblock-remove".to_string(),
            args.sponsorblock_categories.join(","),
        ]);
    }

    // ── Subtitles ──────────────────────────────────────────────────────────────
    if args.subtitle_enabled && !args.audio_only {
        if args.subtitle_include_auto {
            cmd_args.push("--write-auto-subs".to_string());
        }
        cmd_args.extend([
            "--write-subs".to_string(),
            "--sub-lang".to_string(),
            args.subtitle_language.clone(),
        ]);
        if args.subtitle_mode == "embed" {
            cmd_args.push("--embed-subs".to_string());
        } else {
            cmd_args.extend(["--convert-subs".to_string(), "srt".to_string()]);
        }
    }

    // ── Output path & per-job temp isolation ──────────────────────────────────
    // Using `--paths home:` + `--paths temp:` with a relative `-o` template isolates
    // each job's intermediate `.part`/`.ytdl`/`fNNN` fragments inside its own temp
    // folder so cancelling one job never deletes fragments of concurrent downloads.
    let job_temp_dir = job_temp_dir_for(&args.output_dir, &args.job_id);
    std::fs::create_dir_all(&job_temp_dir)
        .map_err(|e| anyhow!("Cannot create job temp dir: {}", e))?;

    cmd_args.extend([
        "--paths".to_string(),
        format!("home:{}", args.output_dir),
        "--paths".to_string(),
        format!("temp:{}", job_temp_dir.to_string_lossy()),
        "-o".to_string(),
        args.file_name_template.clone(),
    ]);

    // ── ffmpeg location ────────────────────────────────────────────────────────
    if let Some(ref ffmpeg_path) = ffmpeg {
        cmd_args.extend(["--ffmpeg-location".to_string(), ffmpeg_path.clone()]);
    }

    // ── Speed & reliability flags ──────────────────────────────────────────────
    cmd_args.extend([
        "--newline".to_string(),
        "--progress".to_string(),
        "--concurrent-fragments".to_string(),
        "4".to_string(),
        "--buffer-size".to_string(),
        "16K".to_string(),
        "--no-warnings".to_string(),
        "--retries".to_string(),
        "5".to_string(),
        "--fragment-retries".to_string(),
        "5".to_string(),
        "--file-access-retries".to_string(),
        "3".to_string(),
        "--geo-bypass".to_string(),
        "--socket-timeout".to_string(),
        "30".to_string(),
        "--add-metadata".to_string(),
        "--no-playlist".to_string(),
        // NOTE: pass both --no-part and --no-continue so yt-dlp restarts cleanly
        // every time without resuming corrupted partial streams.
        "--no-part".to_string(),
        "--no-continue".to_string(),
        // `--print` implies `--simulate` unless `--no-simulate` is explicitly passed.
        "--no-simulate".to_string(),
        "--print".to_string(),
        format!("after_move:{PRINT_FILEPATH_PREFIX}%(filepath)s"),
    ]);

    // ── Cookies (file takes precedence, applies to every site) ─────────────────
    // A cookies.txt file is the bulletproof path: works for any site and sidesteps
    // Windows browser-cookie decryption failures (Chrome/Edge App-Bound Encryption).
    let raw_cookie_file = args.cookie_file.trim();
    if !raw_cookie_file.is_empty() {
        if has_unsafe_path_prefix(raw_cookie_file) {
            return Err(anyhow!(
                "Invalid cookie file path: network or null-byte paths are not allowed"
            ));
        }
        let is_txt = std::path::Path::new(raw_cookie_file)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("txt"))
            .unwrap_or(false);
        if !is_txt {
            return Err(anyhow!("Invalid cookie file: must be a .txt file"));
        }
    }

    let validated_cookie_file = if raw_cookie_file.is_empty() {
        None
    } else if !std::path::Path::new(raw_cookie_file).exists() {
        log::warn!(
            "Configured cookie file does not exist — ignoring it: {}",
            raw_cookie_file
        );
        None
    } else {
        validate_cookie_file(raw_cookie_file)?
    };

    if let Some(ref cookie_path) = validated_cookie_file {
        cmd_args.extend([
            "--cookies".to_string(),
            cookie_path.to_string_lossy().to_string(),
        ]);
    }

    let validated_cookie_browser = if args.has_cookie_browser() {
        Some(validate_cookie_browser(&args.cookie_browser)?)
    } else {
        None
    };

    // ── Platform-specific flags ────────────────────────────────────────────────
    let url_host = url::Url::parse(&args.url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_lowercase()))
        .unwrap_or_default();

    if url_host.contains("vimeo") {
        cmd_args.extend([
            "--add-header".to_string(),
            "Referer:https://vimeo.com/".to_string(),
            "--add-header".to_string(),
            "Origin:https://vimeo.com".to_string(),
        ]);
    } else if url_host.contains("instagram") {
        // Referer always helps; cookies only when a browser is explicitly configured.
        // Empty = no cookies → public reels/posts download fine and avoid DPAPI decrypt errors.
        cmd_args.extend([
            "--add-header".to_string(),
            "Referer:https://www.instagram.com/".to_string(),
        ]);
        // Browser cookies only when no cookies.txt file is set (file already added above).
        if validated_cookie_file.is_none() {
            if let Some(ref browser) = validated_cookie_browser {
                cmd_args.extend(["--cookies-from-browser".to_string(), browser.clone()]);
            }
        }
    } else if (url_host.contains("twitter") || url_host.contains("x.com"))
        && validated_cookie_file.is_none()
    {
        if let Some(ref browser) = validated_cookie_browser {
            cmd_args.extend(["--cookies-from-browser".to_string(), browser.clone()]);
        }
    }

    // ── URL (always last) ──────────────────────────────────────────────────────
    cmd_args.push(args.url.clone());

    log::info!(
        "yt-dlp job {} starting ({} args): {}",
        args.job_id,
        cmd_args.len(),
        sanitize_for_logging(&args.url)
    );

    let job_start_time = SystemTime::now();

    // ── Spawn yt-dlp ──────────────────────────────────────────────────────────
    // On Windows: set CREATE_NO_WINDOW so yt-dlp/ffmpeg run silently.
    // The process will be attached to a Job Object immediately after spawn.
    let mut child = {
        let mut cmd = Command::new(&ytdlp);
        cmd.args(&cmd_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        configure_tokio_command(&mut cmd);
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.spawn()
            .map_err(|e| anyhow!("Failed to spawn yt-dlp: {}", e))?
    };

    // Get the OS PID before moving child into the wait call.
    let child_pid = child.id();

    // ── Assign to Windows Job Object ──────────────────────────────────────────
    // This must happen immediately after spawn, before yt-dlp has a chance to
    // fork ffmpeg. Once assigned, TerminateJobObject kills the whole tree atomically.
    #[cfg(windows)]
    let job_object_handle = create_job_object_for_pid(child_pid);
    #[cfg(not(windows))]
    let job_object_handle: Option<()> = None;

    let stdout = child.stdout.take().expect("stdout pipe missing");
    let stderr = child.stderr.take().expect("stderr pipe missing");

    // ── Shared output-file tracker & inactivity watchdog (parsed from yt-dlp output) ──
    let printed_paths: Arc<StdMutex<Vec<String>>> = Arc::new(StdMutex::new(Vec::new()));
    let printed_paths_writer = printed_paths.clone();
    let output_paths: Arc<StdMutex<Vec<String>>> = Arc::new(StdMutex::new(Vec::new()));
    let output_paths_writer = output_paths.clone();
    let watch_start = Instant::now();
    let last_activity_ms = Arc::new(AtomicU64::new(0));

    // ── Stdout task: parse progress + track output file ───────────────────────
    let job_id_for_stdout = args.job_id.clone();
    let app_for_stdout = app_handle.clone();
    let activity_stdout = last_activity_ms.clone();
    let stdout_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stdout).lines();
        let mut tracker = ProgressTracker::new();

        while let Ok(Some(line)) = reader.next_line().await {
            activity_stdout.store(watch_start.elapsed().as_millis() as u64, Ordering::Relaxed);

            // Exact final filepath printed after post-processing/move
            if let Some(printed) = extract_printed_filepath(&line) {
                if let Ok(mut guard) = printed_paths_writer.lock() {
                    if !guard.contains(&printed) {
                        guard.push(printed);
                    }
                }
                continue;
            }

            // Track where yt-dlp writes intermediate and final output files
            if let Some(dest) = extract_destination(&line) {
                if let Ok(mut guard) = output_paths_writer.lock() {
                    if !guard.contains(&dest) {
                        guard.push(dest);
                    }
                }
            }

            // Parse and emit monotonic progress events (no backward jumps across streams)
            if let Some(parsed) = parse_progress_line(&line) {
                if let Some(update) = tracker.record(parsed) {
                    let _ = app_for_stdout.emit(
                        "download://progress",
                        ProgressEventPayload {
                            job_id: job_id_for_stdout.clone(),
                            progress: update.progress,
                            speed: update.speed,
                            eta: update.eta,
                            status: update.status.as_str().to_string(),
                            total_size: update.total_size,
                        },
                    );
                }
            }
        }
    });

    // ── Stderr task: collect error lines concurrently ─────────────────────────
    let activity_stderr = last_activity_ms.clone();
    let stderr_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr).lines();
        let mut lines = Vec::new();
        while let Ok(Some(line)) = reader.next_line().await {
            activity_stderr.store(watch_start.elapsed().as_millis() as u64, Ordering::Relaxed);
            if !line.trim().is_empty() {
                lines.push(line);
            }
        }
        lines
    });

    // ── Control & inactivity watcher ─────────────────────────────────────────
    //
    // Unlike the old 100ms poll loop, tokio::select! wakes immediately when the
    // sender calls `control_tx.send(ControlSignal::Pause/Cancel)`, AND checks an
    // inactivity interval so silent/hung downloads terminate cleanly.
    let jid_for_watcher = args.job_id.clone();
    let app_for_watcher = app_handle.clone();
    let output_dir_for_watcher = args.output_dir.clone();
    let job_temp_dir_for_watcher = job_temp_dir.clone();
    // All destinations parsed from stdout (streams + merged output) for this job only.
    let output_paths_for_watcher = output_paths.clone();

    // We share an Arc<JobHandle> between run_download and control_watcher so the
    // kernel HANDLE is always closed once via Drop on normal/error exit too.
    #[cfg(windows)]
    let watcher_job_handle = job_object_handle.clone();
    #[cfg(not(windows))]
    let watcher_job_handle = job_object_handle;

    let watcher_acted = Arc::new(AtomicBool::new(false));
    let watcher_acted_flag = watcher_acted.clone();
    let timed_out = Arc::new(AtomicBool::new(false));
    let timed_out_flag = timed_out.clone();
    let activity_watcher = last_activity_ms.clone();
    let mut watcher_rx = control_rx.clone();
    let control_watcher = tokio::spawn(async move {
        let mut tick =
            tokio::time::interval(std::time::Duration::from_secs(WATCHDOG_POLL_INTERVAL_SECS));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                changed = watcher_rx.changed() => {
                    if changed.is_err() {
                        // Sender was dropped (manager shut down) — stop without killing
                        break;
                    }
                    let signal = watcher_rx.borrow().clone();
                    match signal {
                        ControlSignal::Run => continue,
                        ControlSignal::Pause => {
                            watcher_acted_flag.store(true, Ordering::Release);
                            log::info!(
                                "Job {} received Pause signal — terminating process tree",
                                jid_for_watcher
                            );
                            kill_process_tree(child_pid, watcher_job_handle.as_ref());
                            let _ = app_for_watcher.emit(
                                "download://paused",
                                PausedEventPayload {
                                    job_id: jid_for_watcher.clone(),
                                },
                            );
                            break;
                        }
                        ControlSignal::Cancel => {
                            watcher_acted_flag.store(true, Ordering::Release);
                            log::info!(
                                "Job {} received Cancel signal — terminating process tree",
                                jid_for_watcher
                            );
                            kill_process_tree(child_pid, watcher_job_handle.as_ref());
                            cleanup_job_temp_dir(&job_temp_dir_for_watcher);
                            if let Ok(dests) = output_paths_for_watcher.lock() {
                                for dest in dests.iter() {
                                    cleanup_tracked_destination(dest, &output_dir_for_watcher);
                                }
                            }
                            let _ = app_for_watcher.emit(
                                "download://cancelled",
                                CancelledEventPayload {
                                    job_id: jid_for_watcher.clone(),
                                },
                            );
                            break;
                        }
                    }
                }
                _ = tick.tick() => {
                    let elapsed = watch_start.elapsed().as_millis() as u64;
                    let last = activity_watcher.load(Ordering::Relaxed);
                    if is_inactive_timed_out(elapsed, last, INACTIVITY_TIMEOUT_MS) {
                        timed_out_flag.store(true, Ordering::Release);
                        log::warn!(
                            "Job {} timed out after {}s with no yt-dlp output — terminating process tree",
                            jid_for_watcher,
                            INACTIVITY_TIMEOUT_MS / 1000
                        );
                        kill_process_tree(child_pid, watcher_job_handle.as_ref());
                        cleanup_job_temp_dir(&job_temp_dir_for_watcher);
                        if let Ok(dests) = output_paths_for_watcher.lock() {
                            for dest in dests.iter() {
                                cleanup_tracked_destination(dest, &output_dir_for_watcher);
                            }
                        }
                        break;
                    }
                }
            }
        }
    });

    // Wait for process to finish (may be killed by the control watcher)
    let status = child
        .wait()
        .await
        .map_err(|e| anyhow!("Failed to wait for yt-dlp: {}", e))?;

    // Shut down helper tasks cleanly
    control_watcher.abort();
    let _ = control_watcher.await;
    stdout_task.await.ok();
    let stderr_lines = stderr_task.await.unwrap_or_default();
    // Explicitly drop our JobHandle reference now that the child and pipe tasks exited.
    #[cfg(windows)]
    drop(job_object_handle);
    #[cfg(not(windows))]
    let _ = job_object_handle;

    // Check the final signal state to determine why the process exited
    let acted = watcher_acted.load(Ordering::Acquire);
    let final_signal = control_rx.borrow().clone();
    match final_signal {
        ControlSignal::Pause => {
            if !acted {
                if status.success() {
                    // Process finished cleanly just before Pause was handled — keep completion.
                    log::info!(
                        "Job {} exited 0 right as Pause arrived — keeping completed download",
                        args.job_id
                    );
                } else {
                    let _ = app_handle.emit(
                        "download://paused",
                        PausedEventPayload {
                            job_id: args.job_id.clone(),
                        },
                    );
                    return Err(anyhow!("__paused__"));
                }
            } else {
                // Process was killed for pause — partial files preserved intentionally.
                return Err(anyhow!("__paused__"));
            }
        }
        ControlSignal::Cancel => {
            if !acted {
                // Cancel signal arrived right as process exited — complete cleanup & emit event.
                cleanup_job_temp_dir(&job_temp_dir);
                if let Ok(dests) = output_paths.lock() {
                    for dest in dests.iter() {
                        cleanup_tracked_destination(dest, &args.output_dir);
                    }
                }
                let _ = app_handle.emit(
                    "download://cancelled",
                    CancelledEventPayload {
                        job_id: args.job_id.clone(),
                    },
                );
            }
            return Err(anyhow!("__cancelled__"));
        }
        ControlSignal::Run => {
            // Process exited on its own — check timeout and exit code.
        }
    }

    if timed_out.load(Ordering::Acquire) {
        cleanup_job_temp_dir(&job_temp_dir);
        return Err(anyhow!(
            "Download timed out after {} minutes with no output from yt-dlp",
            INACTIVITY_TIMEOUT_MS / 60_000
        ));
    }

    if !status.success() {
        cleanup_job_temp_dir(&job_temp_dir);
        let error_lines: Vec<_> = stderr_lines
            .iter()
            .filter(|l| l.to_lowercase().contains("error"))
            .cloned()
            .collect();
        let msg = if error_lines.is_empty() {
            stderr_lines
                .last()
                .cloned()
                .unwrap_or_else(|| "Download failed (unknown error)".to_string())
        } else {
            error_lines.join("; ")
        };
        return Err(anyhow!("{}", msg));
    }

    // ── Resolve final output file ──────────────────────────────────────────────
    // Priority:
    // 1. Exact path from `--print after_move:__YTDLP_FILEPATH__:%(filepath)s`
    // 2. Last non-temp tracked destination outside `job_temp_dir`
    // 3. Bounded fallback scan (`mtime >= job_start_time`, tracked subdirs, unclaimed)
    let printed = printed_paths
        .lock()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default();
    let tracked = output_paths
        .lock()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default();

    let resolved = select_printed_output(&printed, &args.output_dir)
        .or_else(|| select_final_output(&tracked, &job_temp_dir));

    cleanup_job_temp_dir(&job_temp_dir);

    let final_path = if let Some(p) = resolved {
        p
    } else {
        let claimed_snapshot = args
            .claimed_paths
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        find_most_recent_media_file(
            &args.output_dir,
            &tracked,
            &job_temp_dir,
            job_start_time,
            &claimed_snapshot,
        )?
    };

    if let Ok(mut guard) = args.claimed_paths.lock() {
        guard.insert(normalize_claimed_path(Path::new(&final_path)));
    }
    Ok(final_path)
}

// ─── Windows Job Object ────────────────────────────────────────────────────────

/// RAII wrapper around a Windows Job Object `HANDLE`.
/// Ensures `CloseHandle` is called exactly once whether the download exits normally,
/// fails, is aborted, or is explicitly terminated via `terminate()`.
#[cfg(windows)]
struct JobHandle(StdMutex<Option<windows::Win32::Foundation::HANDLE>>);

#[cfg(windows)]
// SAFETY: Access to the inner HANDLE is serialized by `StdMutex`.
unsafe impl Send for JobHandle {}

#[cfg(windows)]
// SAFETY: Access to the inner HANDLE is serialized by `StdMutex`.
unsafe impl Sync for JobHandle {}

#[cfg(windows)]
impl JobHandle {
    fn new(handle: windows::Win32::Foundation::HANDLE) -> Self {
        Self(StdMutex::new(Some(handle)))
    }

    /// Terminates all processes in the job object and closes the handle once.
    /// Returns `true` if a live handle was terminated.
    fn terminate(&self) -> bool {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::JobObjects::TerminateJobObject;

        let handle = self.0.lock().ok().and_then(|mut guard| guard.take());
        if let Some(h) = handle {
            unsafe {
                let _ = TerminateJobObject(h, 1);
                let _ = CloseHandle(h);
            }
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    fn is_open(&self) -> bool {
        self.0.lock().map(|g| g.is_some()).unwrap_or(false)
    }
}

#[cfg(windows)]
impl Drop for JobHandle {
    fn drop(&mut self) {
        use windows::Win32::Foundation::CloseHandle;
        if let Ok(mut guard) = self.0.lock() {
            if let Some(h) = guard.take() {
                unsafe {
                    let _ = CloseHandle(h);
                }
            }
        }
    }
}

/// Create a Windows Job Object and assign the spawned process to it.
/// Returns a thread-safe `Arc<JobHandle>` owning the `HANDLE`.
/// On failure (e.g., PID already dead), logs a warning and returns None.
#[cfg(windows)]
fn create_job_object_for_pid(pid: Option<u32>) -> Option<Arc<JobHandle>> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };

    let pid = pid?;

    unsafe {
        // Create an anonymous Job Object
        let job = match CreateJobObjectW(None, windows::core::PCWSTR::null()) {
            Ok(h) => h,
            Err(e) => {
                log::warn!("CreateJobObjectW failed: {}", e);
                return None;
            }
        };

        // Set JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE so the process tree dies
        // even if our process exits unexpectedly (belt-and-suspenders).
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = windows::Win32::System::JobObjects::SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );

        // Open the yt-dlp process with sufficient rights to assign to the Job Object
        let proc_handle = match OpenProcess(
            PROCESS_TERMINATE | PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION,
            false,
            pid,
        ) {
            Ok(h) => h,
            Err(e) => {
                log::warn!("OpenProcess({}) failed: {}", pid, e);
                let _ = CloseHandle(job);
                return None;
            }
        };

        // Assign yt-dlp to the Job Object — any process it forks (ffmpeg) is
        // automatically assigned to the same Job Object.
        if let Err(e) = AssignProcessToJobObject(job, proc_handle) {
            log::warn!("AssignProcessToJobObject failed: {}", e);
            let _ = CloseHandle(proc_handle);
            let _ = CloseHandle(job);
            return None;
        }

        let _ = CloseHandle(proc_handle);
        Some(Arc::new(JobHandle::new(job)))
    }
}

// ─── Process Tree Termination ──────────────────────────────────────────────────

/// Kill the entire process tree rooted at the spawned yt-dlp process.
///
/// Windows: Uses `TerminateJobObject` (via the Job Object created at spawn time)
///   which atomically kills yt-dlp AND all forked children (ffmpeg, etc.).
///   Falls back to a direct `TerminateProcess` call if the Job Object is unavailable.
///
/// Unix: Sends SIGKILL to the process group so every child receives the signal.
#[cfg(windows)]
fn kill_process_tree(pid: Option<u32>, job: Option<&Arc<JobHandle>>) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    // Preferred path: terminate via Job Object (kills whole tree atomically)
    if let Some(job_handle) = job {
        if job_handle.terminate() {
            return;
        }
    }

    // Fallback: terminate just the direct yt-dlp process (ffmpeg may linger)
    if let Some(pid) = pid {
        unsafe {
            if let Ok(proc) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(proc, 1);
                let _ = CloseHandle(proc);
            }
        }
    }
}

#[cfg(not(windows))]
fn kill_process_tree(pid: Option<u32>, _job: Option<&()>) {
    use nix::sys::signal::{killpg, Signal};
    use nix::unistd::Pid;
    if let Some(p) = pid {
        let _ = killpg(Pid::from_raw(p as i32), Signal::SIGKILL);
    }
}

// ─── Temp File Cleanup (per-job isolated) ─────────────────────────────────────

/// Deterministic per-job temp directory inside `output_dir` (same filesystem for
/// instant final moves, completely isolated from concurrent downloads).
pub(crate) fn job_temp_dir_for(output_dir: &str, job_id: &str) -> std::path::PathBuf {
    std::path::Path::new(output_dir).join(format!(".ytdl-tmp-{job_id}"))
}

/// Remove only this job's isolated temporary directory (never sweeps `output_dir`).
pub(crate) fn cleanup_job_temp_dir(job_temp_dir: &std::path::Path) {
    if job_temp_dir.exists() {
        if let Err(e) = std::fs::remove_dir_all(job_temp_dir) {
            log::debug!("Could not remove job temp dir {:?}: {}", job_temp_dir, e);
        }
    }
}

/// Clean temp/partial files ONLY for a specific destination path tracked from stdout
/// for this job, after verifying each candidate file resides inside `output_dir`.
/// Never sweeps parent directories so concurrent downloads remain untouched.
fn cleanup_tracked_destination(dest: &str, output_dir: &str) {
    let trimmed = dest.trim();
    if trimmed.is_empty() || has_unsafe_path_prefix(trimmed) {
        return;
    }

    if std::path::Path::new(trimmed)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        log::warn!(
            "Skipping cleanup of destination containing '..': {}",
            trimmed
        );
        return;
    }

    for candidate_str in [
        trimmed.to_string(),
        format!("{trimmed}.part"),
        format!("{trimmed}.ytdl"),
    ] {
        let candidate = std::path::Path::new(&candidate_str);
        if candidate.is_file() {
            match validate_path(&candidate_str, output_dir) {
                Ok(validated) => {
                    let _ = std::fs::remove_file(&validated);
                    log::debug!("Cleaned up tracked temp file: {:?}", validated);
                }
                Err(e) => {
                    log::warn!(
                        "Skipping cleanup of destination outside output_dir ({}): {}",
                        candidate_str,
                        e
                    );
                }
            }
        }
    }
}

/// Select the final output file from tracked destinations, preferring the most recent
/// destination outside `job_temp_dir` (e.g. the merged output over stream fragments).
fn select_final_output(tracked: &[String], job_temp_dir: &std::path::Path) -> Option<String> {
    let norm_temp = job_temp_dir
        .canonicalize()
        .unwrap_or_else(|_| job_temp_dir.to_path_buf());
    for candidate in tracked.iter().rev() {
        let p = std::path::Path::new(candidate);
        if !p.is_file() {
            continue;
        }
        let in_temp = p
            .canonicalize()
            .map(|cp| cp.starts_with(&norm_temp))
            .unwrap_or_else(|_| p.starts_with(job_temp_dir));
        if !in_temp && !is_ytdlp_stream_fragment(p) {
            return Some(candidate.clone());
        }
    }
    None
}

/// Returns true if the path looks like a yt-dlp intermediate stream fragment.
/// Pattern: `Title.fNNN.ext` where NNN is one or more digits (the format code).
fn is_ytdlp_stream_fragment(path: &std::path::Path) -> bool {
    let stem = match path.file_stem().and_then(|s| s.to_str()) {
        Some(s) => s,
        None => return false,
    };
    if let Some(dot_pos) = stem.rfind('.') {
        let after_dot = &stem[dot_pos + 1..];
        return after_dot.starts_with('f')
            && after_dot.len() > 1
            && after_dot[1..].chars().all(|c| c.is_ascii_digit());
    }
    false
}

/// Extract output file path from yt-dlp's stdout lines.
fn extract_destination(line: &str) -> Option<String> {
    if let Some(rest) = line.strip_prefix("[download] Destination: ") {
        let p = rest.trim().to_string();
        if !p.is_empty() {
            return Some(p);
        }
    }
    if line.contains("] Destination: ") {
        if let Some(pos) = line.find("] Destination: ") {
            let p = line[pos + 15..].trim().to_string();
            if !p.is_empty() {
                return Some(p);
            }
        }
    }
    if line.contains("Merging formats into ") {
        if let Some(pos) = line.find("Merging formats into ") {
            let raw = line[pos + 21..].trim().trim_matches('"').to_string();
            if !raw.is_empty() {
                return Some(raw);
            }
        }
    }
    None
}

/// Parse `--print after_move:__YTDLP_FILEPATH__:%(filepath)s` output lines.
fn extract_printed_filepath(line: &str) -> Option<String> {
    let rest = line.strip_prefix(PRINT_FILEPATH_PREFIX)?.trim();
    if rest.is_empty() || rest == "NA" {
        return None;
    }
    Some(rest.to_string())
}

/// Select the exact final output printed by `after_move`, confined to `output_dir`.
fn select_printed_output(printed: &[String], output_dir: &str) -> Option<String> {
    for candidate in printed.iter().rev() {
        let p = Path::new(candidate);
        if p.is_file() && validate_path(candidate, output_dir).is_ok() {
            return Some(
                strip_verbatim_prefix(p.to_path_buf())
                    .to_string_lossy()
                    .to_string(),
            );
        }
    }
    None
}

/// Collect candidate directories for bounded fallback discovery: tracked
/// subdirectories inside `output_dir` (outside `job_temp_dir`) plus `output_dir`.
fn collect_fallback_search_dirs(
    output_dir: &str,
    tracked: &[String],
    job_temp_dir: &Path,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let norm_temp = job_temp_dir
        .canonicalize()
        .unwrap_or_else(|_| job_temp_dir.to_path_buf());

    for dest in tracked.iter().rev() {
        let Some(parent) = Path::new(dest).parent() else {
            continue;
        };
        if !parent.is_dir() {
            continue;
        }
        let in_temp = parent
            .canonicalize()
            .map(|cp| cp.starts_with(&norm_temp))
            .unwrap_or_else(|_| parent.starts_with(job_temp_dir));
        if in_temp {
            continue;
        }
        if let Ok(validated_dir) = validate_path(&parent.to_string_lossy(), output_dir) {
            let clean_dir = strip_verbatim_prefix(validated_dir);
            if !dirs.contains(&clean_dir) {
                dirs.push(clean_dir);
            }
        }
    }

    let root = PathBuf::from(output_dir);
    let clean_root = root
        .canonicalize()
        .map(strip_verbatim_prefix)
        .unwrap_or(root);
    if !dirs.contains(&clean_root) {
        dirs.push(clean_root);
    }
    dirs
}

/// Find the most recently modified unclaimed media file created on or after
/// `job_start_time` across tracked subdirectories and `dir` (bounded fallback).
fn find_most_recent_media_file(
    dir: &str,
    tracked: &[String],
    job_temp_dir: &Path,
    job_start_time: SystemTime,
    claimed: &HashSet<PathBuf>,
) -> Result<String> {
    let root = Path::new(dir);
    if !root.exists() {
        return Err(anyhow!("Output directory does not exist: {}", dir));
    }
    let media_exts = [
        "mp4", "mkv", "webm", "mp3", "m4a", "ogg", "opus", "flac", "wav", "avi", "mov",
    ];
    let search_dirs = collect_fallback_search_dirs(dir, tracked, job_temp_dir);
    let mut best: Option<(SystemTime, PathBuf)> = None;

    for search_dir in search_dirs {
        let Ok(entries) = std::fs::read_dir(&search_dir) else {
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else { continue };
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_lowercase())
                .unwrap_or_default();
            if !media_exts.contains(&ext.as_str()) {
                continue;
            }
            if is_ytdlp_stream_fragment(&p) {
                continue;
            }
            if claimed.contains(&normalize_claimed_path(&p)) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if let Ok(modified) = meta.modified() {
                    if modified < job_start_time {
                        continue;
                    }
                    let is_newer = best.as_ref().is_none_or(|(t, _)| modified > *t);
                    if is_newer {
                        best = Some((modified, p));
                    }
                }
            }
        }
    }

    best.map(|(_, p)| p.to_string_lossy().to_string())
        .ok_or_else(|| {
            anyhow!(
                "No output file found in {}. The download may have failed silently.",
                dir
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ytdl_dl_test_{}_{}", name, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(windows)]
    #[test]
    fn job_handle_terminate_is_idempotent_and_closes_once() {
        use windows::Win32::System::JobObjects::CreateJobObjectW;
        let raw = unsafe { CreateJobObjectW(None, windows::core::PCWSTR::null()) }.unwrap();
        let jh = Arc::new(JobHandle::new(raw));
        assert!(jh.is_open());
        assert!(jh.terminate());
        assert!(!jh.is_open());
        // Second terminate must be a safe no-op (no double-CloseHandle)
        assert!(!jh.terminate());
        drop(jh);
    }

    #[cfg(windows)]
    #[test]
    fn job_handle_drop_closes_unterminated_handle() {
        use windows::Win32::System::JobObjects::CreateJobObjectW;
        let raw = unsafe { CreateJobObjectW(None, windows::core::PCWSTR::null()) }.unwrap();
        let jh = Arc::new(JobHandle::new(raw));
        assert!(jh.is_open());
        drop(jh);
    }

    #[test]
    fn cancel_cleanup_preserves_concurrent_job_fragments() {
        let out_dir = make_temp_dir("concurrent");
        let out_str = out_dir.to_string_lossy().to_string();

        // Job A isolated temp + tracked files
        let tmp_a = job_temp_dir_for(&out_str, "job-a");
        fs::create_dir_all(&tmp_a).unwrap();
        let frag_a = tmp_a.join("VideoA.f137.mp4");
        fs::write(&frag_a, b"a").unwrap();
        let tracked_a = out_dir.join("VideoA.mp4");
        fs::write(&tracked_a, b"a").unwrap();
        let tracked_a_part = out_dir.join("VideoA.mp4.part");
        fs::write(&tracked_a_part, b"a").unwrap();

        // Job B isolated temp + active stream fragment in shared output_dir
        let tmp_b = job_temp_dir_for(&out_str, "job-b");
        fs::create_dir_all(&tmp_b).unwrap();
        let frag_b_in_tmp = tmp_b.join("VideoB.f140.m4a");
        fs::write(&frag_b_in_tmp, b"b").unwrap();
        let frag_b_in_out = out_dir.join("VideoB.f137.mp4");
        fs::write(&frag_b_in_out, b"b").unwrap();

        // Cancel Job A
        cleanup_job_temp_dir(&tmp_a);
        cleanup_tracked_destination(tracked_a.to_str().unwrap(), &out_str);

        assert!(!tmp_a.exists());
        assert!(!tracked_a.exists());
        assert!(!tracked_a_part.exists());

        // Job B files must remain completely intact
        assert!(frag_b_in_tmp.exists());
        assert!(frag_b_in_out.exists());

        let _ = fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn cleanup_tracked_destination_refuses_paths_outside_output_dir() {
        let out_dir = make_temp_dir("confined_out");
        let outside = make_temp_dir("confined_outside");
        let victim = outside.join("important.mp4");
        fs::write(&victim, b"keep").unwrap();

        cleanup_tracked_destination(victim.to_str().unwrap(), out_dir.to_str().unwrap());
        assert!(victim.exists());

        let _ = fs::remove_dir_all(&out_dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn select_final_output_prefers_merged_file_over_temp_streams() {
        let out_dir = make_temp_dir("select_final");
        let tmp_dir = job_temp_dir_for(out_dir.to_str().unwrap(), "job-1");
        fs::create_dir_all(&tmp_dir).unwrap();

        let stream_v = tmp_dir.join("Video.f137.mp4");
        let stream_a = tmp_dir.join("Video.f140.m4a");
        let merged = out_dir.join("Video.mp4");
        fs::write(&stream_v, b"v").unwrap();
        fs::write(&stream_a, b"a").unwrap();
        fs::write(&merged, b"merged").unwrap();

        let tracked = vec![
            stream_v.to_string_lossy().to_string(),
            stream_a.to_string_lossy().to_string(),
            merged.to_string_lossy().to_string(),
        ];

        assert_eq!(
            select_final_output(&tracked, &tmp_dir).as_deref(),
            Some(merged.to_string_lossy().as_ref())
        );

        let _ = fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn printed_filepath_resolution_confines_to_output_dir() {
        let out_dir = make_temp_dir("printed_out");
        let outside = make_temp_dir("printed_outside");
        let sub = out_dir.join("CreatorName");
        fs::create_dir_all(&sub).unwrap();

        let exact = sub.join("Episode 1.mp4");
        fs::write(&exact, b"video").unwrap();
        let rogue = outside.join("rogue.mp4");
        fs::write(&rogue, b"rogue").unwrap();

        assert!(extract_printed_filepath("__YTDLP_FILEPATH__:NA").is_none());
        assert!(extract_printed_filepath("__YTDLP_FILEPATH__:   ").is_none());
        assert_eq!(
            extract_printed_filepath(&format!("__YTDLP_FILEPATH__:{}", exact.to_string_lossy()))
                .as_deref(),
            Some(exact.to_string_lossy().as_ref())
        );

        let candidates = vec![exact.to_string_lossy().to_string()];
        assert_eq!(
            select_printed_output(&candidates, out_dir.to_str().unwrap()).as_deref(),
            Some(exact.to_string_lossy().as_ref())
        );

        let outside_only = vec![rogue.to_string_lossy().to_string()];
        assert!(select_printed_output(&outside_only, out_dir.to_str().unwrap()).is_none());

        let _ = fs::remove_dir_all(&out_dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn fallback_media_search_bounds_mtime_subdir_and_claimed() {
        let out_dir = make_temp_dir("fallback_bounded");
        let tmp_dir = job_temp_dir_for(out_dir.to_str().unwrap(), "job-1");
        let sub_dir = out_dir.join("UploaderSub");
        fs::create_dir_all(&tmp_dir).unwrap();
        fs::create_dir_all(&sub_dir).unwrap();

        let now = SystemTime::now();
        let old_time = now - std::time::Duration::from_secs(60);

        // Old file created before job start must be ignored
        let old_file = out_dir.join("OldVideo.mp4");
        {
            let f = fs::File::create(&old_file).unwrap();
            f.set_modified(old_time).unwrap();
        }

        // Concurrent job file already claimed must be ignored even if newer
        let claimed_file = out_dir.join("ConcurrentClaimed.mp4");
        fs::write(&claimed_file, b"claimed").unwrap();
        let mut claimed = HashSet::new();
        claimed.insert(normalize_claimed_path(&claimed_file));

        // Actual file in tracked subdirectory created after job_start_time
        let tracked_stub = sub_dir.join("RemuxedTarget.mp4");
        let actual_file = sub_dir.join("RemuxedTarget.mkv");
        fs::write(&actual_file, b"mkv").unwrap();

        let found = find_most_recent_media_file(
            out_dir.to_str().unwrap(),
            &[tracked_stub.to_string_lossy().to_string()],
            &tmp_dir,
            now - std::time::Duration::from_secs(1),
            &claimed,
        )
        .unwrap();

        assert_eq!(
            normalize_claimed_path(Path::new(&found)),
            normalize_claimed_path(&actual_file)
        );

        let _ = fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn inactivity_watchdog_and_drive_root_paths_behave_safely() {
        assert!(!is_inactive_timed_out(599_999, 0, INACTIVITY_TIMEOUT_MS));
        assert!(is_inactive_timed_out(600_000, 0, INACTIVITY_TIMEOUT_MS));
        assert!(!is_inactive_timed_out(
            600_000,
            100_000,
            INACTIVITY_TIMEOUT_MS
        ));

        #[cfg(windows)]
        {
            assert_eq!(
                join_output_template(r"D:\", "%(title)s.%(ext)s"),
                PathBuf::from(r"D:\%(title)s.%(ext)s")
            );
            assert_eq!(
                job_temp_dir_for(r"D:\", "job-1"),
                PathBuf::from(r"D:\.ytdl-tmp-job-1")
            );
        }
    }
}

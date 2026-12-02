use anyhow::{anyhow, Result};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use tauri::{AppHandle, Emitter};
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;

use super::job::{ControlSignal, DownloadJob, DownloadOptions, JobStatus};
use crate::database::{run_db, Database, PersistedQueueJob};
use crate::security::path_validator::{validate_download_dir, validate_filename_template};
use crate::security::url_validator::validate_url;
use crate::services::ytdlp::download::{
    cleanup_job_temp_dir, job_temp_dir_for, normalize_claimed_path, run_download,
    CompleteEventPayload, DownloadArgs, ErrorEventPayload, ResumedEventPayload,
    RetriedEventPayload,
};

// ─── Queue-state event payload (sent to frontend after every state change) ─────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct QueueJobDto {
    job_id: String,
    status: String,
    progress: f64,
    speed: String,
    eta: String,
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct QueueUpdatedPayload {
    active_count: usize,
    max_concurrent: usize,
    jobs: Vec<QueueJobDto>,
}

/// Maximum number of finished (`completed` / `failed` / `cancelled`) jobs kept in
/// `DownloadManager.jobs` to prevent unbounded memory and payload growth.
const MAX_RETAINED_TERMINAL_JOBS: usize = 100;

struct RestoreInputs {
    persisted: Vec<PersistedQueueJob>,
    max_concurrent: Option<usize>,
    known_paths: Vec<String>,
}

struct RestoreDbOps {
    to_delete: Vec<String>,
    to_upsert: Vec<PersistedQueueJob>,
}

enum PostErrorDbAction {
    Cancelled {
        cleanup_ids: Vec<String>,
    },
    Failed {
        snapshot: Option<Box<PersistedQueueJob>>,
        evicted_ids: Vec<String>,
    },
}

// ─── Manager ───────────────────────────────────────────────────────────────────

pub struct DownloadManager {
    pub jobs: HashMap<String, DownloadJob>,
    /// Tokio task handles for active downloads.
    /// The handle stays here until the task self-removes (after process exit + cleanup).
    /// We NEVER abort() these handles — that would prevent the kill watcher from running.
    active_handles: HashMap<String, JoinHandle<()>>,
    max_concurrent: usize,
    queue_order: Vec<String>,
    /// Canonicalized file paths already claimed by completed downloads.
    claimed_paths: Arc<StdMutex<HashSet<PathBuf>>>,
}

impl Default for DownloadManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DownloadManager {
    pub fn new() -> Self {
        Self {
            jobs: HashMap::new(),
            active_handles: HashMap::new(),
            max_concurrent: 3,
            queue_order: Vec::new(),
            claimed_paths: Arc::new(StdMutex::new(HashSet::new())),
        }
    }

    /// Restore persisted queue rows on startup without holding the manager mutex
    /// across SQLite operations.
    pub async fn restore_queue(
        dm: &Arc<Mutex<DownloadManager>>,
        db: &Arc<Mutex<Database>>,
        app_handle: &AppHandle,
    ) {
        let inputs = match run_db(db, |db| {
            let persisted = match db.load_queue_jobs() {
                Ok(jobs) => jobs,
                Err(e) => {
                    log::warn!("Failed to load persisted queue jobs: {e}");
                    Vec::new()
                }
            };
            let max_concurrent = match db.get_settings() {
                Ok(s) => Some((s.max_concurrent_downloads as usize).clamp(1, 10)),
                Err(e) => {
                    log::warn!("Failed to load settings during queue restore: {e}");
                    None
                }
            };
            let known_paths = match db.get_known_download_paths() {
                Ok(paths) => paths,
                Err(e) => {
                    log::warn!("Failed to load known download paths during restore: {e}");
                    Vec::new()
                }
            };
            Ok(RestoreInputs {
                persisted,
                max_concurrent,
                known_paths,
            })
        })
        .await
        {
            Ok(inputs) => inputs,
            Err(e) => {
                log::warn!("Queue restore DB task failed: {e}");
                return;
            }
        };

        let db_ops = {
            let mut mgr = dm.lock().await;
            let ops = mgr.apply_restored(inputs);
            mgr.advance_queue(app_handle.clone(), db.clone(), dm.clone());
            mgr.emit_queue_updated(app_handle);
            ops
        };

        if !db_ops.to_delete.is_empty() || !db_ops.to_upsert.is_empty() {
            if let Err(e) = run_db(db, move |db| {
                for id in &db_ops.to_delete {
                    if let Err(err) = db.delete_queue_job(id) {
                        log::warn!("Failed to delete stale queue row {id} on restore: {err}");
                    }
                }
                for snap in &db_ops.to_upsert {
                    if let Err(err) = db.upsert_queue_job(snap) {
                        log::warn!("Failed to upsert restored queue row {}: {err}", snap.job_id);
                    }
                }
                Ok(())
            })
            .await
            {
                log::warn!("Restore persistence DB task failed: {e}");
            }
        }
    }

    fn apply_restored(&mut self, inputs: RestoreInputs) -> RestoreDbOps {
        let mut to_delete = Vec::new();
        let mut to_upsert = Vec::new();

        for p in inputs.persisted {
            // Completed/cancelled jobs are terminal — don't re-add; prune their rows.
            if matches!(p.status.as_str(), "completed" | "cancelled") {
                to_delete.push(p.job_id);
                continue;
            }

            let mut job = DownloadJob::from_persisted(p);
            let job_id = job.job_id.clone();

            // Re-validate persisted options before trusting them for execution.
            if !job.status.is_terminal() {
                if let Err(reason) = validate_restored_options(&job.opts) {
                    log::warn!("Restored job {} failed validation: {}", job_id, reason);
                    job.status = JobStatus::Failed;
                    job.error = Some(format!("Invalid persisted download options: {reason}"));
                }
            }

            to_upsert.push(job.to_persisted());
            self.queue_order.push(job_id.clone());
            self.jobs.insert(job_id, job);
        }

        if let Some(mc) = inputs.max_concurrent {
            self.max_concurrent = mc;
        }
        if let Ok(mut guard) = self.claimed_paths.lock() {
            for raw in inputs.known_paths {
                let p = Path::new(&raw);
                if p.is_file() {
                    guard.insert(normalize_claimed_path(p));
                }
            }
        }
        to_delete.extend(self.prune_terminal_jobs());

        RestoreDbOps {
            to_delete,
            to_upsert,
        }
    }

    pub fn active_count(&self) -> usize {
        self.active_handles.len()
    }

    pub fn max_concurrent(&self) -> usize {
        self.max_concurrent
    }

    fn apply_max_concurrent(&mut self, max_concurrent: u32) -> bool {
        let clamped = (max_concurrent as usize).clamp(1, 10);
        if clamped == self.max_concurrent {
            return false;
        }
        self.max_concurrent = clamped;
        true
    }

    /// Update the live concurrency limit and immediately start queued jobs if slots opened.
    pub fn set_max_concurrent(
        &mut self,
        max_concurrent: u32,
        app_handle: &AppHandle,
        db: Arc<Mutex<Database>>,
        self_arc: Arc<Mutex<DownloadManager>>,
    ) {
        if !self.apply_max_concurrent(max_concurrent) {
            return;
        }
        self.advance_queue(app_handle.clone(), db, self_arc);
        self.emit_queue_updated(app_handle);
    }

    /// Cap retained terminal jobs at `MAX_RETAINED_TERMINAL_JOBS`, removing the oldest first.
    /// Returns any removed job IDs so callers can prune persisted rows if present.
    pub fn prune_terminal_jobs(&mut self) -> Vec<String> {
        let mut terminal: Vec<(i64, i64, String)> = self
            .jobs
            .iter()
            .filter(|(id, j)| j.status.is_terminal() && !self.active_handles.contains_key(*id))
            .map(|(id, j)| {
                (
                    j.completed_at.unwrap_or(j.created_at),
                    j.created_at,
                    id.clone(),
                )
            })
            .collect();

        if terminal.len() <= MAX_RETAINED_TERMINAL_JOBS {
            return Vec::new();
        }

        terminal.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        let remove_count = terminal.len() - MAX_RETAINED_TERMINAL_JOBS;
        let removed_ids: Vec<String> = terminal
            .into_iter()
            .take(remove_count)
            .map(|(_, _, id)| id)
            .collect();

        let removed_set: HashSet<&str> = removed_ids.iter().map(|s| s.as_str()).collect();
        self.queue_order
            .retain(|id| !removed_set.contains(id.as_str()));
        for id in &removed_ids {
            self.jobs.remove(id);
        }
        removed_ids
    }

    /// Remove a finished (`completed` / `failed` / `cancelled`) job from memory.
    pub fn prepare_remove_job(&mut self, job_id: &str) -> Result<()> {
        if self.active_handles.contains_key(job_id) {
            return Err(anyhow!(
                "Cannot remove active job '{}'; cancel it first",
                job_id
            ));
        }
        let Some(job) = self.jobs.get(job_id) else {
            return Err(anyhow!("Job not found: {}", job_id));
        };
        if !job.status.is_terminal() {
            return Err(anyhow!(
                "Cannot remove job '{}' in status '{}'; cancel it first",
                job_id,
                job.status.as_str()
            ));
        }
        let output_dir = job.opts.output_dir.clone();
        self.jobs.remove(job_id);
        self.queue_order.retain(|id| id != job_id);
        cleanup_job_temp_dir(&job_temp_dir_for(&output_dir, job_id));
        Ok(())
    }

    /// Remove a finished job and emit `queue://updated` (no DB lock held).
    pub fn remove_job_and_emit(&mut self, job_id: &str, app_handle: &AppHandle) -> Result<()> {
        self.prepare_remove_job(job_id)?;
        self.emit_queue_updated(app_handle);
        Ok(())
    }

    /// Remove all terminal jobs not currently active and return their IDs.
    pub fn prepare_clear_finished(&mut self) -> Vec<String> {
        let finished_ids: Vec<(String, String)> = self
            .jobs
            .iter()
            .filter(|(id, j)| j.status.is_terminal() && !self.active_handles.contains_key(*id))
            .map(|(id, j)| (id.clone(), j.opts.output_dir.clone()))
            .collect();

        let ids: Vec<String> = finished_ids.iter().map(|(id, _)| id.clone()).collect();
        let id_set: HashSet<&str> = ids.iter().map(|s| s.as_str()).collect();
        self.queue_order.retain(|id| !id_set.contains(id.as_str()));
        for (id, output_dir) in &finished_ids {
            self.jobs.remove(id);
            cleanup_job_temp_dir(&job_temp_dir_for(output_dir, id));
        }
        ids
    }

    /// Remove all finished jobs and emit `queue://updated` when anything changed.
    pub fn clear_finished_and_emit(&mut self, app_handle: &AppHandle) -> Vec<String> {
        let removed = self.prepare_clear_finished();
        if !removed.is_empty() {
            self.emit_queue_updated(app_handle);
        }
        removed
    }

    /// Terminate all active download process trees cleanly during application exit.
    /// Sends `ControlSignal::Pause` and waits up to 2 seconds outside the manager lock
    /// so every child process group / Job Object is torn down before exit.
    pub async fn shutdown_all(dm: Arc<Mutex<DownloadManager>>) {
        let handles: Vec<JoinHandle<()>> = {
            let mut mgr = dm.lock().await;
            let active_ids: Vec<String> = mgr.active_handles.keys().cloned().collect();
            for jid in &active_ids {
                if let Some(job) = mgr.jobs.get_mut(jid) {
                    job.status = JobStatus::Paused;
                    let _ = job.control_tx.send(ControlSignal::Pause);
                }
            }
            mgr.active_handles.drain().map(|(_, h)| h).collect()
        };

        if handles.is_empty() {
            return;
        }

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        for handle in handles {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let _ = tokio::time::timeout(remaining, handle).await;
        }
    }

    pub fn get_all_jobs(&self) -> Vec<DownloadJob> {
        let mut jobs: Vec<DownloadJob> = self.jobs.values().cloned().collect();
        jobs.sort_by(|a, b| {
            let priority = |j: &DownloadJob| -> i32 {
                match j.status {
                    JobStatus::Downloading
                    | JobStatus::Merging
                    | JobStatus::Converting
                    | JobStatus::Finalizing => 0,
                    JobStatus::Queued => 1,
                    JobStatus::Paused => 2,
                    _ => 3,
                }
            };
            priority(a)
                .cmp(&priority(b))
                .then(b.created_at.cmp(&a.created_at))
        });
        jobs
    }

    // ── Queue state broadcast ──────────────────────────────────────────────────

    /// Emit a `queue://updated` event so the frontend always has an authoritative
    /// view of job statuses after any state change. This is the single source of
    /// truth — it fixes the issue where the frontend could miss a paused/resumed
    /// transition if the optimistic UI update raced with a late progress event.
    fn emit_queue_updated(&self, app_handle: &AppHandle) {
        let payload = QueueUpdatedPayload {
            active_count: self.active_handles.len(),
            max_concurrent: self.max_concurrent,
            jobs: self
                .jobs
                .values()
                .map(|j| QueueJobDto {
                    job_id: j.job_id.clone(),
                    status: j.status.as_str().to_string(),
                    progress: j.progress,
                    speed: j.speed.clone(),
                    eta: j.eta.clone(),
                    error: j.error.clone(),
                })
                .collect(),
        };
        let _ = app_handle.emit("queue://updated", payload);
    }

    // ── Add ───────────────────────────────────────────────────────────────────

    /// Add a new job, persist its queued snapshot BEFORE starting, and advance the
    /// queue without holding the manager mutex across database calls.
    pub async fn add_download(
        dm: &Arc<Mutex<DownloadManager>>,
        opts: DownloadOptions,
        max_concurrent: usize,
        app_handle: AppHandle,
        db: Arc<Mutex<Database>>,
    ) -> Result<()> {
        let job = DownloadJob::new(opts);
        let job_id = job.job_id.clone();
        let queued_snap = job.to_persisted();

        // Persist as queued BEFORE enqueueing/advancing so the background task's
        // subsequent `downloading` upsert never gets overwritten by an older write.
        persist_snapshot(&db, &queued_snap).await;

        let mut mgr = dm.lock().await;
        mgr.max_concurrent = max_concurrent.clamp(1, 10);
        mgr.queue_order.push(job_id.clone());
        mgr.jobs.insert(job_id, job);
        mgr.advance_queue(app_handle.clone(), db, dm.clone());
        mgr.emit_queue_updated(&app_handle);
        Ok(())
    }

    // ── Advance queue ─────────────────────────────────────────────────────────

    /// Start as many queued jobs as available slots allow.
    /// SYNCHRONOUS by design — holding a tokio MutexGuard across an .await is !Send.
    /// All async work happens inside tokio::spawn, so the guard is never held
    /// across an await boundary.
    pub fn advance_queue(
        &mut self,
        app_handle: AppHandle,
        db: Arc<Mutex<Database>>,
        self_arc: Arc<Mutex<DownloadManager>>,
    ) {
        // Purge handles for tasks that have already finished
        self.active_handles.retain(|_, h| !h.is_finished());
        let available = self
            .max_concurrent
            .saturating_sub(self.active_handles.len());
        if available == 0 {
            return;
        }

        let queued_ids: Vec<String> = self
            .queue_order
            .iter()
            .filter(|id| {
                self.jobs
                    .get(*id)
                    .is_some_and(|j| j.status == JobStatus::Queued)
            })
            .take(available)
            .cloned()
            .collect();

        for job_id in queued_ids {
            self.start_job(&job_id, app_handle.clone(), db.clone(), self_arc.clone());
        }
    }

    // ── Start job ─────────────────────────────────────────────────────────────

    /// Mark a job Downloading and spawn its worker task.
    ///
    /// Creates a FRESH `watch` channel for this attempt. The sender half is stored
    /// on the job struct (replaces the old cancel_flags map). The receiver is moved
    /// into the spawned task so the download engine can react to Pause/Cancel signals.
    fn start_job(
        &mut self,
        job_id: &str,
        app_handle: AppHandle,
        db: Arc<Mutex<Database>>,
        self_arc: Arc<Mutex<DownloadManager>>,
    ) {
        let job = match self.jobs.get_mut(job_id) {
            Some(j) => j,
            None => return,
        };

        job.status = JobStatus::Downloading;
        job.attempt_id = job.attempt_id.saturating_add(1);
        let attempt_id = job.attempt_id;
        let opts = job.opts.clone();
        let jid = job_id.to_string();
        // Snapshot the now-downloading state to persist at the start of the task.
        let downloading_snap = job.to_persisted();

        // Create a fresh control channel for this download attempt.
        // Initial value is Run — the process starts immediately.
        let (control_tx, control_rx) = watch::channel(ControlSignal::Run);
        // Store the sender on the job so pause_download / cancel_download can signal it.
        job.control_tx = control_tx;

        let control_rx_claimed = self.claimed_paths.clone();
        let handle = tokio::spawn(async move {
            // Persist the downloading status so a restart knows this job was active.
            persist_snapshot(&db, &downloading_snap).await;

            let (ytdlp_override, ffmpeg_override) = run_db(&db, |db| {
                Ok((
                    db.get_setting("ytdlpPath").unwrap_or_default(),
                    db.get_setting("ffmpegPath").unwrap_or_default(),
                ))
            })
            .await
            .unwrap_or((None, None));

            let result = run_download(
                DownloadArgs {
                    job_id: jid.clone(),
                    url: opts.url.clone(),
                    quality: opts.quality.clone(),
                    audio_only: opts.audio_only,
                    subtitle_enabled: opts.subtitle_enabled,
                    subtitle_language: opts.subtitle_language.clone(),
                    subtitle_mode: opts.subtitle_mode.clone(),
                    subtitle_include_auto: opts.subtitle_include_auto,
                    output_dir: opts.output_dir.clone(),
                    file_name_template: opts.file_name_template.clone(),
                    cookie_browser: opts.cookie_browser.clone(),
                    cookie_file: opts.cookie_file.clone(),
                    video_codec: opts.video_codec.clone(),
                    audio_format: opts.audio_format.clone(),
                    audio_quality: opts.audio_quality.clone(),
                    embed_thumbnail: opts.embed_thumbnail,
                    sponsorblock_categories: opts.sponsorblock_categories.clone(),
                    ytdlp_override,
                    ffmpeg_override,
                    claimed_paths: control_rx_claimed,
                },
                app_handle.clone(),
                control_rx,
            )
            .await;

            match result {
                Ok(file_path) => {
                    let file_name = std::path::Path::new(&file_path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string();
                    let file_size = std::fs::metadata(&file_path).map(|m| m.len()).ok();
                    let completed_at = chrono::Utc::now().timestamp_millis();

                    let completion = {
                        let mut mgr = self_arc.lock().await;
                        if !mgr.is_current_attempt(&jid, attempt_id) {
                            // Superseded by a newer attempt — do not touch handles or DB.
                            None
                        } else {
                            mgr.active_handles.remove(&jid);
                            let was_cancelled = mgr
                                .jobs
                                .get(&jid)
                                .is_some_and(|j| j.status == JobStatus::Cancelled);
                            if was_cancelled {
                                // Cancelled concurrently just as yt-dlp finished; keep Cancelled.
                                cleanup_job_temp_dir(&job_temp_dir_for(&opts.output_dir, &jid));
                                let evicted = mgr.prune_terminal_jobs();
                                mgr.advance_queue(app_handle.clone(), db.clone(), self_arc.clone());
                                mgr.emit_queue_updated(&app_handle);
                                if !evicted.is_empty() {
                                    drop(mgr);
                                    delete_queue_jobs(&db, evicted).await;
                                }
                                None
                            } else {
                                let actual_ext = Path::new(&file_path)
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .map(|e| e.trim().to_ascii_lowercase())
                                    .filter(|e| !e.is_empty());
                                let item = if let Some(job) = mgr.jobs.get_mut(&jid) {
                                    job.status = JobStatus::Completed;
                                    job.progress = 100.0;
                                    if let Some(ext) = actual_ext {
                                        job.format = ext;
                                    }
                                    job.file_path = Some(file_path.clone());
                                    job.file_size = file_size;
                                    job.completed_at = Some(completed_at);
                                    Some(build_completed_history_item(
                                        job,
                                        file_path.clone(),
                                        file_size,
                                        completed_at,
                                    ))
                                } else {
                                    None
                                };
                                let evicted = mgr.prune_terminal_jobs();
                                mgr.advance_queue(app_handle.clone(), db.clone(), self_arc.clone());
                                mgr.emit_queue_updated(&app_handle);
                                item.map(|hi| (hi, evicted))
                            }
                        }
                    };

                    let Some((history_item, evicted)) = completion else {
                        return;
                    };

                    let _ = app_handle.emit(
                        "download://complete",
                        CompleteEventPayload {
                            job_id: jid.clone(),
                            file_path,
                            file_name,
                        },
                    );

                    if let Err(e) = run_db(&db, move |db| {
                        db.delete_queue_job(&jid)?;
                        for id in &evicted {
                            if let Err(err) = db.delete_queue_job(id) {
                                log::warn!("Failed to delete pruned queue row {id}: {err}");
                            }
                        }
                        db.insert_history(&history_item)?;
                        Ok(())
                    })
                    .await
                    {
                        log::warn!("Failed to record completed download in DB: {e}");
                    }
                }

                Err(e) => {
                    let error_msg = e.to_string();

                    match error_msg.as_str() {
                        // ── Pause sentinel ────────────────────────────────────
                        // The download engine already emitted download://paused.
                        // We just need to update manager state and free the slot.
                        "__paused__" => {
                            let paused_snap = {
                                let mut mgr = self_arc.lock().await;
                                if mgr.is_current_attempt(&jid, attempt_id) {
                                    mgr.active_handles.remove(&jid);
                                    // Status was already set to Paused by pause_download().
                                    // Do NOT advance queue here — the paused job keeps
                                    // its conceptual position; advance triggers on resume/cancel.
                                    let snap = mgr.jobs.get(&jid).map(|j| j.to_persisted());
                                    mgr.emit_queue_updated(&app_handle);
                                    snap
                                } else {
                                    None
                                }
                            };
                            if let Some(snap) = paused_snap {
                                persist_snapshot(&db, &snap).await;
                            }
                        }

                        // ── Cancel sentinel ───────────────────────────────────
                        // The download engine already emitted download://cancelled.
                        "__cancelled__" => {
                            let cleanup_ids = {
                                let mut mgr = self_arc.lock().await;
                                if mgr.is_current_attempt(&jid, attempt_id) {
                                    mgr.active_handles.remove(&jid);
                                    let mut ids = mgr.prune_terminal_jobs();
                                    ids.push(jid.clone());
                                    mgr.advance_queue(
                                        app_handle.clone(),
                                        db.clone(),
                                        self_arc.clone(),
                                    );
                                    mgr.emit_queue_updated(&app_handle);
                                    Some(ids)
                                } else {
                                    None
                                }
                            };
                            if let Some(ids) = cleanup_ids {
                                delete_queue_jobs(&db, ids).await;
                            }
                        }

                        // ── Real error ────────────────────────────────────────
                        _ => {
                            let action = {
                                let mut mgr = self_arc.lock().await;
                                if !mgr.is_current_attempt(&jid, attempt_id) {
                                    None
                                } else {
                                    mgr.active_handles.remove(&jid);
                                    let was_cancelled = mgr
                                        .jobs
                                        .get(&jid)
                                        .is_some_and(|j| j.status == JobStatus::Cancelled);
                                    if was_cancelled {
                                        // Cancelled concurrently as yt-dlp exited with an error.
                                        cleanup_job_temp_dir(&job_temp_dir_for(
                                            &opts.output_dir,
                                            &jid,
                                        ));
                                        let mut ids = mgr.prune_terminal_jobs();
                                        ids.push(jid.clone());
                                        mgr.advance_queue(
                                            app_handle.clone(),
                                            db.clone(),
                                            self_arc.clone(),
                                        );
                                        mgr.emit_queue_updated(&app_handle);
                                        Some(PostErrorDbAction::Cancelled { cleanup_ids: ids })
                                    } else {
                                        let snap = if let Some(job) = mgr.jobs.get_mut(&jid) {
                                            job.status = JobStatus::Failed;
                                            job.error = Some(error_msg.clone());
                                            Some(Box::new(job.to_persisted()))
                                        } else {
                                            None
                                        };
                                        let evicted = mgr.prune_terminal_jobs();
                                        mgr.advance_queue(
                                            app_handle.clone(),
                                            db.clone(),
                                            self_arc.clone(),
                                        );
                                        mgr.emit_queue_updated(&app_handle);
                                        Some(PostErrorDbAction::Failed {
                                            snapshot: snap,
                                            evicted_ids: evicted,
                                        })
                                    }
                                }
                            };

                            match action {
                                Some(PostErrorDbAction::Cancelled { cleanup_ids }) => {
                                    delete_queue_jobs(&db, cleanup_ids).await;
                                    let _ = app_handle.emit(
                                        "download://cancelled",
                                        crate::services::ytdlp::download::CancelledEventPayload {
                                            job_id: jid.clone(),
                                        },
                                    );
                                }
                                Some(PostErrorDbAction::Failed {
                                    snapshot,
                                    evicted_ids,
                                }) => {
                                    if let Err(e) = run_db(&db, move |db| {
                                        if let Some(ref snap) = snapshot {
                                            db.upsert_queue_job(snap)?;
                                        }
                                        for id in &evicted_ids {
                                            if let Err(err) = db.delete_queue_job(id) {
                                                log::warn!(
                                                    "Failed to delete evicted queue row {id}: {err}"
                                                );
                                            }
                                        }
                                        Ok(())
                                    })
                                    .await
                                    {
                                        log::warn!("Failed to persist failed job state: {e}");
                                    }
                                    let _ = app_handle.emit(
                                        "download://error",
                                        ErrorEventPayload {
                                            job_id: jid.clone(),
                                            error: error_msg,
                                        },
                                    );
                                }
                                None => {}
                            }
                        }
                    }
                }
            }
        });

        self.active_handles.insert(job_id.to_string(), handle);
    }

    // ── Cancel ────────────────────────────────────────────────────────────────

    fn is_current_attempt(&self, job_id: &str, attempt_id: u64) -> bool {
        self.jobs
            .get(job_id)
            .is_some_and(|j| j.attempt_id == attempt_id)
    }

    fn prepare_cancel_transition(&mut self, job_id: &str) -> Result<bool> {
        let has_active = self.active_handles.contains_key(job_id);
        let job = match self.jobs.get_mut(job_id) {
            Some(j) => j,
            None => return Err(anyhow!("Job not found: {}", job_id)),
        };

        if job.status.is_terminal() {
            return Err(anyhow!("Job {} is already {}", job_id, job.status.as_str()));
        }

        if has_active {
            job.status = JobStatus::Cancelled;
            let _ = job.control_tx.send(ControlSignal::Cancel);
            Ok(true)
        } else {
            let output_dir = job.opts.output_dir.clone();
            job.status = JobStatus::Cancelled;
            job.attempt_id = job.attempt_id.saturating_add(1);
            // Clean up any preserved partial temp directory (e.g. Paused -> Cancelled).
            cleanup_job_temp_dir(&job_temp_dir_for(&output_dir, job_id));
            Ok(false)
        }
    }

    /// Cancel a running, paused, or queued download without holding `dm` across DB I/O.
    pub async fn cancel_download(
        dm: &Arc<Mutex<DownloadManager>>,
        db: &Arc<Mutex<Database>>,
        job_id: &str,
        app_handle: &AppHandle,
    ) -> Result<()> {
        let (signaled_active, evicted_ids) = {
            let mut mgr = dm.lock().await;
            let signaled_active = mgr.prepare_cancel_transition(job_id)?;
            let evicted = if !signaled_active {
                let ids = mgr.prune_terminal_jobs();
                let _ = app_handle.emit(
                    "download://cancelled",
                    crate::services::ytdlp::download::CancelledEventPayload {
                        job_id: job_id.to_string(),
                    },
                );
                mgr.emit_queue_updated(app_handle);
                ids
            } else {
                Vec::new()
            };
            (signaled_active, evicted)
        };

        if !signaled_active {
            let mut ids = evicted_ids;
            ids.push(job_id.to_string());
            delete_queue_jobs(db, ids).await;
        }

        Ok(())
    }

    // ── Pause ─────────────────────────────────────────────────────────────────

    fn prepare_pause_transition(&mut self, job_id: &str) -> Result<bool> {
        if self.active_handles.contains_key(job_id) {
            let job = self
                .jobs
                .get_mut(job_id)
                .ok_or_else(|| anyhow!("Job not found: {}", job_id))?;
            job.status = JobStatus::Paused;
            let _ = job.control_tx.send(ControlSignal::Pause);
            return Ok(true);
        }

        let job = self
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| anyhow!("Job not found: {}", job_id))?;
        if job.status == JobStatus::Queued {
            job.status = JobStatus::Paused;
            Ok(false)
        } else {
            Err(anyhow!("Job {} is not currently active", job_id))
        }
    }

    /// Pause a running or queued download without holding `dm` across DB I/O.
    pub async fn pause_download(
        dm: &Arc<Mutex<DownloadManager>>,
        db: &Arc<Mutex<Database>>,
        job_id: &str,
        app_handle: &AppHandle,
    ) -> Result<()> {
        let queued_snap = {
            let mut mgr = dm.lock().await;
            let signaled_active = mgr.prepare_pause_transition(job_id)?;
            if signaled_active {
                None
            } else {
                let snap = mgr.jobs.get(job_id).map(|j| j.to_persisted());
                mgr.emit_queue_updated(app_handle);
                snap
            }
        };

        if let Some(snap) = queued_snap {
            persist_snapshot(db, &snap).await;
        }

        Ok(())
    }

    // ── Resume ────────────────────────────────────────────────────────────────

    fn prepare_resume_transition(&mut self, job_id: &str) -> Result<u64> {
        let job = match self.jobs.get_mut(job_id) {
            Some(j) => j,
            None => return Err(anyhow!("Job not found: {}", job_id)),
        };

        if job.status != JobStatus::Paused {
            return Err(anyhow!(
                "Job {} is not paused (status: {:?})",
                job_id,
                job.status
            ));
        }

        job.status = JobStatus::Queued;
        job.attempt_id = job.attempt_id.saturating_add(1);
        job.progress = 0.0; // yt-dlp restarts from scratch (no --continue)
        job.speed = String::new();
        job.eta = String::new();
        Ok(job.attempt_id)
    }

    /// Resume a paused download without holding `dm` across DB I/O or task joins.
    pub async fn resume_download(
        dm: &Arc<Mutex<DownloadManager>>,
        db: &Arc<Mutex<Database>>,
        job_id: &str,
        app_handle: AppHandle,
    ) -> Result<()> {
        let (snap, lingering_handle, expected_attempt) = {
            let mut mgr = dm.lock().await;
            let expected_attempt = mgr.prepare_resume_transition(job_id)?;
            let snap = mgr
                .jobs
                .get(job_id)
                .map(|j| j.to_persisted())
                .ok_or_else(|| anyhow!("Job not found: {}", job_id))?;
            let lingering_handle = mgr.active_handles.remove(job_id);
            let _ = app_handle.emit(
                "download://resumed",
                ResumedEventPayload {
                    job_id: job_id.to_string(),
                },
            );
            mgr.emit_queue_updated(&app_handle);
            (snap, lingering_handle, expected_attempt)
        };

        persist_snapshot(db, &snap).await;

        spawn_wait_and_advance(
            job_id.to_string(),
            expected_attempt,
            lingering_handle,
            app_handle,
            db.clone(),
            dm.clone(),
            "resume",
        );

        Ok(())
    }

    // ── Retry ─────────────────────────────────────────────────────────────────

    fn prepare_retry_transition(&mut self, job_id: &str) -> Result<u64> {
        let job = match self.jobs.get_mut(job_id) {
            Some(j) => j,
            None => return Err(anyhow!("Job not found: {}", job_id)),
        };

        if !matches!(job.status, JobStatus::Failed | JobStatus::Cancelled) {
            return Err(anyhow!(
                "Job {} cannot be retried in status '{}'",
                job_id,
                job.status.as_str()
            ));
        }

        let output_dir = job.opts.output_dir.clone();
        job.status = JobStatus::Queued;
        job.attempt_id = job.attempt_id.saturating_add(1);
        job.progress = 0.0;
        job.error = None;
        job.speed = String::new();
        job.eta = String::new();
        cleanup_job_temp_dir(&job_temp_dir_for(&output_dir, job_id));

        Ok(job.attempt_id)
    }

    /// Retry a failed or cancelled download without holding `dm` across DB I/O.
    pub async fn retry_download(
        dm: &Arc<Mutex<DownloadManager>>,
        db: &Arc<Mutex<Database>>,
        job_id: &str,
        app_handle: AppHandle,
    ) -> Result<()> {
        let (snap, lingering_handle, expected_attempt) = {
            let mut mgr = dm.lock().await;
            let expected_attempt = mgr.prepare_retry_transition(job_id)?;
            let snap = mgr
                .jobs
                .get(job_id)
                .map(|j| j.to_persisted())
                .ok_or_else(|| anyhow!("Job not found: {}", job_id))?;

            let _ = app_handle.emit(
                "download://retried",
                RetriedEventPayload {
                    job_id: job_id.to_string(),
                },
            );

            let lingering_handle = mgr.active_handles.remove(job_id);
            mgr.emit_queue_updated(&app_handle);
            (snap, lingering_handle, expected_attempt)
        };

        persist_snapshot(db, &snap).await;

        spawn_wait_and_advance(
            job_id.to_string(),
            expected_attempt,
            lingering_handle,
            app_handle,
            db.clone(),
            dm.clone(),
            "retry",
        );

        Ok(())
    }

    /// Remove a finished job cleanly without holding `dm` across DB I/O.
    pub async fn remove_job(
        dm: &Arc<Mutex<DownloadManager>>,
        db: &Arc<Mutex<Database>>,
        job_id: &str,
        app_handle: &AppHandle,
    ) -> Result<()> {
        {
            let mut mgr = dm.lock().await;
            mgr.remove_job_and_emit(job_id, app_handle)?;
        }
        delete_queue_jobs(db, vec![job_id.to_string()]).await;
        Ok(())
    }

    /// Remove all finished jobs cleanly without holding `dm` across DB I/O.
    pub async fn clear_finished(
        dm: &Arc<Mutex<DownloadManager>>,
        db: &Arc<Mutex<Database>>,
        app_handle: &AppHandle,
    ) {
        let removed_ids = {
            let mut mgr = dm.lock().await;
            mgr.clear_finished_and_emit(app_handle)
        };
        if !removed_ids.is_empty() {
            delete_queue_jobs(db, removed_ids).await;
        }
    }
}

fn spawn_wait_and_advance(
    jid: String,
    expected_attempt: u64,
    lingering_handle: Option<JoinHandle<()>>,
    app_handle: AppHandle,
    db: Arc<Mutex<Database>>,
    self_arc: Arc<Mutex<DownloadManager>>,
    action_name: &'static str,
) {
    tokio::spawn(async move {
        if let Some(handle) = lingering_handle {
            if tokio::time::timeout(tokio::time::Duration::from_secs(3), handle)
                .await
                .is_err()
            {
                log::warn!(
                    "Job {}: previous task didn't finish within 3s on {} — proceeding anyway",
                    jid,
                    action_name
                );
            }
        }

        let mut mgr = self_arc.lock().await;
        let still_queued = mgr
            .jobs
            .get(&jid)
            .is_some_and(|j| j.status == JobStatus::Queued && j.attempt_id == expected_attempt);
        if !still_queued {
            log::info!(
                "Job {}: status changed during {} window — skipping advance",
                jid,
                action_name
            );
            mgr.emit_queue_updated(&app_handle);
            return;
        }
        mgr.advance_queue(app_handle.clone(), db.clone(), self_arc.clone());
        mgr.emit_queue_updated(&app_handle);
    });
}

fn resolve_history_title(job_title: &str, file_path: &str) -> String {
    let trimmed = job_title.trim();
    if !trimmed.is_empty() && trimmed != "Fetching…" && trimmed != "Fetching..." {
        return job_title.to_string();
    }
    let path = Path::new(file_path);
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown title".to_string())
}

fn build_completed_history_item(
    job: &DownloadJob,
    file_path: String,
    file_size: Option<u64>,
    completed_at: i64,
) -> crate::commands::history::HistoryItem {
    let format = Path::new(&file_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| job.format.clone());

    crate::commands::history::HistoryItem {
        job_id: job.job_id.clone(),
        url: job.url.clone(),
        title: resolve_history_title(&job.title, &file_path),
        uploader: job.uploader.clone(),
        thumbnail: job.thumbnail.clone(),
        duration: job.duration,
        file_path: Some(file_path),
        file_size,
        format,
        quality: job.quality.clone(),
        audio_only: job.audio_only,
        status: "completed".to_string(),
        created_at: job.created_at,
        completed_at: Some(completed_at),
    }
}

fn validate_restored_options(opts: &DownloadOptions) -> Result<()> {
    validate_url(&opts.url)?;
    validate_filename_template(&opts.file_name_template)?;
    if opts.output_dir.trim().is_empty() {
        return Err(anyhow!("Missing output directory"));
    }
    validate_download_dir(&opts.output_dir)?;
    Ok(())
}

// ─── Free persistence helper (for use inside spawned tasks) ─────────────────────

/// Upsert a pre-built snapshot off the Tokio worker pool using `run_db`.
async fn persist_snapshot(db: &Arc<Mutex<Database>>, snap: &PersistedQueueJob) {
    let job_id = snap.job_id.clone();
    let snap = snap.clone();
    if let Err(e) = run_db(db, move |db| db.upsert_queue_job(&snap)).await {
        log::warn!("Failed to persist queue job {job_id}: {e}");
    }
}

/// Delete queue rows off the Tokio worker pool using `run_db`.
async fn delete_queue_jobs(db: &Arc<Mutex<Database>>, job_ids: Vec<String>) {
    if job_ids.is_empty() {
        return;
    }
    if let Err(e) = run_db(db, move |db| {
        for id in &job_ids {
            db.delete_queue_job(id)?;
        }
        Ok(())
    })
    .await
    {
        log::warn!("Failed to delete queue rows: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ytdl_mgr_test_{}_{}", name, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_opts(job_id: &str, out_dir: &std::path::Path) -> DownloadOptions {
        DownloadOptions {
            job_id: job_id.to_string(),
            url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".to_string(),
            quality: "1080p".to_string(),
            audio_only: false,
            subtitle_enabled: false,
            subtitle_language: "en".to_string(),
            subtitle_mode: "embed".to_string(),
            subtitle_include_auto: false,
            output_dir: out_dir.to_string_lossy().to_string(),
            file_name_template: "%(title)s.%(ext)s".to_string(),
            cookie_browser: "none".to_string(),
            cookie_file: String::new(),
            video_codec: "auto".to_string(),
            audio_format: "mp3".to_string(),
            audio_quality: "192".to_string(),
            embed_thumbnail: false,
            sponsorblock_categories: Vec::new(),
            title: Some("Test Video".to_string()),
            thumbnail: None,
            uploader: None,
            duration: Some(60),
        }
    }

    fn make_manager() -> DownloadManager {
        DownloadManager::new()
    }

    #[test]
    fn retry_transition_requires_failed_or_cancelled_and_bumps_attempt() {
        let dir = make_temp_dir("retry_guard");
        let mut mgr = make_manager();

        for (idx, status) in [
            JobStatus::Queued,
            JobStatus::Downloading,
            JobStatus::Merging,
            JobStatus::Paused,
            JobStatus::Completed,
        ]
        .into_iter()
        .enumerate()
        {
            let jid = format!("job-non-retry-{idx}");
            let mut job = DownloadJob::new(sample_opts(&jid, &dir));
            job.status = status;
            mgr.jobs.insert(jid.clone(), job);
            assert!(mgr.prepare_retry_transition(&jid).is_err());
        }

        let jid = "job-failed".to_string();
        let mut job = DownloadJob::new(sample_opts(&jid, &dir));
        job.status = JobStatus::Failed;
        job.error = Some("network timeout".to_string());
        job.attempt_id = 1;
        mgr.jobs.insert(jid.clone(), job);

        let next_attempt = mgr.prepare_retry_transition(&jid).unwrap();
        assert_eq!(next_attempt, 2);
        let updated = mgr.jobs.get(&jid).unwrap();
        assert_eq!(updated.status, JobStatus::Queued);
        assert_eq!(updated.attempt_id, 2);
        assert!(updated.error.is_none());
        assert!(!mgr.is_current_attempt(&jid, 1));
        assert!(mgr.is_current_attempt(&jid, 2));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_transition_rejects_terminal_and_cleans_paused_temp_dir() {
        let dir = make_temp_dir("cancel_paused");
        let mut mgr = make_manager();

        let done_id = "job-done".to_string();
        let mut done_job = DownloadJob::new(sample_opts(&done_id, &dir));
        done_job.status = JobStatus::Completed;
        mgr.jobs.insert(done_id.clone(), done_job);
        assert!(mgr.prepare_cancel_transition(&done_id).is_err());

        let paused_id = "job-paused".to_string();
        let mut paused_job = DownloadJob::new(sample_opts(&paused_id, &dir));
        paused_job.status = JobStatus::Paused;
        paused_job.attempt_id = 3;
        mgr.jobs.insert(paused_id.clone(), paused_job);

        let tmp = job_temp_dir_for(&dir.to_string_lossy(), &paused_id);
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("part.tmp"), b"x").unwrap();

        let signaled_active = mgr.prepare_cancel_transition(&paused_id).unwrap();
        assert!(!signaled_active);
        assert!(!tmp.exists());
        let cancelled = mgr.jobs.get(&paused_id).unwrap();
        assert_eq!(cancelled.status, JobStatus::Cancelled);
        assert_eq!(cancelled.attempt_id, 4);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_restored_options_rejects_tampered_persisted_rows() {
        let dir = make_temp_dir("restore_val");
        let valid = sample_opts("j1", &dir);
        assert!(validate_restored_options(&valid).is_ok());

        let mut bad_url = valid.clone();
        bad_url.url = "http://youtube.com/watch?v=1".to_string();
        assert!(validate_restored_options(&bad_url).is_err());

        let mut bad_tpl = valid.clone();
        bad_tpl.file_name_template = "../../evil.%(ext)s".to_string();
        assert!(validate_restored_options(&bad_tpl).is_err());

        let mut bad_dir = valid;
        bad_dir.output_dir = r"\\attacker\share\dl".to_string();
        assert!(validate_restored_options(&bad_dir).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_completed_history_item_preserves_metadata_and_falls_back_from_placeholder() {
        let dir = make_temp_dir("history_meta");
        let mut opts = sample_opts("job-hist-1", &dir);
        opts.audio_only = true;
        opts.audio_format = "opus".to_string();
        opts.title = Some("Original Video Title".to_string());
        opts.uploader = Some("Channel Name".to_string());
        opts.thumbnail = Some("https://i.ytimg.com/vi/abc/hqdefault.jpg".to_string());
        opts.duration = Some(345);

        let mut job = DownloadJob::new(opts);
        job.created_at = 1_700_000_000_000;
        let out_file = dir.join("Sanitized_On_Disk_Name.opus");
        let item = build_completed_history_item(
            &job,
            out_file.to_string_lossy().to_string(),
            Some(12345),
            1_700_000_050_000,
        );
        assert_eq!(item.title, "Original Video Title");
        assert_eq!(item.uploader.as_deref(), Some("Channel Name"));
        assert_eq!(
            item.thumbnail.as_deref(),
            Some("https://i.ytimg.com/vi/abc/hqdefault.jpg")
        );
        assert_eq!(item.duration, Some(345));
        assert_eq!(item.created_at, 1_700_000_000_000);
        assert_eq!(item.completed_at, Some(1_700_000_050_000));
        assert_eq!(item.format, "opus");

        // Placeholder "Fetching…" falls back to output filename stem
        let mut placeholder_opts = sample_opts("job-hist-2", &dir);
        placeholder_opts.title = None;
        placeholder_opts.video_codec = "vp9".to_string();
        let job2 = DownloadJob::new(placeholder_opts);
        let mkv_file = dir.join("Fallback_Stem_Title.mkv");
        let item2 = build_completed_history_item(
            &job2,
            mkv_file.to_string_lossy().to_string(),
            Some(999),
            1_700_000_060_000,
        );
        assert_eq!(item2.title, "Fallback_Stem_Title");
        assert_eq!(item2.format, "mkv");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_terminal_jobs_caps_oldest_while_preserving_active_and_queued() {
        let dir = make_temp_dir("prune_cap");
        let mut mgr = make_manager();

        let mut queued = DownloadJob::new(sample_opts("active-queued", &dir));
        queued.status = JobStatus::Queued;
        queued.created_at = 1;
        mgr.queue_order.push("active-queued".to_string());
        mgr.jobs.insert("active-queued".to_string(), queued);

        let total_terminal = MAX_RETAINED_TERMINAL_JOBS + 5;
        for i in 0..total_terminal {
            let id = format!("term-{i:03}");
            let mut j = DownloadJob::new(sample_opts(&id, &dir));
            j.status = JobStatus::Completed;
            j.created_at = 1_000 + i as i64;
            j.completed_at = Some(2_000 + i as i64);
            mgr.queue_order.push(id.clone());
            mgr.jobs.insert(id, j);
        }

        let evicted = mgr.prune_terminal_jobs();
        assert_eq!(evicted.len(), 5);
        for i in 0..5 {
            assert!(!mgr.jobs.contains_key(&format!("term-{i:03}")));
        }
        assert!(mgr.jobs.contains_key("term-005"));
        assert!(mgr.jobs.contains_key("active-queued"));
        assert_eq!(mgr.jobs.len(), MAX_RETAINED_TERMINAL_JOBS + 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_job_and_clear_finished_only_remove_terminal_jobs() {
        let dir = make_temp_dir("remove_clear");
        let mut mgr = make_manager();

        let mut queued = DownloadJob::new(sample_opts("j-queued", &dir));
        queued.status = JobStatus::Queued;
        let mut completed = DownloadJob::new(sample_opts("j-done", &dir));
        completed.status = JobStatus::Completed;
        let mut failed = DownloadJob::new(sample_opts("j-fail", &dir));
        failed.status = JobStatus::Failed;

        for (id, j) in [
            ("j-queued", queued),
            ("j-done", completed),
            ("j-fail", failed),
        ] {
            mgr.queue_order.push(id.to_string());
            mgr.jobs.insert(id.to_string(), j);
        }

        // Cannot remove a queued (non-terminal) job directly
        assert!(mgr.prepare_remove_job("j-queued").is_err());
        assert!(mgr.jobs.contains_key("j-queued"));

        // Can remove a terminal job
        mgr.prepare_remove_job("j-done").unwrap();
        assert!(!mgr.jobs.contains_key("j-done"));

        // clear_finished removes remaining terminal jobs while keeping non-terminal ones
        let cleared = mgr.prepare_clear_finished();
        assert_eq!(cleared, vec!["j-fail".to_string()]);
        assert!(!mgr.jobs.contains_key("j-fail"));
        assert!(mgr.jobs.contains_key("j-queued"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_and_resume_transitions_preserve_invariants_and_bump_attempt() {
        let dir = make_temp_dir("pause_resume");
        let mut mgr = make_manager();

        // Completed / failed / paused jobs cannot be paused
        for (id, st) in [
            ("p-done", JobStatus::Completed),
            ("p-fail", JobStatus::Failed),
            ("p-paused", JobStatus::Paused),
        ] {
            let mut j = DownloadJob::new(sample_opts(id, &dir));
            j.status = st;
            mgr.jobs.insert(id.to_string(), j);
            assert!(mgr.prepare_pause_transition(id).is_err());
        }

        // Queued job pauses synchronously without an active process handle
        let mut queued = DownloadJob::new(sample_opts("p-queued", &dir));
        queued.status = JobStatus::Queued;
        queued.progress = 33.0;
        mgr.jobs.insert("p-queued".to_string(), queued);
        assert!(!mgr.prepare_pause_transition("p-queued").unwrap());
        assert_eq!(mgr.jobs.get("p-queued").unwrap().status, JobStatus::Paused);

        // Resume requires Paused, bumps attempt_id, and invalidates previous attempt
        assert!(mgr.prepare_resume_transition("p-done").is_err());
        let next_attempt = mgr.prepare_resume_transition("p-queued").unwrap();
        assert_eq!(next_attempt, 1);
        let resumed = mgr.jobs.get("p-queued").unwrap();
        assert_eq!(resumed.status, JobStatus::Queued);
        assert_eq!(resumed.progress, 0.0);
        assert!(!mgr.is_current_attempt("p-queued", 0));
        assert!(mgr.is_current_attempt("p-queued", 1));

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn active_pause_signals_control_channel_and_set_max_concurrent_clamps() {
        let dir = make_temp_dir("active_pause_conc");
        let mut mgr = make_manager();

        let job = DownloadJob::new(sample_opts("p-active", &dir));
        let rx = job.control_tx.subscribe();
        mgr.jobs.insert("p-active".to_string(), job);
        let handle = tokio::spawn(async {});
        mgr.active_handles.insert("p-active".to_string(), handle);

        let signaled = mgr.prepare_pause_transition("p-active").unwrap();
        assert!(signaled);
        assert_eq!(*rx.borrow(), ControlSignal::Pause);
        assert_eq!(mgr.jobs.get("p-active").unwrap().status, JobStatus::Paused);

        // set_max_concurrent clamps bounds 1..=10 and detects no-op updates
        assert!(!mgr.apply_max_concurrent(3)); // already default 3
        assert!(mgr.apply_max_concurrent(0));
        assert_eq!(mgr.max_concurrent(), 1);
        assert!(mgr.apply_max_concurrent(99));
        assert_eq!(mgr.max_concurrent(), 10);
        assert!(!mgr.apply_max_concurrent(10));

        let _ = fs::remove_dir_all(&dir);
    }
}

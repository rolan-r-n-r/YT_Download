use crate::commands::history::HistoryItem;
use crate::commands::settings::AppSettings;
use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

pub struct Database {
    conn: Connection,
}

/// A row of the `download_queue` table. Carries everything needed to rebuild a
/// `DownloadJob` (display fields + full `DownloadOptions`) across an app restart.
#[derive(Debug, Clone)]
pub struct PersistedQueueJob {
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
    pub error: Option<String>,
    pub file_path: Option<String>,
    pub file_size: Option<u64>,
    pub created_at: i64,
    pub completed_at: Option<i64>,
    pub subtitle_enabled: bool,
    pub subtitle_language: String,
    pub subtitle_mode: String,
    pub subtitle_include_auto: bool,
    pub output_dir: String,
    pub file_name_template: String,
    pub cookie_browser: String,
    pub cookie_file: String,
    pub video_codec: String,
    pub audio_format: String,
    pub audio_quality: String,
    pub embed_thumbnail: bool,
    /// Stored as a JSON array of strings.
    pub sponsorblock_categories: Vec<String>,
}

impl Database {
    /// Opens (or creates) the SQLite database in the app data directory.
    pub fn new() -> Result<Self> {
        let db_path = Self::db_path();

        // Ensure directory exists
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).context("Failed to create app data directory")?;
        }

        let conn = Connection::open(&db_path).context("Failed to open database")?;

        // Enable WAL mode, normal sync for WAL performance, busy_timeout for lock contention,
        // and foreign-key enforcement.
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA busy_timeout=5000;
             PRAGMA foreign_keys=ON;",
        )?;

        let db = Self { conn };
        db.run_migrations()?;

        // Enforce the history retention policy on startup so stale rows are
        // pruned even if the app was closed when they expired.
        match db.get_settings() {
            Ok(s) => {
                if let Err(e) = db.prune_history(s.keep_history, s.history_retention_days) {
                    log::warn!("Failed to prune history on startup: {e}");
                }
            }
            Err(e) => {
                log::warn!("Failed to read settings on startup for history pruning: {e}");
            }
        }

        Ok(db)
    }

    #[cfg(test)]
    pub fn new_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA busy_timeout=5000; PRAGMA foreign_keys=ON;")?;
        let db = Self { conn };
        db.run_migrations()?;
        Ok(db)
    }

    fn db_path() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default())
            .join("com.mrtracker.ytdownloader")
            .join("data.db")
    }

    fn run_migrations(&self) -> Result<()> {
        const LATEST_SCHEMA_VERSION: u32 = 1;
        let current_version: u32 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;

        if current_version < 1 {
            let tx = self.conn.unchecked_transaction()?;
            tx.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS settings (
                    key   TEXT PRIMARY KEY,
                    value TEXT NOT NULL,
                    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
                );

                CREATE TABLE IF NOT EXISTS history (
                    job_id       TEXT PRIMARY KEY,
                    url          TEXT NOT NULL,
                    title        TEXT NOT NULL,
                    uploader     TEXT,
                    thumbnail    TEXT,
                    duration     INTEGER,
                    file_path    TEXT,
                    file_size    INTEGER,
                    format       TEXT DEFAULT 'mp4',
                    quality      TEXT DEFAULT '720p',
                    audio_only   INTEGER DEFAULT 0,
                    status       TEXT DEFAULT 'completed',
                    created_at   INTEGER NOT NULL,
                    completed_at INTEGER
                );

                CREATE INDEX IF NOT EXISTS idx_history_created_at ON history(created_at DESC);

                CREATE TABLE IF NOT EXISTS download_queue (
                    job_id                 TEXT PRIMARY KEY,
                    url                    TEXT NOT NULL,
                    title                  TEXT NOT NULL DEFAULT '',
                    thumbnail              TEXT,
                    uploader               TEXT,
                    duration               INTEGER,
                    quality                TEXT NOT NULL DEFAULT '',
                    audio_only             INTEGER NOT NULL DEFAULT 0,
                    format                 TEXT NOT NULL DEFAULT 'mp4',
                    status                 TEXT NOT NULL DEFAULT 'queued',
                    progress               REAL NOT NULL DEFAULT 0,
                    error                  TEXT,
                    file_path              TEXT,
                    file_size              INTEGER,
                    created_at             INTEGER NOT NULL,
                    completed_at           INTEGER,
                    -- DownloadOptions (everything needed to re-run the job)
                    subtitle_enabled       INTEGER NOT NULL DEFAULT 0,
                    subtitle_language      TEXT NOT NULL DEFAULT '',
                    subtitle_mode          TEXT NOT NULL DEFAULT '',
                    subtitle_include_auto  INTEGER NOT NULL DEFAULT 0,
                    output_dir             TEXT NOT NULL DEFAULT '',
                    file_name_template     TEXT NOT NULL DEFAULT '',
                    cookie_browser         TEXT NOT NULL DEFAULT '',
                    cookie_file            TEXT NOT NULL DEFAULT '',
                    video_codec            TEXT NOT NULL DEFAULT '',
                    audio_format           TEXT NOT NULL DEFAULT '',
                    audio_quality          TEXT NOT NULL DEFAULT '',
                    embed_thumbnail        INTEGER NOT NULL DEFAULT 0,
                    sponsorblock_categories TEXT NOT NULL DEFAULT '[]'
                );

                CREATE INDEX IF NOT EXISTS idx_queue_created_at ON download_queue(created_at DESC);
                PRAGMA user_version = 1;
                ",
            )?;
            tx.commit()?;
        }

        let _ = LATEST_SCHEMA_VERSION;
        Ok(())
    }

    // ─── Settings ─────────────────────────────────────────────────────────────

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT value FROM settings WHERE key = ?1")?;
        let result: rusqlite::Result<String> = stmt.query_row(params![key], |row| row.get(0));
        match result {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        let mut settings = AppSettings::default();

        let keys = [
            "downloadDir",
            "maxConcurrentDownloads",
            "fileNameTemplate",
            "ytdlpPath",
            "ffmpegPath",
            "theme",
            "showNotifications",
            "autoUpdateBinaries",
            "keepHistory",
            "historyRetentionDays",
            "cookieBrowser",
            "cookieFile",
            "skippedAppVersion",
            "lastYtdlpUpdateCheck",
        ];

        for key in &keys {
            if let Some(value) = self.get_setting(key)? {
                match *key {
                    "downloadDir" => settings.download_dir = value,
                    "maxConcurrentDownloads" => {
                        settings.max_concurrent_downloads = value.parse().unwrap_or(2)
                    }
                    "fileNameTemplate" => settings.file_name_template = value,
                    "ytdlpPath" => settings.ytdlp_path = value,
                    "ffmpegPath" => settings.ffmpeg_path = value,
                    "theme" => settings.theme = value,
                    "showNotifications" => settings.show_notifications = value == "true",
                    "autoUpdateBinaries" => settings.auto_update_binaries = value == "true",
                    "keepHistory" => settings.keep_history = value != "false",
                    "historyRetentionDays" => {
                        settings.history_retention_days = value.parse().unwrap_or(30)
                    }
                    "cookieBrowser" => settings.cookie_browser = value,
                    "cookieFile" => settings.cookie_file = value,
                    "skippedAppVersion" => settings.skipped_app_version = value,
                    "lastYtdlpUpdateCheck" => settings.last_ytdlp_update_check = value,
                    _ => {}
                }
            }
        }

        Ok(settings)
    }

    pub fn save_settings(&self, s: &AppSettings) -> Result<()> {
        let bool_str = |b: bool| {
            if b {
                "true".to_string()
            } else {
                "false".to_string()
            }
        };
        let pairs = [
            ("downloadDir", s.download_dir.as_str()),
            ("fileNameTemplate", s.file_name_template.as_str()),
            ("ytdlpPath", s.ytdlp_path.as_str()),
            ("ffmpegPath", s.ffmpeg_path.as_str()),
            ("theme", s.theme.as_str()),
            ("cookieBrowser", s.cookie_browser.as_str()),
            ("cookieFile", s.cookie_file.as_str()),
            ("skippedAppVersion", s.skipped_app_version.as_str()),
            ("lastYtdlpUpdateCheck", s.last_ytdlp_update_check.as_str()),
        ];
        let owned_pairs = [
            (
                "maxConcurrentDownloads",
                s.max_concurrent_downloads.to_string(),
            ),
            ("showNotifications", bool_str(s.show_notifications)),
            ("autoUpdateBinaries", bool_str(s.auto_update_binaries)),
            ("keepHistory", bool_str(s.keep_history)),
            ("historyRetentionDays", s.history_retention_days.to_string()),
        ];

        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
            )?;
            for (key, value) in &pairs {
                stmt.execute(params![key, value])?;
            }
            for (key, value) in &owned_pairs {
                stmt.execute(params![key, value.as_str()])?;
            }
        }

        // Apply the retention policy inside the same transaction so settings and
        // pruned history commit atomically with a single fsync.
        self.prune_history(s.keep_history, s.history_retention_days)?;
        tx.commit()?;
        Ok(())
    }

    // ─── History ──────────────────────────────────────────────────────────────

    pub fn insert_history(&self, item: &HistoryItem) -> Result<()> {
        // Respect the "keep history" toggle — don't record when disabled.
        if self.get_setting("keepHistory")?.as_deref() == Some("false") {
            return Ok(());
        }

        self.conn.execute(
            "INSERT OR REPLACE INTO history
                (job_id, url, title, uploader, thumbnail, duration, file_path, file_size,
                 format, quality, audio_only, status, created_at, completed_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![
                item.job_id,
                item.url,
                item.title,
                item.uploader,
                item.thumbnail,
                item.duration.map(|d| d as i64),
                item.file_path,
                item.file_size.map(|s| s as i64),
                item.format,
                item.quality,
                item.audio_only as i32,
                item.status,
                item.created_at,
                item.completed_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_history(&self, page: u32, page_size: u32) -> Result<Vec<HistoryItem>> {
        let Some(offset) = page.checked_mul(page_size) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            "SELECT job_id, url, title, uploader, thumbnail, duration, file_path, file_size,
                    format, quality, audio_only, status, created_at, completed_at
             FROM history
             ORDER BY created_at DESC
             LIMIT ?1 OFFSET ?2",
        )?;

        let items = stmt.query_map(params![page_size as i64, offset as i64], |row| {
            Ok(HistoryItem {
                job_id: row.get(0)?,
                url: row.get(1)?,
                title: row.get(2)?,
                uploader: row.get(3)?,
                thumbnail: row.get(4)?,
                duration: row.get::<_, Option<i64>>(5)?.map(|d| d as u64),
                file_path: row.get(6)?,
                file_size: row.get::<_, Option<i64>>(7)?.map(|s| s as u64),
                format: row.get(8)?,
                quality: row.get(9)?,
                audio_only: row.get::<_, i32>(10)? != 0,
                status: row.get(11)?,
                created_at: row.get(12)?,
                completed_at: row.get(13)?,
            })
        })?;

        let result: rusqlite::Result<Vec<_>> = items.collect();
        Ok(result?)
    }

    pub fn delete_history_item(&self, job_id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM history WHERE job_id = ?1", params![job_id])?;
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        self.conn.execute("DELETE FROM history", [])?;
        Ok(())
    }

    /// Returns file/output path entries recorded across history and active queue
    /// so `open_folder` can verify a directory belongs to a known download location.
    pub fn get_known_download_paths(&self) -> Result<Vec<String>> {
        let mut paths = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT file_path FROM history WHERE file_path != ''")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for path in rows.flatten() {
                paths.push(path);
            }
        }
        {
            let mut stmt = self.conn.prepare(
                "SELECT DISTINCT output_dir, COALESCE(file_path, '') FROM download_queue",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for (out_dir, file_path) in rows.flatten() {
                if !out_dir.is_empty() {
                    paths.push(out_dir);
                }
                if !file_path.is_empty() {
                    paths.push(file_path);
                }
            }
        }
        Ok(paths)
    }

    // ─── Download queue (persisted across restarts) ─────────────────────────────

    /// Insert or update a queued/active/paused job so it survives an app restart.
    pub fn upsert_queue_job(&self, j: &PersistedQueueJob) -> Result<()> {
        let categories =
            serde_json::to_string(&j.sponsorblock_categories).unwrap_or_else(|_| "[]".to_string());
        self.conn.execute(
            "INSERT OR REPLACE INTO download_queue
                (job_id, url, title, thumbnail, uploader, duration, quality, audio_only,
                 format, status, progress, error, file_path, file_size, created_at, completed_at,
                 subtitle_enabled, subtitle_language, subtitle_mode, subtitle_include_auto,
                 output_dir, file_name_template, cookie_browser, cookie_file, video_codec,
                 audio_format, audio_quality, embed_thumbnail, sponsorblock_categories)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,
                     ?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)",
            params![
                j.job_id,
                j.url,
                j.title,
                j.thumbnail,
                j.uploader,
                j.duration.map(|d| d as i64),
                j.quality,
                j.audio_only as i32,
                j.format,
                j.status,
                j.progress,
                j.error,
                j.file_path,
                j.file_size.map(|s| s as i64),
                j.created_at,
                j.completed_at,
                j.subtitle_enabled as i32,
                j.subtitle_language,
                j.subtitle_mode,
                j.subtitle_include_auto as i32,
                j.output_dir,
                j.file_name_template,
                j.cookie_browser,
                j.cookie_file,
                j.video_codec,
                j.audio_format,
                j.audio_quality,
                j.embed_thumbnail as i32,
                categories,
            ],
        )?;
        Ok(())
    }

    /// Remove a job from the persisted queue (e.g. completed or cancelled).
    pub fn delete_queue_job(&self, job_id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM download_queue WHERE job_id = ?1",
            params![job_id],
        )?;
        Ok(())
    }

    /// Load every persisted queue job (oldest first, so queue order is preserved).
    pub fn load_queue_jobs(&self) -> Result<Vec<PersistedQueueJob>> {
        let mut stmt = self.conn.prepare(
            "SELECT job_id, url, title, thumbnail, uploader, duration, quality, audio_only,
                    format, status, progress, error, file_path, file_size, created_at, completed_at,
                    subtitle_enabled, subtitle_language, subtitle_mode, subtitle_include_auto,
                    output_dir, file_name_template, cookie_browser, cookie_file, video_codec,
                    audio_format, audio_quality, embed_thumbnail, sponsorblock_categories
             FROM download_queue
             ORDER BY created_at ASC",
        )?;

        let rows = stmt.query_map([], |row| {
            let categories_json: String = row.get(28)?;
            Ok(PersistedQueueJob {
                job_id: row.get(0)?,
                url: row.get(1)?,
                title: row.get(2)?,
                thumbnail: row.get(3)?,
                uploader: row.get(4)?,
                duration: row.get::<_, Option<i64>>(5)?.map(|d| d as u64),
                quality: row.get(6)?,
                audio_only: row.get::<_, i32>(7)? != 0,
                format: row.get(8)?,
                status: row.get(9)?,
                progress: row.get(10)?,
                error: row.get(11)?,
                file_path: row.get(12)?,
                file_size: row.get::<_, Option<i64>>(13)?.map(|s| s as u64),
                created_at: row.get(14)?,
                completed_at: row.get(15)?,
                subtitle_enabled: row.get::<_, i32>(16)? != 0,
                subtitle_language: row.get(17)?,
                subtitle_mode: row.get(18)?,
                subtitle_include_auto: row.get::<_, i32>(19)? != 0,
                output_dir: row.get(20)?,
                file_name_template: row.get(21)?,
                cookie_browser: row.get(22)?,
                cookie_file: row.get(23)?,
                video_codec: row.get(24)?,
                audio_format: row.get(25)?,
                audio_quality: row.get(26)?,
                embed_thumbnail: row.get::<_, i32>(27)? != 0,
                sponsorblock_categories: serde_json::from_str(&categories_json).unwrap_or_default(),
            })
        })?;

        let result: rusqlite::Result<Vec<_>> = rows.collect();
        Ok(result?)
    }

    /// Enforces the history retention policy.
    /// - `keep_history == false` → wipe all history.
    /// - `retention_days > 0`    → drop rows older than that many days.
    /// - `retention_days == 0`   → keep forever (no-op when keeping history).
    pub fn prune_history(&self, keep_history: bool, retention_days: u32) -> Result<()> {
        if !keep_history {
            self.conn.execute("DELETE FROM history", [])?;
            return Ok(());
        }

        if retention_days > 0 {
            let cutoff =
                chrono::Utc::now().timestamp_millis() - (retention_days as i64) * 86_400_000;
            self.conn
                .execute("DELETE FROM history WHERE created_at < ?1", params![cutoff])?;
        }

        Ok(())
    }
}

/// Execute a synchronous SQLite closure on Tokio's blocking thread pool.
/// Acquires the async `Database` mutex via `lock_owned().await` without
/// blocking executor worker threads.
pub async fn run_db<F, R>(db: &Arc<AsyncMutex<Database>>, f: F) -> Result<R>
where
    F: FnOnce(&Database) -> Result<R> + Send + 'static,
    R: Send + 'static,
{
    let guard = Arc::clone(db).lock_owned().await;
    tokio::task::spawn_blocking(move || f(&guard))
        .await
        .map_err(|e| anyhow::anyhow!("Database blocking task failed: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_set_user_version_and_preserve_legacy_v0_data() {
        let conn = Connection::open_in_memory().unwrap();
        // Simulate an existing v0 database without user_version set
        conn.execute_batch(
            "CREATE TABLE settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
             );
             INSERT INTO settings (key, value) VALUES ('theme', 'light');",
        )
        .unwrap();

        let db = Database { conn };
        db.run_migrations().unwrap();

        let uv: u32 = db
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(uv, 1);
        assert_eq!(db.get_setting("theme").unwrap().as_deref(), Some("light"));

        // Running migrations again is a safe no-op
        db.run_migrations().unwrap();
    }

    #[test]
    fn pragmas_save_settings_tx_and_history_offset_overflow() {
        let db = Database::new_in_memory().unwrap();
        let timeout: i64 = db
            .conn
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .unwrap();
        assert_eq!(timeout, 5000);

        let settings = AppSettings {
            theme: "light".to_string(),
            max_concurrent_downloads: 4,
            ..Default::default()
        };
        db.save_settings(&settings).unwrap();

        let loaded = db.get_settings().unwrap();
        assert_eq!(loaded.theme, "light");
        assert_eq!(loaded.max_concurrent_downloads, 4);

        // Extreme page index must not overflow or panic
        let empty = db.get_history(u32::MAX, 100).unwrap();
        assert!(empty.is_empty());
    }

    fn sample_history_item(job_id: &str, created_at: i64) -> HistoryItem {
        HistoryItem {
            job_id: job_id.to_string(),
            url: format!("https://www.youtube.com/watch?v={job_id}"),
            title: format!("Title {job_id}"),
            uploader: Some("Creator".to_string()),
            thumbnail: Some("https://i.ytimg.com/vi/abc/hqdefault.jpg".to_string()),
            duration: Some(125),
            file_path: Some(format!(r"C:\Downloads\{job_id}.mp4")),
            file_size: Some(4096),
            format: "mp4".to_string(),
            quality: "1080p".to_string(),
            audio_only: false,
            status: "completed".to_string(),
            created_at,
            completed_at: Some(created_at + 1_000),
        }
    }

    #[test]
    fn history_insert_paginate_delete_and_prune() {
        let db = Database::new_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let old_ts = now - 10 * 86_400_000;
        let mid_ts = now - 2 * 86_400_000;
        let new_ts = now - 60_000;

        db.insert_history(&sample_history_item("old", old_ts))
            .unwrap();
        db.insert_history(&sample_history_item("mid", mid_ts))
            .unwrap();
        db.insert_history(&sample_history_item("new", new_ts))
            .unwrap();

        // Ordered newest-first and paginated
        let page0 = db.get_history(0, 2).unwrap();
        assert_eq!(page0.len(), 2);
        assert_eq!(page0[0].job_id, "new");
        assert_eq!(page0[0].uploader.as_deref(), Some("Creator"));
        assert_eq!(page0[0].duration, Some(125));
        assert_eq!(page0[1].job_id, "mid");

        let page1 = db.get_history(1, 2).unwrap();
        assert_eq!(page1.len(), 1);
        assert_eq!(page1[0].job_id, "old");

        // retention_days = 0 keeps forever when keep_history = true
        db.prune_history(true, 0).unwrap();
        assert_eq!(db.get_history(0, 10).unwrap().len(), 3);

        // retention_days = 7 removes the 10-day-old item while keeping newer ones
        db.prune_history(true, 7).unwrap();
        let after_prune: Vec<String> = db
            .get_history(0, 10)
            .unwrap()
            .into_iter()
            .map(|h| h.job_id)
            .collect();
        assert_eq!(after_prune, vec!["new".to_string(), "mid".to_string()]);

        // delete_history_item removes a single item
        db.delete_history_item("mid").unwrap();
        let after_delete = db.get_history(0, 10).unwrap();
        assert_eq!(after_delete.len(), 1);
        assert_eq!(after_delete[0].job_id, "new");

        // keep_history = false wipes all history
        db.prune_history(false, 30).unwrap();
        assert!(db.get_history(0, 10).unwrap().is_empty());

        // clear_history clears any newly inserted rows
        db.insert_history(&sample_history_item("extra", now))
            .unwrap();
        db.clear_history().unwrap();
        assert!(db.get_history(0, 10).unwrap().is_empty());
    }

    #[test]
    fn queue_persistence_round_trip() {
        let db = Database::new_in_memory().unwrap();
        let row = PersistedQueueJob {
            job_id: "q-1".to_string(),
            url: "https://www.youtube.com/watch?v=abc".to_string(),
            title: "Queued Track".to_string(),
            thumbnail: None,
            uploader: Some("Artist".to_string()),
            duration: Some(240),
            quality: "best".to_string(),
            audio_only: true,
            format: "flac".to_string(),
            status: "paused".to_string(),
            progress: 42.5,
            error: None,
            file_path: None,
            file_size: None,
            created_at: 1_700_000_000_000,
            completed_at: None,
            subtitle_enabled: false,
            subtitle_language: "en".to_string(),
            subtitle_mode: "embed".to_string(),
            subtitle_include_auto: false,
            output_dir: r"C:\Music".to_string(),
            file_name_template: "%(title)s.%(ext)s".to_string(),
            cookie_browser: "firefox".to_string(),
            cookie_file: String::new(),
            video_codec: "auto".to_string(),
            audio_format: "flac".to_string(),
            audio_quality: "0".to_string(),
            embed_thumbnail: true,
            sponsorblock_categories: vec!["sponsor".to_string(), "intro".to_string()],
        };

        db.upsert_queue_job(&row).unwrap();
        let loaded = db.load_queue_jobs().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].job_id, "q-1");
        assert!(loaded[0].audio_only);
        assert_eq!(loaded[0].audio_format, "flac");
        assert_eq!(
            loaded[0].sponsorblock_categories,
            vec!["sponsor".to_string(), "intro".to_string()]
        );

        db.delete_queue_job("q-1").unwrap();
        assert!(db.load_queue_jobs().unwrap().is_empty());
    }
}

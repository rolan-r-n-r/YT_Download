use once_cell::sync::Lazy;
use regex::Regex;

/// Parsed progress data from a single yt-dlp output line.
#[derive(Debug, Clone)]
pub struct ProgressUpdate {
    pub progress: f64,      // 0.0–100.0
    pub speed: String,      // e.g. "2.5MiB/s"
    pub eta: String,        // e.g. "00:30"
    pub total_size: String, // e.g. "123.4MiB"
    pub status: ProcessingStatus,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProcessingStatus {
    Downloading,
    Merging,
    Converting,
    Finalizing,
}

impl ProcessingStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Downloading => "downloading",
            Self::Merging => "merging",
            Self::Converting => "converting",
            Self::Finalizing => "finalizing",
        }
    }
}

/// Ensures emitted progress never jumps backward across multi-stream
/// (`bestvideo+bestaudio`) downloads or post-processing stage transitions.
#[derive(Debug, Default)]
pub struct ProgressTracker {
    last_emitted_progress: f64,
    max_progress: f64,
    last_status: Option<ProcessingStatus>,
}

impl ProgressTracker {
    pub fn new() -> Self {
        Self {
            last_emitted_progress: -1.0,
            max_progress: 0.0,
            last_status: None,
        }
    }

    /// Record a parsed progress update and return `Some` when the UI should be
    /// notified (monotonic progress advance >= 0.5% or status change).
    pub fn record(&mut self, mut update: ProgressUpdate) -> Option<ProgressUpdate> {
        let clamped = update.progress.clamp(0.0, 100.0);
        let monotonic = clamped.max(self.max_progress);
        self.max_progress = monotonic;
        update.progress = monotonic;

        let status_changed = self.last_status.as_ref() != Some(&update.status);
        let progressed =
            self.last_emitted_progress < 0.0 || (monotonic - self.last_emitted_progress) >= 0.5;

        if progressed || status_changed {
            self.last_emitted_progress = monotonic;
            self.last_status = Some(update.status.clone());
            Some(update)
        } else {
            None
        }
    }
}

// Pre-compiled regexes supporting binary (B/KiB/MiB/GiB/TiB) and SI (B/KB/MB/GB/TB) units.
static PROGRESS_PCT_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[download\]\s+(\d+(?:\.\d+)?)%").unwrap());

static SPEED_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"at\s+(\d+(?:\.\d+)?\s*(?:[KMGTP]i?B|B)/s)").unwrap());

static ETA_REGEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"ETA\s+(\d+(?::\d+)+)").unwrap());

static SIZE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"of\s+~?\s*(\d+(?:\.\d+)?\s*(?:[KMGTP]i?B|B))\b").unwrap());

/// Parse a yt-dlp output line and return a ProgressUpdate if it contains progress info.
pub fn parse_progress_line(line: &str) -> Option<ProgressUpdate> {
    // Detect processing stages
    if line.contains("[Merger]") || line.contains("[MKVMerge]") || line.contains("[VideoRemuxer]") {
        return Some(ProgressUpdate {
            progress: 99.0,
            speed: String::new(),
            eta: "00:00".to_string(),
            total_size: String::new(),
            status: ProcessingStatus::Merging,
        });
    }

    if line.contains("[ExtractAudio]")
        || line.contains("[VideoConvertor]")
        || (line.contains("[ffmpeg]") && line.contains("audio"))
    {
        return Some(ProgressUpdate {
            progress: 99.0,
            speed: String::new(),
            eta: "00:00".to_string(),
            total_size: String::new(),
            status: ProcessingStatus::Converting,
        });
    }

    if line.contains("[FixupM3u8]")
        || line.contains("[FixupDuration]")
        || line.contains("[EmbedSubtitle]")
        || line.contains("[EmbedThumbnail]")
        || line.contains("[Metadata]")
        || line.contains("[ModifyChapters]")
        || line.contains("[SponsorBlock]")
    {
        return Some(ProgressUpdate {
            progress: 99.5,
            speed: String::new(),
            eta: "00:00".to_string(),
            total_size: String::new(),
            status: ProcessingStatus::Finalizing,
        });
    }

    // Parse download progress line
    if !line.contains("[download]") {
        return None;
    }

    let caps = PROGRESS_PCT_REGEX.captures(line)?;
    let progress: f64 = caps[1].parse().unwrap_or(0.0);
    let speed = SPEED_REGEX
        .captures(line)
        .map(|c| c[1].trim().to_string())
        .unwrap_or_default();
    let eta = ETA_REGEX
        .captures(line)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    let total_size = SIZE_REGEX
        .captures(line)
        .map(|c| c[1].trim().to_string())
        .unwrap_or_default();

    Some(ProgressUpdate {
        progress,
        speed,
        eta,
        total_size,
        status: ProcessingStatus::Downloading,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_download_progress() {
        let line = "[download]  45.3% of 123.4MiB at 2.50MiB/s ETA 00:30";
        let update = parse_progress_line(line).unwrap();
        assert!((update.progress - 45.3).abs() < 0.01);
        assert_eq!(update.total_size, "123.4MiB");
        assert_eq!(update.speed, "2.50MiB/s");
        assert_eq!(update.eta, "00:30");
        assert_eq!(update.status, ProcessingStatus::Downloading);
    }

    #[test]
    fn test_parse_bytes_tib_and_si_units() {
        let b_line = "[download]  12.0% of ~512B at 256B/s ETA 00:02";
        let b_upd = parse_progress_line(b_line).unwrap();
        assert_eq!(b_upd.total_size, "512B");
        assert_eq!(b_upd.speed, "256B/s");

        let tib_line = "[download]  75.5% of 1.25TiB at 45.2MB/s ETA 01:12:05";
        let tib_upd = parse_progress_line(tib_line).unwrap();
        assert_eq!(tib_upd.total_size, "1.25TiB");
        assert_eq!(tib_upd.speed, "45.2MB/s");
        assert_eq!(tib_upd.eta, "01:12:05");

        let si_line = "[download]  50.0% of 800KB at 120.5KB/s ETA 00:03";
        let si_upd = parse_progress_line(si_line).unwrap();
        assert_eq!(si_upd.total_size, "800KB");
        assert_eq!(si_upd.speed, "120.5KB/s");
    }

    #[test]
    fn test_parse_merger() {
        for line in [
            "[Merger] Merging formats into \"video.mp4\"",
            "[VideoRemuxer] Not remuxing media file",
        ] {
            let update = parse_progress_line(line).unwrap();
            assert_eq!(update.status, ProcessingStatus::Merging);
        }
    }

    #[test]
    fn test_parse_extract_audio() {
        let line = "[ExtractAudio] Destination: audio.mp3";
        let update = parse_progress_line(line).unwrap();
        assert_eq!(update.status, ProcessingStatus::Converting);
    }

    #[test]
    fn test_parse_finalizing_postprocessors() {
        for line in [
            "[SponsorBlock] Fetching segments from API",
            "[ModifyChapters] Removing chapters from file",
            "[EmbedThumbnail] Adding thumbnail to video.mp4",
            "[Metadata] Adding metadata to video.mp4",
        ] {
            let update = parse_progress_line(line).unwrap();
            assert_eq!(update.status, ProcessingStatus::Finalizing);
        }
    }

    #[test]
    fn test_progress_tracker_prevents_backward_jumps_across_streams() {
        let mut tracker = ProgressTracker::new();

        let p1 = tracker
            .record(parse_progress_line("[download] 40.0% of 100MiB at 2MiB/s ETA 00:30").unwrap())
            .unwrap();
        assert!((p1.progress - 40.0).abs() < 0.01);

        let p2 = tracker
            .record(parse_progress_line("[download] 100.0% of 100MiB in 00:50 at 2MiB/s").unwrap())
            .unwrap();
        assert!((p2.progress - 100.0).abs() < 0.01);

        // Second stream resets yt-dlp to 5%; tracker must not jump backward or emit stale drop
        assert!(tracker
            .record(parse_progress_line("[download] 5.0% of 10MiB at 1MiB/s ETA 00:09").unwrap())
            .is_none());

        // Stage change emits with non-decreasing progress
        let merged = tracker
            .record(parse_progress_line("[Merger] Merging formats into \"v.mp4\"").unwrap())
            .unwrap();
        assert_eq!(merged.status, ProcessingStatus::Merging);
        assert!((merged.progress - 100.0).abs() < 0.01);
    }

    #[test]
    fn test_progress_tracker_throttles_small_deltas_and_ignores_noise() {
        assert!(parse_progress_line("[youtube] dQw4w9WgXcQ: Downloading webpage").is_none());
        assert!(parse_progress_line("[info] Writing video metadata").is_none());

        let mut tracker = ProgressTracker::new();
        assert!(tracker
            .record(parse_progress_line("[download] 10.0% of 100MiB at 1MiB/s ETA 01:00").unwrap())
            .is_some());
        // < 0.5% advance with identical status is throttled
        assert!(tracker
            .record(parse_progress_line("[download] 10.2% of 100MiB at 1MiB/s ETA 00:59").unwrap())
            .is_none());
        // >= 0.5% advance emits
        assert!(tracker
            .record(parse_progress_line("[download] 10.6% of 100MiB at 1MiB/s ETA 00:58").unwrap())
            .is_some());
    }
}

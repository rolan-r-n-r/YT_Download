import type { VideoCodec } from '../types/download';
import type { VideoFormat } from '../types/video';

const CODEC_VCODEC_PREFIX: Record<Exclude<VideoCodec, 'auto'>, string> = {
  h264: 'avc1',
  vp9: 'vp9',
  av1: 'av01',
};

/**
 * Estimate download byte size for a quality option from `VideoInfo.formats`,
 * pairing video-only DASH streams with the best audio stream when needed.
 */
export function estimateQualitySize(
  formats: VideoFormat[],
  quality: string,
  videoCodec: VideoCodec
): number | null {
  const withSize = formats.filter((f) => typeof f.filesize === 'number' && f.filesize > 0);
  if (withSize.length === 0) return null;

  const videoAtQuality = withSize.filter(
    (f) => f.quality === quality && f.vcodec && f.vcodec !== 'none'
  );
  if (videoAtQuality.length === 0) return null;

  const codecPrefix = videoCodec === 'auto' ? null : CODEC_VCODEC_PREFIX[videoCodec];
  const codecMatched = codecPrefix
    ? videoAtQuality.filter((f) => f.vcodec?.toLowerCase().startsWith(codecPrefix))
    : [];
  const pool = codecMatched.length > 0 ? codecMatched : videoAtQuality;

  let bestVideo = pool[0];
  for (const f of pool) {
    if ((f.filesize ?? 0) > (bestVideo.filesize ?? 0)) {
      bestVideo = f;
    }
  }

  let total = bestVideo.filesize ?? 0;
  if (!bestVideo.acodec || bestVideo.acodec === 'none') {
    let bestAudioSize = 0;
    for (const f of withSize) {
      if ((!f.vcodec || f.vcodec === 'none') && f.acodec && f.acodec !== 'none') {
        if ((f.filesize ?? 0) > bestAudioSize) {
          bestAudioSize = f.filesize ?? 0;
        }
      }
    }
    total += bestAudioSize;
  }

  return total > 0 ? total : null;
}

/**
 * Format seconds into human-readable duration string.
 * Examples: 65 → "1:05", 3661 → "1:01:01"
 */
export function formatDuration(seconds: number): string {
  if (!seconds || seconds <= 0) return '0:00';
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = Math.floor(seconds % 60);
  if (h > 0) {
    return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
  }
  return `${m}:${String(s).padStart(2, '0')}`;
}

const SPEED_UNITS: Record<string, string> = {
  MiB: 'MB',
  KiB: 'KB',
  GiB: 'GB',
  B: 'B',
};

/**
 * Format download speed string.
 * Input: "2.5MiB/s" → "2.5 MB/s"
 */
export function formatSpeed(speed: string): string {
  if (!speed || speed === '0' || speed === 'Unknown' || speed === 'Complete') return '';
  return speed.replace(/\s*(MiB|KiB|GiB|B)\/s\b/g, (_, unit: string) => ` ${SPEED_UNITS[unit]}/s`);
}

/**
 * Format file size in bytes to human-readable.
 * Examples: 1048576 → "1.0 MB"
 */
export function formatFileSize(bytes: number): string {
  if (!bytes || bytes <= 0) return '—';
  const units = ['B', 'KB', 'MB', 'GB'];
  let value = bytes;
  let unitIndex = 0;
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex++;
  }
  return `${value.toFixed(1)} ${units[unitIndex]}`;
}

/**
 * Format a unix millisecond timestamp to a readable date.
 */
export function formatDate(ms: number): string {
  if (!ms) return '—';
  const date = new Date(ms);
  return date.toLocaleDateString(undefined, {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}

/**
 * Truncate a string to a max length, appending "…" if truncated.
 */
export function truncate(str: string, maxLen: number): string {
  if (str.length <= maxLen) return str;
  return str.slice(0, maxLen - 1) + '…';
}

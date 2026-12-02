import { useState, useCallback, useRef } from 'react';
import { useQueueStore } from '../store/queueStore';
import { getVideoInfo, startDownload } from '../services/tauriApi';
import type { VideoInfo, SubtitleOptions } from '../types/video';
import {
  DEFAULT_ADVANCED_OPTIONS,
  computeExpectedFormat,
  type DownloadJob,
  type DownloadOptions,
  type AdvancedOptions,
} from '../types/download';
import { extractErrorMessage } from '../utils/errors';

/**
 * Invokes `startDownload` and optimistically inserts the new `DownloadJob` into
 * the Zustand queue store, persisting full display metadata cleanly.
 */
export async function enqueueDownloadJob(
  addJob: (job: DownloadJob) => void,
  opts: DownloadOptions
): Promise<string> {
  const advanced = opts.advanced ?? DEFAULT_ADVANCED_OPTIONS;
  const jobId = await startDownload({
    url: opts.url,
    quality: opts.quality,
    audioOnly: opts.audioOnly,
    subtitleOptions: opts.subtitleOptions,
    outputDir: opts.outputDir,
    advanced,
    // Pass metadata so the backend can persist it for queue restore.
    title: opts.title,
    thumbnail: opts.thumbnail,
    uploader: opts.uploader,
    duration: opts.duration,
  });

  const job: DownloadJob = {
    jobId,
    url: opts.url,
    title: opts.title?.trim() || 'Fetching…',
    thumbnail: opts.thumbnail,
    uploader: opts.uploader,
    duration: opts.duration,
    quality: opts.quality,
    audioOnly: opts.audioOnly,
    subtitleOptions: opts.subtitleOptions,
    format: computeExpectedFormat(opts.audioOnly, advanced),
    status: 'queued',
    progress: 0,
    speed: '',
    eta: '',
    createdAt: Date.now(),
  };

  addJob(job);
  return jobId;
}

/**
 * Hook that manages the full download flow:
 * 1. Fetch video info
 * 2. Start download via Tauri (returns job_id)
 * 3. Add job to Zustand queue store
 *
 * Progress updates arrive via Tauri events (handled in useQueue).
 */
export function useDownload() {
  const addJob = useQueueStore((s) => s.addJob);

  const [videoInfo, setVideoInfo] = useState<VideoInfo | null>(null);
  const [isFetching, setIsFetching] = useState(false);
  const [fetchError, setFetchError] = useState<string | null>(null);
  const requestIdRef = useRef(0);

  const fetchVideoInfo = useCallback(async (url: string) => {
    const reqId = ++requestIdRef.current;
    setIsFetching(true);
    setFetchError(null);
    setVideoInfo(null);
    try {
      const info = await getVideoInfo(url);
      if (reqId !== requestIdRef.current) return null;
      setVideoInfo(info);
      return info;
    } catch (err) {
      if (reqId !== requestIdRef.current) return null;
      setFetchError(extractErrorMessage(err, 'Failed to fetch video info'));
      return null;
    } finally {
      if (reqId === requestIdRef.current) {
        setIsFetching(false);
      }
    }
  }, []);

  const queueDownload = useCallback(
    async (opts: {
      url: string;
      quality: string;
      audioOnly: boolean;
      subtitleOptions: SubtitleOptions;
      advanced?: AdvancedOptions;
    }): Promise<string | null> => {
      try {
        return await enqueueDownloadJob(addJob, {
          url: opts.url,
          quality: opts.quality,
          audioOnly: opts.audioOnly,
          subtitleOptions: opts.subtitleOptions,
          advanced: opts.advanced ?? DEFAULT_ADVANCED_OPTIONS,
          title: videoInfo?.title,
          thumbnail: videoInfo?.thumbnail,
          uploader: videoInfo?.uploader,
          duration: videoInfo?.duration,
        });
      } catch (err) {
        throw new Error(extractErrorMessage(err, 'Failed to start download'));
      }
    },
    [videoInfo, addJob]
  );

  const clearVideoInfo = useCallback(() => {
    requestIdRef.current += 1;
    setVideoInfo(null);
    setFetchError(null);
    setIsFetching(false);
  }, []);

  return {
    videoInfo,
    isFetching,
    fetchError,
    fetchVideoInfo,
    queueDownload,
    clearVideoInfo,
  };
}

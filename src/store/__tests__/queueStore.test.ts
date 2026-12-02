import { beforeEach, describe, expect, it } from 'vitest';
import type { DownloadJob } from '../../types/download';
import { useQueueStore } from '../queueStore';

function makeJob(overrides: Partial<DownloadJob> = {}): DownloadJob {
  return {
    jobId: 'job-1',
    url: 'https://www.youtube.com/watch?v=abc',
    title: 'Sample Video',
    quality: '1080p',
    audioOnly: false,
    format: 'mp4',
    status: 'queued',
    progress: 0,
    speed: '',
    eta: '',
    createdAt: 1_700_000_000_000,
    ...overrides,
  };
}

describe('queueStore', () => {
  beforeEach(() => {
    useQueueStore.setState({
      jobs: [],
      activeCount: 0,
      maxConcurrent: 2,
      pendingEvents: {},
    });
  });

  it('reconciles applyQueuePatch by status priority so stale events never clobber paused/terminal state', () => {
    const store = useQueueStore.getState();
    store.addJob(makeJob({ jobId: 'j-paused', status: 'paused', progress: 40 }));
    store.addJob(makeJob({ jobId: 'j-done', status: 'completed', progress: 100 }));
    store.addJob(makeJob({ jobId: 'j-active', status: 'queued', progress: 0 }));

    store.applyQueuePatch({
      activeCount: 3,
      maxConcurrent: 4,
      jobs: [
        { jobId: 'j-paused', status: 'downloading', progress: 55, speed: '2MiB/s', eta: '00:10' },
        { jobId: 'j-done', status: 'downloading', progress: 80, speed: '1MiB/s', eta: '00:05' },
        { jobId: 'j-active', status: 'downloading', progress: 25, speed: '3MiB/s', eta: '00:20' },
      ],
    });

    const state = useQueueStore.getState();
    expect(state.maxConcurrent).toBe(4);
    expect(state.jobs.find((j) => j.jobId === 'j-paused')?.status).toBe('paused');
    expect(state.jobs.find((j) => j.jobId === 'j-done')?.status).toBe('completed');
    expect(state.jobs.find((j) => j.jobId === 'j-active')?.status).toBe('downloading');
    expect(state.activeCount).toBe(1);
  });

  it('handles markRetried and markCancelled while maintaining accurate activeCount', () => {
    const store = useQueueStore.getState();
    store.addJob(makeJob({ jobId: 'j-fail', status: 'failed', error: 'timeout' }));
    store.addJob(makeJob({ jobId: 'j-cancel', status: 'cancelled' }));
    store.addJob(makeJob({ jobId: 'j-merge', status: 'merging', progress: 99 }));
    store.addJob(makeJob({ jobId: 'j-done', status: 'completed', progress: 100 }));

    expect(useQueueStore.getState().activeCount).toBe(1);

    // Retry transitions failed/cancelled -> queued and clears error, ignoring completed jobs
    useQueueStore.getState().markRetried('j-fail');
    useQueueStore.getState().markRetried('j-cancel');
    useQueueStore.getState().markRetried('j-done');

    let next = useQueueStore.getState();
    const retriedFail = next.jobs.find((j) => j.jobId === 'j-fail')!;
    expect(retriedFail.status).toBe('queued');
    expect(retriedFail.error).toBeUndefined();
    expect(next.jobs.find((j) => j.jobId === 'j-cancel')?.status).toBe('queued');
    expect(next.jobs.find((j) => j.jobId === 'j-done')?.status).toBe('completed');

    // Cancelling an active merging job decrements derived activeCount to 0
    useQueueStore.getState().markCancelled('j-merge');
    next = useQueueStore.getState();
    expect(next.jobs.find((j) => j.jobId === 'j-merge')?.status).toBe('cancelled');
    expect(next.activeCount).toBe(0);
  });

  it('buffers early events before addJob() and applies them cleanly upon registration', () => {
    const store = useQueueStore.getState();

    // Progress and completion arrive before addJob resolves
    store.updateProgress({
      jobId: 'early-1',
      progress: 65,
      speed: '4MiB/s',
      eta: '00:05',
      status: 'downloading',
    });
    store.markComplete('early-1', 'C:\\Downloads\\early.mp4');

    // Late progress update must not override buffered terminal status
    store.updateProgress({
      jobId: 'early-1',
      progress: 70,
      speed: '4MiB/s',
      eta: '00:04',
      status: 'downloading',
    });

    expect(useQueueStore.getState().pendingEvents['early-1']?.status).toBe('completed');

    useQueueStore.getState().addJob(makeJob({ jobId: 'early-1', status: 'queued', progress: 0 }));

    const next = useQueueStore.getState();
    const added = next.jobs.find((j) => j.jobId === 'early-1')!;
    expect(added.status).toBe('completed');
    expect(added.progress).toBe(100);
    expect(added.filePath).toBe('C:\\Downloads\\early.mp4');
    expect(next.pendingEvents['early-1']).toBeUndefined();
  });
});

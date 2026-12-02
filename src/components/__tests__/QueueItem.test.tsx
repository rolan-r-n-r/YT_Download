import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import QueueItem from '../queue/QueueItem';
import * as tauriApi from '../../services/tauriApi';
import { useQueueStore } from '../../store/queueStore';
import type { DownloadJob } from '../../types/download';

vi.mock('../../services/tauriApi', async () => {
  const actual = await vi.importActual<typeof import('../../services/tauriApi')>(
    '../../services/tauriApi'
  );
  return {
    ...actual,
    retryDownload: vi.fn(),
    cancelDownload: vi.fn(),
    pauseDownload: vi.fn(),
    resumeDownload: vi.fn(),
    removeJob: vi.fn(),
  };
});

function makeJob(overrides: Partial<DownloadJob> = {}): DownloadJob {
  return {
    jobId: 'job-queue-1',
    url: 'https://www.youtube.com/watch?v=abc',
    title: 'Sample Queue Video',
    quality: '1080p',
    audioOnly: false,
    format: 'mp4',
    status: 'failed',
    progress: 0,
    speed: '',
    eta: '',
    error: 'Network connection reset',
    createdAt: 1_700_000_000_000,
    ...overrides,
  };
}

describe('QueueItem', () => {
  beforeEach(() => {
    useQueueStore.setState({
      jobs: [],
      activeCount: 0,
      maxConcurrent: 2,
      pendingEvents: {},
    });
    vi.mocked(tauriApi.retryDownload).mockResolvedValue(undefined);
    vi.mocked(tauriApi.cancelDownload).mockResolvedValue(undefined);
  });

  it('renders error text and invokes retryDownload + markRetried on Retry click', async () => {
    const failedJob = makeJob();
    useQueueStore.getState().addJob(failedJob);

    render(<QueueItem job={failedJob} />);

    expect(screen.getByText(/Network connection reset/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Retry download' }));

    await waitFor(() => expect(tauriApi.retryDownload).toHaveBeenCalledWith('job-queue-1'));
    expect(useQueueStore.getState().jobs[0].status).toBe('queued');
  });

  it('invokes cancelDownload and displays totalSize + stage text for active/postprocessing jobs', async () => {
    const activeJob = makeJob({
      jobId: 'job-active-1',
      status: 'downloading',
      progress: 45,
      totalSize: '120.0MiB',
      speed: '2.5MiB/s',
      eta: '00:12',
      error: undefined,
    });

    const { rerender } = render(<QueueItem job={activeJob} />);

    expect(screen.getByText(/45% of 120\.0MiB · 2\.5 MB\/s/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(tauriApi.cancelDownload).toHaveBeenCalledWith('job-active-1'));

    rerender(<QueueItem job={{ ...activeJob, status: 'converting' }} />);
    expect(screen.getByText('🎵 Converting audio…')).toBeInTheDocument();

    rerender(<QueueItem job={{ ...activeJob, status: 'finalizing' }} />);
    expect(screen.getByText('✨ Finalizing metadata…')).toBeInTheDocument();
  });

  it('expands and copies long error messages', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });

    const longError =
      'ERROR: [youtube] dQw4w9WgXcQ: Video unavailable in this region due to uploader geo-restriction settings';
    const failedJob = makeJob({ error: longError });

    render(<QueueItem job={failedJob} />);

    // Truncated initially with Show details toggle
    expect(screen.queryByText(new RegExp(longError))).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Show details' }));
    expect(screen.getByText(/geo-restriction settings/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Copy error' }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(longError));
  });
});

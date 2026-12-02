import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import QueuePage from '../../pages/QueuePage';
import * as tauriApi from '../../services/tauriApi';
import { useQueueStore } from '../../store/queueStore';
import type { DownloadJob } from '../../types/download';

vi.mock('../../services/tauriApi', async () => {
  const actual = await vi.importActual<typeof import('../../services/tauriApi')>(
    '../../services/tauriApi'
  );
  return {
    ...actual,
    pauseDownload: vi.fn(),
    resumeDownload: vi.fn(),
    retryDownload: vi.fn(),
    clearFinished: vi.fn(),
  };
});

function makeJob(overrides: Partial<DownloadJob> = {}): DownloadJob {
  return {
    jobId: 'j1',
    url: 'https://www.youtube.com/watch?v=abc',
    title: 'Video Title',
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

describe('QueuePage', () => {
  beforeEach(() => {
    useQueueStore.setState({
      jobs: [],
      activeCount: 0,
      maxConcurrent: 2,
      pendingEvents: {},
    });
    vi.mocked(tauriApi.pauseDownload).mockResolvedValue(undefined);
    vi.mocked(tauriApi.resumeDownload).mockResolvedValue(undefined);
    vi.mocked(tauriApi.retryDownload).mockResolvedValue(undefined);
    vi.mocked(tauriApi.clearFinished).mockResolvedValue(undefined);
  });

  it('shows accurate non-finished status summary, filters by status, and triggers batch actions', async () => {
    useQueueStore.getState().addJob(makeJob({ jobId: 'j-paused', title: 'Paused Clip', status: 'paused', progress: 30 }));
    useQueueStore.getState().addJob(makeJob({ jobId: 'j-failed', title: 'Failed Clip', status: 'failed', error: 'Boom' }));
    useQueueStore.getState().addJob(makeJob({ jobId: 'j-done', title: 'Done Clip', status: 'completed', progress: 100 }));

    render(<QueuePage />);

    // Must not falsely say "All downloads finished" while paused/failed remain
    expect(screen.queryByText('All downloads finished')).not.toBeInTheDocument();
    expect(screen.getByText('1 paused · 1 failed')).toBeInTheDocument();

    // Filter to Failed
    fireEvent.click(screen.getByRole('button', { name: 'Failed (1)' }));
    expect(screen.getByText('Failed Clip')).toBeInTheDocument();
    expect(screen.queryByText('Paused Clip')).not.toBeInTheDocument();

    // Batch actions: Retry all failed, Resume all, Clear finished
    fireEvent.click(screen.getByRole('button', { name: /Retry all failed/i }));
    await waitFor(() => expect(tauriApi.retryDownload).toHaveBeenCalledWith('j-failed'));

    fireEvent.click(screen.getByRole('button', { name: /Resume all/i }));
    await waitFor(() => expect(tauriApi.resumeDownload).toHaveBeenCalledWith('j-paused'));

    fireEvent.click(screen.getByRole('button', { name: /Clear finished/i }));
    expect(screen.queryByText('Done Clip')).not.toBeInTheDocument();
  });
});

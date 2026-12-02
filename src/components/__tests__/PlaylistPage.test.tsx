import { MemoryRouter } from 'react-router-dom';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import PlaylistPage from '../../pages/PlaylistPage';
import * as tauriApi from '../../services/tauriApi';
import { useQueueStore } from '../../store/queueStore';

vi.mock('../../services/tauriApi', async () => {
  const actual = await vi.importActual<typeof import('../../services/tauriApi')>(
    '../../services/tauriApi'
  );
  return {
    ...actual,
    getPlaylistInfo: vi.fn(),
    startDownload: vi.fn(),
  };
});

describe('PlaylistPage', () => {
  beforeEach(() => {
    useQueueStore.setState({ jobs: [], activeCount: 0, maxConcurrent: 2, pendingEvents: {} });
    vi.mocked(tauriApi.startDownload).mockResolvedValue('job-pl-1');
    vi.mocked(tauriApi.getPlaylistInfo).mockResolvedValue({
      id: 'PL1000',
      title: 'Large Test Playlist',
      uploader: 'Creator',
      entryCount: 1000,
      entries: Array.from({ length: 1000 }, (_, i) => ({
        id: `vid-${i + 1}`,
        title: `Entry ${i + 1}`,
        url: `https://www.youtube.com/watch?v=v${i + 1}`,
        duration: 120,
      })),
    });
  });

  it('auto-fetches routed playlist URL, virtualizes 1000 entries, and toggles selection', async () => {
    render(
      <MemoryRouter
        initialEntries={[
          {
            pathname: '/playlist',
            state: { playlistUrl: 'https://www.youtube.com/playlist?list=PL1000' },
          },
        ]}
      >
        <PlaylistPage />
      </MemoryRouter>
    );

    await waitFor(() => expect(screen.getByText('Large Test Playlist')).toBeInTheDocument());
    expect(screen.getByText('1000 selected')).toBeInTheDocument();

    // Full 4K / 2K / codec / subtitle presets are exposed via shared FormatSelector
    expect(screen.getByRole('button', { name: '4K' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '2K' })).toBeInTheDocument();

    // Virtualization mounts only the visible viewport slice (+ overscan), not all 1000 rows.
    const renderedEntries = screen.getAllByText(/^Entry \d+$/);
    expect(renderedEntries.length).toBeLessThan(50);

    // Select all checkbox unselects all 1000 entries immediately
    const selectAllCheckbox = screen.getByLabelText('Select all playlist items');
    fireEvent.click(selectAllCheckbox);
    expect(screen.getByText('0 selected')).toBeInTheDocument();
  });

  it('queues selected entries with 4K/VP9/subtitle options and full entry metadata', async () => {
    vi.mocked(tauriApi.getPlaylistInfo).mockResolvedValueOnce({
      id: 'PLSMALL',
      title: 'Small Playlist',
      uploader: 'Playlist Channel',
      entryCount: 1,
      entries: [
        {
          id: 'v1',
          title: 'Episode One',
          url: 'https://www.youtube.com/watch?v=ep1',
          duration: 345,
          thumbnail: 'https://i.ytimg.com/vi/ep1/hqdefault.jpg',
          uploader: 'Episode Author',
        },
      ],
    });

    render(
      <MemoryRouter
        initialEntries={[
          {
            pathname: '/playlist',
            state: { playlistUrl: 'https://www.youtube.com/playlist?list=PLSMALL' },
          },
        ]}
      >
        <PlaylistPage />
      </MemoryRouter>
    );

    await waitFor(() => expect(screen.getByText('Small Playlist')).toBeInTheDocument());

    fireEvent.click(screen.getByRole('button', { name: '4K' }));
    fireEvent.click(screen.getByRole('button', { name: 'VP9' }));
    fireEvent.click(screen.getByRole('button', { name: 'Sidecar (.srt)' }));
    fireEvent.click(screen.getByRole('button', { name: /Queue 1 Download/i }));

    await waitFor(() =>
      expect(tauriApi.startDownload).toHaveBeenCalledWith(
        expect.objectContaining({
          url: 'https://www.youtube.com/watch?v=ep1',
          quality: '2160p',
          audioOnly: false,
          title: 'Episode One',
          thumbnail: 'https://i.ytimg.com/vi/ep1/hqdefault.jpg',
          uploader: 'Episode Author',
          duration: 345,
          subtitleOptions: expect.objectContaining({ enabled: true, mode: 'sidecar' }),
          advanced: expect.objectContaining({ videoCodec: 'vp9' }),
        })
      )
    );
  });
});

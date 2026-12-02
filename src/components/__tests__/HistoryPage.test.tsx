import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import HistoryPage from '../../pages/HistoryPage';
import * as tauriApi from '../../services/tauriApi';
import type { HistoryItem } from '../../types/download';

vi.mock('../../services/tauriApi', async () => {
  const actual = await vi.importActual<typeof import('../../services/tauriApi')>(
    '../../services/tauriApi'
  );
  return {
    ...actual,
    getHistory: vi.fn(),
    deleteHistoryItem: vi.fn(),
    clearHistory: vi.fn(),
  };
});

function makeHistoryItem(idx: number, overrides: Partial<HistoryItem> = {}): HistoryItem {
  return {
    jobId: `hist-${idx}`,
    url: `https://www.youtube.com/watch?v=v${idx}`,
    title: `History Entry ${idx}`,
    uploader: `Channel ${idx}`,
    thumbnail: null,
    duration: 90,
    filePath: `C:\\Downloads\\entry_${idx}.mp4`,
    fileSize: 2_048_576,
    format: 'mp4',
    quality: '1080p',
    audioOnly: false,
    status: 'completed',
    createdAt: 1_700_000_000_000 - idx * 1_000,
    completedAt: 1_700_000_005_000 - idx * 1_000,
    ...overrides,
  };
}

describe('HistoryPage', () => {
  beforeEach(() => {
    vi.mocked(tauriApi.deleteHistoryItem).mockResolvedValue(undefined);
    vi.mocked(tauriApi.clearHistory).mockResolvedValue(undefined);
  });

  it('supports search/format filters, Copy URL, Re-download navigation, Load more pagination, and Clear confirmation dialog', async () => {
    const page0 = Array.from({ length: 50 }, (_, i) =>
      makeHistoryItem(i + 1, i === 1 ? { title: 'Audio Track', audioOnly: true, format: 'mp3' } : {})
    );
    const page1 = [makeHistoryItem(51, { title: 'Older Item 51' })];

    vi.mocked(tauriApi.getHistory).mockImplementation(async (page) => {
      if (page === 0) return page0;
      if (page === 1) return page1;
      return [];
    });

    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });

    render(
      <MemoryRouter initialEntries={['/history']}>
        <Routes>
          <Route path="/history" element={<HistoryPage />} />
          <Route path="/" element={<div data-testid="download-route">Download Route</div>} />
        </Routes>
      </MemoryRouter>
    );

    await waitFor(() => expect(screen.getByText('50 completed downloads')).toBeInTheDocument());

    // Pagination: clicking Load more fetches page 1 and appends item 51
    fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
    await waitFor(() => expect(tauriApi.getHistory).toHaveBeenCalledWith(1, 50));
    expect(screen.getByText('51 completed downloads')).toBeInTheDocument();

    // Filter by Audio
    fireEvent.click(screen.getByRole('button', { name: 'Audio' }));
    expect(screen.getByText('Audio Track')).toBeInTheDocument();
    expect(screen.queryByText('History Entry 1')).not.toBeInTheDocument();

    // Reset filter and search by title
    fireEvent.click(screen.getByRole('button', { name: 'All' }));
    const searchInput = screen.getByLabelText('Search download history');
    fireEvent.change(searchInput, { target: { value: 'Audio Track' } });
    expect(screen.getByText('Audio Track')).toBeInTheDocument();
    expect(screen.queryByText('History Entry 1')).not.toBeInTheDocument();

    // Copy URL action
    fireEvent.click(screen.getByRole('button', { name: 'Copy URL for Audio Track' }));
    await waitFor(() =>
      expect(writeText).toHaveBeenCalledWith('https://www.youtube.com/watch?v=v2')
    );

    // Clear all requires confirmation dialog before calling clearHistory
    fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
    expect(tauriApi.clearHistory).not.toHaveBeenCalled();
    expect(screen.getByText('Clear download history?')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'Clear History' }));
    await waitFor(() => expect(tauriApi.clearHistory).toHaveBeenCalledTimes(1));
  });

  it('navigates to Download route on Re-download click', async () => {
    vi.mocked(tauriApi.getHistory).mockResolvedValue([makeHistoryItem(1)]);

    render(
      <MemoryRouter initialEntries={['/history']}>
        <Routes>
          <Route path="/history" element={<HistoryPage />} />
          <Route path="/" element={<div data-testid="download-route">Download Route</div>} />
        </Routes>
      </MemoryRouter>
    );

    await waitFor(() => expect(screen.getByText('History Entry 1')).toBeInTheDocument());
    fireEvent.click(screen.getByRole('button', { name: 'Re-download History Entry 1' }));

    expect(screen.getByTestId('download-route')).toBeInTheDocument();
  });
});

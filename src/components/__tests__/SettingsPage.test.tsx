import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPage from '../../pages/SettingsPage';
import * as tauriApi from '../../services/tauriApi';
import { useSettingsStore } from '../../store/settingsStore';
import { DEFAULT_SETTINGS } from '../../types/settings';

vi.mock('../../services/tauriApi', async () => {
  const actual = await vi.importActual<typeof import('../../services/tauriApi')>(
    '../../services/tauriApi'
  );
  return {
    ...actual,
    checkBinaries: vi.fn(),
    saveSettings: vi.fn(),
    selectFolder: vi.fn(),
    selectCookieFile: vi.fn(),
  };
});

describe('SettingsPage', () => {
  beforeEach(() => {
    useSettingsStore.setState({
      settings: { ...DEFAULT_SETTINGS },
      isLoaded: true,
    });
    vi.mocked(tauriApi.checkBinaries).mockResolvedValue({
      ytdlp: { name: 'yt-dlp', found: true, version: '2025.01.01', path: 'C:\\tools\\yt-dlp.exe' },
      ffmpeg: { name: 'ffmpeg', found: true, version: '7.1', path: 'C:\\tools\\ffmpeg.exe' },
    });
    vi.mocked(tauriApi.saveSettings).mockResolvedValue(undefined);
  });

  it('keeps default downloadDir empty, tracks dirty edits, resets, and saves updated path', async () => {
    render(<SettingsPage />);

    // Wait for initial mount binary check to settle cleanly
    await waitFor(() => expect(screen.getByText('yt-dlp')).toBeInTheDocument());

    const folderInput = screen.getByPlaceholderText('Default: ~/Downloads') as HTMLInputElement;
    expect(folderInput.value).toBe('');
    expect(screen.queryByText('You have unsaved changes')).not.toBeInTheDocument();

    // Editing downloadDir marks form dirty without fake default prefixing
    fireEvent.change(folderInput, { target: { value: 'D:\\Media' } });
    expect(folderInput.value).toBe('D:\\Media');
    expect(screen.getByText('You have unsaved changes')).toBeInTheDocument();

    // Reset button restores empty string (system default)
    fireEvent.click(screen.getByRole('button', { name: 'Reset download folder to default' }));
    expect(folderInput.value).toBe('');
    expect(screen.queryByText('You have unsaved changes')).not.toBeInTheDocument();

    // Enter path again and click Save Settings
    fireEvent.change(folderInput, { target: { value: 'C:\\Videos' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save Settings' }));

    await waitFor(() =>
      expect(tauriApi.saveSettings).toHaveBeenCalledWith(
        expect.objectContaining({ downloadDir: 'C:\\Videos' })
      )
    );
  });

  it('persists theme selection immediately and saves historyRetentionDays', async () => {
    render(<SettingsPage />);
    await waitFor(() => expect(screen.getByText('yt-dlp')).toBeInTheDocument());

    // Selecting Light theme updates store and triggers immediate persistence
    fireEvent.click(screen.getByRole('button', { name: 'Light' }));
    await waitFor(() =>
      expect(tauriApi.saveSettings).toHaveBeenCalledWith(
        expect.objectContaining({ theme: 'light' })
      )
    );
    expect(useSettingsStore.getState().settings.theme).toBe('light');

    // Change history retention via MUI Select and click Save Settings
    const retentionSelect = screen.getByLabelText('History retention').closest('.MuiSelect-select')
      ?? screen.getByText('30 days (default)');
    fireEvent.mouseDown(retentionSelect);
    fireEvent.click(screen.getByRole('option', { name: '7 days' }));

    fireEvent.click(screen.getByRole('button', { name: 'Save Settings' }));
    await waitFor(() =>
      expect(tauriApi.saveSettings).toHaveBeenCalledWith(
        expect.objectContaining({ historyRetentionDays: 7 })
      )
    );
  });

  it('saves settings via Ctrl+S keyboard shortcut', async () => {
    render(<SettingsPage />);
    await waitFor(() => expect(screen.getByText('yt-dlp')).toBeInTheDocument());

    const folderInput = screen.getByPlaceholderText('Default: ~/Downloads') as HTMLInputElement;
    fireEvent.change(folderInput, { target: { value: 'D:\\CtrlSaved' } });
    fireEvent.keyDown(window, { key: 's', ctrlKey: true });

    await waitFor(() =>
      expect(tauriApi.saveSettings).toHaveBeenCalledWith(
        expect.objectContaining({ downloadDir: 'D:\\CtrlSaved' })
      )
    );
  });
});

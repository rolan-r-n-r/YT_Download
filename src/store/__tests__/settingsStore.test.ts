import { beforeEach, describe, expect, it } from 'vitest';
import { DEFAULT_DOWNLOAD_PREFERENCES, DEFAULT_SETTINGS } from '../../types/settings';
import { useSettingsStore } from '../settingsStore';

describe('settingsStore', () => {
  beforeEach(() => {
    localStorage.clear();
    useSettingsStore.setState({
      settings: { ...DEFAULT_SETTINGS },
      downloadPreferences: { ...DEFAULT_DOWNLOAD_PREFERENCES },
      isLoaded: false,
    });
  });

  it('rehydrates partial localStorage theme and downloadPreferences while preserving defaults', async () => {
    localStorage.setItem(
      'yt-downloader-settings',
      JSON.stringify({
        state: {
          settings: { theme: 'light' },
          downloadPreferences: { audioOnly: true, audioFormat: 'flac', audioQuality: '320' },
        },
        version: 0,
      })
    );

    await useSettingsStore.persist.rehydrate();
    const state = useSettingsStore.getState();

    expect(state.settings.theme).toBe('light');
    expect(state.settings.maxConcurrentDownloads).toBe(DEFAULT_SETTINGS.maxConcurrentDownloads);
    expect(state.settings.fileNameTemplate).toBe(DEFAULT_SETTINGS.fileNameTemplate);
    expect(state.settings.cookieBrowser).toBe(DEFAULT_SETTINGS.cookieBrowser);
    expect(state.settings.historyRetentionDays).toBe(DEFAULT_SETTINGS.historyRetentionDays);
    expect(state.downloadPreferences.audioOnly).toBe(true);
    expect(state.downloadPreferences.audioFormat).toBe('flac');
    expect(state.downloadPreferences.audioQuality).toBe('320');
    expect(state.downloadPreferences.quality).toBe(DEFAULT_DOWNLOAD_PREFERENCES.quality);
    expect(state.downloadPreferences.videoCodec).toBe(DEFAULT_DOWNLOAD_PREFERENCES.videoCodec);
    // Partial cache hydration must never skip backend SQLite load
    expect(state.isLoaded).toBe(false);
  });

  it('persists theme + downloadPreferences via partialize and merges full settings updates cleanly', () => {
    const store = useSettingsStore.getState();
    store.setSettings({
      ...DEFAULT_SETTINGS,
      theme: 'dark',
      downloadDir: 'C:\\Videos',
      maxConcurrentDownloads: 4,
    });
    store.setDownloadPreferences({ audioOnly: true, audioFormat: 'flac', audioQuality: '320' });

    const updated = useSettingsStore.getState();
    expect(updated.isLoaded).toBe(true);
    expect(updated.settings.downloadDir).toBe('C:\\Videos');
    expect(updated.settings.maxConcurrentDownloads).toBe(4);
    expect(updated.downloadPreferences.audioFormat).toBe('flac');

    const persistedRaw = JSON.parse(localStorage.getItem('yt-downloader-settings') || '{}');
    expect(persistedRaw.state.settings).toEqual({ theme: 'dark' });
    expect(persistedRaw.state.downloadPreferences).toMatchObject({
      audioOnly: true,
      audioFormat: 'flac',
      audioQuality: '320',
    });

    updated.updateSetting('maxConcurrentDownloads', 5);
    expect(useSettingsStore.getState().settings.maxConcurrentDownloads).toBe(5);
  });
});

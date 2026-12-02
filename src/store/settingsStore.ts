import { create } from 'zustand';
import { persist } from 'zustand/middleware';
import { immer } from 'zustand/middleware/immer';
import type { AppSettings, DownloadPreferences } from '../types/settings';
import { DEFAULT_DOWNLOAD_PREFERENCES, DEFAULT_SETTINGS } from '../types/settings';

interface SettingsStore {
  settings: AppSettings;
  downloadPreferences: DownloadPreferences;
  isLoaded: boolean;
  setSettings: (settings: AppSettings) => void;
  updateSetting: <K extends keyof AppSettings>(key: K, value: AppSettings[K]) => void;
  setDownloadPreferences: (prefs: Partial<DownloadPreferences>) => void;
  setLoaded: (loaded: boolean) => void;
}

export const useSettingsStore = create<SettingsStore>()(
  persist(
    immer((set) => ({
      settings: DEFAULT_SETTINGS,
      downloadPreferences: DEFAULT_DOWNLOAD_PREFERENCES,
      isLoaded: false,

      setSettings: (settings) =>
        set((state) => {
          state.settings = { ...DEFAULT_SETTINGS, ...settings };
          state.isLoaded = true;
        }),

      updateSetting: (key, value) =>
        set((state) => {
          (state.settings as Record<string, unknown>)[key] = value;
        }),

      setDownloadPreferences: (prefs) =>
        set((state) => {
          state.downloadPreferences = { ...state.downloadPreferences, ...prefs };
        }),

      setLoaded: (loaded) =>
        set((state) => {
          state.isLoaded = loaded;
        }),
    })),
    {
      name: 'yt-downloader-settings',
      // Only persist theme + download format preferences locally; backend SQLite owns the rest
      partialize: (state) => ({
        settings: { theme: state.settings.theme },
        downloadPreferences: state.downloadPreferences,
      }),
      merge: (persistedState, currentState) => {
        const persisted = persistedState as
          | { settings?: Partial<AppSettings>; downloadPreferences?: Partial<DownloadPreferences> }
          | undefined;
        const persistedSettings =
          persisted && typeof persisted.settings === 'object' && persisted.settings !== null
            ? persisted.settings
            : {};
        const persistedPrefs =
          persisted &&
          typeof persisted.downloadPreferences === 'object' &&
          persisted.downloadPreferences !== null
            ? persisted.downloadPreferences
            : {};
        return {
          ...currentState,
          settings: {
            ...DEFAULT_SETTINGS,
            ...currentState.settings,
            ...persistedSettings,
          },
          downloadPreferences: {
            ...DEFAULT_DOWNLOAD_PREFERENCES,
            ...currentState.downloadPreferences,
            ...persistedPrefs,
          },
          // Never treat localStorage partial hydration as loaded from SQLite
          isLoaded: false,
        };
      },
    }
  )
);

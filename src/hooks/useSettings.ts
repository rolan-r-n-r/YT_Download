import { useEffect, useCallback } from 'react';
import { useSettingsStore } from '../store/settingsStore';
import { getSettings, saveSettings, IS_TAURI } from '../services/tauriApi';
import type { AppSettings } from '../types/settings';

let inflightHydration: Promise<void> | null = null;

/**
 * Hook to load and persist application settings via Tauri/SQLite.
 */
export function useSettings() {
  const { settings, isLoaded, setSettings, updateSetting } = useSettingsStore();

  // Load settings from Rust/SQLite on first mount (deduplicated across callers/StrictMode)
  useEffect(() => {
    if (isLoaded || !IS_TAURI) return;
    if (!inflightHydration) {
      inflightHydration = getSettings()
        .then((s) => {
          if (s) useSettingsStore.getState().setSettings(s);
        })
        .catch(console.error)
        .finally(() => {
          inflightHydration = null;
        });
    }
  }, [isLoaded]);

  const save = useCallback(
    async (partial?: Partial<AppSettings>) => {
      const current = useSettingsStore.getState().settings;
      const updated = partial ? { ...current, ...partial } : current;
      setSettings(updated);
      await saveSettings(updated);
    },
    [setSettings]
  );

  return { settings, isLoaded, save, updateSetting };
}

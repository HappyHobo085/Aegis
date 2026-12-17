// Design notes: src/DESIGN-NOTES.md § hooks/useSettings.ts
import { useCallback, useEffect, useRef, useState } from 'react';
import type { Settings } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import { applyTheme, watchSystemTheme } from '../lib/theme';
import { onSyncChange } from '../lib/syncBus';
import { publishSettings } from '../lib/settingsBus';

const emptySettings: Settings = {
  homeUrl: '',
  primaryColor: '#2563eb',
  defaultSearchTemplate: '',
  searchEngines: [],
  hideChromeByDefault: false,
  downloadDir: '',
  httpsOnly: true,
  tabIdleTimeout: 30,
  webrtcPolicy: 'public-only',
  themeMode: 'system',
  syncServerUrl: '',
  antiFingerprint: 'off',
};

export function useSettings(): {
  settings: Settings;
  update(partial: Partial<Settings>): Promise<void>;
} {
  const [settings, setSettings] = useState<Settings>(emptySettings);
  const settingsRef = useRef<Settings>(emptySettings);

  useEffect(() => {
    let active = true;
    void aegis.settings.get().then((s) => {
      if (active) {
        setSettings(s);
        settingsRef.current = s;
      }
    });
    const off = onSyncChange('settings', () => {
      void aegis.settings.get().then((s) => {
        if (!active) return;
        setSettings(s);
        settingsRef.current = s;
        applyTheme(s);
        publishSettings(s);
      });
    });
    const offWatch = watchSystemTheme(() => {
      applyTheme(settingsRef.current);
    });
    return () => {
      active = false;
      off();
      offWatch();
    };
  }, []);

  const update = useCallback(async (partial: Partial<Settings>): Promise<void> => {
    const next = await aegis.settings.set(partial);
    setSettings(next);
    settingsRef.current = next;
    if (partial.primaryColor !== undefined || partial.themeMode !== undefined) {
      applyTheme(next);
    }
    publishSettings(next);
  }, []);

  return { settings, update };
}

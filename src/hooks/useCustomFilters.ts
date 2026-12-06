import { useCallback, useEffect, useState } from 'react';
import { aegis } from '../lib/ipcClient';
import { onSyncChange } from '../lib/syncBus';

export function useCustomFilters(): {
  text: string;
  save(text: string): Promise<void>;
} {
  const [text, setText] = useState<string>('');

  useEffect(() => {
    let active = true;
    const load = () =>
      void aegis.customFilters.get().then((stored) => {
        if (active) setText(stored);
      });
    // BUG(F2): `picker.onPicked` is an async `listen()` — its backend listener exists only
    const offPicked = aegis.picker.onPicked(load);
    load();
    const off = onSyncChange('customFilters', load);
    return () => {
      active = false;
      off();
      offPicked();
    };
  }, []);

  const save = useCallback(async (next: string): Promise<void> => {
    setText(await aegis.customFilters.set(next));
  }, []);

  return { text, save };
}

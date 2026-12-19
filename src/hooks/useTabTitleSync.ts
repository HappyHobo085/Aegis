// Design notes: src/DESIGN-NOTES.md § hooks/useTabTitleSync.ts
import { useEffect, useRef } from 'react';
import type { ViewId } from '../../shared/types';
import { aegis } from '../lib/ipcClient';

export function useTabTitleSync(): void {
  const last = useRef(new Map<ViewId, string>());

  useEffect(() => {
    const seen = last.current;
    const unsubscribe = aegis.nav.onState((s) => {
      const title = s.title?.trim() ?? '';
      if (!title || seen.get(s.viewId) === title) return;
      seen.set(s.viewId, title);
      void aegis.tabs.setTitle(s.viewId, title);
    });
    return () => {
      seen.clear();
      unsubscribe();
    };
  }, []);
}

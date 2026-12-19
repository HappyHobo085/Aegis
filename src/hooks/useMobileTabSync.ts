// Design notes: src/DESIGN-NOTES.md § hooks/useMobileTabSync.ts
import { useEffect, useRef } from 'react';
import type { TabMeta, ViewId } from '../../shared/types';
import { activateTab, closeTab, discardTab } from '../lib/ipcClient';

export function useMobileTabSync(tabs: TabMeta[], activeId: ViewId): void {
  const prevTabs = useRef<TabMeta[] | null>(null);
  const activatedId = useRef<ViewId | null>(null);

  useEffect(() => {
    const active = tabs.find((t) => t.id === activeId);

    if (active && activatedId.current !== activeId) {
      activateTab(activeId, active.url, active.private);
      activatedId.current = activeId;
    }

    const before = prevTabs.current;
    if (before) {
      for (const b of before) {
        if (!tabs.some((t) => t.id === b.id)) closeTab(b.id);
      }
      for (const b of before) {
        const now = tabs.find((t) => t.id === b.id);
        if (b.live && now && !now.live) discardTab(b.id);
      }
    }
    prevTabs.current = tabs;
  }, [tabs, activeId]);
}

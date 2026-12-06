import { useCallback, useEffect, useRef, useState } from 'react';
import type { AdblockState, BlockedCount, ViewId } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import { onSyncChange } from '../lib/syncBus';
import { hostOf } from '../lib/url';

const emptyState: AdblockState = {
  enabled: true,
  allowlistedHosts: [],
  sessionBlocked: 0,
};

export function useAdblock(
  viewId: ViewId,
  currentUrl: string,
): {
  state: AdblockState;
  page: number;
  setEnabled(enabled: boolean): void;
  toggleAllowlist(): void;
  removeAllowlist(host: string): void;
  clearAllowlist(): void;
} {
  const [state, setState] = useState<AdblockState>(emptyState);
  const [page, setPage] = useState<number>(0);

  const urlRef = useRef<string>(currentUrl);
  urlRef.current = currentUrl;

  useEffect(() => {
    let active = true;
    // BUG(F2): subscribe BEFORE the seed fetch. `onBlockedCount` registers its backend
    let sawCount = false;
    const unsubscribe = aegis.adblock.onBlockedCount((c: BlockedCount) => {
      if (c.viewId !== viewId) return;
      sawCount = true;
      setPage(c.page);
      setState((prev) =>
        prev.sessionBlocked === c.session ? prev : { ...prev, sessionBlocked: c.session },
      );
    });
    void aegis.adblock.getState(viewId).then((s) => {
      if (!active) return;
      if (sawCount) {
        setState((prev) => ({
          ...s,
          sessionBlocked: Math.max(s.sessionBlocked, prev.sessionBlocked),
        }));
        return;
      }
      setState(s);
      setPage(s.pageBlocked ?? 0);
    });
    const offSync = onSyncChange('allowlist', () => {
      void aegis.adblock.getState(viewId).then((s) => {
        if (active) setState(s);
      });
    });
    return () => {
      active = false;
      unsubscribe();
      offSync();
    };
  }, [viewId]);

  const setEnabled = useCallback((enabled: boolean) => {
    void aegis.adblock.setEnabled(enabled).then((s) => setState(s));
  }, []);

  const toggleAllowlist = useCallback(() => {
    const host = hostOf(urlRef.current);
    if (host === null) return;
    void aegis.adblock.toggleAllowlist(host).then((s) => setState(s));
  }, []);

  const removeAllowlist = useCallback((host: string) => {
    void aegis.adblock.removeAllowlist(host).then((s) => setState(s));
  }, []);

  const clearAllowlist = useCallback(() => {
    void aegis.adblock.clearAllowlist().then((s) => setState(s));
  }, []);

  return {
    state,
    page,
    setEnabled,
    toggleAllowlist,
    removeAllowlist,
    clearAllowlist,
  };
}

import { useCallback, useEffect, useRef, useState } from 'react';
import type { NavState, ViewId } from '../../shared/types';
import { PRIMARY_VIEW_ID } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import { addressParse } from '../lib/addressParse';
import { toast } from '../lib/toast';
import { onSettingsChange } from '../lib/settingsBus';

const emptyState = (viewId: ViewId): NavState => ({
  viewId,
  url: '',
  title: '',
  canGoBack: false,
  canGoForward: false,
  isLoading: false,
  crashed: false,
});

export function useNav(viewId: ViewId): {
  state: NavState;
  navigate(raw: string): void;
  back(): void;
  forward(): void;
  reloadOrStop(): void;
  home(): void;
  /** The active search template, exposed for the omnibox's "Search for …" row. */
  searchTemplate: string;
} {
  const [state, setState] = useState<NavState>(() => emptyState(viewId));
  const [searchTemplate, setSearchTemplate] = useState<string>('https://duckduckgo.com/?q=%s');
  const stateRef = useRef<NavState>(state);
  stateRef.current = state;

  useEffect(() => {
    let active = true;
    // BUG(F2): subscribe BEFORE the seed fetch. `nav.onState` registers its backend listener
    let sawEvent = false;
    const unsubscribe = aegis.nav.onState((s) => {
      if (s.viewId !== viewId) return;
      sawEvent = true;
      setState(s);
    });
    void aegis.nav.getState(viewId).then((s) => {
      if (active && !sawEvent) setState(s);
    });
    void aegis.settings.get().then((s) => {
      if (active) setSearchTemplate(s.defaultSearchTemplate);
    });
    const offSettings = onSettingsChange((s) => {
      if (active) setSearchTemplate(s.defaultSearchTemplate);
    });
    return () => {
      active = false;
      offSettings();
      unsubscribe();
    };
  }, [viewId]);

  const navigate = useCallback(
    (raw: string) => {
      const result = addressParse(raw, {
        currentUrl: stateRef.current.url,
        searchTemplate,
      });
      if (result.kind === 'reload') {
        void aegis.nav.reloadOrStop(viewId);
      } else if (result.kind === 'navigate') {
        void aegis.nav.navigate(viewId, result.url);
      } else if (result.kind === 'rejected') {
        console.warn('Address rejected:', result.reason);
        toast.error(result.reason || "That address can't be opened.");
      }
    },
    [viewId, searchTemplate],
  );

  const back = useCallback(() => {
    void aegis.nav.back(viewId);
  }, [viewId]);
  const forward = useCallback(() => {
    void aegis.nav.forward(viewId);
  }, [viewId]);
  const reloadOrStop = useCallback(() => {
    void aegis.nav.reloadOrStop(viewId);
  }, [viewId]);
  const home = useCallback(() => {
    void aegis.nav.home(viewId);
  }, [viewId]);

  return { state, navigate, back, forward, reloadOrStop, home, searchTemplate };
}

export { PRIMARY_VIEW_ID } from '../../shared/types';

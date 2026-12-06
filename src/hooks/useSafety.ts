import { useCallback, useEffect, useState } from 'react';
import type { SafetyInterstitialPayload } from '../../shared/types';
import { aegis } from '../lib/ipcClient';

export function useSafety() {
  const [interstitial, setInterstitial] = useState<SafetyInterstitialPayload | null>(null);

  useEffect(() => {
    let active = true;
    // BUG(F2): subscribe BEFORE the seed fetch, or an interstitial raised while
    let sawEvent = false;
    const unsubscribe = aegis.safety.onInterstitial((p) => {
      sawEvent = true;
      setInterstitial(p);
    });
    void aegis.safety.getState().then((s) => {
      if (active && !sawEvent) setInterstitial(s);
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, []);

  const proceed = useCallback((url: string): Promise<void> => aegis.safety.proceed(url), []);
  return { interstitial, proceed };
}
